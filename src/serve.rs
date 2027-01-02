//! Local web UI and JSON API. One embedded HTML page, a handful of endpoints,
//! all backed by the same functions the MCP server uses. With `--allow-edit`
//! the page can also write YAML files, through `edit.rs`.
//!
//! Every space is served under `/s/<id>/` (page and API alike); a bare `/api/...`
//! goes to the default space so single-folder set-ups keep working.

//!
//! Every route but the login itself needs a sign-in. Two tokens (0.3.6): the login
//! token signs a person in to the page, which keeps a cookie made from it (never the
//! token itself); agents send the agent token to `/mcp` as `Authorization: Bearer`.
//! Page writes take the cookie only, so an agent can propose and never accept.
//! `POST /mcp` speaks MCP's Streamable HTTP transport through the same `Hub`
//! as `lorefile mcp` does over stdio; `GET /mcp` opens a session's notification
//! stream (#61).

use crate::access::Reach;
use crate::api::{Access, Role};
use crate::decide::trust_json;
use crate::edit::{self, Change, EditConfig, Note, Outcome, PAGE};
use crate::mcp::{Hub, Server as McpServer};
use crate::oauth;
use crate::page::metric_json;
use crate::patch;
use crate::proposals;
use crate::review;
use crate::signin::{Place, Told};
use crate::spaces::{Loaded, Registry, Slot, Space, Writer};
use crate::team::{self, Person};
use crate::tokens;
use anyhow::Result;
use serde_json::{json, Value as Json};
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tiny_http::{Header, Method, Request, Response, Server, StatusCode};

// changing a workspace's spaces on a branch: its routes and who sees a space on a branch
#[path = "serve_structure.rs"]
mod structure_routes;
#[cfg(feature = "team-tools")]
#[path = "serve_team_tools.rs"]
pub(crate) mod team_tools_routes;
#[cfg(not(feature = "team-tools"))]
#[path = "serve_team_tools_off.rs"]
mod team_tools_routes;

/// An answer, whole in memory.
type Resp = Response<std::io::Cursor<Vec<u8>>>;

const INDEX_HTML: &str = include_str!("ui/index.html");

/// The page a server serves. What only one with `--team-tools` has (the Tools page and its lines elsewhere) is in
/// `ui/index.html` between two marks; without the flag all of it is cut out here, so that page is the one it was before.
fn page_html(team_tools: bool) -> &'static str {
    static WITH: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    static WITHOUT: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    if team_tools { WITH.get_or_init(|| marked(INDEX_HTML, true)) } else { WITHOUT.get_or_init(|| marked(INDEX_HTML, false)) }
}

const MARK_FROM: &str = "/*tt<*/";
const MARK_TO: &str = "/*>tt*/";

/// `page` with what is between the marks (`keep`), or without it; the marks themselves are never served. A mark alone on
/// its line takes the line with it.
fn marked(page: &str, keep: bool) -> String {
    let mut out = String::with_capacity(page.len());
    let mut rest = page;
    while let Some((before, after)) = rest.split_once(MARK_FROM) {
        out.push_str(before);
        let (inside, after) = after.split_once(MARK_TO).unwrap_or((after, ""));
        let whole_lines = out.is_empty() || out.ends_with('\n');
        if keep {
            out.push_str(inside);
        }
        rest = after.strip_prefix('\n').filter(|_| whole_lines).unwrap_or(after);
    }
    out.push_str(rest);
    out
}

/// A space taken for writing: one writer per space at a time (see `spaces::Slot`).
type State<'a> = Writer<'a>;

// ---------------------------------------------------------------------------
// Login: one token, the way Jupyter and code-server do it
// ---------------------------------------------------------------------------

pub const TOKEN_ENV: &str = "LOREFILE_TOKEN";
/// The agent token (0.3.6): what agents connect to `/mcp` with. Never the page's password.
pub const AGENT_TOKEN_ENV: &str = "LOREFILE_AGENT_TOKEN";

/// Where the server's token came from, for the start-up lines.
#[derive(Clone)]
pub enum TokenFrom {
    Flag,
    Env,
    File(PathBuf),
    /// Made on this start and saved to the file.
    New(PathBuf),
    /// Made on this start, but the file could not be written: it lasts until the server stops.
    Unsaved(PathBuf, String),
}

/// The login the server runs with. `token: None` is `--no-auth`.
#[derive(Clone)]
pub struct Login {
    /// The login token: the person's password for the page (its sign-in and its cookie).
    pub token: Option<String>,
    pub from: Option<TokenFrom>,
    /// The agent token (0.3.6): what agents send to `/mcp`. It never signs in to the page and never
    /// works as its cookie, so an agent can propose and never accept. `None` with `--no-auth`.
    pub agent: Option<String>,
    pub agent_from: Option<TokenFrom>,
    /// Names a request may give as `Host` with no login, besides this machine's own and the
    /// address the server is bound to (`--allow-host`, for a proxy or Docker).
    pub hosts: Vec<String>,
    /// What there is to say of `auth.toml` (`signin`), whether no earlier start kept a file in the git
    /// folder, and why this one's tokens could not be saved: for the start's one line.
    pub told: Option<Told>,
    pub first: bool,
    pub unsaved: Option<String>,
}

/// What a token may hold: the characters of base64, base64url, hex and UUIDs,
/// all safe in a cookie and a header.
fn token_ok(t: &str) -> Result<(), String> {
    if t.is_empty() {
        return Err("the token is empty".into());
    }
    if let Some(c) = t.chars().find(|c| !(c.is_ascii_alphanumeric() || "-._~+/=".contains(*c))) {
        return Err(format!("the token holds `{}`; use letters, digits and - . _ ~ + / = only", c));
    }
    Ok(())
}

/// One `key = "value"` of `auth.toml`: `token` (the login token) or `agent_token`.
fn read_auth_key(at: &Place, key: &str) -> Option<String> {
    let text = at.read().ok()?;
    text.lines().find_map(|line| {
        let rest = line.trim().strip_prefix(key)?.trim_start().strip_prefix('=')?;
        let v = rest.trim().trim_matches('"').trim_matches('\'').trim();
        (!v.is_empty()).then(|| v.to_string())
    })
}

/// Save the tokens where only this user can read them (mode 0600 on Unix): the login token when it
/// is the folder's own (not a flag's or the environment's), and the agent token likewise.
fn write_auth_file(at: &Place, token: Option<&str>, agent: Option<&str>) -> std::io::Result<()> {
    let path = at.to_write()?;
    let mut body = String::from("# Lorefile's tokens for this folder. Delete this file and restart to get new ones.\n");
    if let Some(t) = token {
        body.push_str(&format!("# The login token: the person's password for the page, where Accept is. Never give it to an agent.\n# LOREFILE_TOKEN or --token take precedence.\ntoken = \"{}\"\n", t));
    }
    if let Some(a) = agent {
        body.push_str(&format!("# The agent token: what agents send to /mcp (Authorization: Bearer …). It can't sign in to the page.\n# LOREFILE_AGENT_TOKEN or --agent-token take precedence.\nagent_token = \"{}\"\n", a));
    }
    crate::oauth::write_private(&path, &body)
}

/// Unpadded base64url, the alphabet that is safe in URLs, headers and cookies.
pub(crate) fn base64url(bytes: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = (chunk[0] as u32) << 16 | (*chunk.get(1).unwrap_or(&0) as u32) << 8 | *chunk.get(2).unwrap_or(&0) as u32;
        for i in 0..=chunk.len() {
            out.push(A[((n >> (18 - 6 * i)) & 63) as usize] as char);
        }
    }
    out
}

/// 32 random bytes from the operating system, as 43 characters of base64url.
pub fn new_token() -> Result<String> {
    let mut b = [0u8; 32];
    getrandom::getrandom(&mut b).map_err(|e| anyhow::anyhow!("the operating system gave no random bytes for the login token: {}", e))?;
    Ok(base64url(&b))
}

/// One token, in this order: the flag, the environment variable (`None`: an app's server, which
/// reads no environment), `auth.toml`'s `key` (`at` finds the file, asked only now), else none yet
/// (`Ok(None)`: the caller makes one).
fn one_token<'a>(at: &dyn Fn() -> &'a Place, flag: Option<String>, env: Option<&str>, flag_name: &str, key: &str) -> Result<Option<(String, TokenFrom)>> {
    let checked = |t: &str, what: &str| -> Result<String> {
        token_ok(t).map_err(|e| anyhow::anyhow!("{}: {}", what, e))?;
        Ok(t.to_string())
    };
    if let Some(t) = flag {
        return Ok(Some((checked(t.trim(), flag_name)?, TokenFrom::Flag)));
    }
    if let Some(env) = env {
        if let Ok(t) = std::env::var(env) {
            if !t.trim().is_empty() {
                return Ok(Some((checked(t.trim(), env)?, TokenFrom::Env)));
            }
        }
    }
    if let Some(t) = read_auth_key(at(), key) {
        let path = &at().path;
        let what = format!("{} (fix it, or delete it to get new tokens)", path.display());
        return Ok(Some((checked(&t, &what)?, TokenFrom::File(path.clone()))));
    }
    Ok(None)
}

/// The shortest agent token `serve` takes; a login token this short only gets a warning.
pub(crate) const MIN_AGENT_TOKEN: usize = 16;

/// The two tokens (0.3.6): the login token (`--token`, `LOREFILE_TOKEN`, `auth.toml`'s `token`) and
/// the agent token (`--agent-token`, `LOREFILE_AGENT_TOKEN`, `auth.toml`'s `agent_token`), each made
/// and saved there when there is none yet. The two must differ. `--no-auth` turns the login off.
pub fn resolve_login(root: &Path, flag: Option<String>, agent_flag: Option<String>, no_auth: bool) -> Result<Login> {
    if no_auth {
        return Ok(Login { token: None, from: None, agent: None, agent_from: None, hosts: Vec::new(), told: None, first: false, unsaved: None });
    }
    login_from(root, flag, agent_flag, true)
}

/// The two tokens for a server an app starts (`lorefile::Server`, #38): the ones the app gives,
/// else `auth.toml`'s, else new ones saved there, exactly as `resolve_login` without the
/// environment, which is the app's and not Lorefile's to read. There is no `--no-auth` here.
pub fn resolve_login_given(root: &Path, token: Option<String>, agent: Option<String>) -> Result<Login> {
    login_from(root, token, agent, false)
}

fn login_from(root: &Path, flag: Option<String>, agent_flag: Option<String>, read_env: bool) -> Result<Login> {
    // where `auth.toml` is, looked for once and only when a token isn't given
    let first = !crate::signin::begun(root);
    let found = std::cell::OnceCell::new();
    let at = || found.get_or_init(|| crate::signin::place(root, "auth.toml", true));
    let login = one_token(&at, flag, read_env.then_some(TOKEN_ENV), "--token", "token")?;
    let agent = one_token(&at, agent_flag, read_env.then_some(AGENT_TOKEN_ENV), "--agent-token", "agent_token")?;
    // an agent token is new in 0.3.6, so no setup has a short one: refused, never repeated (polish after
    // the 0.3.6 re-check). A short login token only warns at start: setups made before may use one
    if let Some((t, from)) = &agent {
        if t.chars().count() < MIN_AGENT_TOKEN {
            let what = match from {
                TokenFrom::Flag => "--agent-token".to_string(),
                TokenFrom::Env => AGENT_TOKEN_ENV.to_string(),
                _ => format!("agent_token in {}", at().path.display()),
            };
            anyhow::bail!("{}: the agent token is {} characters, and it must be at least {} so nobody can guess it (`openssl rand -base64 32` makes a good one)", what, t.chars().count(), MIN_AGENT_TOKEN);
        }
    }
    let (token, from, made_login) = match login {
        Some((t, f)) => (t, f, false),
        None => (new_token()?, TokenFrom::New(at().path.clone()), true),
    };
    let (agent, agent_from, made_agent) = match agent {
        Some((t, f)) => (t, f, false),
        None => (new_token()?, TokenFrom::New(at().path.clone()), true),
    };
    if same_token(&token, &agent) {
        anyhow::bail!("the agent token must differ from the login token: the login token opens the page, where Accept is, and an agent must never hold it");
    }
    // what is the folder's own is kept in the file: a new one, and one already there
    let mut from = from;
    let mut agent_from = agent_from;
    let mut unsaved = None;
    if made_login || made_agent {
        // a token the file holds stays in it, even while a flag or the environment gives another
        let keep = |own: bool, t: &str, key: &str| -> Option<String> { if own { Some(t.to_string()) } else { read_auth_key(at(), key) } };
        let keep_login = keep(matches!(from, TokenFrom::New(_) | TokenFrom::File(_)), &token, "token");
        let keep_agent = keep(matches!(agent_from, TokenFrom::New(_) | TokenFrom::File(_)), &agent, "agent_token");
        if let Err(e) = write_auth_file(at(), keep_login.as_deref(), keep_agent.as_deref()) {
            if made_login {
                from = TokenFrom::Unsaved(at().path.clone(), e.to_string());
            }
            if made_agent {
                agent_from = TokenFrom::Unsaved(at().path.clone(), e.to_string());
            }
            unsaved = Some(e.to_string());
        }
    }
    let told = found.get().and_then(|p: &Place| p.told.clone());
    Ok(Login { token: Some(token), from: Some(from), agent: Some(agent), agent_from: Some(agent_from), hosts: Vec::new(), told, first, unsaved })
}

/// The page's cookie value: a key derived from the login token (HMAC), never the token itself and
/// never the agent token, so neither works as the cookie and the cookie works as no bearer (0.3.6).
/// `sign_out` is what the last Sign out changed it to (`.lorefile/sign-out`, empty before the first),
/// so a copy of a cookie from before a Sign out stops working (polish after the 0.3.6 re-check).
pub(crate) fn page_cookie(login: &str, sign_out: &str) -> String {
    let mut msg = b"lorefile page sign-in, version 1".to_vec();
    if !sign_out.is_empty() {
        msg.push(b'\n');
        msg.extend_from_slice(sign_out.as_bytes());
    }
    base64url(&crate::oauth::hmac(login.as_bytes(), &msg))
}

/// `<root>/.lorefile/sign-out`: the random value the last Sign out keyed the page's cookie with.
/// Not a secret (the cookie needs the login token too); kept so a restart keeps the new cookie.
fn sign_out_file(root: &Path) -> PathBuf {
    root.join(".lorefile").join("sign-out")
}

/// The value the last Sign out saved: its last line that isn't a comment. Empty when there is no
/// file (nobody signed out yet). A file that is there but can't be read, or holds no value Lorefile
/// wrote, gives a new value and a warning: every browser signs in again, and a cookie from before
/// the first Sign out never comes back (0.3.6 review of #23, T6).
fn read_sign_out(root: &Path) -> String {
    let path = sign_out_file(root);
    let why = match crate::spaces::read_own(root, "sign-out") {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return String::new(),
        Err(e) => format!("can't be read ({})", e),
        Ok(t) => match t.lines().map(str::trim).rfind(|l| !l.is_empty() && !l.starts_with('#')) {
            Some(v) if token_ok(v).is_ok() => return v.to_string(),
            _ => "holds no value Lorefile wrote".to_string(),
        },
    };
    let fresh = new_token().unwrap_or_else(|_| format!("unreadable-{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)));
    let saved = match write_sign_out(root, &fresh) {
        Ok(()) => String::new(),
        Err(e) => format!(" It can't be written either ({}), so this happens again at every start until it can.", e),
    };
    crate::notice(&format!("Warning: {} {}, so the page's cookie now uses a new value and every browser signs in again.{}", path.display(), why, saved));
    fresh
}

/// Sign out: a new value for the page's cookie, saved for the next start.
fn write_sign_out(root: &Path, value: &str) -> std::io::Result<()> {
    std::fs::write(crate::spaces::own_path(root, "sign-out")?, format!("# Lorefile: what the last Sign out changed the page's cookie to. Not a token; delete this file and\n# cookies from before the first Sign out work again.\n{}\n", value))
}

/// `--allow-host`'s value as a `Host` is compared: the name alone, lower case (`Lore.Example:8080`
/// → `lore.example`). Refused when it is not a name or an address.
pub fn allowed_host(v: &str) -> Result<String, String> {
    let t = v.trim();
    let t = t.strip_prefix("http://").or_else(|| t.strip_prefix("https://")).unwrap_or(t).trim_end_matches('/');
    // a bare IPv6 address (`fe80::1`) is the name itself; otherwise the port comes off
    let name = if t.parse::<std::net::IpAddr>().is_ok() { t.to_ascii_lowercase() } else { host_only(t).trim_end_matches('.').to_ascii_lowercase() };
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ':')) {
        return Err(format!("--allow-host `{}`: give the name a browser or proxy sends as Host, e.g. lorefile.example.com or 192.168.1.20", v));
    }
    Ok(name)
}

/// The `Host` a request named, when there is no login: this machine's own names (`localhost`,
/// `*.localhost`, `127.0.0.1`, `[::1]`), the address the server is bound to, or an `--allow-host`.
/// Anything else is how DNS rebinding looks: a page on another site whose name now points here.
fn host_allowed(h: &str, extra: &[String]) -> bool {
    let name = host_only(h).trim_end_matches('.').to_ascii_lowercase();
    !name.is_empty() && (is_loopback(&name) || name.ends_with(".localhost") || extra.contains(&name))
}

/// 127.0.0.1, ::1 and localhost: addresses only this machine can reach.
pub fn is_loopback(host: &str) -> bool {
    let h = host.trim().trim_start_matches('[').trim_end_matches(']');
    h.eq_ignore_ascii_case("localhost") || h.parse::<std::net::IpAddr>().map(|ip| ip.is_loopback()).unwrap_or(false)
}

/// Equal tokens, compared in time that does not depend on where they differ.
pub(crate) fn same_token(given: &str, want: &str) -> bool {
    let (a, b) = (given.as_bytes(), want.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b) {
        diff |= x ^ y;
    }
    std::hint::black_box(diff) == 0
}

fn bearer(req: &Asked) -> Option<String> {
    let v = header_value(req, "Authorization")?;
    // the scheme ends at any white space, a tab as well as a space (the 0.4.30 security review, N5): `Bearer<TAB>key`
    // is a bearer too, so a page write that carries one is refused as M5 says
    let (scheme, rest) = v.trim().split_once(|c: char| c.is_ascii_whitespace())?;
    scheme.eq_ignore_ascii_case("bearer").then(|| rest.trim().to_string())
}

fn cookie_values(req: &Asked, name: &str) -> Vec<String> {
    req.headers
        .iter()
        .filter(|h| h.field.equiv("Cookie"))
        .flat_map(|h| h.value.as_str().split(';').map(|p| p.trim().to_string()).collect::<Vec<_>>())
        .filter_map(|p| p.split_once('=').filter(|(k, _)| k.trim() == name).map(|(_, v)| v.trim().trim_matches('"').to_string()))
        .collect()
}

/// Whether the request may read: a bearer header with the login token or the agent token (reads
/// only: a page write takes the cookie alone), or (when `cookie_ok`) the page's own sign-in: its
/// cookie, or the app's sign-in that answered for this request (#113).
fn signed_in(req: &Asked, ctx: &Ctx, cookie_ok: bool) -> bool {
    let Some(want) = &ctx.token else { return true };
    // the agent token reads the page for somebody working alone, as ever. Once there is a team, or a
    // review is required, it is an AI's token like the others, and opens `/mcp` only (#108, rule 4)
    if bearer(req).is_some_and(|t| same_token(&t, want) || (!ctx.one_owner() && ctx.agent.as_deref().is_some_and(|a| same_token(&t, a)))) {
        return true;
    }
    cookie_ok && page_signed_in(req, ctx)
}

/// Whether a browser signed in on the page, as the owner or as one of the people, or the app that runs
/// Lorefile inside it said who it is (#113).
fn page_signed_in(req: &Asked, _ctx: &Ctx) -> bool {
    req.me != Me::Nobody
}

/// Who a request's browser is (#108), read from its cookie alone and once per request; or who the app
/// that runs Lorefile inside it says it is (#113), which comes first.
#[derive(Debug, Clone, PartialEq)]
enum Me {
    /// No page sign-in: a bearer, or nobody at all.
    Nobody,
    /// The cookie holds the value derived from the login token (or there is no login).
    Owner,
    /// The cookie is one person's own.
    Person(Person),
    /// The app's own sign-in (`ServeOptions::identify`) answered for this request (#113).
    Host(HostMe),
}

/// Somebody the app that runs Lorefile inside it signed in, on the page (#113): a person by the name the
/// app gave, and what the app lets them do there.
#[derive(Debug, Clone, PartialEq)]
struct HostMe {
    person: Person,
    /// Their draft (`branch::host_draft_id`), which their id names too.
    draft: String,
    level: tokens::Level,
    /// The spaces the app gave them (#78), by id; `None`: every space.
    spaces: Option<Vec<String>>,
    /// Which spaces they open, and as what, as the app passed it (`HostCaller::access`); `None`: every space.
    access: Option<Access>,
    /// Who they are to the team's other tools, as the app says; None: nobody.
    #[cfg(feature = "team-tools")]
    team_tools: Option<crate::TeamToolsCaller>,
}

/// What a person the app signed in has for an id (#113), where one of the people's (#108) is `u…`: their
/// draft's name after it (`branch::host_draft_id`), so the same name from the same sign-in is the same
/// person, whichever request it came with.
const HOST_ID: &str = "host:";

impl HostMe {
    fn of(g: &HostGrant) -> HostMe {
        let draft = crate::branch::host_draft_id(&g.name, &g.verified_by);
        HostMe { person: Person { id: format!("{}{}", HOST_ID, draft), name: g.name.clone() }, draft, level: g.level, spaces: g.spaces.clone(), access: g.access.clone(), #[cfg(feature = "team-tools")] team_tools: g.team_tools.clone() }
    }
}

impl Me {
    fn of(req: &Asked, ctx: &Ctx) -> Me {
        if let HostSaid::Caller(g) = &req.host {
            return Me::Host(HostMe::of(g));
        }
        let Some(want) = ctx.page_key() else { return if ctx.token.is_none() { Me::Owner } else { Me::Nobody } };
        let mut found = cookie_values(req, &ctx.cookie).into_iter().filter_map(|c| if same_token(&c, &want) { Some(Me::Owner) } else { ctx.team.by_cookie(&c).map(Me::Person) });
        found.next().unwrap_or(Me::Nobody)
    }

    /// The person whose name the request goes by, whatever it sends: one of the people, or somebody the
    /// app signed in.
    fn person(&self) -> Option<&Person> {
        match self {
            Me::Person(p) => Some(p),
            Me::Host(h) => Some(&h.person),
            _ => None,
        }
    }

    /// Somebody the app that runs Lorefile inside it signed in (#113).
    fn host(&self) -> Option<&HostMe> {
        match self {
            Me::Host(h) => Some(h),
            _ => None,
        }
    }

    /// The person's id, for a list that shows each person their own.
    fn id(&self) -> Option<&str> {
        self.person().map(|p| p.id.as_str())
    }

}

/// What a page request reaches (access per space, the one function's first half): the owner every space as
/// Owner; one of the people what `team.json` says now (read on every request, so a change holds from the next
/// one); somebody the app signed in what the app passed (#113), with the spaces it named (#78), capped by the
/// level it gave them. A bearer that reads the page is the owner's: the login token the owner, the agent token
/// (somebody working alone) the owner's AI, which never reads an archived space (Part 14), as on `/mcp`.
fn page_reach(req: &Asked, ctx: &Ctx) -> Reach {
    let r = match &req.me {
        Me::Nobody if !bearer(req).is_some_and(|t| ctx.token.as_deref().is_some_and(|want| same_token(&t, want))) => Reach::of(Access::every(Role::Owner), None, None, None),
        Me::Owner | Me::Nobody => Reach::owner(),
        // a person no longer on the team opens nothing (their sign-in is refused at the door anyway)
        Me::Person(p) => Reach::of(ctx.team.access_of(&p.id).unwrap_or_else(|| Access::only([])), None, None, Some(p.name.clone())),
        Me::Host(h) => Reach::of(h.access.clone().unwrap_or_else(|| Access::every(Role::Owner)), Some(h.level), h.spaces.clone(), Some(h.person.name.clone())),
    };
    // a space on somebody else's branch isn't there until it is published (changing spaces on a branch, Part 2)
    let hidden = structure_routes::hidden_on_page(req, ctx, &r);
    // an archived space (Part 14) is the owner's alone, read-only
    r.with_archived(archived_ids(ctx)).with_hidden(hidden)
}

/// The workspace's archived spaces (Part 14), by id; `Err` when its list of spaces can't be read (`list_unread`).
fn archived_ids(ctx: &Ctx) -> std::result::Result<Vec<String>, String> {
    crate::workspace::archived(&ctx.root).map(|l| l.into_iter().map(|a| a.id).collect())
}

/// What a request for the workspace's spaces (`/api/…`, `/mcp`) is answered when its list of spaces can't be read: why,
/// the file named, for everybody, the owner too, rather than every space hidden or none archived. Sign-in and sign-out
/// still answer.
fn list_unread(req: &Asked, ctx: &Ctx) -> Option<Resp> {
    let asks = (req.path.starts_with("/api/") && req.path != "/api/login" && req.path != "/api/logout") || req.path == "/mcp";
    let why = req.reach(ctx).archive_unread.filter(|_| asks)?;
    Some(json_response_private(503, &json!({ "error": format!("The workspace's list of spaces can't be read, so no space is shown until it is fixed: {}", why), "list_unread": true })))
}

/// What a caller of `/mcp` reaches (access per space, Part 5): a person's token or connection follows its
/// person, read from `team.json` on every call, and does the lesser of what it was given and what the person
/// may do in each space; its own list (#78) only narrows. The owner's agent token reaches every space; a token
/// made on the command line has no person and keeps its own list and level; an app's caller what the app passed.
fn caller_reach(who: &Caller, ctx: &Ctx) -> Reach {
    let follows = |p: &Person| ctx.team.access_of(&p.id).unwrap_or_else(|| Access::only([]));
    let r = match who {
        // the owner's agent token reaches every space but an archived one (Part 14): no AI reads that
        Caller::Owner => Reach::of(Access::every(Role::Owner), None, None, None),
        Caller::Token(g) => match &g.person {
            Some((p, _)) => Reach::of(follows(p), Some(g.level), g.spaces.clone(), Some(p.name.clone())),
            None => Reach::of(Access::every(Role::Owner), Some(g.level), g.spaces.clone(), None),
        },
        Caller::Connection(g) => {
            let level = if !g.can_propose() {
                tokens::Level::Read
            } else if g.direct && !team_tools_routes::suggests_only(who, ctx) {
                tokens::Level::Direct
            } else {
                tokens::Level::Propose
            };
            match &g.person {
                Some(p) => Reach::of(follows(p), Some(level), g.spaces.clone(), Some(p.name.clone())),
                None => Reach::of(Access::every(Role::Owner), Some(level), g.spaces.clone(), None),
            }
        }
        Caller::Host(g) => Reach::of(g.access.clone().unwrap_or_else(|| Access::every(Role::Owner)), Some(g.level), g.spaces.clone(), Some(g.name.clone())),
    };
    // a space on a branch is seen by its own person's AIs only (changing spaces on a branch, Part 2)
    let hidden = structure_routes::hidden_for_ai(who, ctx);
    r.with_archived(archived_ids(ctx)).with_hidden(hidden)
}

/// What the app's own sign-in said about a page request (#113), asked once for each request.
#[derive(Debug, Clone)]
enum HostSaid {
    /// Not asked yet.
    Unasked,
    /// Not asked (no hook, or a request the hook isn't asked about), or it answered `None`.
    Nobody,
    Caller(Box<HostGrant>),
    /// It answered with something the server can't take: the request is refused with these words.
    Refused(String),
}

/// Whether the app's sign-in is asked about this request (#113): every request but `/mcp`, which `caller`
/// asks about itself, and the ones open to everybody or that check for themselves (the health check,
/// OAuth's addresses, a discovery address).
fn asks_host(req: &Asked) -> bool {
    !(req.path == "/mcp" || req.full_path == "/healthz" || oauth::is_route(&req.full_path) || req.full_path.starts_with("/.well-known/") || req.path.starts_with("/.well-known/"))
}

/// The app's sign-in asked about a page request (#113), once: what it said is kept on the request, and
/// every later look at who is asking reads it there. It sees what it sees of `/mcp` (`host_ask`): the
/// method, the path and the headers it names, never the body, never Lorefile's own tokens or cookie.
fn ask_host(req: &mut Asked, ctx: &Ctx) {
    if !matches!(req.host, HostSaid::Unasked) {
        return;
    }
    let said = match &ctx.identify {
        Some(identify) if asks_host(req) => {
            let method = req.method.as_str().to_string();
            let ask = host_ask(req, ctx, &method, &req.full_path);
            identify(&ask)
        }
        _ => None,
    };
    req.host = match said {
        None => HostSaid::Nobody,
        Some(Ok(g)) => HostSaid::Caller(Box::new(g)),
        Some(Err(why)) => HostSaid::Refused(why),
    };
}

/// What a person the app lets read only is told when they try to change something (#113).
const HOST_PAGE_READ_ONLY: &str = "The app you signed in with lets you read here, not change anything. Ask whoever runs it if you need to.";
/// What a person the app lets suggest only is told when they try more (#113).
const HOST_PAGE_SUGGEST: &str = "The app you signed in with lets you suggest changes, not make or accept them: edit on your branch and press Ask for review, and somebody who may accept takes it in.";
/// An edit by such a person in a space with no drafts (#113).
const HOST_NO_DRAFT: &str = "The app you signed in with lets you suggest changes, and this space has no history of its own, so there is no draft to keep them on for somebody to accept. Ask whoever runs it to start history (Settings › History).";
/// A file under `private/` never goes into a draft (#113).
const HOST_PRIVATE: &str = "The app you signed in with lets you suggest changes, and a file under private/ never goes into a draft, so nobody could accept the change. It can only be made in the folder itself, on the server's computer.";
/// Anything but a key-making key sent to `/api/keys` as its bearer (customer keys, Part 3.2). The owner makes one on the
/// page as well as on the command line: a hosted owner has no command line. A customer key may be the one told, so the
/// product is not named (0.4.29's rule for what a customer key reads; the 0.4.30 reviews).
const KEYS_BEARER: &str = "/api/keys takes a key-making key as its bearer, or the owner signed in on the page. The workspace's owner makes key-making keys: on the page (Settings › Connections › Customer keys › Make a key-making key), or on the server's command line (token add <name> --makes-keys)";
/// A key-making key, or any bearer, sent to make or revoke a key-making key: no key makes another, or takes one out.
const MAKER_BY_BEARER: &str = "A key-making key is made and revoked by the workspace's owner, signed in on the page (its cookie, with no Authorization header), never with a bearer: no key makes another key-making key or takes one out.";
/// A key made on a server with no login (`--no-auth`), where everybody who reaches it is the owner: it would outlive that
/// (the 0.4.30 security review, S1), as Settings › Team's people would.
const KEY_NO_AUTH: &str = "This server runs with --no-auth, so everybody who reaches it is the owner, and a key made here would go on working once the server has a login. Start it with a login to make keys here, or make one on its command line.";
/// Anybody but the workspace's owner sent to make or revoke a key-making key.
const MAKER_OWNER_ONLY: &str = "Only the workspace's owner, who signs in with the login token, makes and revokes key-making keys.";

/// `/api/keys` and what is under it (customer keys, Part 3.2).
fn keys_path(path: &str) -> bool {
    path == "/api/keys" || path.starts_with("/api/keys/")
}

/// Making or revoking a key-making key: `POST /api/keys/makers` and `POST /api/keys/makers/<name>/revoke`. A GET of
/// `/api/keys/makers` is the customer key named `makers`, as in 0.4.29 (the 0.4.30 reviews).
fn makers_route(method: &Method, path: &str) -> bool {
    *method == Method::Post && (path == "/api/keys/makers" || maker_named(path).is_some())
}

/// A key-making key sent to `/mcp` (customer keys, Part 3.2).
const MAKER_ON_MCP: &str = "This key makes customer keys and reads no space: send it to /api/keys only. A customer key it makes reads one space here.";
/// Settings › Connect my AI, for a person the app signed in (#113): the token would outlive the app's word.
const HOST_NO_TOKENS: &str = "You signed in through the app that runs Lorefile, so your AI apps connect through it, not with a token Lorefile makes here.";
/// A new space for a person the app gave some spaces only (#113, #78).
const HOST_NO_NEW_SPACE: &str = "The app you signed in with gave you some spaces only, so no other space is made or added here.";

/// Why a person the app signed in may not make this request (#113), by the level the app gave them: `read`
/// reads; `propose` reads, edits on their own draft and asks for a review of it; `direct` does what one of
/// the people does (#108). Anything that reads is open to all three; what they may not do is refused here,
/// before the route, with a sentence. `None` for everybody else, and for what the level allows.
fn host_refusal(req: &Asked, body: &Json) -> Option<Resp> {
    let h = req.me.host()?;
    let (method, path) = (&req.method, req.path.as_str());
    // changing spaces on a branch asks the role in each space it names itself
    if path.starts_with("/api/structure") {
        return None;
    }
    if !matches!(method, Method::Post | Method::Put | Method::Delete) || reads_by_post(path, body) {
        return None;
    }
    let refuse = |why: &str| Some(json_response_private(403, &json!({ "error": why, "app_sign_in": true })));
    if *method == Method::Post && path == "/api/tokens" {
        return refuse(HOST_NO_TOKENS);
    }
    if h.spaces.is_some() && *method == Method::Post && matches!(path, "/api/spaces" | "/api/examples/add") {
        return refuse(HOST_NO_NEW_SPACE);
    }
    // "This answer is wrong" (0.4.22): anyone signed in may flag an answer, readers too; a flag edits nothing
    if *method == Method::Post && path == "/api/flags" {
        return None;
    }
    // the role in the space this request names (access per space), which the level caps; the level alone where
    // the request names no space they open (the route answers 404 then)
    let level = match req.here {
        Some(Role::Reader) => tokens::Level::Read,
        Some(Role::Suggester) => tokens::Level::Propose,
        Some(_) => tokens::Level::Direct,
        None => h.level,
    };
    match level {
        tokens::Level::Read => refuse(HOST_PAGE_READ_ONLY),
        tokens::Level::Propose => {
            // closing a flag is not theirs (0.4.22 review): it takes a flag off the owner's Needs you, as a dismiss would
            let open = matches!(path, "/api/draft/ask" | "/api/draft/update" | "/api/draft/discard" | "/api/draft/take_out" | "/api/draft/bring_back" | "/api/draft/describe" | "/api/releases/go_back" | "/api/space_templates/suggest" | "/api/next-steps/answers" | "/api/next-steps/not-now")
                || (path == "/api/git/sync" && body.get("status").and_then(|v| v.as_bool()).unwrap_or(false))
                || (is_edit(method, path) && from_page(req) && !moves_to_private(path, body))
                || (path == "/api/space/rename" && from_page(req));
            if open { None } else { refuse(HOST_PAGE_SUGGEST) }
        }
        tokens::Level::Direct => None,
    }
}

/// Whether a write to this path is a write to the space the request names (access per space): the team, the
/// tokens, the connections, signing in and out, a new space and an example have rules of their own, and a flag
/// is anybody's who opens the space.
fn space_write(path: &str) -> bool {
    // changing spaces on a branch asks the role in each space it names itself (Suggester or better in both)
    if path.starts_with("/api/structure") {
        return false;
    }
    // the house rules are the workspace's: changed from any space's page, an archived one's too (0.4.34)
    let own = ["/api/tokens", "/api/team", "/api/oauth/connections", "/api/oauth/callers", "/api/workspace", "/api/house-rules"];
    !(own.iter().any(|p| path == *p || path.starts_with(&format!("{}/", p))) || matches!(path, "/api/login" | "/api/logout" | "/api/auth/reveal" | "/api/spaces" | "/api/examples/add" | "/mcp" | "/api/flags"))
}

/// Why one of the people may not make this write (access per space, Part 2), by their role in the space it
/// names: a Reader reads; a Suggester edits on their own branch and asks for a review of it, as somebody the
/// app lets `propose` does (#113); an Editor and an Owner do the rest. Refused before the route, with a
/// sentence, so nothing changes. `None` for everybody else (the owner; an app's person, `host_refusal`), for
/// a space they can't open (the route answers 404, as for one that isn't there), and for what the role allows.
fn person_refusal(req: &Asked, space: Option<&str>, body: &Json) -> Option<Resp> {
    let Me::Person(_) = &req.me else { return None };
    let (method, path) = (&req.method, req.path.as_str());
    if !matches!(method, Method::Post | Method::Put | Method::Delete) || reads_by_post(path, body) || !space_write(path) {
        return None;
    }
    let (Some(role), Some(space)) = (req.here, space) else { return None };
    let refuse = |why: String| Some(json_response_private(403, &json!({ "error": why, "role": role.word() })));
    match role {
        Role::Reader => refuse(crate::access::reader_refusal(space)),
        Role::Suggester => {
            // a template suggested on an empty space's home waits for an Accept, as their AI's `add_template` does
            let open = matches!(path, "/api/draft/ask" | "/api/draft/update" | "/api/draft/discard" | "/api/draft/take_out" | "/api/draft/bring_back" | "/api/draft/describe" | "/api/releases/go_back" | "/api/space_templates/suggest" | "/api/next-steps/answers" | "/api/next-steps/not-now")
                || (path == "/api/git/sync" && body.get("status").and_then(|v| v.as_bool()).unwrap_or(false))
                || (is_edit(method, path) && from_page(req) && !moves_to_private(path, body))
                // a rename is an edit of the manifest (Part 14): on their branch, for an Accept, as their other edits
                || (path == "/api/space/rename" && from_page(req));
            if open { None } else { refuse(crate::access::suggester_refusal(space)) }
        }
        _ => None,
    }
}

/// Whether this request's edits wait on a draft for somebody else's Accept: a required review (#108), or a
/// person the app lets suggest only (#113).
fn edits_wait(req: &Asked, ctx: &Ctx) -> bool {
    ctx.require_review || req.suggests_only()
}

/// What such an edit is told when it has no draft to wait on: `silent`, git didn't answer.
fn no_draft(ctx: &Ctx, silent: bool) -> &'static str {
    match (ctx.require_review, silent) {
        (true, true) => REVIEW_FIRST,
        (true, false) => REVIEW_NO_DRAFT,
        (false, _) => HOST_NO_DRAFT,
    }
}

/// The list of spaces as its sender sees it (access per space, Part 4; #113, #78): the spaces they open, each
/// with their role there (`you read`, `you suggest`) for anybody but the owner; a default they open; and a New
/// space only for those who may make one (decision 14).
fn reached_spaces(mut j: Json, reach: &Reach, me: &Me) -> Json {
    let owner = matches!(me, Me::Owner | Me::Nobody);
    // an archived space is in no list (Part 14): the owner finds it under `archived`, with Restore
    if owner {
        let gone: Vec<Json> = j["spaces"].as_array().into_iter().flatten().filter(|s| s["id"].as_str().is_some_and(|id| reach.is_archived(id) && reach.open_as(id).is_some())).cloned().collect();
        j["archived"] = json!(gone);
    }
    // the switcher's heading is the workspace's first space's name only to whoever that space is listed for, and a space
    // a person can't open is no base of one they can (0.4.31 reviews)
    if !owner && j["workspace_space"].as_str().is_some_and(|id| !reach.lists(id)) {
        j["workspace"] = j["workspace_folder"].clone();
    }
    let main = j["workspace_space"].as_str().map(str::to_string);
    if let Some(o) = j.as_object_mut() {
        o.remove("workspace_space");
        o.remove("workspace_folder");
    }
    if let Some(list) = j.get_mut("spaces").and_then(|s| s.as_array_mut()) {
        list.retain(|s| s.get("id").and_then(|id| id.as_str()).is_some_and(|id| reach.lists(id)));
        for s in list.iter_mut() {
            // the workspace's first space, which keeps its people and lists in a bucket: its main space, beside the others,
            // never their parent, and no secret (0.4.31)
            if main.as_deref().is_some_and(|m| s["id"] == m) {
                s["main"] = json!(true);
            }
            if let Some(on) = s.get_mut("builds_on").and_then(|b| b.as_array_mut()) {
                on.retain(|b| b.as_str().is_some_and(|b| reach.lists(b)));
            }
        }
        if !owner {
            for s in list.iter_mut() {
                if let Some(r) = s.get("id").and_then(|id| id.as_str()).and_then(|id| reach.open_as(id)) {
                    s["role"] = json!(r.word());
                }
            }
        }
    }
    let first = j["spaces"].as_array().and_then(|l| l.iter().find(|s| !s["builtin"].as_bool().unwrap_or(false)).or_else(|| l.first())).and_then(|s| s.get("id")).cloned().unwrap_or(Json::Null);
    if !j["default"].as_str().is_some_and(|id| reach.lists(id)) {
        j["default"] = first;
    }
    if !reach.may_make_space() {
        j["can_create"] = json!(false);
    }
    if reach.limited() {
        j["examples"] = json!([]);
    }
    // a person with no space left signs in to a screen that says so (Part 13, watch 4)
    if !owner && j["spaces"].as_array().is_some_and(|l| l.is_empty()) {
        j["no_space"] = json!(crate::access::NO_SPACE_YET);
    }
    j
}

/// One link an app that runs Lorefile inside it adds to the page's side menu (#112), checked
/// (`menu_link`): the group it is drawn in, what it says, where it goes, and whether it opens inside
/// the page, in its main area, with the menu and the header kept (#136).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuLink {
    pub group: String,
    pub label: String,
    /// The address, without `inside:`.
    pub href: String,
    pub inside: bool,
    /// The icon drawn before it (0.4.24), one of `MENU_ICONS`; `None` draws the globe, as before.
    pub icon: Option<String>,
}

/// The icons a menu link may name (0.4.24), each one of the page's own glyphs (`GLYPHS` in
/// `ui/index.html`, drawn as `<use href="#g-NAME">`). A name not in this list is refused, so only these
/// words ever reach the page.
pub const MENU_ICONS: [&str; 38] = [
    "bolt", "book", "box", "bucket", "building", "calendar", "chart", "chat", "check", "clock", "close", "cube", "cylinder", "document", "flag", "gear", "globe", "home", "info", "layers", "link", "megaphone", "paperclip", "pencil", "people", "person", "pin", "plug", "plus", "receipt", "repeat", "search", "sheet", "shield", "star", "tag", "target", "truck",
];

/// A menu link's icon (0.4.24), checked: `None` or an empty name is no icon (the globe); anything else is
/// one of `MENU_ICONS`, or why it can't be.
fn menu_icon(whose: &str, icon: Option<&str>) -> Result<Option<String>, String> {
    let Some(name) = icon.map(str::trim).filter(|n| !n.is_empty()) else {
        return Ok(None);
    };
    if MENU_ICONS.contains(&name) {
        return Ok(Some(name.to_string()));
    }
    Err(format!("{} names the icon `{}`, which the page doesn't have: a menu link's icon is one of {}", whose, name.chars().take(40).collect::<String>(), MENU_ICONS.join(", ")))
}

/// The most links the page's menu takes, in all its groups.
pub const MENU_MAX: usize = 20;
/// The most characters in a label or a group's name.
const MENU_WORDS: usize = 40;
/// The longest address, in bytes.
const MENU_ADDRESS: usize = 2000;
/// The group a link given without one is drawn in.
const MENU_GROUP: &str = "Links";
/// What an address starts with when its page opens inside Lorefile's page (#136): `inside:/billing`.
const INSIDE: &str = "inside:";

/// The page's own items an app can replace with a link of its own or hide (#137), by the names they
/// keep: "How to use it" (since 0.4.22 an app's own link after Known questions) and "Agents" in the side menu's Use group, and "Connect an agent" in the
/// footer (and in the header's "⋯" menu, which opens the same thing).
/// Since 0.4.21 also "Data & SQL" in the Use group (`data`, for an app that wants no SQL page), and the link to
/// where sign-ins are managed (`team`: People's last line and Settings, Lorefile's own Settings › Team without it).
pub const PAGE_ITEMS: [&str; 5] = ["how_to_use", "agents", "connect_agent", "data", "team"];

/// One of the page's own items, replaced with a link of the app's or hidden (#137), checked
/// (`page_item`). `link: None` hides it; a link's group is not used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageItem {
    pub name: String,
    pub link: Option<MenuLink>,
}

/// A character that shows nothing or turns the text around it (U+202E): a label with one could
/// read as something else than it says.
fn hidden_char(c: char) -> bool {
    matches!(c, '\u{00AD}' | '\u{061C}' | '\u{180E}' | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{2069}' | '\u{FEFF}' | '\u{E0000}'..='\u{E007F}')
}

/// A label (or a group's name) of 1 to 40 characters with no control character in it, and none that
/// shows nothing or turns the text around (`hidden_char`).
fn menu_words(what: &str, s: &str, href: &str) -> Result<(), String> {
    if s.is_empty() {
        return Err(format!("a menu link needs a label: `{}` has none", href));
    }
    if s.chars().count() > MENU_WORDS {
        return Err(format!("the menu link's {} \"{}\" is longer than {} characters", what, s.chars().take(MENU_WORDS).collect::<String>(), MENU_WORDS));
    }
    if s.chars().any(char::is_control) {
        return Err(format!("the menu link's {} {:?} has a control character in it", what, s));
    }
    if let Some(c) = s.chars().find(|c| hidden_char(*c)) {
        return Err(format!("the menu link's {} {:?} has U+{:04X} in it, a character that can't be seen or that turns the text around it", what, s, c as u32));
    }
    Ok(())
}

/// Whether a path has a `.` or `..` part, written plainly or with `%2e`, which a browser resolves
/// (`/..//elsewhere` is `//elsewhere`).
fn dot_segment(path: &str) -> bool {
    let path = path.split(['?', '#']).next().unwrap_or("");
    path.split('/').any(|part| matches!(part.to_ascii_lowercase().replace("%2e", ".").as_str(), "." | ".."))
}

/// A link's label and address, checked: the address as the page uses it, and whether it opens inside
/// the page. `whose`: how a refusal names the link ("the menu link \"Billing\"").
fn checked_link(whose: &str, label: &str, href: &str) -> Result<(String, String, bool), String> {
    let (label, href) = (label.trim(), href.trim());
    menu_words("label", label, href)?;
    let (inside, href) = match href.strip_prefix(INSIDE) {
        Some(path) => (true, path),
        None => (false, href),
    };
    let shown: String = href.chars().take(80).collect();
    let rest = match (href.strip_prefix('/'), href.get(..8).filter(|p| p.eq_ignore_ascii_case("https://"))) {
        (Some(rest), _) => Some(rest),
        (None, Some(_)) if !inside => href.get(8..).filter(|r| !r.is_empty()),
        _ => None,
    };
    let Some(rest) = rest.filter(|r| !r.starts_with(['/', '\\'])) else {
        if inside {
            return Err(format!("{} opens inside the page, so its address is a path on this site (inside:/account/billing), not `{}`: the page shows nothing from another site in itself", whose, shown));
        }
        return Err(format!("{} goes to `{}`: an address in the menu is a path on this site (/account), one that opens inside the page (inside:/account), or an https:// address, so nothing else can run in the page or take a person somewhere unsafe", whose, shown));
    };
    if href.len() > MENU_ADDRESS {
        return Err(format!("{} has an address longer than {} bytes", whose, MENU_ADDRESS));
    }
    if !rest.chars().all(|c| c.is_ascii_graphic() && !matches!(c, '"' | '\'' | '<' | '>' | '\\' | '`')) {
        return Err(format!("{} goes to `{}`, which has a space, a quote, <, >, a backslash or a letter outside ASCII in it: write those with %, as %20 for a space", whose, shown));
    }
    if inside && dot_segment(href) {
        return Err(format!("{} opens inside the page, so its address is a path on this site written without `.` or `..` parts (inside:/account/billing), not `{}`", whose, shown));
    }
    Ok((label.to_string(), href.to_string(), inside))
}

/// A link for the page's menu (#112), or why it can't be one. The label and the group's name are 1 to 40
/// characters with no control character in them, and none that shows nothing or turns the text around
/// (`hidden_char`; a group left empty is "Links"); the address is a path on
/// this site (`/account/billing`) or an `https://` address, written with printable ASCII alone, with no
/// space, quote, `<`, `>` or backslash. So `javascript:`, `data:`, `http:` and `//elsewhere` are refused,
/// and nothing a link says can run in the page: the page writes every part of it as text. A path written
/// `inside:/account/billing` opens inside the page, in a frame in its main area (#136); an `https://`
/// address can't, nor a path with a `.` or `..` part.
pub fn menu_link(group: &str, label: &str, href: &str) -> Result<MenuLink, String> {
    menu_link_with_icon(group, label, href, None)
}

/// A menu link (`menu_link`) with the icon drawn before it (0.4.24): one of `MENU_ICONS`, or none (the
/// globe). An icon the page doesn't have is refused by name.
pub fn menu_link_with_icon(group: &str, label: &str, href: &str, icon: Option<&str>) -> Result<MenuLink, String> {
    let group = if group.trim().is_empty() { MENU_GROUP } else { group.trim() };
    menu_words("group's name", group, href.trim())?;
    let whose = format!("the menu link \"{}\"", label.trim());
    let (label, href, inside) = checked_link(&whose, label, href)?;
    let icon = menu_icon(&whose, icon)?;
    Ok(MenuLink { group: group.to_string(), label, href, inside, icon })
}

/// The links an app gave for the page's menu (#112), as (group, label, address, icon), each checked
/// (`menu_link_with_icon`), and no more than `MENU_MAX`.
pub fn menu_links(given: &[(String, String, String, Option<String>)]) -> Result<Vec<MenuLink>, String> {
    if given.len() > MENU_MAX {
        return Err(format!("the page's menu takes {} links at most, and {} were given", MENU_MAX, given.len()));
    }
    given.iter().map(|(group, label, href, icon)| menu_link_with_icon(group, label, href, icon.as_deref())).collect()
}

/// `lorefile serve --menu` (#112): `Help=https://wiki.example.com/lorefile`, or with its group first,
/// `Your account: Billing=/account/billing`, or `Your account: Billing=inside:/account/billing` to open it
/// inside the page (#136). The label ends at the first `=`, the group at the first `:`.
pub fn menu_flag(v: &str) -> Result<MenuLink, String> {
    let Some((left, href)) = v.split_once('=') else {
        return Err(format!("--menu takes LABEL=ADDRESS, or GROUP: LABEL=ADDRESS (Help=https://wiki.example.com/lorefile), not `{}`", v.chars().take(80).collect::<String>()));
    };
    let (group, label) = left.split_once(':').unwrap_or(("", left));
    menu_link(group, label, href)
}

/// One of the page's own items (#137), replaced with the app's link (label, address) or hidden (`None`),
/// or why it can't be: `name` is one of `PAGE_ITEMS`, and the link is checked as a menu link is.
pub fn page_item(name: &str, link: Option<(&str, &str)>) -> Result<PageItem, String> {
    let name = name.trim();
    if !PAGE_ITEMS.contains(&name) {
        return Err(format!("the page has no item `{}`: the items an app can replace or hide are {}", name.chars().take(40).collect::<String>(), PAGE_ITEMS.join(", ")));
    }
    let link = match link {
        Some((label, href)) => {
            let (label, href, inside) = checked_link(&format!("the link \"{}\" for the page's {}", label.trim(), name), label, href)?;
            Some(MenuLink { group: String::new(), label, href, inside, icon: None })
        }
        None => None,
    };
    Ok(PageItem { name: name.to_string(), link })
}

/// The page's own items an app replaced or hid (#137), as (name, link or none), each checked
/// (`page_item`), and each named once.
pub fn page_items(given: &[(String, Option<(String, String)>)]) -> Result<Vec<PageItem>, String> {
    let items = given.iter().map(|(name, link)| page_item(name, link.as_ref().map(|(l, h)| (l.as_str(), h.as_str())))).collect::<Result<Vec<_>, _>>()?;
    for (i, item) in items.iter().enumerate() {
        if items[..i].iter().any(|x| x.name == item.name) {
            return Err(format!("the page's item `{}` is replaced or hidden twice: name each item once", item.name));
        }
    }
    Ok(items)
}

/// `lorefile serve --replace-item` (#137): `how_to_use: Connect AI=inside:/account/connect-ai`, the
/// item's name, then its link as `--menu` writes one.
pub fn replace_item_flag(v: &str) -> Result<PageItem, String> {
    let parts = v.split_once(':').and_then(|(name, link)| link.split_once('=').map(|(label, href)| (name, label, href)));
    let Some((name, label, href)) = parts else {
        return Err(format!("--replace-item takes ITEM: LABEL=ADDRESS (how_to_use: Connect AI=inside:/account/connect-ai), not `{}`", v.chars().take(80).collect::<String>()));
    };
    page_item(name, Some((label, href)))
}

/// `lorefile serve --hide-item` (#137): the item's name.
pub fn hide_item_flag(v: &str) -> Result<PageItem, String> {
    page_item(v, None)
}

/// The name a link that opens inside the page goes by in the page's address (`#app/billing`, #136):
/// its label in lowercase ASCII letters and digits, with a dash for anything else, and a number after it
/// when a link to another address has it already. Links to one address share one name.
fn inside_key(label: &str, href: &str, taken: &mut Vec<(String, String)>) -> String {
    if let Some((_, key)) = taken.iter().find(|(h, _)| h == href) {
        return key.clone();
    }
    let mut slug = String::new();
    for c in label.chars() {
        if c.is_ascii_alphanumeric() {
            slug.push(c.to_ascii_lowercase());
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let slug = match slug.trim_end_matches('-') {
        "" => "page",
        s => s,
    };
    let (mut key, mut n) = (slug.to_string(), 1);
    while taken.iter().any(|(_, k)| *k == key) {
        n += 1;
        key = format!("{}-{}", slug, n);
    }
    taken.push((href.to_string(), key.clone()));
    key
}

/// The page with the app's menu links (#112) and its replaced or hidden items (#137) in it, or `None`
/// when it gave neither: then the page goes out as it is, byte for byte. They ride in one JSON block
/// before `</head>`, which the page reads and draws as text; `<`, `>` and `&` in it are written
/// `\u003c`, `\u003e` and `\u0026`, so nothing in a label or an address can end the block. Each link
/// is checked again here, whoever made it. A link that opens inside the page carries the name the
/// page's address calls it by (`"inside": "billing"`, #136); one that doesn't is written as in 0.4.11.
pub fn menu_page(links: &[MenuLink], items: &[PageItem], team_tools: bool) -> Result<Option<String>, String> {
    if links.is_empty() && items.is_empty() {
        return Ok(None);
    }
    if links.len() > MENU_MAX {
        return Err(format!("the page's menu takes {} links at most, and {} were given", MENU_MAX, links.len()));
    }
    let mut taken = Vec::new();
    let mut written = |label: String, href: String, inside: bool| {
        let mut link = json!({ "label": label, "href": href });
        if inside {
            link["inside"] = json!(inside_key(&label, &href, &mut taken));
        }
        link
    };
    let mut groups: Vec<(String, Vec<Json>)> = Vec::new();
    for l in links {
        let l = menu_link_with_icon(&l.group, &l.label, &format!("{}{}", if l.inside { INSIDE } else { "" }, l.href), l.icon.as_deref())?;
        let mut link = written(l.label, l.href, l.inside);
        if let Some(icon) = l.icon {
            link["icon"] = json!(icon);
        }
        match groups.iter_mut().find(|(name, _)| *name == l.group) {
            Some((_, list)) => list.push(link),
            None => groups.push((l.group, vec![link])),
        }
    }
    let mut menu = json!({ "groups": groups.into_iter().map(|(name, links)| json!({ "name": name, "links": links })).collect::<Vec<_>>() });
    if !items.is_empty() {
        let given: Vec<(String, Option<(String, String)>)> = items.iter().map(|i| (i.name.clone(), i.link.as_ref().map(|l| (l.label.clone(), format!("{}{}", if l.inside { INSIDE } else { "" }, l.href))))).collect();
        let mut by_name = serde_json::Map::new();
        for item in page_items(&given)? {
            by_name.insert(item.name, item.link.map(|l| written(l.label, l.href, l.inside)).unwrap_or(Json::Null));
        }
        menu["items"] = Json::Object(by_name);
    }
    let text = serde_json::to_string(&menu).map_err(|e| e.to_string())?.replace('<', "\\u003c").replace('>', "\\u003e").replace('&', "\\u0026").replace('\u{2028}', "\\u2028").replace('\u{2029}', "\\u2029");
    Ok(Some(page_html(team_tools).replacen("</head>", &format!("<script type=\"application/json\" id=\"lf-menu\">{}</script>\n</head>", text), 1)))
}

/// Whether the page shows a page of the app's inside itself (#136): then its frames may show this site
/// alone (`frame-src 'self'`), so a frame redirected or led elsewhere shows nothing.
pub fn page_frames(links: &[MenuLink], items: &[PageItem]) -> bool {
    links.iter().any(|l| l.inside) || items.iter().any(|i| i.link.as_ref().is_some_and(|l| l.inside))
}

/// The names a request may go by (#108), settled here for every route: a signed-in person is their
/// own name, whatever the header or the body says; the owner (and a script, or a bearer) types a name
/// as before, but never one of the people's. Somebody the app that runs Lorefile inside it signed in is
/// the name the app gave (#113), which is asked here, once for each request.
fn settle_name(req: &mut Asked, ctx: &Ctx) {
    ask_host(req, ctx);
    req.me = Me::of(req, ctx);
    let is_me = |h: &Header| h.field.equiv("X-Lorefile-Me");
    if let Some(p) = req.me.person() {
        let name = percent_encode(&p.name);
        req.headers.retain(|h| !is_me(h));
        req.headers.push(header("X-Lorefile-Me", &name));
    } else if header_name(req).is_some_and(|n| ctx.person_named(&n).is_some()) {
        req.taken = header_name(req);
        req.headers.retain(|h| !is_me(h));
    }
}

/// The body's `by`, settled the same way. `Err` refuses a write in somebody else's name.
fn settle_by(req: &Asked, ctx: &Ctx, body: &mut Json) -> Result<(), String> {
    let Some(o) = body.as_object_mut() else { return Ok(()) };
    if let Some(p) = req.me.person() {
        o.insert("by".into(), json!(p.name));
        return Ok(());
    }
    let typed = o.get("by").and_then(|b| b.as_str()).map(str::to_string).or_else(|| req.taken.clone());
    if let Some(p) = typed.and_then(|n| ctx.person_named(&n)) {
        o.remove("by");
        return Err(format!("{} signs in with a link of their own, so nobody else can be {} here. Type your own name in Your name and try again; nothing was changed.", p.name, p.name));
    }
    if let Some(n) = header_name(req) {
        o.entry("by").or_insert_with(|| json!(n));
    }
    Ok(())
}

/// The draft a person's writes go on (#108): the one of the name they write by; for somebody the app that
/// runs Lorefile inside it signed in (#113), one of their own (`branch::host_draft_id`), which none of the
/// people's names can reach, so the app's "Maya" never writes on the draft of the team's Maya. Their name
/// is shown as it is.
fn draft_key(req: &Asked, by: &str) -> String {
    match req.me.host() {
        Some(h) => h.draft.clone(),
        None => crate::branch::draft_id(by),
    }
}

/// A name as the page's header carries it (`encodeURIComponent`).
fn percent_encode(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{:02X}", b) }).collect()
}

/// The address a request came from, for the OAuth registration limit. A tunnel agent or
/// reverse proxy on this machine or network connects from a loopback or private address and
/// reports the real one in X-Forwarded-For (its own entry is the last); anyone else is taken
/// at their address, whatever headers they send.
pub fn peer_of(remote: Option<std::net::IpAddr>, forwarded_for: Option<String>) -> String {
    let local = remote.map(|ip| match ip {
        std::net::IpAddr::V4(v4) => v4.is_loopback() || v4.is_private() || v4.is_link_local(),
        std::net::IpAddr::V6(v6) => v6.is_loopback() || v6.is_unique_local() || v6.is_unicast_link_local(),
    });
    // with no address at all (a request an app handed a host without one), nobody vouches for the header
    if local.unwrap_or(false) {
        if let Some(hop) = forwarded_for.and_then(|v| v.rsplit(',').next().map(|s| s.trim().to_string())).filter(|s| !s.is_empty() && s.len() <= 64) {
            return hop;
        }
    }
    remote.map(|ip| ip.to_string()).unwrap_or_default()
}

/// The page's cookie, or (with `None`) the header that clears it. One name per
/// port, because browsers share cookies across the ports of one host.
fn cookie_header(req: &Asked, ctx: &Ctx, value: Option<&str>) -> Header {
    // X-Forwarded-Proto, Forwarded or CF-Visitor: the request came in over HTTPS
    let secure = oauth::asked(&|name| header_value(req, name)).https;
    let (v, age) = match value {
        Some(t) => (t, 400 * 24 * 3600),
        None => ("", 0),
    };
    header("Set-Cookie", &format!("{}={}; Path=/; HttpOnly; SameSite=Strict; Max-Age={}{}", ctx.cookie, v, age, if secure { "; Secure" } else { "" }))
}

/// A path on this server to land on after signing in; anything else lands on `/`.
fn local_path(next: &str) -> String {
    let ok = next.starts_with('/') && !next.starts_with("//") && next.chars().all(|c| c.is_ascii_graphic() && c != '\\');
    if ok { next.to_string() } else { "/".to_string() }
}

fn redirect(to: &str) -> Resp {
    Response::from_string(String::new())
        .with_status_code(StatusCode(303))
        .with_header(header("Location", &local_path(to)))
        .with_header(header("Cache-Control", "no-store"))
}

pub(crate) fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;")
}

const SIGN_IN_FIRST: &str = "sign in first: open the link the server printed (it ends in ?token=…), or send Authorization: Bearer <agent token> to read";
pub(crate) const WRONG_TOKEN: &str = "That is not this server's token. Check for a missing character, or for a newer token if the server was started again with another one.";
/// What `/mcp` answers a named token that is no token (revoked, or never made).
const NO_SUCH_KEY: &str = "This key isn't valid: it was revoked, or never made. Ask whoever gave it to you for a new one.";
/// The login token sent to `/mcp` (0.3.6): it is the page's password, and agents have their own.
const LOGIN_TOKEN_ON_MCP: &str = "That is the login token: the page's password, which agents never use since Lorefile 0.3.6. Agents connect with the agent token: the server prints it when it starts (\"Agents …\"), and saves it as agent_token in .lorefile/auth.toml in the folder it serves, or where its first lines say (or it is in LOREFILE_AGENT_TOKEN, or given with --agent-token). Send Authorization: Bearer <agent token> instead.";
/// A person's sign-in sent to `/mcp` (#108).
const PERSON_ON_MCP: &str = "That is a person's sign-in, which opens the page and never the AI connection. Open Lorefile in a browser with your link, go to Settings › Connect my AI, and give this app the token it makes there.";
/// An AI app's token sent to the page, or typed into its sign-in (#108).
const AI_TOKEN_ON_PAGE: &str = "That is an AI app's token, which opens the AI connection (/mcp) and never the page. To sign in here, open the link the owner gave you, or the one the server printed when it started.";
/// `SIGN_IN_FIRST` on a server that people share, where each has a link of their own.
const SIGN_IN_TEAM: &str = "sign in first: open your own sign-in link (it ends in ?token=…). Whoever runs this server makes one in Settings › Team.";

fn sign_in_first(ctx: &Ctx) -> &'static str {
    if ctx.one_owner() { SIGN_IN_TEAM } else { SIGN_IN_FIRST }
}

/// The agent token on the page, on a server that people share.
const AGENT_TOKEN_TEAM: &str = "That is the agent token. People share this server, so it opens the AI connection (/mcp) and no longer the page. A script that reads the page signs in with the login token.";
/// A person's token sent as a bearer: it signs a browser in, and nothing else.
const PERSON_BEARER: &str = "That is a person's sign-in: open its link in a browser (it ends in ?token=…). It is not taken in an Authorization header.";
/// A person's link that signs nobody in any more.
/// On a server that keeps its space in a bucket (#110): it would have to trust a list that may be old.
const CANT_ASK: &str = "This server can't reach the bucket its space is kept in, so it can't tell whether you are still on the team. Try again in a few minutes; whoever is signed in already can go on reading.";
const OLD_LINK: &str = "That sign-in link doesn't work (any more). Ask the owner of this server to add you again in Settings › Team; they get a new link for you.";
const OWNER_ONLY: &str = "Only the owner, who signs in with the login token, can do this.";
/// The agent token typed into the page's sign-in (0.3.6).
const AGENT_TOKEN_ON_PAGE: &str = "That is the agent token, which agents send to /mcp. The page signs in with the login token: the server prints it when it starts (the link ending in ?token=…), and saves it as token in .lorefile/auth.toml, or where its first lines say.";

/// The login screen: one card, in the page's design system.
fn login_page(ctx: &Ctx, next: &str, error: Option<&str>) -> Resp {
    let err = error.map(|e| format!("<div class=\"err\">{}</div>", html_escape(e))).unwrap_or_default();
    let html = LOGIN_HTML.replace("{{team}}", if ctx.one_owner() { LOGIN_TEAM } else { "" }).replace("{{style}}", PAGE_STYLE).replace("{{logo}}", BRAND).replace("{{error}}", &err).replace("{{next}}", &html_escape(&local_path(next)));
    html_response(401, html)
}

/// The look of the server's own small pages (sign in, connect an app, a sign-in problem): the
/// page's design system, from one file that tests/ui_tokens.rs checks against src/ui/index.html.
pub(crate) const PAGE_STYLE: &str = include_str!("ui/pages.css");

/// Lorefile's name as the page's header writes it: the book, then the serif wordmark.
pub(crate) const BRAND: &str = r##"<div class="brand"><svg aria-hidden="true" focusable="false" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M5 3h14v18H5z"/><path d="M9 3v18M12 8h4M12 12h4"/></svg><span class="wordmark">Lorefile</span></div>"##;

/// First on the sign-in page of a server that people share: they have no terminal, and no login token.
const LOGIN_TEAM: &str = "<p><b>Were you given a link?</b> Open it again: it signs you in as yourself. Or paste its last part, from <code>lfp_</code> on, below. The login token is for whoever runs this server: don't ask for it.</p>\n";

const LOGIN_HTML: &str = r##"<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><meta name="color-scheme" content="light">
<title>Lorefile · sign in</title>
<style>{{style}}</style></head>
<body><main>
{{logo}}
{{error}}
{{team}}<form method="post" action="/api/login">
<label for="token">Paste the login token printed in the terminal</label>
<div class="row"><input id="token" class="secret" name="token" type="password" autocomplete="current-password" spellcheck="false" autofocus required></div>
<label for="me" class="spaced">Your name</label>
<p>So every change says who made it. Kept in this browser.</p>
<div class="row"><input id="me" type="text" autocomplete="name" spellcheck="false" maxlength="60" placeholder="e.g. Vinay" required><button type="submit">Go</button></div>
<div class="err" id="me-err" hidden></div>
<input type="hidden" name="next" value="{{next}}">
</form>
<p>Running in Docker? It is in <code>LOREFILE_TOKEN</code>.</p>
<p>Started it yourself? It is also saved as <code>token</code> in <code>.lorefile/auth.toml</code> in the folder the server was started on, or where its first lines say. (The <code>agent_token</code> there is for agents, and can't sign in here.)</p>
</main>
<script>
// The name stays in this browser (the page reads it from the same place) and never goes to the
// server with the token. The input has no name attribute, so the form does not send it.
// A token of a person's own (issue 108, it starts lfp_) says who they are: no name is asked for then.
(() => { try {
  const tok = document.getElementById('token'), theirs = () => /^\s*lfp_/.test(tok.value);
  const me = document.getElementById('me'), kept = localStorage.getItem('lorefile-name') || '';
  if (kept && !me.value) me.value = kept;
  const ok = (n) => n.length <= 60 && /^[\p{L}\p{N} .'_-]+$/u.test(n) && !/agent/i.test(n) && !n.toLowerCase().split(/\s+/).some(w => w === 'via' || w === 'as');
  tok.addEventListener('input', () => { me.required = !theirs(); });
  document.querySelector('form').addEventListener('submit', (ev) => {
    if (theirs()) return;
    const v = me.value.trim(), err = document.getElementById('me-err');
    // a name is required: every change from the page says who made it
    if (!v || !ok(v)) { ev.preventDefault(); err.hidden = false; err.textContent = v ? 'That name cannot be used: up to 60 letters, digits, spaces and . - \' _ (no "agent", and not the words "via" or "as").' : 'Type your name: every change you make records it.'; me.focus(); return; }
    try { localStorage.setItem('lorefile-name', v); } catch (e) {}
  });
} catch (e) {} })();
// A link from another site arrives without the cookie (it is SameSite=Strict). Ask once from
// this page, where the cookie is sent, and come back in if it is already there.
(async () => { try {
  const k = 'lorefile-auth-retry', last = +(sessionStorage.getItem(k) || 0);
  if (Date.now() - last < 10000) return;
  const r = await fetch('/api/auth', { credentials: 'same-origin' }); const j = await r.json();
  if (j.signed_in) { sessionStorage.setItem(k, String(Date.now())); location.replace(location.pathname + location.search + location.hash); }
} catch (e) {} })();
</script>
</body></html>
"##;

pub(crate) fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < bytes.len() => {
                let hex = s.get(i + 1..i + 3).unwrap_or("");
                if let Ok(v) = u8::from_str_radix(hex, 16) {
                    out.push(v);
                    i += 2;
                } else {
                    out.push(b'%');
                }
            }
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

pub(crate) fn query_params(url: &str) -> (String, HashMap<String, String>) {
    let (path, qs) = url.split_once('?').unwrap_or((url, ""));
    let mut map = HashMap::new();
    for pair in qs.split('&').filter(|p| !p.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        map.insert(percent_decode(k), percent_decode(v));
    }
    (path.to_string(), map)
}

fn header(k: &str, v: &str) -> Header {
    Header::from_bytes(k.as_bytes(), v.as_bytes()).unwrap()
}

fn json_response(status: u16, body: &Json) -> Resp {
    let text = serde_json::to_string(body).unwrap_or_default();
    Response::from_string(text)
        .with_status_code(StatusCode(status))
        .with_header(header("Content-Type", "application/json; charset=utf-8"))
        .with_header(header("Cache-Control", "no-store"))
        .with_header(header("X-Content-Type-Options", "nosniff"))
}

/// The same shape, kept separate so a write's reply is never confused with a read's.
fn json_response_private(status: u16, body: &Json) -> Resp {
    let text = serde_json::to_string(body).unwrap_or_default();
    Response::from_string(text)
        .with_status_code(StatusCode(status))
        .with_header(header("Content-Type", "application/json; charset=utf-8"))
        .with_header(header("Cache-Control", "no-store"))
        .with_header(header("X-Content-Type-Options", "nosniff"))
}

fn text_response(status: u16, mime: &str, body: String) -> Resp {
    Response::from_string(body)
        .with_status_code(StatusCode(status))
        .with_header(header("Content-Type", mime))
        .with_header(header("Cache-Control", "no-store"))
        .with_header(header("X-Content-Type-Options", "nosniff"))
}

/// The page or its login screen. No other website may show it in a frame: a person could be made to
/// press a button there that they can't see. The OAuth windows say the same (`oauth::Reply::html`).
fn html_response(status: u16, html: String) -> Resp {
    text_response(status, "text/html; charset=utf-8", html).with_header(header("X-Frame-Options", "DENY")).with_header(header("Content-Security-Policy", "frame-ancestors 'none'"))
}

/// The page when it shows the app's own pages inside itself (#136): as `html_response`, and a frame in
/// it may show only this site, so a page there that redirects or links elsewhere shows nothing in it.
fn framing_page(html: String) -> Resp {
    text_response(200, "text/html; charset=utf-8", html).with_header(header("X-Frame-Options", "DENY")).with_header(header("Content-Security-Policy", "frame-ancestors 'none'; frame-src 'self'"))
}

/// Gzip for a client that asks for it (`Accept-Encoding: gzip`), on answers worth it: the page
/// itself, a large space's plane and its lists shrink about tenfold (readiness WP 5).
fn packed(req: &Asked, resp: Resp) -> Resp {
    let wants = header_value(req, "Accept-Encoding").map(|v| v.split(',').any(|e| e.split(';').next().map(|x| x.trim().eq_ignore_ascii_case("gzip")).unwrap_or(false))).unwrap_or(false);
    if wants { gzipped(resp) } else { resp }
}

/// A server an app starts with `serve` alone has no `flate2` (#38): its answers go out plain.
#[cfg(not(feature = "cli"))]
fn gzipped(resp: Resp) -> Resp {
    resp
}

#[cfg(feature = "cli")]
fn gzipped(resp: Resp) -> Resp {
    use std::io::Write;
    if resp.data_length().map(|n| n < 1400).unwrap_or(true) || resp.headers().iter().any(|h| h.field.equiv("Content-Encoding")) {
        return resp;
    }
    let (status, headers) = (resp.status_code(), resp.headers().to_vec());
    let body = resp.into_reader().into_inner();
    let mut gz = flate2::write::GzEncoder::new(Vec::with_capacity(body.len() / 6), flate2::Compression::fast());
    let (data, packed) = match gz.write_all(&body).ok().and_then(|_| gz.finish().ok()) {
        Some(p) => (p, true),
        None => (body, false),
    };
    let mut out = Response::from_data(data).with_status_code(status);
    for h in headers {
        out.add_header(h);
    }
    if packed {
        out = out.with_header(header("Content-Encoding", "gzip"));
    }
    out.with_header(header("Vary", "Accept-Encoding"))
}

fn header_value(req: &Asked, name: &'static str) -> Option<String> {
    req.headers.iter().find(|h| h.field.equiv(name)).map(|h| h.value.as_str().to_string())
}

/// Sync's answers from the page (#66): `keep` is a list of `{ item, keep }`, keep being ours, theirs
/// or both.
fn sync_answers(body: &Json) -> Result<Vec<(String, crate::sync::Keep)>, String> {
    let mut out = Vec::new();
    for a in body.get("keep").and_then(|k| k.as_array()).into_iter().flatten() {
        let item = a.get("item").and_then(|v| v.as_str()).map(str::trim).filter(|i| !i.is_empty()).ok_or_else(|| "each answer names its item: { \"item\": \"entity Invoice\", \"keep\": \"theirs\" }".to_string())?;
        let keep = crate::sync::Keep::parse(a.get("keep").and_then(|v| v.as_str()).unwrap_or(""))?;
        out.push((item.to_string(), keep));
    }
    Ok(out)
}

/// The spaces a new space builds on (`builds_on`: a name or a list, 0.4.32), each one beside it that the caller opens;
/// one they can't open is one that isn't there, to them.
pub(crate) fn bases_named(reg: &Mutex<Registry>, reach: &crate::access::Reach, body: &Json) -> Result<Vec<String>, String> {
    let asked: Vec<String> = match body.get("builds_on") {
        Some(Json::String(s)) => vec![s.clone()],
        Some(Json::Array(a)) => a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect(),
        _ => Vec::new(),
    };
    let mut out = Vec::new();
    for b in asked.iter().map(|b| b.trim()).filter(|b| !b.is_empty()) {
        let r = lock(reg);
        let id = r.resolve(Some(b)).unwrap_or_else(|_| b.to_string());
        if r.spaces.get(&id).is_none_or(|s| s.builtin) || reach.open_as(&id).is_none() || reach.is_archived(&id) {
            return Err(format!("nothing to build on: no space named '{}' beside it", b));
        }
        if !out.contains(&id) {
            out.push(id);
        }
    }
    Ok(out)
}

fn str_field<'a>(body: &'a Json, key: &str) -> &'a str {
    body.get(key).and_then(|v| v.as_str()).unwrap_or("")
}

/// What this build can do that another can't (0.4.21): `sql`, whether it reads rows with SQL (the `duckdb`
/// feature). The page draws no Data & SQL, and no "Open in Data & SQL", where it can't.
fn can_json() -> Json {
    json!({ "sql": crate::mcp::SQL_HERE })
}

fn overview(st: &Loaded, space: &Space, root: &str, single: bool, edit: EditConfig) -> Json {
    let ont = &st.ont;
    // a large space: a small first answer, and every list in pages from /api/list (readiness WP 5)
    if crate::page::paged(ont) {
        let pending = proposals::waiting_count(&st.dir);
        let mut j = crate::page::first_answer(st, pending);
        for (k, v) in [
            ("version", json!(env!("CARGO_PKG_VERSION"))),
            ("namespace", json!(ont.iris.namespace)),
            ("rdf", json!(cfg!(feature = "rdf"))),
            ("can", can_json()),
            ("ok", json!(st.report.ok())),
            ("dir", json!(st.dir.display().to_string())),
            ("root", json!(root)),
            ("single", json!(single)),
            ("space", json!({ "id": space.id, "name": space.name, "builtin": space.builtin, "group": space.group })),
            ("editable", json!(edit.allow)),
            ("commit_edits", json!(edit.commit)),
            ("git", json!(edit::git_status(&st.dir))),
        ] {
            j[k] = v;
        }
        if space.downloaded {
            j["space"]["downloaded"] = json!(true);
        }
        return j;
    }
    // each entity under its area, worked out once (not once per area)
    let mut in_area: HashMap<String, Vec<&crate::schema::TypeDef>> = HashMap::new();
    for t in ont.types.values() {
        if let Some(d) = ont.domain_of(&t.name) {
            in_area.entry(d).or_default().push(t);
        }
    }
    let mut domains: Vec<Json> = Vec::new();
    let mut placed: HashSet<&str> = HashSet::new();
    for d in &ont.manifest.domains {
        let members: &[&crate::schema::TypeDef] = in_area.get(&d.name).map(|v| v.as_slice()).unwrap_or(&[]);
        let types: Vec<Json> = members.iter().map(|t| json!({ "name": t.name, "description": t.description })).collect();
        placed.extend(members.iter().map(|t| t.name.as_str()));
        domains.push(json!({ "name": d.name, "description": d.description, "types": types, "color": d.color, "listed": d.types }));
        // its sub-areas right after it, each saying which area it is in (format 3)
        for a in &d.areas {
            let path = crate::ontology::area_path(&d.name, &a.name);
            let members: &[&crate::schema::TypeDef] = in_area.get(&path).map(|v| v.as_slice()).unwrap_or(&[]);
            let types: Vec<Json> = members.iter().map(|t| json!({ "name": t.name, "description": t.description })).collect();
            placed.extend(members.iter().map(|t| t.name.as_str()));
            domains.push(json!({ "name": path, "description": a.description, "types": types, "top": d.name, "listed": [] }));
        }
    }
    let rest: Vec<Json> = ont
        .types
        .values()
        .filter(|t| !placed.contains(t.name.as_str()))
        .map(|t| json!({ "name": t.name, "description": t.description }))
        .collect();
    if !rest.is_empty() {
        domains.push(json!({ "name": if domains.is_empty() { "Types" } else { "Other" }, "description": "", "types": rest }));
    }
    let mut constraint_files: Vec<&str> = ont.constraints.values().map(|c| c.file.as_str()).collect();
    constraint_files.sort();
    constraint_files.dedup();
    let types: Vec<Json> = ont.types.values().map(|t| crate::page::type_row(ont, t)).collect();
    let pending = proposals::waiting_count(&st.dir);
    let trust = trust_json(ont);
    let mut j = json!({
        "trust": trust,
        "manifest": ont.manifest,
        // each base loaded, with the listed base that brought it (#75): Settings' "Where definitions come from"
        "through": ont.through,
        "stats": ont.stats(),
        "types": types,
        "proposals_pending": pending,
        "domains": domains,
        "relationships": ont.relationships,
        "constraints": ont.constraints.values().collect::<Vec<_>>(),
        "constraint_files": constraint_files,
        "actions": ont.actions.values().map(|a| a.answer_json()).collect::<Vec<_>>(),
        // the guardrails each action's check runs, by id (the Graph's action card lists them)
        "action_rules": ont.actions.values().map(|a| (a.name.clone(), json!(ont.check_plan(a).runs.iter().map(|p| p.rule.id.clone()).collect::<Vec<_>>()))).collect::<serde_json::Map<String, Json>>(),
        "sources": ont.sources.values().map(crate::sources::safe_json).collect::<Vec<_>>(),
        // where reference files live (0.4.17): the places for files, the default first
        "file_stores": crate::references::stores_json(ont),
        "glossary": ont.glossary,
        "metrics": ont.metrics.values().map(|m| metric_json(m, ont)).collect::<Vec<_>>(),
        "functions": ont.functions.values().collect::<Vec<_>>(),
        "files": ont.files,
        "version": env!("CARGO_PKG_VERSION"),
        "namespace": ont.iris.namespace,
        "rdf": cfg!(feature = "rdf"),
        "can": can_json(),
        "diagnostics": st.report.diags,
        "advice": crate::validate::advise(ont),
        "ok": st.report.ok(),
        "dir": st.dir.display().to_string(),
        "root": root,
        "single": single,
        "space": { "id": space.id, "name": space.name, "builtin": space.builtin, "group": space.group },
        "editable": edit.allow,
        "commit_edits": edit.commit,
        "git": edit::git_status(&st.dir),
    });
    // a large example added with `lorefile examples add`: read-only like the shipped ones, but not inside the binary
    if space.downloaded {
        j["space"]["downloaded"] = json!(true);
    }
    j
}

/// The People list for a space: owners, grades, the activity log and, when history is on, the
/// names of the last 500 commits' authors (never their email).
fn people_derived(st: &crate::spaces::Loaded, history_on: bool) -> crate::people::Derived {
    let mut seen: Vec<crate::people::Seen> = Vec::new();
    for a in proposals::activity(&st.dir, 2000) {
        if let Some(n) = a["who"].as_str().and_then(crate::people::person_from_by) {
            seen.push(crate::people::Seen { name: n, source: "activity", at: a["at"].as_str().map(|s| s.to_string()) });
        }
    }
    if history_on {
        for (author, at) in edit::git_authors(&st.dir, 500) {
            if let Some(n) = crate::people::person_from_by(&author) {
                seen.push(crate::people::Seen { name: n, source: "history", at: Some(at) });
            }
        }
    }
    crate::people::derive(&st.ont, &seen)
}

/// The `by` words for a write from the page: "Priya via page" when the page sent a name (Settings), else "person via page".
fn page_by(body: &Json) -> String {
    let name = body.get("by").and_then(|v| v.as_str());
    crate::trust::by_words(name, "page")
}

/// The cookie for whoever this token signs in on the page, or why it signs in nobody.
fn sign_in_with(token: &str, req: &Asked, ctx: &Ctx) -> Result<String, &'static str> {
    let t = token.trim();
    if ctx.token.as_deref().is_some_and(|want| same_token(t, want)) {
        return ctx.page_key().ok_or(WRONG_TOKEN);
    }
    if ctx.agent.as_deref().is_some_and(|a| same_token(t, a)) {
        return Err(AGENT_TOKEN_ON_PAGE);
    }
    if t.starts_with(team::PREFIX) {
        return match (&ctx.home, req.sure) {
            (None, _) | (_, Some(true)) => ctx.team.sign_in(t).ok_or(OLD_LINK),
            (_, Some(false)) => Err(CANT_ASK),
            // it writes to the list of people, so it waits for its turn with the folder (`sure_sign_in`)
            (_, None) => Err(OLD_LINK),
        };
    }
    Err(if t.starts_with(tokens::PREFIX) || t.starts_with("lfa_") { AI_TOKEN_ON_PAGE } else { WRONG_TOKEN })
}

/// Writes must come from our own page, signed in with its cookie. The page sends
/// `X-Lorefile: write`: a custom header, so a cross-site browser request needs a
/// preflight that this server never grants. When the browser also sends
/// `Origin`, it has to match the `Host` the page was loaded from, whatever
/// address the server is bound to or proxied behind.
fn write_allowed(req: &Asked) -> bool {
    let marked = header_value(req, "X-Lorefile").map(|v| matches!(v.trim(), "write" | "page")).unwrap_or(false);
    // a write sent with `Authorization: Bearer` (either token, or an OAuth connection's) is refused
    // (0.3.6 review, M5): only the page's own sign-in, its cookie, accepts, edits, grades or changes a
    // connection, so an agent holding its token can propose and never accept
    marked && origin_matches(req) && bearer(req).is_none()
}

/// The page marks its own writes `X-Lorefile: page` (a script sends `write`): a page write says
/// who is making it, and a person's edits from the page go to their draft.
fn from_page(req: &Asked) -> bool {
    header_value(req, "X-Lorefile").map(|v| v.trim() == "page").unwrap_or(false)
}

/// The name the page sends on every request (`X-Lorefile-Me`, percent-encoded): whose draft to
/// lay over the space, and who a write is by when its body does not say.
fn header_name(req: &Asked) -> Option<String> {
    header_value(req, "X-Lorefile-Me").map(|v| percent_decode(v.trim()).trim().to_string()).filter(|v| !v.is_empty())
}

/// A name that can stand in history (`trust::by_words`), from the body's `by` or the page's header.
fn usable_name(body: &Json, req: &Asked) -> Option<String> {
    let name = body.get("by").and_then(|v| v.as_str()).map(|s| s.to_string()).or_else(|| header_name(req))?;
    let by = crate::trust::by_words(Some(&name), "page");
    (crate::trust::who_said(&by) != "a person").then_some(by)
}

/// A name a write records must be a person's or a team's (polish after the 0.3.6 re-check; T4 of
/// the #23 review): the check `learn_run` gives whose run it was, on every write that says who
/// (decisions, grades, edits, drafts, People), so "Claude", "admin" or "the user" changes nothing.
fn agent_name_refusal(body: &Json) -> Option<String> {
    let typed = crate::trust::who_said(&page_by(body));
    (typed != "a person" && crate::run::person_ok(&typed).is_err()).then(|| format!("\"{}\" reads as an agent's name or a stand-in, and every change on the page names the person who makes it. Type your own name in Your name and try again (if this is your name, add a family name or an initial); nothing was changed.", typed))
}

/// A page write with no usable name (decision 6): refused, so every change from the page says who.
const SAY_WHO: &str = "Say who you are first: type your name, so every change says who made it.";

/// Requests that read, sent as POST: they change nothing, so they need no name.
fn reads_by_post(path: &str, body: &Json) -> bool {
    // what a customer key would see is worked out and answered, never saved (the 0.4.29 engineering review)
    matches!(path, "/api/query" | "/api/check" | "/api/reload" | "/api/login" | "/api/logout" | "/api/auth/reveal" | "/mcp" | "/api/keys/preview") || (path == "/api/tool" && !matches!(str_field(body, "name"), "propose_change" | "propose_patch" | "learn_file" | "learn_run" | "propose_bundle" | "learn_schema"))
}

/// No `Origin` (a client that is not a browser), or one that names the `Host`.
fn origin_matches(req: &Asked) -> bool {
    match (header_value(req, "Origin"), header_value(req, "Host")) {
        (Some(origin), Some(host)) => {
            let o = origin.trim().trim_start_matches("http://").trim_start_matches("https://").trim_end_matches('/');
            o.eq_ignore_ascii_case(host.trim())
        }
        _ => true,
    }
}

const SHIPPED_READ_ONLY: &str = "this is a shipped example and stays read-only; copy it into a space of your own to change it";
const SHIPPED_HISTORY: &str = "off (shipped example, read-only)";

const WRITE_REFUSED: &str = "writes need the `X-Lorefile: write` header the page sends, an Origin that matches the Host, and the page's own sign-in, never a bearer token (an agent proposes with its token over /mcp, and a person accepts on the page); cross-site requests are refused";

/// What a request may carry before anybody signs in (the sign-in form, Sign out): a few kilobytes, so
/// senders with no token can't fill what bodies may hold at once (`BODIES_AT_ONCE`).
const SIGN_IN_BODY: usize = 16 * 1024;

/// Bodies larger than this are refused before they are read, unless the server allows more (`Uploads`).
const MAX_BODY: usize = 4 * 1024 * 1024;
/// An MCP request may carry a bundle (`propose_bundle`: up to 5 MB of text, which JSON escaping
/// can nearly double), so `/mcp` takes more.
const MAX_MCP_BODY: usize = 12 * 1024 * 1024;

/// How large an upload may be (#128), in one place for every way a request reaches a space: the
/// largest request body on the page, on `/mcp`, and the most text one bundle holds. By default 4 MB,
/// 12 MB and 5 MB. `lorefile serve --max-upload-mb N` (`ServeOptions::max_upload_mb`) makes the page's
/// body and the bundle N MB, and `/mcp`'s twice that and 2 MB more, as JSON escaping can nearly double
/// a bundle's text. OAuth's own addresses keep their 16 KB whatever it says.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Uploads {
    /// The largest page body and bundle, in bytes; `None`: the defaults.
    max: Option<usize>,
}

impl Uploads {
    /// The most `--max-upload-mb` allows: a body is held whole in memory while it is answered, and read
    /// as JSON besides (`BODIES_AT_ONCE`).
    pub const MAX_MB: u32 = 100;

    /// `--max-upload-mb`: none, the defaults; else 1 to `MAX_MB` megabytes.
    pub fn of_mb(mb: Option<u32>) -> Result<Uploads, String> {
        match mb {
            None => Ok(Uploads::default()),
            Some(n) if (1..=Uploads::MAX_MB).contains(&n) => Ok(Uploads { max: Some(n as usize * 1024 * 1024) }),
            Some(n) => Err(format!("the largest upload is 1 to {} MB, not {}", Uploads::MAX_MB, n)),
        }
    }

    /// The largest request body on the page.
    pub fn page(&self) -> usize {
        self.max.unwrap_or(MAX_BODY)
    }

    /// The largest request body on `/mcp`.
    pub fn mcp(&self) -> usize {
        self.max.map(|m| m * 2 + 2 * 1024 * 1024).unwrap_or(MAX_MCP_BODY)
    }

    /// The most text one bundle holds.
    pub fn bundle(&self) -> usize {
        self.max.unwrap_or(crate::bundle::MAX_BYTES)
    }

    /// The largest body a request to `path` may carry, and the words that say it: on one of OAuth's
    /// own addresses (`oauth`) 16 KB, on `/mcp` `mcp()`, elsewhere `page()`.
    pub fn body_cap(&self, oauth: bool, path: &str) -> (usize, String) {
        let cap = match oauth {
            true => oauth::MAX_BODY,
            // what anybody may send before signing in is small, whatever the setting
            false if matches!(path, "/api/login" | "/api/logout" | "/api/auth/reveal") => SIGN_IN_BODY,
            false if path == "/mcp" => self.mcp(),
            false => self.page(),
        };
        (cap, crate::bundle::size_words(cap))
    }
}

/// Needs you › Move to format 5 (format 5 spec, E8): `lorefile migrate` on this one space, pressed
/// by a person on the page. The same engine as the CLI: refused when the moved space would not
/// compile, or while proposals wait unless the body says `leave_waiting: true` (they are then set
/// aside); one commit, "Migrate to format 5", by "<name> via page" when the space's history is its own.
fn migrate_space(st: &mut State<'_>, spaces_root: &Path, body: &Json, by: &str) -> Resp {
    let plan = match crate::migrate::plan(&st.dir) {
        Ok(p) => p,
        Err(e) => return json_response_private(409, &json!({ "error": e })),
    };
    let to = crate::migrate::TO;
    if plan.from >= to {
        return json_response_private(200, &json!({ "ok": true, "written": false, "nothing": true, "summary": format!("This space is already format {}: there is nothing to move.", to) }));
    }
    let leave_waiting = body.get("leave_waiting").and_then(|v| v.as_bool()).unwrap_or(false);
    if !plan.waiting.is_empty() && !leave_waiting {
        let n = plan.waiting.len();
        let (them, wait) = if n == 1 { ("it", "proposal waits") } else { ("them", "proposals wait") };
        return json_response_private(409, &json!({
            "error": format!("{} {} for a person, written in format {}'s spelling. Accept or set {} aside first, or move anyway: {} then set aside, to be proposed again.", n, wait, plan.from, them, if n == 1 { "it is" } else { "they are" }),
            "waiting": n,
        }));
    }
    let files = plan.files.len() + usize::from(plan.trust.is_some());
    match crate::migrate::write(&plan, leave_waiting, by, spaces_root) {
        Ok(words) => {
            proposals::log(&st.dir, by, &format!("moved the space from format {} to format {}", plan.from, to), crate::loader::manifest_rel(&st.dir, &Default::default()));
            let moved: Vec<(String, Option<String>)> = plan.files.iter().map(|(f, _, m)| (f.clone(), Some(m.text.clone()))).chain(plan.trust.clone().map(|t| (crate::trust::FILE.to_string(), Some(t)))).collect();
            crate::events::emit(&st.dir, crate::events::saved(by, &moved, &format!("Moved the space from format {} to format {}", plan.from, to), None, &[&st.ont]));
            st.reload();
            let mut j = json!({ "ok": true, "written": true, "summary": words, "from": plan.from, "to": to, "files": files, "set_aside": if leave_waiting { plan.waiting.len() } else { 0 }, "by": by });
            j["git"] = edit::git_status(&st.dir).unwrap_or(Json::Null);
            j["stats"] = json!(st.ont.stats());
            json_response_private(200, &j)
        }
        Err(e) => json_response_private(409, &json!({ "error": e })),
    }
}

/// How long the person who flagged an answer sees its outcome under Needs you › Recently closed.
const FLAG_RECENT_DAYS: i64 = 14;

/// "This answer is wrong" (0.4.22): `GET /api/flags` (the open flags, the ones this person closed lately, and the
/// definitions a `?flag=` link names, as `names`), `POST /api/flags` (anyone signed in, readers too: a flag edits
/// nothing) and `POST /api/flags/close` (whoever may edit). The page shows every definition to the people it signs
/// in, so nothing is masked here; `needs_you` and events mask private names.
#[allow(clippy::too_many_arguments)] // the request's parts, as the other routes take them
fn flags_api(req: &Asked, st: &crate::spaces::Loaded, method: &Method, path: &str, params: &HashMap<String, String>, body: &Json, json_body: bool, editable: bool, builtin: bool) -> Resp {
    let ont = &st.ont;
    let me = req.me.person().map(|p| p.name.clone()).or_else(|| header_name(req));
    let viewer = crate::flags::Viewer { person: me.as_deref(), person_id: req.me.id(), hide: None };
    let answered = crate::flags::answered_on(ont);
    let activity = proposals::activity(&st.dir, 500);
    let shown = |f: &crate::flags::Flag| crate::flags::shown(f, ont, &answered, &activity, &viewer);
    if *method == Method::Get && path == "/api/flags" {
        let all = crate::flags::all(&st.dir);
        let open: Vec<Json> = crate::flags::needs_rows(&st.dir, ont, &viewer).iter().filter_map(|r| all.iter().find(|f| Some(f.id.as_str()) == r["id"].as_str())).filter_map(shown).collect();
        let since = (chrono::Utc::now() - chrono::Duration::days(FLAG_RECENT_DAYS)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        let recent: Vec<Json> = all.iter().filter_map(shown).filter(|j| j["state"] != "open" && j["mine"] == true && j["closed_at"].as_str().is_none_or(|t| t >= since.as_str())).take(20).collect();
        let mut j = json!({ "open": open, "recent": recent, "may_flag": !builtin, "may_close": editable && req.accepts_here(), "most_open": crate::flags::MOST_OPEN, "note_max": crate::flags::NOTE_MAX });
        if let Some(id) = params.get("id") {
            j["flag"] = all.iter().find(|f| &f.id == id).and_then(shown).unwrap_or(Json::Null);
        }
        // a link's names, read against main: one that isn't there is left out without a word
        if let Some(names) = params.get("names") {
            j["names"] = json!(crate::flags::read_link(names).into_iter().filter_map(|(k, n)| {
                let name = crate::flags::resolve(ont, k, &n)?;
                Some(json!({ "kind": k.word(), "name": name, "owner": crate::flags::owner(ont, k, &name) }))
            }).collect::<Vec<_>>());
        }
        return json_response_private(200, &j);
    }
    if *method != Method::Post {
        return json_response(405, &json!({ "error": "method not allowed" }));
    }
    if !write_allowed(req) {
        return json_response_private(403, &json!({ "error": WRITE_REFUSED }));
    }
    if !json_body {
        return json_response_private(415, &json!({ "error": "send the body as application/json" }));
    }
    if builtin {
        return json_response_private(403, &json!({ "error": SHIPPED_READ_ONLY }));
    }
    // who: the person the page signed in, else the name typed in this browser; never a name the flag's sheet types
    let Some(name) = me.clone() else {
        return json_response_private(400, &json!({ "error": "Type your name first: a flag says who sent it.", "name_needed": true }));
    };
    let by = crate::trust::by_words(Some(&name), "page");
    if crate::trust::who_said(&by) == "a person" {
        return json_response_private(400, &json!({ "error": "Type your name first: a flag says who sent it.", "name_needed": true }));
    }
    if path == "/api/flags" {
        let about: Vec<(crate::ontology::Listed, String)> = match body.get("about") {
            Some(Json::Array(a)) => crate::flags::read_link(&a.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join(",")),
            Some(Json::String(s)) => crate::flags::read_link(s),
            _ => Vec::new(),
        };
        return match crate::flags::file(&st.dir, ont, &name, req.me.id(), str_field(body, "note"), &about) {
            Ok(f) => {
                crate::flags::told_filed(&st.dir, ont, &by, &f);
                json_response_private(200, &json!({ "ok": true, "joined": f.joined, "flag": shown(&f.flag) }))
            }
            Err(e) => json_response_private(if e == crate::flags::TOO_MANY { 429 } else { 400 }, &json!({ "error": cap_first(&e) })),
        };
    }
    // closing: whoever may edit
    if !editable {
        return json_response_private(403, &json!({ "error": "edit mode is off; start the server with --allow-edit to close a flag", "editable": false }));
    }
    let id = str_field(body, "id");
    let state = str_field(body, "state");
    let done = if state == "right" {
        // "It's right as it is": the why went in as a decision on the definition, an edit as any other. The flag says
        // so, and closes once the decision is on main
        crate::flags::answer(&st.dir, id, crate::flags::Answer { by: by.clone(), at: proposals::now(), save: String::new(), says: str_field(body, "why").chars().take(300).collect() })
    } else {
        crate::flags::close(&st.dir, ont, id, &by, state, str_field(body, "why")).inspect(|f| crate::flags::told_closed(&st.dir, &by, f))
    };
    for f in crate::flags::settle(&st.dir, ont) {
        crate::flags::told_closed(&st.dir, f.closed_by.as_deref().unwrap_or("Lorefile"), &f);
    }
    match done.map(|_| crate::flags::get(&st.dir, id)) {
        Ok(Some(f)) => json_response_private(200, &json!({ "ok": true, "flag": shown(&f) })),
        Ok(None) => json_response_private(404, &json!({ "error": format!("there is no flag {}", id) })),
        Err(e) => json_response_private(409, &json!({ "error": cap_first(&e) })),
    }
}

/// What the page's `/api/tool` says to a tool list (0.4.37): an AI sends it.
const TOOLS_FROM_AI: &str = "An AI sends another MCP's tool list over MCP (learn_tools), with its own key; the page doesn't.";

/// The most steps the page is sent at once: the first three, and the rest behind "Show more".
const PAGE_STEPS: usize = 12;

/// Whose word it is on the page (`voice_of`): the same id their own AI has, so what they told it is theirs here too.
fn page_voice(req: &Asked, ctx: &Ctx, space: &str) -> crate::advice::Voice {
    let reach = req.reach(ctx);
    let owner = matches!(req.me, Me::Owner | Me::Nobody) || reach.owns_every_space();
    let named = req.me.person().map(|p| p.name.clone()).or_else(|| header_name(req));
    let (id, name) = match &named {
        Some(n) => (draft_key(req, &crate::trust::by_words(Some(n), "page")), crate::trust::who_said(n)),
        None if owner => (crate::advice::OWNER.to_string(), "the owner".to_string()),
        None => (String::new(), "a person".to_string()),
    };
    voice_of(&reach, owner, true, id, name, space)
}

/// `GET /api/next-steps` (0.4.38, specs/2026-12-29-spaces-pr-view-and-advice.md, item 8): the setup questions, answered and
/// not, the ranked steps an AI's save gets (`advice::steps`), each with what one press does, and what was set aside.
/// Somebody who may only read is asked nothing; a space this person can't open is never named.
fn next_steps(req: &Asked, reg: &Mutex<Registry>, ctx: &Ctx, st: &Loaded, space: &Space, editable: bool) -> Resp {
    let may = editable && !space.builtin && req.here.is_none_or(|r| r >= Role::Suggester);
    let reach = req.reach(ctx);
    let around = if may { crate::advice::around(reg, &space.id, &|id| reach.open_as(id).is_some(), page_voice(req, ctx, &space.id)) } else { None };
    let Some(mut a) = around else {
        return json_response_private(200, &json!({ "may_answer": false, "new": false, "questions": [], "answered": [], "steps": [], "more": 0, "set_aside": [] }));
    };
    a.may_make = reach.may_make_space() && !ctx.require_review;
    let person = header_name(req).map(|n| crate::trust::by_words(Some(&n), "page")).unwrap_or_default();
    a.draft = (!person.is_empty()).then(|| (reg.lock().unwrap_or_else(|e| e.into_inner()).root.clone(), draft_key(req, &person)));
    let steps = crate::advice::steps(&st.ont, &st.report.diags, &a, &Default::default());
    json_response_private(200, &json!({
        "may_answer": true,
        "new": crate::advice::asks(&st.ont, &a),
        "questions": crate::advice::unanswered_in(&a),
        "answered": crate::advice::answered(&a),
        "steps": steps.iter().take(PAGE_STEPS).map(crate::advice::Step::page).collect::<Vec<_>>(),
        "more": steps.len().saturating_sub(PAGE_STEPS),
        "set_aside": crate::advice::set_aside(&st.ont, &a),
    }))
}

/// `POST /api/next-steps/answers` (`{answers: {purpose: "…", …}}`) and `POST /api/next-steps/not-now` (`{id, back?}`), by
/// somebody who may at least suggest here. They touch `.lorefile/workspace-advice.json` alone.
#[allow(clippy::too_many_arguments)] // one call per kind of request, as `flags_api`
fn keep_advice(req: &Asked, ctx: &Ctx, space: &str, method: &Method, path: &str, body: &Json, json_body: bool, editable: bool, builtin: bool) -> Resp {
    if *method != Method::Post {
        return json_response(405, &json!({ "error": "method not allowed" }));
    }
    if !write_allowed(req) {
        return json_response_private(403, &json!({ "error": WRITE_REFUSED }));
    }
    if !json_body {
        return json_response_private(415, &json!({ "error": "send the body as application/json" }));
    }
    if builtin || !editable {
        return json_response_private(403, &json!({ "error": if builtin { SHIPPED_READ_ONLY } else { "edit mode is off; start the server with --allow-edit" }, "editable": false }));
    }
    let me = page_voice(req, ctx, space);
    let kept = if path.ends_with("/answers") {
        crate::advice::read_answers(body.get("answers").unwrap_or(&Json::Null)).and_then(|a| crate::advice::answer(&ctx.root, space, &a, &me))
    } else {
        crate::advice::not_now(&ctx.root, space, str_field(body, "id"), body.get("back").and_then(Json::as_bool) == Some(true), &me)
    };
    match kept {
        Ok(s) => {
            ctx.changes.other();
            let a = crate::advice::Around { id: space.to_string(), said: s, me, ..Default::default() };
            json_response_private(200, &json!({ "ok": true, "questions": crate::advice::unanswered(&a.said), "answered": crate::advice::answered(&a) }))
        }
        Err(e) => json_response_private(400, &json!({ "error": cap_first(&e) })),
    }
}

/// Another MCP's tools, as AIs saw them (0.4.37, specs/2026-12-24-mcp-sources.md, Parts 4 and 5): `GET /api/mcp-tools`
/// (Needs you's two groups, Another MCP changed and the changing tools no action names, and whose list each MCP
/// source's newest is) and `POST /api/mcp-tools/no-rule` (`{connection, tool, on}`: a person says a changing tool needs
/// no rule, or takes that back). Marking is a person's, on the page, as closing a flag is: whoever may edit, never a
/// bearer token, so no AI marks it. It touches `.lorefile/tools.json` alone.
#[allow(clippy::too_many_arguments)] // one call per kind of request, as `flags_api`
fn mcp_tools_api(req: &Asked, st: &crate::spaces::Loaded, method: &Method, path: &str, body: &Json, json_body: bool, editable: bool, builtin: bool) -> Resp {
    let ont = &st.ont;
    let may = editable && req.accepts_here() && !builtin;
    if *method == Method::Get && path == "/api/mcp-tools" {
        let mut j = crate::mcp_tools::page(ont);
        j["may_mark"] = json!(may);
        return json_response_private(200, &j);
    }
    if *method != Method::Post || path != "/api/mcp-tools/no-rule" {
        return json_response(405, &json!({ "error": "method not allowed" }));
    }
    if !write_allowed(req) {
        return json_response_private(403, &json!({ "error": WRITE_REFUSED }));
    }
    if !json_body {
        return json_response_private(415, &json!({ "error": "send the body as application/json" }));
    }
    if builtin {
        return json_response_private(403, &json!({ "error": SHIPPED_READ_ONLY }));
    }
    if !may {
        return json_response_private(403, &json!({ "error": "only somebody who may edit this space marks a tool; with edit mode off, start the server with --allow-edit", "editable": false }));
    }
    // who: the person the page signed in, else the name typed in this browser
    let me = req.me.person().map(|p| p.name.clone()).or_else(|| header_name(req));
    let by = crate::trust::by_words(me.as_deref(), "page");
    if crate::trust::who_said(&by) == "a person" {
        return json_response_private(400, &json!({ "error": "Type your name first: a mark says who decided it.", "name_needed": true }));
    }
    let on = body.get("on").and_then(Json::as_bool).unwrap_or(true);
    let (connection, tool) = (str_field(body, "connection"), str_field(body, "tool"));
    match crate::mcp_tools::mark(&st.dir, ont, connection, tool, &crate::trust::who_said(&by), on) {
        Ok(j) => {
            // event: no event (a tool list is Lorefile's own note beside the history, nothing a host acts on)
            proposals::log(&st.dir, &by, &format!("{} `{}` on {}", if on { "marked no rule needed for" } else { "asked for a rule again for" }, tool.trim(), connection.trim()), "");
            json_response_private(200, &j)
        }
        Err(e) => json_response_private(409, &json!({ "error": cap_first(&e) })),
    }
}

/// What AIs read (0.4.23, specs/2026-12-16-usage-and-flags.md, Part 1): `GET /api/usage` (each definition's line,
/// Needs you's question, the switch), `POST /api/usage` (Settings' switch: `{counting: false}` deletes the counts) and
/// `POST /api/usage/keep` (`{kind, name}`: Needs you doesn't ask about it for 90 days). Both writes touch
/// `.lorefile/usage.json` alone and are whoever may edit's. `book` is `None` on a server that counts nothing.
#[allow(clippy::too_many_arguments)] // one call per kind of request, as `flags_api`
fn usage_api(req: &Asked, book: Option<&Arc<crate::usage::Book>>, st: &crate::spaces::Loaded, method: &Method, path: &str, body: &Json, json_body: bool, editable: bool, builtin: bool) -> Resp {
    let may = editable && req.accepts_here();
    let Some(book) = book.filter(|_| !builtin) else {
        if *method == Method::Get && path == "/api/usage" {
            return json_response_private(200, &json!({ "server": book.is_some(), "counting": false, "builtin": builtin, "keeps": crate::usage::KEEPS }));
        }
        let why = if builtin { SHIPPED_READ_ONLY } else { "this server counts nothing: it was started with --no-usage" };
        return json_response_private(409, &json!({ "error": why }));
    };
    // what a caller who may not see private definitions reads: only that is ever counted
    let seen = st.public().map(|p| &p.ont).unwrap_or(&st.ont);
    if *method == Method::Get && path == "/api/usage" {
        let mut j = crate::usage::page(book.counts(&st.dir).as_ref(), &st.ont, seen, crate::usage::today());
        j["may_change"] = json!(may);
        return json_response_private(200, &j);
    }
    if *method != Method::Post {
        return json_response(405, &json!({ "error": "method not allowed" }));
    }
    if !write_allowed(req) {
        return json_response_private(403, &json!({ "error": WRITE_REFUSED }));
    }
    if !json_body {
        return json_response_private(415, &json!({ "error": "send the body as application/json" }));
    }
    if !may {
        return json_response_private(403, &json!({ "error": "only somebody who may edit this space can change what is counted; with edit mode off, start the server with --allow-edit", "editable": false }));
    }
    if path == "/api/usage" {
        let Some(on) = body.get("counting").and_then(Json::as_bool) else {
            return json_response_private(400, &json!({ "error": "send {\"counting\": true} or {\"counting\": false}" }));
        };
        return match book.set_counting(&st.dir, on) {
            Ok(c) => {
                let who = req.me.person().map(|p| p.name.clone()).or_else(|| header_name(req));
                // event: no event (what AIs read is Lorefile's own note beside the history, nothing a host acts on)
                proposals::log(&st.dir, &crate::trust::by_words(who.as_deref(), "page"), if on { "turned on counting what AIs read" } else { "turned off counting what AIs read, and deleted the counts" }, "");
                json_response_private(200, &json!({ "ok": true, "counting": c.counting, "since": c.since }))
            }
            Err(e) => json_response_private(500, &json!({ "error": e })),
        };
    }
    // Keep: a definition a person can see, never a private one
    let kind = crate::ontology::Listed::parse(str_field(body, "kind")).filter(|k| crate::usage::KINDS.contains(k));
    let Some(name) = kind.and_then(|k| crate::flags::resolve(seen, k, str_field(body, "name"))) else {
        return json_response_private(404, &json!({ "error": format!("there is no {} {} to keep", str_field(body, "kind"), str_field(body, "name")) }));
    };
    let key = crate::usage::key(kind.unwrap_or(crate::ontology::Listed::Entity), &name);
    match book.keep(&st.dir, &key) {
        Ok(until) => json_response_private(200, &json!({ "ok": true, "kept": key, "until": until })),
        Err(e) => json_response_private(409, &json!({ "error": cap_first(&e) })),
    }
}

/// A sentence with its first letter in capitals.
fn cap_first(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

/// `--require-review` (#108): no definition reaches main without the Accept of a person other than the
/// one who wrote it. Every route that may write is refused unless it is listed here: it writes no
/// definition, it lands on a draft or in the queue, it is an Accept (`decide` looks at who), a grade,
/// or an Undo. A route added later is refused until somebody puts it here.
fn writes_past_review(req: &Asked, body: &Json) -> bool {
    let (method, path) = (&req.method, req.path.as_str());
    if !matches!(method, Method::Post | Method::Put | Method::Delete) {
        return false;
    }
    let open = match path {
        "/api/reload" | "/api/query" | "/api/check" | "/api/tool" | "/api/promote" | "/api/trust" => true,
        "/api/examples/add" => true,
        // a template picked on an empty space's home is a suggestion a person accepts (experimental)
        "/api/space_templates/suggest" => true,
        // who opens a space (access per space) changes no definition; a rename is an edit, on the person's branch
        "/api/access" | "/api/space/rename" => true,
        "/api/proposals/accept" | "/api/proposals/accept_group" | "/api/proposals/dismiss" | "/api/proposals/reopen" | "/api/proposals/sign" | "/api/proposals/take_back" => true,
        "/api/draft/ask" | "/api/draft/update" | "/api/draft/discard" | "/api/draft/take_out" | "/api/draft/bring_back" | "/api/draft/describe" => true,
        // a flag, and closing one, touch only `.lorefile/flags/`; "right as it is" is an edit, on the person's draft
        "/api/flags" | "/api/flags/close" => true,
        // what AIs read (0.4.23): the switch and Keep touch only `.lorefile/usage.json`
        "/api/usage" | "/api/usage/keep" => true,
        // another MCP's tools (0.4.37): "no rule needed" touches only `.lorefile/tools.json`
        "/api/mcp-tools/no-rule" => true,
        // what a space is for, and a step set aside (0.4.38): beside the space, no definition changes
        "/api/next-steps/answers" | "/api/next-steps/not-now" => true,
        "/api/git/undo" | "/api/git/init" | "/api/git/commit" | "/api/git/remote" | "/api/git/push" => true,
        "/api/git/sync" => body.get("status").and_then(|v| v.as_bool()).unwrap_or(false),
        // named releases: a name changes no definition; going back is a save on the person's branch
        "/api/releases/mark" | "/api/releases/remove" | "/api/releases/go_back" => true,
        // an edit on the page goes to the person's draft; `answer` refuses one that has none to go to
        _ => is_edit(method, path) && from_page(req) && !moves_to_private(path, body),
    };
    !open
}

/// What such a write is told.
const REVIEW_FIRST: &str = "This server requires a review, so nothing goes straight to main: make the change on your branch, press Ask for review, and another person accepts it.";
/// A new space under a required review: its name alone is words nobody else read, and agents read them.
const REVIEW_NEW_SPACE: &str = "This server requires a review, and AI apps read a new space at once, so none is made on the page: make it on the server's computer, in the folder of spaces (lorefile init <name>).";
/// An edit under a required review in a space that keeps no drafts.
const REVIEW_NO_DRAFT: &str = "This server requires a review, and this space has no history of its own, so there is no draft for another person to read. Start history (Settings › History), then make the change again.";
/// A file under `private/` never enters history, so no draft can carry it.
const REVIEW_PRIVATE: &str = "This server requires a review, and a file under private/ never goes into a draft, so nobody could read the change first. It can only be made in the folder itself, on the server's computer.";

fn review_first(why: &str) -> Resp {
    json_response_private(403, &json!({ "error": why, "review_required": true }))
}

/// Why this browser may not accept this draft (#108): nobody accepts their own. `by`: the name typed.
fn own_draft(req: &Asked, ctx: &Ctx, s: &crate::asks::Shown, by: &str) -> Option<String> {
    let author = &s.proposal.name;
    let own = "This is your own draft: another person accepts it.";
    if let Some(p) = req.me.person() {
        // by the branch, which only its author writes to, never by what a file says of it alone
        return (draft_key(req, &p.name) == s.ask.draft || team::same_person(&p.name, author)).then(|| own.to_string());
    }
    // asked by somebody the app that runs Lorefile inside it signed in (#113): anybody else accepts it
    if s.ask.person.as_deref().is_some_and(|id| id.starts_with(HOST_ID)) {
        return None;
    }
    // asked by that person themselves, not by the owner under a name somebody was given later
    if ctx.person_named(author).is_some_and(|p| s.ask.person.as_ref() == Some(&p.id)) {
        return None;
    }
    if s.ask.person.is_some() {
        // they left the team, and their name is free to type again: only what they asked about
        return (s.draft.tip != s.ask.tip).then(|| format!("{} left the team, and the draft changed since they asked. Publish what you want of it on a draft of your own.", author));
    }
    if ctx.one_owner() {
        return Some(format!("{}'s draft was made with the login token, and everybody who signs in with it counts as one person here, the owner. One of the people on the team accepts it (Settings › Team).", author));
    }
    let typed = crate::trust::who_said(by);
    if typed == "a person" {
        return Some("Type your name first: a draft is accepted by another person, by name.".into());
    }
    team::same_person(&typed, author).then(|| own.to_string())
}

/// Why this browser may not accept a suggestion while a review is required (#108): what somebody's AI
/// app suggested counts as theirs. The agent token, and what was made or allowed with the login
/// token, is the owner's. An agent's report of a check is a grade, not a definition.
fn own_suggestion(req: &Asked, ctx: &Ctx, p: &proposals::Proposal) -> Option<String> {
    if !ctx.require_review || p.check.is_some() {
        return None;
    }
    let behind = match review::behind(&p.via) {
        review::Behind::Unread => return Some("This server requires a review, and Lorefile can't read whose AI app suggested this, so nobody accepts it. Set it aside and ask for it again.".into()),
        // an app's own sign-in (`identify`) named somebody of the team: theirs, as an AI app's token is. To
        // somebody the app signed in on the page (#113), whatever it named is somebody's by that name
        review::Behind::Verified(n) => ctx.person_named(&n).map(|p| p.name).or_else(|| req.me.host().map(|_| n)),
        review::Behind::Person(n) => Some(n),
        review::Behind::Nobody => None,
    };
    match req.me.person() {
        Some(me) => behind.filter(|n| team::same_person(n, &me.name)).map(|_| "This server requires a review, and what your AI app suggests counts as yours: another person accepts it.".to_string()),
        None => {
            // a person's AI app says whose it is; a person's own (a promote) only its name
            let theirs = behind.is_some_and(|n| review::big::is_agent(&p.via) || ctx.person_named(&n).is_some());
            (!theirs).then(|| "This server requires a review, and what came in with the login token or the agent token counts as the owner's: one of the people on the team accepts it (Settings › Team).".to_string())
        }
    }
}

/// `POST /api/space_templates/suggest {templates}` (experimental): the templates as one `add_template`
/// change from the person on the page, queued for a person to accept whatever the edit mode (the
/// MCP op's own path, with nothing written straight away). What the space has is kept.
fn suggest_templates(req: &Asked, st: &mut State<'_>, edit: EditConfig, body: &Json) -> Resp {
    if let Some(sentence) = st.ont.older_refusal() {
        return json_response_private(409, &json!({ "error": sentence, "code": "W157" }));
    }
    let by = req.me.person().map(|p| format!("{} via page", p.name)).unwrap_or_else(|| page_by(body));
    let args = json!({ "op": "add_template", "templates": body.get("templates").cloned().unwrap_or(json!([])), "reason": "Picked on the page: start this space from a template." });
    let edit = EditConfig { allow: false, commit: false, reviewed: true, ..edit };
    let reply = McpServer::with_data(&st.ont, st.data()).with_edit(edit).with_via(&by).with_private(st).call_tool("propose_patch", &args);
    let failed = reply["isError"].as_bool() == Some(true);
    let text = reply["content"][0]["text"].as_str().unwrap_or("");
    match serde_json::from_str::<Json>(text) {
        Ok(j) if !failed => json_response_private(200, &j),
        _ => json_response_private(400, &json!({ "error": text })),
    }
}

/// The write endpoints. Takes the write lock, applies the change, reloads.
#[allow(clippy::too_many_arguments)] // one call site per transport; a struct would only rename the arguments
fn mutate(req: &Asked, ctx: &Ctx, st: &mut State<'_>, space_id: &str, builtin: bool, edit: EditConfig, spaces_root: &Path, method: &Method, path: &str, params: &HashMap<String, String>, body: &Json, as_tool: bool) -> Resp {
    if builtin {
        return json_response_private(403, &json!({ "error": SHIPPED_READ_ONLY, "editable": false, "builtin": true }));
    }
    if path == "/api/edit" && !moves_to_private(path, body) {
        let now = edit::safe_rel_path(str_field(body, "file")).ok().and_then(|f| std::fs::read_to_string(st.dir.join(f)).ok());
        if let Some(no) = saved_since(body, now.as_deref().map(text_seen)) {
            return no;
        }
    }
    // an agent's proposal is validated and queued even when edit mode is off: the same code as MCP
    if as_tool {
        let args = body.get("arguments").cloned().unwrap_or(json!({}));
        let (reply, reload, saved) = {
            // whose page it was sent from (#108), and nothing straight to main while a review is required
            let via = req.me.person().map(|p| format!("agent via API (for {})", p.name)).unwrap_or_else(|| "agent via API".to_string());
            let edit = if ctx.require_review { EditConfig { allow: false, commit: false, reviewed: true, ..edit } } else { edit };
            // what a save may contradict reads this space and its bases only here, named by its id (0.4.35 review, N6)
            let srv = McpServer::with_data(&st.ont, st.data()).with_edit(edit).with_via(&via).with_private(st).with_max_bundle(ctx.uploads.bundle()).with_around(Some(crate::clash::Around::alone(space_id, &st.dir)));
            let r = srv.call_tool(str_field(body, "name"), &args);
            (r, srv.reload_needed.get(), srv.saved.take())
        };
        if reload {
            st.take_saved(saved);
        }
        return json_response_private(200, &reply);
    }
    // a person's decision on a proposal: Accept, Not now, Look again, Take it back
    if matches!(path, "/api/proposals/accept" | "/api/proposals/accept_group" | "/api/proposals/dismiss" | "/api/proposals/reopen" | "/api/proposals/take_back" | "/api/proposals/sign") {
        return decide(req, ctx, st, edit, spaces_root, path, body);
    }
    if !edit.allow {
        return json_response_private(403, &json!({ "error": "edit mode is off; start the server with --allow-edit", "editable": false }));
    }
    let mut extra = json!({});
    let by = page_by(body);
    if path == "/api/migrate" {
        return migrate_space(st, spaces_root, body, &by);
    }
    let mut outcome: Outcome = if path == "/api/trust" {
        let kind_word = str_field(body, "kind");
        let kind = crate::trust::Kind::parse(kind_word);
        if !kind_word.trim().is_empty() && kind.is_none() {
            return json_response_private(400, &json!({ "error": format!("kind is metric, binding, word, guardrail, entity, link, action, function or source, not `{}`", kind_word) }));
        }
        let op = match str_field(body, "op") {
            "vouch_all" => Ok(edit::GradeOp::VouchAll),
            "accept_area" => Ok(edit::GradeOp::AcceptArea { area: str_field(body, "area").to_string() }),
            "accept" => edit::find_graded(&st.ont, kind, str_field(body, "name")).map(|(kind, name)| edit::GradeOp::Accept { kind, name }),
            "check" => edit::find_graded(&st.ont, kind, str_field(body, "name")).map(|(kind, name)| edit::GradeOp::Check { kind, name, against: str_field(body, "against").to_string(), note: str_field(body, "note").to_string() }),
            "sign" => edit::find_graded(&st.ont, kind, str_field(body, "name")).map(|(kind, name)| edit::GradeOp::Sign { items: vec![(kind, name)] }),
            "distinct" if crate::trust::who_said(&by) == "a person" => Err("type your name first: saying two things differ on purpose needs one".into()),
            "distinct" => Ok(edit::GradeOp::Distinct { a: str_field(body, "a").to_string(), b: str_field(body, "b").to_string(), why: str_field(body, "why").to_string() }),
            other => Err(format!("op is accept, check, sign, distinct, vouch_all or accept_area, not `{}`", other)),
        };
        match op {
            Ok(op) => {
                let out = edit::grade(&st.dir, edit, &st.report, &op, &by);
                if out.written {
                    let what = match &op {
                        edit::GradeOp::Accept { kind, name } => format!("accepted {}", kind.name_words(name)),
                        edit::GradeOp::Check { kind, name, against, .. } => format!("checked {} against {}", kind.name_words(name), against),
                        edit::GradeOp::VouchAll => format!("vouched for {} definitions", out.name),
                        edit::GradeOp::AcceptArea { .. } => {
                            let said = out.area.as_ref().map(|a| format!("Accepted {} in {}", a["take_words"].as_str().unwrap_or("definitions"), out.name)).unwrap_or_else(|| format!("Accepted {}", out.name));
                            extra["summary"] = json!(said);
                            said.replacen("Accepted", "accepted", 1)
                        }
                        edit::GradeOp::Sign { .. } => format!("{} put their name on {}", edit::sentence(&crate::trust::who_said(&by)), out.stamped.join(" and ")),
                        edit::GradeOp::Distinct { a, b, why } => format!("{} said {} and {} are different on purpose{}", edit::sentence(&crate::trust::who_said(&by)), crate::trust::side_words(a), crate::trust::side_words(b), if why.trim().is_empty() { String::new() } else { format!(": \"{}\"", why.trim()) }),
                    };
                    if matches!(op, edit::GradeOp::Sign { .. } | edit::GradeOp::Distinct { .. }) {
                        extra["summary"] = json!(what);
                    }
                    // event: space_changed, from the save (edit::grade)
                    proposals::log(&st.dir, &by, &what, crate::trust::FILE);
                }
                out
            }
            Err(e) => Outcome { file: crate::trust::FILE.into(), refused: Some(e), ..Default::default() },
        }
    } else if *method == Method::Delete {
        let file = params.get("file").cloned().unwrap_or_else(|| str_field(body, "file").to_string());
        // the entities it defined also leave every area's list, in the same save
        let files = patch::delete_files(&st.ont, &file);
        if files.len() > 1 {
            let summary = format!("Deleted {} (and took it off its area's list)", file);
            edit::apply_files(&st.dir, edit, &st.report, &files, &Note { via: &by, summary: &summary, loaded: Some(&st.ont), ..Default::default() }, None)
        } else {
            edit::apply(&st.dir, edit, &st.report, &file, Change::Delete, &Note { loaded: Some(&st.ont), ..Note::via(&by) }, None)
        }
    } else if path == "/api/create" {
        let (kind, name, content) = (str_field(body, "kind"), str_field(body, "name"), str_field(body, "content"));
        let file = body.get("file").and_then(|f| f.as_str()).filter(|f| !f.trim().is_empty());
        match edit::plan_create(&st.dir, kind, name, content, file) {
            Ok((rel, text)) => edit::apply(&st.dir, edit, &st.report, &rel, Change::Write(text), &Note { loaded: Some(&st.ont), ..Note::via(&by) }, Some((kind, name))),
            Err(e) => Outcome { file: file.unwrap_or("").to_string(), refused: Some(e), ..Default::default() },
        }
    } else if path == "/api/seen" {
        // the page's "Seen" button: a person has read every announced check change up to this
        // version (F4), written as `checked_with:` straight to main, like a grade
        let running = env!("CARGO_PKG_VERSION");
        let rel = crate::loader::manifest_rel(&st.dir, &Default::default());
        let text = std::fs::read_to_string(st.dir.join(rel)).unwrap_or_default();
        let summary = format!("{} saw every announced check change up to Lorefile {}", edit::sentence(&crate::trust::who_said(&by)), running);
        extra["summary"] = json!(summary);
        extra["checked_with"] = json!(running);
        edit::apply_many(&st.dir, edit, &st.report, &[(rel.to_string(), crate::changes::seen_text(&text, running))], &Note { via: &by, summary: &summary, loaded: Some(&st.ont), ..Default::default() }, Some(("space", "checked_with")))
    } else if path == "/api/remove_copy" {
        // "Remove my copy" (W168, #75): this space's copy taken out, through the save gate
        match crate::promote::remove_copy_files(&st.ont, str_field(body, "kind"), str_field(body, "name")) {
            Ok((files, summary)) => {
                extra["summary"] = json!(summary);
                edit::apply_files(&st.dir, edit, &st.report, &files, &Note { via: &by, summary: &summary, loaded: Some(&st.ont), ..Default::default() }, None)
            }
            Err(e) => Outcome { refused: Some(e), ..Default::default() },
        }
    } else if path == "/api/people" {
        let who = edit::sentence(&crate::trust::who_said(&by));
        match str_field(body, "op") {
            "rename" => match crate::people::rename_plan(&st.ont, str_field(body, "from"), str_field(body, "to")) {
                Ok(plan) => {
                    let summary = format!("{} {} {} {} {}: {}", who, if plan.merge { "merged" } else { "renamed" }, plan.from, if plan.merge { "into" } else { "to" }, plan.to, plan.counts_words());
                    extra["summary"] = json!(summary);
                    extra["merge"] = json!(plan.merge);
                    extra["lossy"] = json!(plan.lossy);
                    edit::apply_many(&st.dir, edit, &st.report, &plan.files, &Note { via: &by, summary: &summary, rename: true, loaded: Some(&st.ont), ..Default::default() }, Some(("person", &plan.to)))
                }
                Err(e) => Outcome { file: crate::people::FILE.into(), refused: Some(e), ..Default::default() },
            },
            op => match crate::people::edit_file(&st.ont, op, str_field(body, "name"), str_field(body, "other")) {
                Ok((f, what)) => {
                    let summary = format!("{} {}", who, what);
                    extra["summary"] = json!(summary);
                    let empty = f.people.is_empty() && f.not_same.is_empty();
                    let exists = st.dir.join(crate::people::FILE).is_file();
                    // written in the style of the people.yaml it replaces (#63)
                    let was = std::fs::read_to_string(st.dir.join(crate::people::FILE)).unwrap_or_default();
                    let text = if empty { None } else { Some(crate::people::render_over(&was, &f)) };
                    if empty && !exists {
                        Outcome { file: crate::people::FILE.into(), ok: true, ..Default::default() }
                    } else {
                        edit::apply_files(&st.dir, edit, &st.report, &[(crate::people::FILE.to_string(), text)], &Note { via: &by, summary: &summary, people: true, loaded: Some(&st.ont), ..Default::default() }, Some(("person", str_field(body, "name"))))
                    }
                }
                Err(e) => Outcome { file: crate::people::FILE.into(), refused: Some(e), ..Default::default() },
            },
        }
    } else if path == "/api/patch" && (body.get("ops").is_some() || patch::multi_file(body)) {
        // several ops, or one op that writes several files: one change
        let ops: Vec<Json> = body.get("ops").and_then(|o| o.as_array()).cloned().unwrap_or_else(|| vec![body.clone()]);
        match patch::plan_many(&st.ont, &ops) {
            Ok(plan) => {
                let summary = if str_field(body, "op") == "make_parent" {
                    format!("made {} the parent of {}", str_field(body, "name"), body.get("children").and_then(|c| c.as_array()).map(|a| a.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join(", ")).unwrap_or_default())
                } else {
                    plan.sentences().join("; ")
                };
                extra["summary"] = json!(summary);
                extra["summaries"] = json!(plan.sentences());
                let label = if ops.len() == 1 { plan.kinds.first().cloned() } else { None };
                let label = label.as_ref().map(|(k, n)| (k.as_str(), n.as_str()));
                let label = if str_field(body, "op") == "make_parent" { Some(("type", str_field(body, "name"))) } else { label };
                if plan.files.len() == 1 {
                    let (f, t) = plan.files[0].clone();
                    edit::apply(&st.dir, edit, &st.report, &f, Change::Write(t), &Note { via: &by, summary: &summary, loaded: Some(&st.ont), ..Default::default() }, label)
                } else {
                    edit::apply_files(&st.dir, edit, &st.report, &plan.files.iter().map(|(f, t)| (f.clone(), if t.is_empty() { None } else { Some(t.clone()) })).collect::<Vec<_>>(), &Note { via: &by, summary: &summary, loaded: Some(&st.ont), ..Default::default() }, label)
                }
            }
            Err(e) => Outcome { file: String::new(), refused: Some(e), ..Default::default() },
        }
    } else if path == "/api/patch" {
        match patch::plan(&st.ont, body) {
            Ok(p) => {
                extra["summary"] = json!(p.summary);
                edit::apply(&st.dir, edit, &st.report, &p.file, Change::Write(p.text), &Note { via: &by, summary: &p.summary, loaded: Some(&st.ont), ..Default::default() }, Some((&p.kind, &p.name)))
            }
            Err(e) => Outcome { file: str_field(body, "type").to_string(), refused: Some(e), ..Default::default() },
        }
    } else if moves_to_private(path, body) {
        let file = str_field(body, "file");
        match edit::plan_to_private(&st.dir, file) {
            Ok(files) => {
                // the commit and the activity line name no private file: more than the owner read them
                let summary = "Moved 1 file to private/".to_string();
                extra["summary"] = json!(summary);
                edit::apply_files(&st.dir, edit, &st.report, &files, &Note { via: &by, summary: &summary, loaded: Some(&st.ont), ..Default::default() }, None)
            }
            Err(e) => Outcome { file: file.to_string(), refused: Some(e), ..Default::default() },
        }
    } else {
        edit::apply(&st.dir, edit, &st.report, str_field(body, "file"), Change::Write(str_field(body, "content").to_string()), &Note { via: &by, reason: str_field(body, "reason"), loaded: Some(&st.ont), ..Default::default() }, None)
    };
    if outcome.written {
        if path == "/api/patch" || path == "/api/people" || moves_to_private(path, body) {
            // event: space_changed, from the save (edit::apply, apply_files)
            proposals::log(&st.dir, &by, extra["summary"].as_str().unwrap_or("edited"), &outcome.file);
        } else if path == "/api/edit" || path == "/api/create" {
            // event: space_changed, from the save (edit::apply)
            proposals::log(&st.dir, &by, &format!("edited {}", outcome.file), &outcome.file);
        } else if *method == Method::Delete {
            // event: space_changed, from the save (edit::apply, apply_files)
            proposals::log(&st.dir, &by, &format!("deleted {}", outcome.file), &outcome.file);
        }
        st.take_saved(outcome.state.take());
    }
    let mut j = outcome.to_json();
    if let Some(o) = extra.as_object() {
        for (k, v) in o {
            j[k] = v.clone();
        }
    }
    if outcome.written {
        j["git"] = edit::git_status(&st.dir).unwrap_or(Json::Null);
        j["stats"] = json!(st.ont.stats());
        j["trust"] = trust_json(&st.ont);
        // the words history and trust.yaml got: a name the page sent may not have been usable
        j["by"] = json!(by);
    }
    json_response_private(outcome.status(), &j)
}

// ---------------------------------------------------------------------------
// Drafts: a person's edits from the page, on their own branch until Publish
// ---------------------------------------------------------------------------

/// What the server keeps about drafts, per space: the space's repository and its draft tips,
/// asked of git at most every few seconds (and again right after each of its own draft saves), and
/// each person's draft view, compiled once per draft tip and state of main. Only the page, sending
/// a person's name, ever gets a draft view; MCP and everyone else read main.
#[derive(Default)]
struct Drafts {
    spaces: HashMap<String, SpaceDrafts>,
}

struct SpaceDrafts {
    /// When git was last asked; `None`: ask it next time.
    at: Option<std::time::Instant>,
    repo: Option<crate::branch::Repo>,
    /// draft id (`vinay`) → its tip
    tips: HashMap<String, String>,
    // each person's view is kept with their AI's, within one memory budget (`mine::keep_page_view`, 0.4.24)
}

/// How long a look at a space's draft tips stands before git is asked again.
const DRAFTS_FRESH: std::time::Duration = std::time::Duration::from_secs(5);

/// The space's repository and its draft tips (none where its history is not its own).
fn space_drafts(ctx: &Ctx, space_id: &str, dir: &Path, spaces_root: &Path) -> (Option<crate::branch::Repo>, HashMap<String, String>) {
    {
        let d = ctx.drafts.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(sd) = d.spaces.get(space_id).filter(|sd| sd.at.map(|a| a.elapsed() < DRAFTS_FRESH).unwrap_or(false)) {
            return (sd.repo.clone(), sd.tips.clone());
        }
    }
    // git is asked with no lock held
    let repo = crate::branch::Repo::of(dir, spaces_root).ok().flatten();
    let tips: HashMap<String, String> = repo.as_ref().and_then(|r| r.list().ok()).unwrap_or_default().into_iter().filter(|b| b.kind == crate::branch::Kind::Draft).map(|b| (b.id, b.tip)).collect();
    let mut d = ctx.drafts.lock().unwrap_or_else(|e| e.into_inner());
    let sd = d.spaces.entry(space_id.to_string()).or_insert_with(|| SpaceDrafts { at: None, repo: None, tips: HashMap::new() });
    sd.at = Some(std::time::Instant::now());
    sd.repo = repo.clone();
    sd.tips = tips.clone();
    (repo, tips)
}

/// How many saves a person's branch here holds that aren't published, and whether the page reads their branch of a
/// space this one builds on (0.4.33, as `view_for` lays it over main): what the page's own `summary` says they read
/// (0.4.34). `None` when they have neither, and read main.
fn page_branch_saves(ctx: &Ctx, space_id: &str, dir: &Path, spaces_root: &Path, draft: &str) -> Option<(usize, bool)> {
    let bases = !crate::compose::branch_tips(dir, draft).is_empty();
    let (repo, tips) = space_drafts(ctx, space_id, dir, spaces_root);
    let here = repo.filter(|_| tips.contains_key(draft)).and_then(|repo| {
        let d = crate::branch::draft(&repo, draft).ok().flatten()?;
        crate::mine::saves(&repo, &d).ok().map(|s| crate::mine::unpublished(&s))
    });
    match (here, bases) {
        (Some(n), _) => Some((n, bases)),
        (None, true) => Some((0, true)),
        (None, false) => None,
    }
}

/// After a draft save, Publish, Discard, Update or Start history: look at git again next time.
fn forget_drafts(ctx: &Ctx, space_id: &str) {
    let mut d = ctx.drafts.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(sd) = d.spaces.get_mut(space_id) {
        sd.at = None;
    }
}

/// main's fingerprint with a draft's tip mixed in: a different draft is a different version.
fn draft_fp(fp: crate::spaces::Fingerprint, tip: &str) -> crate::spaces::Fingerprint {
    let h = tip.bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3));
    (fp.0, fp.1, fp.2 ^ ((h as u128) << 64 | h as u128))
}

/// Why a person's branch of this space can't be published alone (0.4.33): it reads their unpublished branch of a space it
/// builds on, and with that base as it is live it has errors their view doesn't. `None` when it can.
fn waits_on_bases(w: &Loaded, id: &str, d: &crate::branch::Draft) -> Option<String> {
    let bases = crate::compose::branch_bases(&w.dir, id);
    if bases.is_empty() {
        return None;
    }
    let errors = |r: &crate::validate::Report| r.diags.iter().filter(|x| x.level == crate::validate::Level::Error).count();
    let live = edit::check_many(&w.dir, &d.overrides()).ok().map(|(_, r)| errors(&r))?;
    let mine = crate::compose::on_branch(id, || edit::check_many(&w.dir, &d.overrides())).ok().map(|(_, r)| errors(&r))?;
    (live > mine).then(|| format!("This reads your unpublished changes in {}: publish {} first, then this one. (nothing was published)", bases.join(" and "), bases.join(" and ")))
}

/// Keep a person's draft view (after their save, so the next page load needs no compile).
fn keep_view(ctx: &Ctx, space_id: &str, id: &str, draft: &crate::branch::Draft, main: &Loaded, kept: crate::edit::Kept) -> Arc<Loaded> {
    let (ont, report) = *kept.0;
    // kept by the branch's tips in the bases it reads too (0.4.33)
    let tips = format!("{}{}", draft.tip, crate::compose::branch_tips(&main.dir, id));
    let view = Arc::new(main.overlay(ont, report, draft_fp(main.fp, &tips)));
    let mut d = ctx.drafts.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(sd) = d.spaces.get_mut(space_id) {
        sd.tips.insert(id.to_string(), draft.tip.clone());
    }
    drop(d);
    crate::mine::keep_page_view(&main.dir, &draft.branch, main.fp, &tips, view.clone());
    view
}

/// The space as this person sees it: their draft laid over main, or main when they have none.
fn view_for(ctx: &Ctx, space_id: &str, dir: &Path, spaces_root: &Path, main: Arc<Loaded>, draft: &str) -> Arc<Loaded> {
    let (repo, tips) = space_drafts(ctx, space_id, dir, spaces_root);
    let id = draft.to_string();
    // none here: main, with each base read as their branch has it when they have one there (0.4.33)
    let (Some(repo), Some(tip)) = (repo, tips.get(&id)) else { return crate::mine::bases_view(&main, &id).unwrap_or(main) };
    let branch = repo.refname(crate::branch::Kind::Draft, &id).map(|r| crate::branch::Repo::short(&r));
    // kept by the branch's tips in the bases it reads too, and read with them (0.4.33)
    let tips = format!("{}{}", tip, crate::compose::branch_tips(&main.dir, &id));
    if let Some(v) = branch.as_ref().ok().and_then(|b| crate::mine::kept_view(&main.dir, b, main.fp, &tips)) {
        return v;
    }
    let built = crate::branch::draft(&repo, &id).and_then(|d| d.ok_or_else(|| "the draft is gone".to_string())).and_then(|d| crate::compose::on_branch(&id, || edit::check_many(&main.dir, &d.overrides())).map(|x| (d, x)).map_err(|e| format!("{:#}", e)));
    match built {
        Ok((d, (ont, report))) => {
            let tips = format!("{}{}", d.tip, crate::compose::branch_tips(&main.dir, &id));
            let view = Arc::new(main.overlay(ont, report, draft_fp(main.fp, &tips)));
            crate::mine::keep_page_view(&main.dir, &d.branch, main.fp, &tips, view.clone());
            view
        }
        Err(e) => {
            crate::notice(&format!("warn  the draft {} in {} could not be laid over the space ({}); showing main", draft, space_id, e));
            main
        }
    }
}

/// A file as this person's draft has it: `None` when the draft leaves it alone (or there is none),
/// `Some(None)` when the draft takes it out. An error when git can't say: main's text in its place would
/// undo the draft with the next save.
fn drafted_text(ctx: &Ctx, space_id: &str, dir: &Path, spaces_root: &Path, draft: &str, file: &str) -> Result<Option<Option<String>>, String> {
    let (repo, tips) = space_drafts(ctx, space_id, dir, spaces_root);
    let id = draft.to_string();
    let Some(repo) = repo.filter(|_| tips.contains_key(&id)) else { return Ok(None) };
    Ok(crate::branch::draft(&repo, &id)?.and_then(|d| d.files.into_iter().find(|(f, _)| f == file).map(|(_, t)| t)))
}

/// Which text the editor opened: it comes with the text, and goes back with the save (`seen`).
const SEEN: &str = "X-Lorefile-Seen";

fn text_seen(text: &str) -> String {
    review::fingerprint(&[(String::new(), text.to_string())])
}

/// Main's text of a file the person's draft takes out: a save puts it back. Told from the same text opened
/// before the draft took it out, whose save would undo that unseen.
fn back_seen(main: &str) -> String {
    format!("back-{}", text_seen(main))
}

fn yaml_response(text: String) -> Resp {
    let seen = text_seen(&text);
    yaml_seen(text, &seen)
}

fn yaml_seen(text: String, seen: &str) -> Resp {
    text_response(200, "text/yaml; charset=utf-8", text).with_header(header(SEEN, seen)).with_header(header("Cache-Control", "no-store"))
}

/// A save of a whole file from an editor that was opened before the file was saved again (another tab,
/// somebody's Accept): it would undo that one, so it is refused. `now`: what opening it gives now.
fn saved_since(body: &Json, now: Option<String>) -> Option<Resp> {
    let seen = str_field(body, "seen");
    (!seen.is_empty() && now.as_deref() != Some(seen)).then(|| json_response_private(409, &json!({ "error": format!("{} was saved again since you opened it here, so this save would undo that one, and nothing was saved. Copy what you changed, open the file again and put it in there.", str_field(body, "file")), "changed": true })))
}

/// What a person's edit plans: the files it writes (`None` removes one), its sentence, and what it is about.
type Planned = (Vec<(String, Option<String>)>, String, Option<(String, String)>);

/// The Share card's "Move to private/" (#60): `POST /api/edit` with `{ "file": …, "to_private":
/// true }`, a whole file moved into `private/` (`edit::plan_to_private`). It is saved on the folder,
/// never on a person's draft: a draft is history, and a file under `private/` never enters it.
fn moves_to_private(path: &str, body: &Json) -> bool {
    path == "/api/edit" && body.get("to_private").and_then(|v| v.as_bool()).unwrap_or(false)
}

/// The edits a person makes from the page that land on their draft.
fn is_edit(method: &Method, path: &str) -> bool {
    (*method == Method::Post && matches!(path, "/api/edit" | "/api/create" | "/api/patch")) || (*method == Method::Delete && path == "/api/file")
}

/// A person's edit from the page while the space's history is its own: planned on the space as
/// they see it (their draft laid over main) and saved on their draft branch. main, the folder and
/// what agents read stay as they are.
#[allow(clippy::too_many_arguments)] // the request's parts and the person's branch; a struct would only rename them
fn draft_write(ctx: &Ctx, space_id: &str, main: &Loaded, view: &Loaded, repo: &crate::branch::Repo, draft: Option<&crate::branch::Draft>, cfg: EditConfig, method: &Method, path: &str, params: &HashMap<String, String>, body: &Json, by: &str, id: &str) -> Resp {
    let id = id.to_string();
    let pending = draft.map(|d| d.planned()).unwrap_or_default();
    let ws = patch::Workspace { ont: &view.ont, pending: &pending };
    let mut extra = json!({});
    let planned: Result<Planned, String> = if *method == Method::Delete {
        let file = params.get("file").cloned().unwrap_or_else(|| str_field(body, "file").to_string());
        let files = patch::delete_files_in(&ws, &file);
        let summary = if files.len() > 1 { format!("Deleted {} (and took it off its area's list)", file) } else { String::new() };
        Ok((files, summary, None))
    } else if path == "/api/create" {
        let (kind, name, content) = (str_field(body, "kind"), str_field(body, "name"), str_field(body, "content"));
        let file = body.get("file").and_then(|f| f.as_str()).filter(|f| !f.trim().is_empty());
        edit::plan_create_over(&view.dir, &pending, kind, name, content, file).map(|(rel, text)| (vec![(rel, Some(text))], String::new(), Some((kind.to_string(), name.to_string()))))
    } else if path == "/api/patch" && (body.get("ops").is_some() || patch::multi_file(body)) {
        let ops: Vec<Json> = body.get("ops").and_then(|o| o.as_array()).cloned().unwrap_or_else(|| vec![body.clone()]);
        let start: Vec<(String, String)> = pending.iter().map(|(f, t)| (f.clone(), t.clone())).collect();
        patch::plan_many_over(&view.ont, &start, &ops).map(|plan| {
            let summary = if str_field(body, "op") == "make_parent" {
                format!("made {} the parent of {}", str_field(body, "name"), body.get("children").and_then(|c| c.as_array()).map(|a| a.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join(", ")).unwrap_or_default())
            } else {
                plan.sentences().join("; ")
            };
            extra["summary"] = json!(summary);
            extra["summaries"] = json!(plan.sentences());
            let label = if str_field(body, "op") == "make_parent" { Some(("type".to_string(), str_field(body, "name").to_string())) } else if ops.len() == 1 { plan.kinds.first().cloned() } else { None };
            // only what this edit changes: the draft's other files ride along unchanged
            let files = plan.files.iter().filter(|(f, t)| pending.get(f) != Some(t)).map(|(f, t)| (f.clone(), if t.is_empty() { None } else { Some(t.clone()) })).collect();
            (files, summary, label)
        })
    } else if path == "/api/patch" {
        patch::plan_in(&ws, body).map(|p| {
            extra["summary"] = json!(p.summary);
            (vec![(p.file, Some(p.text))], p.summary, Some((p.kind, p.name)))
        })
    } else {
        let file = edit::safe_rel_path(str_field(body, "file")).unwrap_or_default();
        let on_main = || std::fs::read_to_string(view.dir.join(&file)).ok();
        let now = match draft.and_then(|d| d.files.iter().find(|(f, _)| *f == file)) {
            Some((_, Some(t))) => Some(text_seen(t)),
            Some((_, None)) => on_main().as_deref().map(back_seen),
            None => on_main().as_deref().map(text_seen),
        };
        if let Some(no) = saved_since(body, now) {
            return no;
        }
        Ok((vec![(str_field(body, "file").to_string(), Some(str_field(body, "content").to_string()))], String::new(), None))
    };
    let (files, summary, label) = match planned {
        Ok(x) => x,
        Err(e) => return json_response_private(400, &Outcome { refused: Some(e), ..Default::default() }.to_json()),
    };
    // a required review, or somebody the app lets suggest only (#113, `cfg.reviewed`): nothing goes past the draft
    if (ctx.require_review || cfg.reviewed) && files.iter().any(|(f, _)| edit::safe_rel_path(f).is_ok_and(|r| crate::private::under_private(&r))) {
        return review_first(if ctx.require_review { REVIEW_PRIVATE } else { HOST_PRIVATE });
    }
    // the page's own save has no title; its reason is cleaned as an AI's is, so a typed `Title:` line stays words (0.4.36)
    let reason = crate::mine::Said::new(None, str_field(body, "reason")).body();
    let note = Note { via: by, summary: &summary, reason: &reason, loaded: Some(&view.ont), ..Default::default() };
    let label = label.as_ref().map(|(k, n)| (k.as_str(), n.as_str()));
    let mut out = edit::apply_draft(&view.dir, cfg, repo, &id, draft, &view.report, &files, &note, label);
    let mut j = out.to_json();
    if let Some(o) = extra.as_object() {
        for (k, v) in o {
            j[k] = v.clone();
        }
    }
    if out.written {
        let what = if summary.is_empty() { format!("{} {}", if *method == Method::Delete { "deleted" } else { "edited" }, out.file) } else { summary.clone() };
        // a file under private/ is written to the folder, never to the draft (the 0.4.4 review's
        // item 6), and the activity log, which more than the owner read, names no private file
        if out.files.is_empty() && crate::private::under_private(&out.file) {
            // event: space_changed, from the save (edit::apply_draft writes private/ to the folder)
            proposals::log(&view.dir, by, &format!("{} a file under private/ (on this computer only)", if *method == Method::Delete { "deleted" } else { "edited" }), "");
        } else {
            // event: none (a draft is the person's own until Publish; agents read main)
            proposals::log(&view.dir, by, &format!("{} (in their draft, not published yet)", what), &out.file);
        }
        forget_drafts(ctx, space_id);
        match crate::branch::draft(repo, &id) {
            Ok(Some(d)) => {
                if let Some(kept) = out.state.take() {
                    let v = keep_view(ctx, space_id, &id, &d, main, kept);
                    j["stats"] = json!(v.ont.stats());
                    j["trust"] = trust_json(&v.ont);
                }
                j["draft"] = crate::branch::draft_json(repo, &d);
            }
            Ok(None) => {}
            Err(e) => j["git_error"] = json!(e),
        }
        j["by"] = json!(by);
    }
    json_response_private(out.status(), &j)
}

// ---------------------------------------------------------------------------
// Named releases (specs/2026-12-16-releases-and-email.md, Part A): a name on main, on the page only
// ---------------------------------------------------------------------------

/// The release the page reads ("Read it"), by its id: the page sends `X-Lorefile-Release` with every
/// request while it shows one.
fn reading_release(req: &Asked) -> Option<String> {
    header_value(req, "X-Lorefile-Release").map(|v| percent_decode(v.trim()).trim().to_string()).filter(|v| !v.is_empty())
}

/// The space as the release the page reads has it, and the release; an error in words when there is none.
fn release_read(main: &Loaded, space: &Space, spaces_root: &Path, asked: &str) -> Result<(Arc<Loaded>, crate::releases::Release, crate::branch::Repo), String> {
    let repo = if space.builtin { None } else { crate::branch::Repo::of(&space.dir, spaces_root)? };
    let Some(repo) = repo else { return Err(crate::releases::NO_HISTORY.to_string()) };
    let Some(r) = crate::releases::get(&repo, asked)? else { return Err(crate::releases::unknown(asked, &crate::releases::list(&repo)?)) };
    Ok((crate::releases::view(main, &repo, &r)?, r, repo))
}

/// `/api/releases`: the list (GET), what changed since one (GET `/api/releases/since?id=`), and Mark, Remove and
/// Go back (POST). Only a person on the page marks, removes or goes back: never a token, never an agent (the
/// gate in `write_allowed` refuses a bearer). Marking and removing need what publishing to main needs; going back
/// is one save on the person's own branch, which then goes through Publish or Ask for review like any other.
#[allow(clippy::too_many_arguments)] // the request's parts and the space; a struct would only rename them
fn releases_api(req: &Asked, ctx: &Ctx, slot: &Slot, space: &Space, space_id: &str, spaces_root: &Path, cfg: EditConfig, method: &Method, path: &str, params: &HashMap<String, String>, body: &Json, json_body: bool) -> Resp {
    let silent = |e: String| if edit::is_silent(&e) { edit::git_silent_save() } else { e };
    let repo = if space.builtin { Ok(None) } else { crate::branch::Repo::of(&space.dir, spaces_root) };
    let repo = match repo {
        Ok(r) => r,
        Err(e) => return json_response_private(409, &json!({ "error": silent(e) })),
    };
    // who may publish to main may mark: the owner, one of the people, the app's `direct`; never `read` or `propose`
    let may_mark = cfg.allow && !space.builtin && repo.is_some() && req.accepts_here();
    let main = match slot.read() {
        Ok((l, _)) => l,
        Err(e) => return json_response(500, &json!({ "error": format!("{} could not be loaded: {:#}", space_id, e) })),
    };
    if *method == Method::Get {
        let Some(repo) = repo else { return json_response(200, &json!({ "on": false, "why": crate::releases::NO_HISTORY, "releases": [] })) };
        if path == "/api/releases/since" {
            let asked = params.get("id").map(|s| s.as_str()).unwrap_or("");
            return match release_read(&main, space, spaces_root, asked) {
                Ok((v, r, _)) => {
                    let s = crate::releases::since(&main, &v, &r);
                    let mut j = (*s).clone();
                    j["release"] = r.json();
                    j["say"] = json!(edit::sentence(&crate::releases::since_words(&repo.main, &s)));
                    json_response(200, &j)
                }
                Err(e) => json_response(404, &json!({ "error": e })),
            };
        }
        if path != "/api/releases" {
            return json_response(404, &json!({ "error": "unknown releases address" }));
        }
        let all = match crate::releases::list(&repo) {
            Ok(a) => a,
            Err(e) => return json_response(409, &json!({ "error": silent(e) })),
        };
        let mut rows: Vec<Json> = all.iter().map(|r| {
            let mut j = r.json();
            j["shared"] = json!(crate::releases::shared(&repo, r));
            j
        }).collect();
        // how far main moved since the newest: worked out once per state of main
        if let (Some(r), Some(row)) = (all.first(), rows.first_mut()) {
            if let Ok(v) = crate::releases::view(&main, &repo, r) {
                let s = crate::releases::since(&main, &v, r);
                row["changes_since"] = s["changes_since"].clone();
                row["changed"] = s["changed"].clone();
            }
        }
        // what the Mark dialog shows first: main as it is now (errors can't be there; the person decides)
        let st = &main.report;
        let state = json!({ "entities": main.ont.types.len(), "errors": st.errors().len(), "warnings": st.warnings().len(), "open_questions": crate::decisions::to_settle(&main.ont).len() });
        return json_response(200, &json!({ "on": true, "main": repo.main, "releases": rows, "can_mark": may_mark, "main_now": state }));
    }
    if *method != Method::Post {
        return json_response(405, &json!({ "error": "method not allowed" }));
    }
    if !write_allowed(req) {
        return json_response_private(403, &json!({ "error": WRITE_REFUSED }));
    }
    if !json_body {
        return json_response_private(415, &json!({ "error": "send the body as application/json" }));
    }
    if space.builtin {
        return json_response_private(403, &json!({ "error": SHIPPED_READ_ONLY, "editable": false, "builtin": true }));
    }
    if !cfg.allow {
        return json_response_private(403, &json!({ "error": "edit mode is off; start the server with --allow-edit", "editable": false }));
    }
    let Some(repo) = repo else { return json_response_private(409, &json!({ "error": crate::releases::NO_HISTORY })) };
    let Some(by) = usable_name(body, req) else { return json_response_private(400, &json!({ "error": agent_name_refusal(body).unwrap_or_else(|| SAY_WHO.to_string()), "name_needed": true })) };
    if let Some(no) = agent_name_refusal(body) {
        return json_response_private(400, &json!({ "error": no, "name_needed": true }));
    }
    if matches!(path, "/api/releases/mark" | "/api/releases/remove") && !may_mark {
        return json_response_private(403, &json!({ "error": "Only someone who may publish to main marks or removes a release. You can still read one, see what changed since, and go back to one on your branch." }));
    }
    let w = match slot.write() {
        Ok(w) => w,
        Err(e) => return json_response_private(500, &json!({ "error": format!("{} could not be loaded: {:#}", space_id, e) })),
    };
    if let Some(gone) = signed_out_since(req, ctx) {
        return gone;
    }
    let main = w.shared();
    match path {
        "/api/releases/mark" => match crate::releases::mark(&repo, str_field(body, "name"), str_field(body, "note"), &by) {
            Ok(r) => {
                proposals::log(&w.dir, &by, &format!("marked the release '{}'", r.name), "");
                crate::events::emit(&w.dir, crate::events::release_marked(&r, &by, &main.ont));
                json_response_private(200, &json!({ "ok": true, "written": true, "release": r.json(), "summary": format!("Marked {} on {}: nothing in the space changed", r.called(), repo.main) }))
            }
            Err(e) => json_response_private(409, &json!({ "error": silent(e) })),
        },
        "/api/releases/remove" => {
            let r = match crate::releases::get(&repo, str_field(body, "id")) {
                Ok(Some(r)) => r,
                Ok(None) => return json_response_private(404, &json!({ "error": format!("There is no release {} here (removed already?)", str_field(body, "id")) })),
                Err(e) => return json_response_private(409, &json!({ "error": silent(e) })),
            };
            match crate::releases::remove(&repo, &r) {
                Ok(()) => {
                    proposals::log(&w.dir, &by, &format!("removed the release '{}'", r.name), "");
                    crate::events::emit(&w.dir, crate::events::release_removed(&r, &by, &main.ont));
                    json_response_private(200, &json!({ "ok": true, "written": true, "summary": format!("Removed the name \u{201c}{}\u{201d}: {} and History keep every change", r.name, repo.main) }))
                }
                Err(e) => json_response_private(409, &json!({ "error": silent(e) })),
            }
        }
        "/api/releases/go_back" => {
            let r = match crate::releases::get(&repo, str_field(body, "id")) {
                Ok(Some(r)) => r,
                Ok(None) => return json_response_private(404, &json!({ "error": format!("There is no release {} here", str_field(body, "id")) })),
                Err(e) => return json_response_private(409, &json!({ "error": silent(e) })),
            };
            drop(w);
            release_go_back(req, ctx, (space_id, spaces_root), &main, &repo, &r, cfg, &by)
        }
        _ => json_response_private(404, &json!({ "error": "unknown releases address" })),
    }
}

/// Go back to a release: one save on the person's branch that puts every definition file as the release has it
/// (grades, People and `private/` left alone). Nothing changes for anyone else until they publish it.
#[allow(clippy::too_many_arguments)] // the person, the space and the release
fn release_go_back(req: &Asked, ctx: &Ctx, (space_id, spaces_root): (&str, &Path), main: &Arc<Loaded>, repo: &crate::branch::Repo, r: &crate::releases::Release, cfg: EditConfig, by: &str) -> Resp {
    if !(cfg.commit && cfg.own) {
        return json_response_private(409, &json!({ "error": crate::releases::NO_HISTORY }));
    }
    let cfg = if req.suggests_only() { EditConfig { reviewed: true, ..cfg } } else { cfg };
    let id = draft_key(req, by);
    let d = match crate::branch::draft(repo, &id) {
        Ok(d) => d,
        Err(e) => return json_response_private(409, &json!({ "error": if edit::is_silent(&e) { edit::git_silent_save() } else { e } })),
    };
    let files = match crate::releases::go_back_files(repo, r, d.as_ref()) {
        Ok(f) => f,
        Err(e) => return json_response_private(409, &json!({ "error": if edit::is_silent(&e) { edit::git_silent_save() } else { e } })),
    };
    if files.is_empty() {
        return json_response_private(409, &json!({ "error": format!("Nothing to put back: {} already has every definition as {} has it.", if d.is_some() { "your branch" } else { repo.main.as_str() }, r.called()), "written": false }));
    }
    let n = crate::releases::view(main, repo, r).map(|v| crate::releases::since(main, &v, r)["changes_since"].as_u64().unwrap_or(0) as usize).unwrap_or(0);
    let n = if n == 0 { files.len() } else { n };
    let summary = crate::releases::go_back_words(r, n);
    // with no branch here yet, main with the person's branch of each base (0.4.33 reviews): `view_for` falls back to main
    let view = view_for(ctx, space_id, &main.dir, spaces_root, main.clone(), &id);
    let reason = if d.as_ref().is_some_and(|d| d.changes > 0) { "It goes on top of the saves already on your branch, and also undoes what those saves changed where the release had it differently.".to_string() } else { String::new() };
    let note = Note { via: by, summary: &summary, reason: &reason, loaded: Some(&view.ont), ..Default::default() };
    let mut out = edit::apply_draft(&view.dir, cfg, repo, &id, d.as_ref(), &view.report, &files, &note, Some(("release", &r.name)));
    let mut j = out.to_json();
    if out.written {
        // event: none (a save on the person's branch; Publish sends what any Publish sends)
        proposals::log(&view.dir, by, &format!("{} (in their draft, not published yet)", summary), "");
        forget_drafts(ctx, space_id);
        // the page's toast adds where it waits ("in your branch, until …"); an answer read elsewhere says it here
        j["summary"] = json!(summary);
        j["waits"] = json!(if ctx.require_review || cfg.reviewed { "On your branch until you ask for a review and another person accepts it." } else { "On your branch until you publish it: nothing changes for anyone else before." });
        match crate::branch::draft(repo, &id) {
            Ok(Some(nd)) => {
                if let Some(kept) = out.state.take() {
                    let v = keep_view(ctx, space_id, &id, &nd, main, kept);
                    j["stats"] = json!(v.ont.stats());
                }
                j["draft"] = crate::branch::draft_json(repo, &nd);
            }
            Ok(None) => {}
            Err(e) => j["git_error"] = json!(e),
        }
        j["by"] = json!(by);
    }
    json_response_private(out.status(), &j)
}

/// `/api/draft`: the caller's draft (GET), and Publish, Discard, Update my draft (POST).
#[allow(clippy::too_many_arguments)] // the request's parts and the space; a struct would only rename them
fn draft_api(req: &Asked, ctx: &Ctx, slot: &Slot, space: &Space, spaces_root: &Path, cfg: EditConfig, method: &Method, path: &str, body: &Json, json_body: bool) -> Resp {
    let name = usable_name(body, req);
    let on = cfg.allow && cfg.commit && cfg.own && !space.builtin;
    if *method == Method::Get && path == "/api/draft" {
        let Some(by) = name else { return json_response(200, &json!({ "on": on, "draft": null })) };
        if !on {
            return json_response(200, &json!({ "on": false, "draft": null, "name": crate::trust::who_said(&by) }));
        }
        let repo = match crate::branch::Repo::of(&space.dir, spaces_root) {
            Ok(Some(r)) => r,
            Ok(None) => return json_response(200, &json!({ "on": false, "draft": null })),
            Err(e) => return json_response(200, &json!({ "on": true, "unknown": true, "error": if edit::is_silent(&e) { edit::git_silent_save() } else { e }, "draft": null })),
        };
        return match crate::branch::draft(&repo, &draft_key(req, &by)) {
            Ok(d) => json_response(200, &json!({ "on": true, "review_required": ctx.require_review, "name": crate::trust::who_said(&by), "branch": format!("drafts/{}", draft_key(req, &by)), "branch_words": crate::mine::branch_words("drafts/", true, None), "main": repo.main, "draft": d.map(|d| crate::branch::draft_json(&repo, &d)) })),
            Err(e) => json_response(200, &json!({ "on": true, "unknown": true, "error": e, "draft": null })),
        };
    }
    // My branch (Part 4): the Publish screen's cards, the caller's own branch or (`draft=<id>`) one asked of them
    if *method == Method::Get && matches!(path, "/api/draft/saves" | "/api/draft/save" | "/api/draft/save/files" | "/api/draft/all" | "/api/draft/all/files") {
        return branch_saves(req, ctx, slot, space, spaces_root, name.as_deref(), on, path);
    }
    if *method != Method::Post {
        return json_response(405, &json!({ "error": "method not allowed" }));
    }
    if !write_allowed(req) {
        return json_response_private(403, &json!({ "error": WRITE_REFUSED }));
    }
    if !json_body {
        return json_response_private(415, &json!({ "error": "send the body as application/json" }));
    }
    if space.builtin {
        return json_response_private(403, &json!({ "error": SHIPPED_READ_ONLY, "editable": false, "builtin": true }));
    }
    if !cfg.allow {
        return json_response_private(403, &json!({ "error": "edit mode is off; start the server with --allow-edit", "editable": false }));
    }
    let Some(by) = name else { return json_response_private(400, &json!({ "error": SAY_WHO, "name_needed": true })) };
    let mut w = match slot.write() {
        Ok(w) => w,
        Err(e) => return json_response_private(500, &json!({ "error": format!("{} could not be loaded: {:#}", space.id, e) })),
    };
    if let Some(gone) = signed_out_since(req, ctx) {
        return gone;
    }
    let repo = match crate::branch::Repo::of(&w.dir, spaces_root) {
        Ok(Some(r)) => r,
        Ok(None) => return json_response_private(409, &json!({ "error": "this space has no history of its own, so there are no drafts: page edits are saved straight away" })),
        Err(e) => return json_response_private(409, &json!({ "error": if edit::is_silent(&e) { edit::git_silent_save() } else { e } })),
    };
    let id = draft_key(req, &by);
    let d = match crate::branch::draft(&repo, &id) {
        Ok(Some(d)) => d,
        Ok(None) => return json_response_private(409, &json!({ "error": "you have no draft here: there is nothing to publish", "draft": null })),
        Err(e) => return json_response_private(409, &json!({ "error": if edit::is_silent(&e) { edit::git_silent_save() } else { e } })),
    };
    let who = edit::sentence(&crate::trust::who_said(&by));
    // a branch that changes spaces is published, discarded and taken out as one, from the banner (decision 9)
    if matches!(path, "/api/draft/publish" | "/api/draft/discard" | "/api/draft/take_out" | "/api/draft/ask") {
        if let Some(no) = structure_routes::guard(ctx, &id, &space.id) {
            return no;
        }
    }
    // what this branch reads from the person's unpublished branch of a base fails live (0.4.33): worked out once
    let waits = if path == "/api/draft/publish" { waits_on_bases(&w, &id, &d) } else { None };
    let resp = match path {
        // Ask for review (#108): the draft waits in everybody else's Needs you, on its own branch
        "/api/draft/ask" => {
            let says: String = str_field(body, "says").trim().chars().take(500).collect();
            let ask = crate::asks::Ask { draft: id.clone(), by: by.clone(), person: req.me.id().map(str::to_string), tip: d.tip.clone(), at: proposals::now(), says, not_now: None, left: vec![] };
            let asked = crate::asks::shown(&w.dir, &repo, &ask).and_then(|s| match s {
                Some(s) if s.files.is_empty() => Err("your branch changes no definition, so there is nothing to review".to_string()),
                Some(crate::asks::Shown { clash: Some(_), .. }) => Err(crate::branch::lined_up(&repo, &d).err().unwrap_or_default()),
                Some(_) => crate::asks::set(&w.dir, &id, Some(ask)),
                None => Err("you have no draft here: there is nothing to review".to_string()),
            });
            match asked {
                Ok(()) => {
                    proposals::log(&w.dir, &by, &format!("{} asked for a review of their draft", who), "");
                    crate::events::emit(&w.dir, crate::events::review_asked(&id, &by, crate::mine::saves(&repo, &d).map(|s| crate::mine::unpublished(&s)).unwrap_or(0).max(d.changes.min(1)), &str_field(body, "says").chars().take(500).collect::<String>(), &w.ont));
                    json_response_private(200, &json!({ "ok": true, "written": true, "id": crate::asks::id_of(&id), "summary": if ctx.one_owner() && !ctx.team.any() && req.me.host().is_none() { "Asked for a review, and there is nobody else here yet: add a person in Settings › Team, and it waits for them" } else { "Asked for a review: it waits in everybody else's Needs you" }, "draft": crate::branch::draft_json(&repo, &d) }))
                }
                Err(e) => json_response_private(409, &json!({ "error": if edit::is_silent(&e) { edit::git_silent_save() } else { e }, "draft": crate::branch::draft_json(&repo, &d) })),
            }
        }
        // a person's own title and description for a save (0.4.36): a commit that changes no file
        "/api/draft/describe" => {
            let save = str_field(body, "save").trim().to_string();
            let words = crate::mine::Said::new(Some(str_field(body, "title")), str_field(body, "reason"));
            match crate::mine::describe(&repo, &d, &save, &words, &by) {
                Ok(_) => {
                    let n = crate::mine::saves(&repo, &d).ok().and_then(|all| all.iter().find(|x| x.id == save).map(|x| x.n)).unwrap_or(0);
                    // event: none (a branch is its person's own until it is published)
                    proposals::log(&w.dir, &by, &format!("{} edited the title and description of save {} of their branch", who, n), "");
                    let after = crate::branch::draft(&repo, &id).ok().flatten().map(|d| crate::branch::draft_json(&repo, &d)).unwrap_or(Json::Null);
                    let summary = if words.cut { format!("Saved the title and description of save {} (the description was cut at {} characters, at a sentence end)", n, crate::mine::DESCRIPTION_MAX_WORDS) } else { format!("Saved the title and description of save {}", n) };
                    json_response_private(200, &json!({ "ok": true, "written": true, "summary": summary, "draft": after }))
                }
                Err(e) => json_response_private(409, &json!({ "error": if edit::is_silent(&e) { edit::git_silent_save() } else { e }, "draft": crate::branch::draft_json(&repo, &d) })),
            }
        }
        "/api/draft/take_out" | "/api/draft/bring_back" => {
            let save = str_field(body, "save").trim().to_string();
            let done = if path == "/api/draft/take_out" { crate::mine::take_out(&repo, &d, &save, &by) } else { crate::mine::bring_back(&repo, &d, &save, &by) };
            match done {
                Ok(_) => {
                    let n = crate::mine::saves(&repo, &d).ok().and_then(|all| all.iter().find(|x| x.id == save).map(|x| x.n)).unwrap_or(0);
                    let what = if path == "/api/draft/take_out" { "took out" } else { "brought back" };
                    // event: none (a branch is its person's own until it is published)
                    proposals::log(&w.dir, &by, &format!("{} {} save {} of their branch", who, what, n), "");
                    let after = crate::branch::draft(&repo, &id).ok().flatten().map(|d| crate::branch::draft_json(&repo, &d)).unwrap_or(Json::Null);
                    json_response_private(200, &json!({ "ok": true, "written": true, "summary": format!("{} save {}: your AIs {} read it", edit::sentence(what), n, if path == "/api/draft/take_out" { "no longer" } else { "again" }), "draft": after }))
                }
                Err(e) => json_response_private(409, &json!({ "error": if edit::is_silent(&e) { edit::git_silent_save() } else { e }, "draft": crate::branch::draft_json(&repo, &d) })),
            }
        }
        // what this branch reads from the person's unpublished branch of a base fails live (0.4.33): said before anything
        "/api/draft/publish" if waits.is_some() => json_response_private(409, &json!({
            "error": waits.clone().unwrap_or_default(),
            "draft": crate::branch::draft_json(&repo, &d),
        })),
        "/api/draft/publish" if branch_has_ai(&repo, &d) && str_field(body, "tip") != d.tip => json_response_private(409, &json!({
            "error": "Your branch changed since you looked (your AI saved again): look at the Publish screen again, then publish what it shows",
            "stale": true,
            "draft": crate::branch::draft_json(&repo, &d),
        })),
        "/api/draft/publish" if branch_has_ai(&repo, &d) => {
            // My branch (Part 4): Accept all and publish; what the space's policy holds stays on the branch
            let all = crate::mine::saves(&repo, &d).unwrap_or_default();
            let cards = crate::mine::cards(&repo, &d, &all, &w.ont);
            let held: Vec<String> = cards.iter().filter(|c| crate::mine::held_from_publish(c)).filter_map(|c| c["id"].as_str().map(str::to_string)).collect();
            let keep: Vec<String> = all.iter().filter(|x| x.live() && !held.contains(&x.id)).map(|x| x.id.clone()).collect();
            let n = keep.len();
            let mut out = if held.is_empty() {
                let chosen: Vec<&crate::mine::Save> = all.iter().filter(|x| keep.contains(&x.id)).collect();
                edit::publish_branch(&w.dir, cfg, &repo, &d, &w.report, &by, &w.ont, n, &crate::mine::said_of(&chosen, &w.ont))
            } else if keep.is_empty() {
                edit::Outcome::refuse("", "every save left on your branch is held by the space's policy: an agent may not change what it guards, or a second person must accept it. Make it your own by editing it on the page, Ask for review, or take it out.")
            } else {
                let line = format!("Publish {} save{}", n, if n == 1 { "" } else { "s" });
                crate::mine::publish_some(&w.dir, cfg, &repo, &d, &all, &keep, &w.report, &by, &by, &w.ont, &line)
            };
            let mut j = out.to_json();
            if out.written {
                // event: space_changed, from the save (edit::apply_files)
                proposals::log(&w.dir, &by, &format!("{} published {} save{} from their branch", who, n, if n == 1 { "" } else { "s" }), &out.file);
                if held.is_empty() {
                    let _ = crate::asks::set(&w.dir, &id, None);
                }
                w.take_saved(out.state.take());
                j["summary"] = json!(if held.is_empty() { format!("Published {} save{}: every agent reads them now", n, if n == 1 { "" } else { "s" }) } else { format!("Published {} save{}; {} held by the space's policy stay{} on your branch", n, if n == 1 { "" } else { "s" }, held.len(), if held.len() == 1 { "s" } else { "" }) });
                j["git"] = edit::git_status(&w.dir).unwrap_or(Json::Null);
                j["stats"] = json!(w.ont.stats());
                j["trust"] = trust_json(&w.ont);
                j["by"] = json!(by);
                j["draft"] = crate::branch::draft(&repo, &id).ok().flatten().map(|d| crate::branch::draft_json(&repo, &d)).unwrap_or(Json::Null);
            } else {
                j["draft"] = crate::branch::draft_json(&repo, &d);
            }
            json_response_private(out.status(), &j)
        }
        "/api/draft/publish" => {
            // its saves, named on main as an AI's are (0.4.36 review): by title, a person's title edit no change
            let all = crate::mine::saves(&repo, &d).unwrap_or_default();
            let live: Vec<&crate::mine::Save> = all.iter().filter(|x| x.live()).collect();
            let mut out = edit::publish_draft(&w.dir, cfg, &repo, &d, &w.report, &by, &w.ont, live.len(), &crate::mine::said_of(&live, &w.ont));
            let mut j = out.to_json();
            if out.written {
                // saves, as the commit counts them (0.4.36 re-check); changes when they can't be read
                let (n, unit) = if live.is_empty() { (d.changes.max(1), "change") } else { (live.len(), "save") };
                let what = format!("published {} {}{} from their draft", n, unit, if n == 1 { "" } else { "s" });
                // event: space_changed, from the save (edit::apply_files)
                proposals::log(&w.dir, &by, &format!("{} {}", who, what), &out.file);
                let _ = crate::asks::set(&w.dir, &id, None);
                w.take_saved(out.state.take());
                j["summary"] = json!(format!("Published {} {}{}: agents read them now", n, unit, if n == 1 { "" } else { "s" }));
                j["git"] = edit::git_status(&w.dir).unwrap_or(Json::Null);
                j["stats"] = json!(w.ont.stats());
                j["trust"] = trust_json(&w.ont);
                j["by"] = json!(by);
                j["draft"] = Json::Null;
            } else {
                j["draft"] = crate::branch::draft_json(&repo, &d);
            }
            json_response_private(out.status(), &j)
        }
        "/api/draft/discard" => match crate::branch::discard(&repo, &d) {
            Ok(()) => {
                // event: none (a draft is the person's own; main is unchanged)
                proposals::log(&w.dir, &by, &format!("{} discarded their draft ({} change{})", who, d.changes, if d.changes == 1 { "" } else { "s" }), "");
                let _ = crate::asks::set(&w.dir, &id, None);
                json_response_private(200, &json!({ "ok": true, "written": true, "summary": format!("Discarded your branch: {} change{} thrown away", d.changes, if d.changes == 1 { "" } else { "s" }), "draft": null }))
            }
            Err(e) => json_response_private(409, &json!({ "error": if edit::is_silent(&e) { edit::git_silent_save() } else { e } })),
        },
        "/api/draft/update" => match crate::branch::update(&repo, &d, &by) {
            Ok(s) => {
                let after = crate::branch::draft(&repo, &id).ok().flatten().map(|d| crate::branch::draft_json(&repo, &d)).unwrap_or(Json::Null);
                json_response_private(200, &json!({ "ok": true, "written": true, "summary": s, "draft": after }))
            }
            Err(e) => json_response_private(409, &json!({ "error": if edit::is_silent(&e) { edit::git_silent_save() } else { e }, "draft": crate::branch::draft_json(&repo, &d) })),
        },
        _ => json_response(404, &json!({ "error": "not found" })),
    };
    drop(w);
    forget_drafts(ctx, &space.id);
    resp
}

/// `GET /api/needs?for=me` (0.4.23, item 15): what waits for the person asking, and why (`needs::for_person`), read
/// against main. Only ever the person asking: somebody signed in (one of the people, or somebody the app's sign-in
/// vouched for) is who they signed in as, whatever name the page sends; the owner is the name they typed. Nobody
/// reads what waits for another person. Without `private=show` it reads as a caller who may not see private
/// definitions: what an app may put in a mail.
#[allow(clippy::too_many_arguments)] // the request, the space and where it lives
fn needs_for_me(req: &Asked, ctx: &Ctx, st: &Loaded, space: &Space, spaces_root: &Path, params: &HashMap<String, String>, editable: bool) -> Resp {
    if params.get("for").map(|f| f.trim()) != Some("me") {
        return json_response_private(400, &json!({ "error": "Ask with for=me: what waits for the person asking. Nobody reads what waits for somebody else." }));
    }
    let me = match req.me.person() {
        Some(p) => Some(p.name.clone()),
        None if req.me == Me::Owner => header_name(req),
        None => None,
    }
    .map(|n| crate::trust::who_said(&n))
    .filter(|n| n != "a person" && n != "an agent");
    let Some(me) = me else {
        return json_response_private(200, &json!({ "person": null, "split": false, "total": 0, "items": [], "say": "Nobody is named here: type your name, or sign in, to see what waits for you." }));
    };
    let set = (params.get("private").map(String::as_str) != Some("show")).then(|| crate::private::PrivateSet::of(&st.ont));
    let mut around = crate::needs::Around::default();
    if !space.builtin {
        // only what this person can accept here (access per space, Part 7): a Reader's or a Suggester's Needs you
        // asks nothing of them
        around.pending = proposals::waiting(&st.dir).into_iter().filter(|p| p.status == "pending" && req.accepts_here() && own_suggestion(req, ctx, p).is_none()).collect();
        if let Ok(Some(repo)) = crate::branch::Repo::of(&space.dir, spaces_root) {
            let mine = draft_key(req, &me);
            // the branches other people asked a review of, when this person may accept them
            if editable && req.accepts_here() {
                for a in crate::asks::all(&st.dir).into_iter().filter(|a| a.not_now.is_none() && a.draft != mine && structure_routes::guard(ctx, &a.draft, &space.id).is_none()) {
                    if let Ok(Some(d)) = crate::branch::draft(&repo, &a.draft) {
                        if crate::asks::about(&repo, &a, &d.tip) {
                            let n = crate::mine::saves(&repo, &d).map(|s| crate::mine::unpublished(&s)).unwrap_or(0).max(d.changes.min(1));
                            around.asked.push(json!({ "id": crate::asks::id_of(&a.draft), "who": crate::trust::who_said(&a.by), "saves": n, "says": a.says, "at": a.at }));
                        }
                    }
                }
            }
            if let Some(nn) = crate::asks::get(&st.dir, &mine).and_then(|a| a.not_now) {
                around.back = Some(json!({ "who": crate::trust::who_said(&nn.by), "why": nn.why, "at": nn.at }));
            }
        }
        let named = crate::needs::person(&st.ont, &me).name;
        around.flags = crate::flags::needs_rows(&st.dir, &st.ont, &crate::flags::Viewer { person: Some(&named), person_id: req.me.id(), hide: set.as_ref() });
    }
    json_response_private(200, &crate::needs::for_person(&st.ont, &me, &around, set.as_ref()))
}

/// Whether a person's branch holds a save of an AI's (My branch): then Publish grades what it adds anew,
/// accepted by the person, as an Accept does.
fn branch_has_ai(repo: &crate::branch::Repo, d: &crate::branch::Draft) -> bool {
    crate::mine::saves(repo, d).map(|all| all.iter().any(|s| s.live() && s.by_agent())).unwrap_or(false)
}

/// Everyone People names, and the person the caller says they are: who a sign-in name can be tied to (0.4.21).
fn names_with(ont: &crate::ontology::Ontology, req: &Asked) -> Vec<String> {
    let mut names = crate::people::named(ont);
    for me in [header_name(req), req.me.person().map(|p| p.name.clone())].into_iter().flatten() {
        let me = crate::trust::who_said(&me);
        if me != "a person" {
            names.push(me);
        }
    }
    names
}

/// The most files a save's Files answer holds, and the longest text of one it sends (0.4.36).
const SAVE_FILES: usize = 50;
const SAVE_FILE_TEXT: usize = 300_000;

/// A save's Files (0.4.36): each file's text before and after, and whether it was added, deleted or changed; `shown`
/// says where they were laid (`mine::FilesOn`). A text past `SAVE_FILE_TEXT` is left out (`too_big`), and the files
/// past the first `SAVE_FILES` by path are counted in `more`.
fn save_files_json(s: Option<&crate::mine::Save>, files: &[crate::mine::FileChange], on: crate::mine::FilesOn, more: usize) -> Json {
    let shown: Vec<Json> = files
        .iter()
        .map(|f| {
            let status = match (&f.before, &f.after) {
                (None, Some(_)) => "added",
                (Some(_), None) => "deleted",
                (b, a) if b == a => "same",
                _ => "changed",
            };
            let big = f.before.as_ref().is_some_and(|t| t.len() > SAVE_FILE_TEXT) || f.after.as_ref().is_some_and(|t| t.len() > SAVE_FILE_TEXT);
            if big {
                json!({ "file": f.file, "status": status, "too_big": true })
            } else {
                json!({ "file": f.file, "status": status, "before": f.before, "after": f.after })
            }
        })
        .collect();
    json!({ "id": s.map(|s| s.id.as_str()), "n": s.map(|s| s.n), "shown": on.word(), "files": shown, "more": more })
}

/// `GET /api/draft/saves`: a branch as the Publish screen shows it (My branch, Part 4): each save as a card,
/// what the branch lets agents do that main doesn't ("Changes what agents may do"), and the warnings after it.
/// `draft=<id>`: a branch whose person asked for a review, for the reviewer.
#[allow(clippy::too_many_arguments)]
fn branch_saves(req: &Asked, ctx: &Ctx, slot: &Slot, space: &Space, spaces_root: &Path, name: Option<&str>, on: bool, part: &str) -> Resp {
    if !on {
        return json_response(200, &json!({ "on": false, "saves": [] }));
    }
    let repo = match crate::branch::Repo::of(&space.dir, spaces_root) {
        Ok(Some(r)) => r,
        Ok(None) => return json_response(200, &json!({ "on": false, "saves": [] })),
        Err(e) => return json_response(200, &json!({ "on": true, "unknown": true, "error": if edit::is_silent(&e) { edit::git_silent_save() } else { e }, "saves": [] })),
    };
    let asked = req.params.get("draft").map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    let (id, ask) = match &asked {
        Some(d) => match crate::asks::get(&space.dir, d) {
            Some(a) => (d.clone(), Some(a)),
            None => return json_response(404, &json!({ "error": "That branch is not waiting for a review here.", "saves": [] })),
        },
        None => match name {
            Some(by) => (draft_key(req, by), crate::asks::get(&space.dir, &draft_key(req, by))),
            None => return json_response(200, &json!({ "on": true, "saves": [], "name_needed": true })),
        },
    };
    let d = match crate::branch::draft(&repo, &id) {
        Ok(Some(d)) => d,
        Ok(None) => return json_response(200, &json!({ "on": true, "draft": null, "saves": [] })),
        Err(e) => return json_response(200, &json!({ "on": true, "unknown": true, "error": e, "saves": [] })),
    };
    let all = match crate::mine::saves(&repo, &d) {
        Ok(a) => a,
        Err(e) => return json_response(200, &json!({ "on": true, "unknown": true, "error": e, "saves": [] })),
    };
    let main = match slot.read() {
        Ok((l, _)) => l,
        Err(e) => return json_response(500, &json!({ "error": format!("{:#}", e) })),
    };
    // one save's files (0.4.36, the card's Files): what this save alone does to each, as Publish would write it
    if part == "/api/draft/save/files" {
        let sid = req.params.get("id").map(|s| s.trim().to_string()).unwrap_or_default();
        let Some(s) = all.iter().find(|s| s.id == sid) else { return json_response_private(404, &json!({ "error": format!("There is no save {} on this branch.", sid) })) };
        return match crate::mine::save_files(&repo, &d, s, SAVE_FILES) {
            Ok((files, on, more)) => json_response_private(200, &save_files_json(Some(s), &files, on, more)),
            Err(e) => json_response_private(409, &json!({ "error": if edit::is_silent(&e) { edit::git_silent_save() } else { e } })),
        };
    }
    // one save's changes (0.4.33): what changes a shared shape first, with before and after, then the rest
    if part == "/api/draft/save" {
        let sid = req.params.get("id").map(|s| s.trim().to_string()).unwrap_or_default();
        // a reviewer reads it against each base as it is live; its person, against their branch of each (0.4.33)
        return match crate::mine::save_changes(&main, &repo, &d, &all, &sid, asked.is_none()) {
            Ok(j) => json_response_private(200, &j),
            Err(e) => json_response_private(404, &json!({ "error": e })),
        };
    }
    // the branch as one change (0.4.38): what publishing all of it does to main, once per definition, and its files
    if part == "/api/draft/all/files" {
        return match crate::mine::all_files(&repo, &d, &all, SAVE_FILES) {
            Ok((files, on, more)) => json_response_private(200, &save_files_json(None, &files, on, more)),
            Err(e) => json_response_private(409, &json!({ "error": if edit::is_silent(&e) { edit::git_silent_save() } else { e } })),
        };
    }
    if part == "/api/draft/all" {
        return match crate::mine::all_changes(&main, &d, &all, asked.is_none()) {
            Ok(j) => json_response_private(200, &j),
            Err(e) => json_response_private(409, &json!({ "error": e })),
        };
    }
    let mut cards = crate::mine::cards(&repo, &d, &all, &main.ont);
    // the person this page's caller says they are, too: a sign-in their full name spells is theirs (0.4.21), unless
    // another sign-in on this branch spells it as well
    let mut names = names_with(&main.ont, req);
    for s in &all {
        crate::review::add_signin(&crate::review::who_for(&s.via, &[]), &mut names);
    }
    for c in cards.iter_mut() {
        if let Some(u) = c["who_unsure"].as_str().map(str::to_string) {
            if crate::people::signin_person(&names, &u).is_some() {
                c["who"] = json!(crate::review::tie_who(c["who"].as_str().unwrap_or(""), &names));
                if let Some(o) = c.as_object_mut() {
                    o.remove("who_unsure");
                }
            }
        }
    }
    // what a reviewer said "Not now" on, on its card
    for l in ask.iter().flat_map(|a| a.left.iter()) {
        if let Some(c) = cards.iter_mut().find(|c| c["id"] == l.save.as_str()) {
            c["not_now"] = json!({ "by": crate::trust::who_said(&l.by), "at": l.at, "why": l.why });
        }
    }
    let viewed = crate::mine::view_with(&main, &d, &all, asked.is_none());
    // how many shared shapes each save changes, from its files (0.4.33): light, the changes come with `/api/draft/save`
    if let Ok((v, _)) = &viewed {
        let shared = v.ont.shared_all();
        for c in cards.iter_mut() {
            let files: Vec<&str> = c["files"].as_array().map(|f| f.iter().filter_map(|x| x.as_str()).collect()).unwrap_or_default();
            let n = v.ont.types.values().filter(|t| files.contains(&t.file.as_str()) && shared.contains_key(&t.name)).count();
            if n > 0 {
                c["shared"] = json!(n);
            }
        }
    }
    // what the branch lets agents do that main doesn't, and what it stops that went through (0.4.34)
    let (lets, stops, after, to_fix) = match viewed {
        Ok((v, _)) => {
            let whole = crate::review::compare_whole(&main.ont, &v.ont);
            // in the page's words (0.4.34 review): an action by its label, a guardrail by its id and name, as the box's
            // other list says them; "now stops", since the box says what publishing does
            let page = crate::review::StopsFor { page: true, ..Default::default() };
            (crate::review::lets_through(&main.ont, &v.ont, &whole), crate::review::stops_more(&main.ont, &v.ont, &whole, page), Some(v.report.diags.iter().filter(|x| x.level == crate::validate::Level::Warning).count()), crate::changelist::left_to_fix(&main.report, &v.report))
        }
        Err(_) => (vec![], vec![], None, None),
    };
    // a corrected save says what it does as a whole, its first try kept beside it (0.4.34): worked out for those alone,
    // and kept while the branch's tip stays the same. A reviewer's, against each base as it is live
    let corrected: Vec<&crate::mine::Save> = all.iter().filter(|s| s.live() && !s.corrected.is_empty()).collect();
    let tips = if corrected.is_empty() { String::new() } else { crate::mine::headline_tips(&main, &d, asked.is_none()) };
    for s in corrected {
        if let Some(words) = crate::mine::save_headline(&main, &repo, &d, s, asked.is_none(), &tips) {
            if let Some(c) = cards.iter_mut().find(|c| c["id"] == s.id.as_str()) {
                c["first_summary"] = json!(s.summary);
                c["summary"] = json!(words);
            }
        }
    }
    let seen = asked.as_ref().and(ask.as_ref()).and_then(|a| crate::asks::shown(&space.dir, &repo, a).ok().flatten()).map(|s| s.seen);
    json_response(200, &json!({
        "on": true,
        "branch": d.branch,
        "branch_words": crate::mine::branch_words(&d.branch, asked.is_none(), ask.as_ref().map(|a| crate::trust::who_said(&a.by)).as_deref()),
        "main": repo.main,
        "person": ask.as_ref().map(|a| crate::trust::who_said(&a.by)),
        "unpublished": crate::mine::unpublished(&all),
        "saves": cards,
        "lets_through": lets,
        "stops_more": stops,
        "warnings_after": after,
        // which of them this branch brings, in a line (0.4.38)
        "to_fix": to_fix,
        "review_required": ctx.require_review || req.suggests_only(),
        "seen": seen,
        "tip": d.tip,
        "draft": crate::branch::draft_json(&repo, &d),
        // customer keys (Part 4.1): a branch that would make this space build on an internal one says so first
        "pauses": crate::keys::publish_pauses(&ctx.root, &space.id, &d.files),
        // the spaces it builds on where this person has unpublished saves too (0.4.33): they publish first, or both
        "reads_bases": if asked.is_none() { crate::compose::branch_bases(&main.dir, &id) } else { Vec::new() },
    }))
}

const REVIEW_READ_ONLY: &str = "This Lorefile server is read-only (started without --allow-edit), so nobody can accept or set aside here. Restart it with --allow-edit.";

/// The decisions on a proposal, each under the space's decision lock, in the order the spec
/// gives (specs/2026-11-27-review-flow.md, Part 3). Every refusal says what happened in words.
fn decide(req: &Asked, ctx: &Ctx, st: &mut State<'_>, edit: EditConfig, spaces_root: &Path, path: &str, body: &Json) -> Resp {
    if !edit.allow {
        return json_response_private(403, &json!({ "error": REVIEW_READ_ONLY, "editable": false }));
    }
    let by = page_by(body);
    let name = edit::sentence(&crate::trust::who_said(&by));
    // a decision names the person who makes it: the request was refused before here when the name
    // reads as an agent's (`agent_name_refusal`)
    let id = str_field(body, "id").to_string();
    // 1. one decision at a time per space, across processes; held until the log line is written
    let _lock = match edit::SpaceLock::take(&st.dir, edit::DECIDE_LOCK) {
        Ok(l) => l,
        Err(e) => return json_response_private(409, &json!({ "error": e })),
    };
    // the files may have moved on in another process since this request began
    st.reload();
    if let Some(draft) = crate::asks::draft_of(&id) {
        return decide_draft(req, ctx, st, edit, spaces_root, path, body, draft, &by, &name);
    }
    // 2. read the proposal again
    let Some(p) = proposals::get(&st.dir, &id) else {
        return json_response_private(404, &json!({ "error": format!("There is no proposal {} in this space.", id), "missing": true }));
    };
    if matches!(path, "/api/proposals/accept" | "/api/proposals/accept_group") {
        if let Some(why) = own_suggestion(req, ctx, &p) {
            return json_response_private(403, &json!({ "error": why, "own": true }));
        }
        // where the policy asks for several people, the owner is one of them, whatever name they type
        if req.me == Me::Owner && ctx.one_owner() {
            if let Some(a) = p.approvals.iter().find(|a| ctx.person_named(&a.by).is_none()) {
                return json_response_private(409, &json!({ "error": format!("{} approved this with the login token, and everybody who signs in with it counts as one person, the owner. It waits for one of the people on the team.", a.by) }));
            }
        }
    }
    match path {
        "/api/proposals/dismiss" => {
            let d = crate::decide::set_aside(st, &p, &by, &name, str_field(body, "why"), None);
            json_response_private(d.status, &d.body)
        }
        "/api/proposals/reopen" => {
            let changes = review::own_changes(&st.ont, &p);
            match proposals::reopen(&st.dir, &id, &by) {
                Ok(p) => {
                    proposals::log(&st.dir, &by, &format!("{} looked again at {}", name, review::object_words(&p, &changes)), &p.file);
                    crate::events::emit(&st.dir, crate::events::reopened(&p.id, &by));
                    json_response_private(200, &json!({ "ok": true, "proposal": p, "summary": "Waiting for review again" }))
                }
                Err(e) => json_response_private(409, &json!({ "error": e, "state": p.status })),
            }
        }
        "/api/proposals/take_back" => take_back(st, edit, spaces_root, &p, &by, &name),
        "/api/proposals/sign" => sign_proposal(st, edit, &p, &by, &name),
        "/api/proposals/accept_group" => accept_group(st, edit, spaces_root, &p, body, &by, &name),
        _ => accept(ctx, st, edit, spaces_root, &p, body, &by, &name),
    }
}

/// A draft waiting for a review, as it is now; `None` when nobody asked, or it is gone.
fn shown_draft(root: &Path, spaces_root: &Path, draft: &str) -> Result<Option<(crate::branch::Repo, crate::asks::Shown)>, String> {
    let Some(ask) = crate::asks::get(root, draft) else { return Ok(None) };
    let Some(repo) = crate::branch::Repo::of(root, spaces_root)? else { return Ok(None) };
    Ok(crate::asks::shown(root, &repo, &ask)?.map(|s| (repo, s)))
}

/// Accept, Not now and Look again on a person's draft (#108), under the decision lock.
#[allow(clippy::too_many_arguments)] // the request, the space, the draft and who decides
fn decide_draft(req: &Asked, ctx: &Ctx, st: &mut State<'_>, edit: EditConfig, spaces_root: &Path, path: &str, body: &Json, draft: &str, by: &str, name: &str) -> Resp {
    let (repo, s) = match shown_draft(&st.dir, spaces_root, draft) {
        Ok(Some(x)) => x,
        Ok(None) => return json_response_private(404, &json!({ "error": "That draft is not waiting here: its author published it, discarded it, or somebody accepted it.", "missing": true })),
        Err(e) => return json_response_private(409, &json!({ "error": if edit::is_silent(&e) { edit::git_silent_save() } else { e } })),
    };
    let d = match path {
        "/api/proposals/accept" => {
            if let Some(why) = own_draft(req, ctx, &s, by) {
                return json_response_private(403, &json!({ "error": why, "own": true }));
            }
            // My branch (decision 3): "Not now" on some saves, the rest accepted
            let left: Vec<(String, String)> = body.get("left").and_then(|l| l.as_array()).into_iter().flatten().filter_map(|x| Some((x.get("save")?.as_str()?.to_string(), x.get("why").and_then(|w| w.as_str()).unwrap_or("").to_string()))).filter(|(id, _)| crate::mine::is_id(id)).collect();
            let held = crate::mine::saves(&repo, &s.draft).map(|all| crate::mine::cards(&repo, &s.draft, &all, &st.ont).iter().any(crate::mine::held_from_review)).unwrap_or(true);
            if left.is_empty() && !held {
                crate::decide::accept_draft(st, edit, &repo, &s, str_field(body, "seen"), by, name)
            } else {
                crate::decide::accept_some(st, edit, &repo, &s, str_field(body, "seen"), by, name, &left)
            }
        }
        "/api/proposals/dismiss" => crate::decide::give_back(st, &s, by, name, str_field(body, "why")),
        "/api/proposals/reopen" => {
            if s.ask.not_now.is_none() {
                return json_response_private(409, &json!({ "error": format!("{}'s draft is waiting already.", s.proposal.name) }));
            }
            return match crate::asks::set(&st.dir, draft, Some(crate::asks::Ask { not_now: None, ..s.ask.clone() })) {
                Ok(()) => {
                    // event: none (a draft is its author's until it is accepted or published)
                    proposals::log(&st.dir, by, &format!("{} looked again at {}'s draft", name, s.proposal.name), "");
                    json_response_private(200, &json!({ "ok": true, "summary": "Waiting for review again" }))
                }
                Err(e) => json_response_private(500, &json!({ "error": e })),
            };
        }
        _ => return json_response_private(409, &json!({ "error": "A draft is accepted whole, or given back." })),
    };
    for note in &d.notes {
        crate::notice(&format!("warn  {}", note));
    }
    let mut j = d.body;
    if d.written {
        st.reload();
        j["git"] = edit::git_status(&st.dir).unwrap_or(Json::Null);
        j["stats"] = json!(st.ont.stats());
        j["trust"] = trust_json(&st.ont);
    }
    json_response_private(d.status, &j)
}

/// "Put your name on it" for a decision made with no name: the proposal's `accepted_by` (or
/// `decided_by`) and every anonymous grade of the things it graded take the name, in one save.
/// Named records are left alone and listed as already named.
fn sign_proposal(st: &mut State<'_>, edit: EditConfig, p: &proposals::Proposal, by: &str, name: &str) -> Resp {
    let who = crate::trust::who_said(by);
    if who == "a person" || who == "an agent" {
        return json_response_private(400, &json!({ "error": "Type your name first: putting your name on a decision needs one." }));
    }
    let anon = |b: &Option<String>| b.as_deref().map(|b| crate::trust::who_said(b) == "a person").unwrap_or(false);
    let (field_anon, when) = match p.status.as_str() {
        "accepted" => (anon(&p.accepted_by), "accepted"),
        "set_aside" => (anon(&p.decided_by), "set aside"),
        _ => return json_response_private(409, &json!({ "error": format!("{} is {}; only a decision can take a name.", p.id, p.state_words()) })),
    };
    let graded = if p.status == "accepted" { review::graded_by(&st.ont, p) } else { vec![] };
    let mut items = Vec::new();
    let mut named = Vec::new();
    for (k, n) in graded {
        match edit::sign_refusal(&st.ont, k, &n) {
            None => items.push((k, n)),
            Some(why) => named.push(why),
        }
    }
    if items.is_empty() && !field_anon {
        return json_response_private(409, &json!({ "error": if named.is_empty() { format!("{} already says who decided it.", p.id) } else { format!("Nothing here is missing a name: {}.", named.join("; ")) } }));
    }
    let mut out = Outcome { written: true, ok: true, file: crate::trust::FILE.into(), ..Default::default() };
    let trust_was = std::fs::read_to_string(st.dir.join(crate::trust::FILE)).ok();
    if !items.is_empty() {
        out = edit::grade(&st.dir, edit, &st.report, &edit::GradeOp::Sign { items }, by);
        if !out.written {
            return json_response_private(409, &out.to_json());
        }
    }
    // a name changes no meaning: Take it back stays possible when it was before
    let trust_now = std::fs::read_to_string(st.dir.join(crate::trust::FILE)).ok();
    if let Err(e) = proposals::sign(&st.dir, &p.id, field_anon.then_some(by), trust_was, trust_now) {
        return json_response_private(409, &json!({ "error": e }));
    }
    let changes = review::own_changes(&st.ont, p);
    let date = crate::trust::short_date(p.resolved_at.get(..10).unwrap_or(""));
    let what = format!("{} put their name on {} ({} {} with no name)", name, review::object_words(p, &changes), when, date);
    // event: space_changed, from the save (edit::grade) when grades took the name; a name on the record alone changes no file
    proposals::log(&st.dir, by, &what, &p.file);
    st.reload();
    let mut j = out.to_json();
    j["written"] = json!(true);
    j["summary"] = json!(what);
    j["already_named"] = json!(named);
    json_response_private(200, &j)
}

/// Accept: `decide::accept` (the library's accept too), wrapped as the page's answer. After a
/// written save the space is read again, and the answer says the space as it is now.
#[allow(clippy::too_many_arguments)] // the space, the decision and who made it; a struct would only rename them
fn accept(ctx: &Ctx, st: &mut State<'_>, edit: EditConfig, spaces_root: &Path, p: &proposals::Proposal, body: &Json, by: &str, name: &str) -> Resp {
    let fixes = body.get("fixes").and_then(|f| f.as_array()).map(|f| f.as_slice()).unwrap_or(&[]);
    let ask = crate::decide::AcceptAsk { seen: str_field(body, "seen"), fixes, leave_out: body.get("leave_out"), verified_by: None, no_fixes: ctx.require_review };
    let d = crate::decide::accept(st, edit, spaces_root, p, &ask, by, name);
    // a server inside an app prints nothing (#38): the note goes where the program's other notes go
    for note in &d.notes {
        crate::notice(&format!("warn  {}", note));
    }
    let mut j = d.body;
    if d.written {
        st.reload();
        if j.get("git").is_some() {
            j["git"] = edit::git_status(&st.dir).unwrap_or(Json::Null);
            j["stats"] = json!(st.ont.stats());
        }
        j["trust"] = trust_json(&st.ont);
    }
    json_response_private(d.status, &j)
}

/// Accept by group (readiness spec, Part 7 and Part 8): one area, or one kind of thing, out of a
/// large proposal. Its files (whole, or main's text with only its items laid in) go through the
/// save gate as one merge into main, graded accepted by the person in the same write; the rest
/// waits on its branch, rebased onto the new main. When the group points at something that sits
/// in another group, nothing is written: the answer names it and the groups to take together.
#[allow(clippy::too_many_arguments)] // the space, the decision and who made it; a struct would only rename them
fn accept_group(st: &mut State<'_>, edit: EditConfig, spaces_root: &Path, p: &proposals::Proposal, body: &Json, by: &str, name: &str) -> Resp {
    if p.status != "pending" {
        return json_response_private(409, &json!({ "error": format!("{} is {}.", p.id, p.state_words()), "state": p.status }));
    }
    if p.check.is_some() {
        return json_response_private(400, &json!({ "error": "A reported check has no groups to accept." }));
    }
    // a run's claims are accepted whole, as its review shows them (Keep or Leave out each claim): its
    // Accept checks what the person saw and signs the claims, which taking a group would skip
    if p.run.is_some() {
        return json_response_private(409, &json!({ "error": "A run's claims are accepted from its review as a whole: keep or leave out each claim, then Accept. Nothing was written." }));
    }
    let mut groups: Vec<String> = match body.get("groups").and_then(|g| g.as_array()) {
        Some(a) => a.iter().filter_map(|g| g.as_str()).map(|g| g.trim().to_string()).filter(|g| !g.is_empty()).collect(),
        None => vec![str_field(body, "group").trim().to_string()].into_iter().filter(|g| !g.is_empty()).collect(),
    };
    groups.dedup();
    if groups.is_empty() {
        return json_response_private(400, &json!({ "error": "Say which group: an area (`area:Stands`) or a kind of thing (`kind:rule`)." }));
    }
    // what Accept writes, as proposed: a bundle carries no ops to make it again on newer files
    let files = match review::prepare(&st.ont, p) {
        review::Prepared::Fresh { files, .. } => files,
        review::Prepared::Replayed { .. } => return json_response_private(409, &json!({ "error": "The space changed since this was proposed, so it can only be accepted whole, from a fresh review.", "stale": true })),
        review::Prepared::Stale { why } => return json_response_private(409, &json!({ "error": why, "stale": true })),
    };
    if str_field(body, "seen") != review::fingerprint(&files) {
        return json_response_private(409, &json!({ "error": "The space changed while you were looking. Review it again.", "stale": true }));
    }
    let version = format!("{:?}", st.fp);
    let big = review::big::get_for(&st.ont, &st.report, &version, p);
    if let Some(g) = groups.iter().find(|g| !big.knows_group(g)) {
        return json_response_private(400, &json!({ "error": format!("{} has no group `{}`.", p.id, g) }));
    }
    if !big.errors.is_empty() {
        return json_response_private(409, &json!({ "error": "This can't be accepted as it is: it leaves errors in the space." }));
    }
    let dir = st.dir.clone();
    let plan = match big.plan(&st.ont, &groups, &|f| std::fs::read_to_string(dir.join(f)).ok()) {
        Ok(plan) => plan,
        Err(needs) => {
            let asked: Vec<String> = groups.iter().map(|g| g.trim_start_matches("area:").trim_start_matches("kind:").to_string()).collect();
            let said: Vec<String> = needs.direct.iter().map(|(_, n, why)| if why.is_empty() { n.clone() } else { format!("{}: {}", n, why) }).collect();
            let error = if needs.closure.is_empty() {
                format!("{} can't be accepted by itself ({}). Nothing was written.", asked.join(" and "), said.join("; "))
            } else {
                format!("{} needs what sits in another group first ({}). Take them together, or accept the other group first.", asked.join(" and "), said.join("; "))
            };
            return json_response_private(409, &json!({ "error": error, "needs": needs.direct.iter().map(|(k, n, why)| json!({ "key": k, "name": n, "why": why })).collect::<Vec<_>>(), "take": needs.closure }));
        }
    };
    if plan.files.is_empty() {
        return json_response_private(409, &json!({ "error": "What these cards show comes from something that belongs to no group (the space's own keys, such as params), so it comes with Accept all. Nothing was written." }));
    }
    // the space's policy (preview origin-policy, #76): a group it guards is not accepted by group
    // while the preview lasts; nothing is written
    if crate::policy::guards(&st.ont) {
        let ov: Vec<(String, Option<String>)> = plan.files.iter().map(|(f, t)| (f.clone(), Some(t.clone()))).collect();
        if let Some((after, _)) = review::overlay(&st.dir, &ov) {
            let judged = crate::policy::judge(&st.ont, &after, crate::policy::agent_proposed(p));
            if !judged.is_empty() {
                let said = crate::policy::card(&judged, &p.approvals)["words"].as_str().unwrap_or("").to_string();
                return json_response_private(409, &json!({ "error": format!("{} What the space's policy guards is not accepted by group while the preview lasts: ask the agent for it as a proposal of its own.", said) }));
            }
        }
    }
    // a proposal on its own branch: the group's files are a merge commit of that branch into main
    let branch_tip = match (&p.branch, edit.commit && edit.own) {
        (Some(b), true) => crate::branch::Repo::of(&st.dir, spaces_root).ok().flatten().and_then(|r| {
            let kind = if b.starts_with("imports/") { crate::branch::Kind::Import } else { crate::branch::Kind::Proposal };
            r.refname(kind, &p.id).ok().and_then(|rf| r.tip(&rf).ok().flatten())
        }),
        _ => None,
    };
    // the suggestion's own title, the one its card, review and History say (0.4.16)
    let what = if big.headline.trim().is_empty() { review::big::title(p) } else { big.headline.clone() };
    let line = format!("Accept {}: {}", plan.words, what);
    let reason = p.reason.clone();
    let owners_as_teams = p.kind == crate::bundle::IMPORT && plan.files.iter().any(|(f, _)| edit::is_people_file(f));
    let errors_before: Vec<proposals::KnownError> = st.report.diags.iter().filter(|d| d.level == crate::validate::Level::Error).map(|d| proposals::KnownError { code: d.code.to_string(), file: d.file.clone(), message: d.message.clone() }).collect();
    let mut out = {
        let note = match (&branch_tip, &p.branch) {
            (Some(tip), Some(b)) => Note { via: by, summary: &line, reason: &reason, accepted_by: Some(by), merge: Some((b.as_str(), tip.as_str())), people: owners_as_teams, loaded: Some(&st.ont), ..Default::default() },
            _ => Note { via: if p.via.trim().is_empty() { "agent" } else { p.via.as_str() }, summary: &line, reason: &reason, accepted_by: Some(by), people: owners_as_teams, loaded: Some(&st.ont), ..Default::default() },
        };
        edit::apply_many(&st.dir, edit, &st.report, &plan.files, &note, None)
    };
    let mut j = out.to_json();
    j["proposal_id"] = json!(p.id);
    if !out.written {
        // errors that name what sits in another group: say which, and the groups to take together
        let errors: Vec<String> = out.diagnostics.iter().filter(|d| d.level == crate::validate::Level::Error).map(|d| d.message.clone()).collect();
        if let Some(needs) = big.needs_from_errors(&groups, &errors) {
            let said: Vec<String> = needs.direct.iter().map(|(_, n, why)| format!("{}: {}", n, why)).collect();
            j["error"] = json!(if needs.closure.is_empty() { format!("{} can't be accepted by itself ({}). Nothing was written.", plan.words, said.join("; ")) } else { format!("{} needs what sits in another group first ({}). Take them together.", plan.words, said.join("; ")) });
            j["needs"] = json!(needs.direct.iter().map(|(k, n, why)| json!({ "key": k, "name": n, "why": why })).collect::<Vec<_>>());
            j["take"] = json!(needs.closure);
            return json_response_private(409, &j);
        }
        // the whole compiles and this part doesn't: what it lacks is no group's
        if let Some(e) = errors.first() {
            j["error"] = json!(format!("{} can't be accepted by itself ({}). Accept all of it, or ask for it as a proposal of its own.", plan.words, e.trim_end_matches('.')));
        }
        return json_response_private(out.status(), &j);
    }
    let kept = out.state.take();
    // the rest waits on: each file still waiting with main's text now as its `before`
    let done: HashSet<&str> = plan.done.iter().map(|f| f.as_str()).collect();
    let summaries: HashMap<String, String> = p.files.iter().map(|f| (f.file.clone(), f.summary.clone())).collect();
    let rest: Vec<proposals::ProposedFile> = p
        .parts()
        .into_iter()
        .filter(|(f, _, _)| !done.contains(f.as_str()))
        .map(|(f, t, _)| proposals::ProposedFile { before: std::fs::read_to_string(st.dir.join(&f)).unwrap_or_default(), summary: summaries.get(&f).cloned().unwrap_or_default(), file: f, content: t })
        .collect();
    let left = big.changes.len().saturating_sub(plan.things);
    let record = proposals::GroupAccepted { groups: groups.clone(), words: plan.words.clone(), by: by.to_string(), at: proposals::now(), commit: out.commit.clone(), files: plan.files.len(), things: plan.things };
    let mut moved: Option<String> = None;
    if rest.is_empty() {
        let _ = proposals::keep_rest(&st.dir, &p.id, None, None, record);
        let _ = proposals::mark_accepted(&st.dir, &p.id, by, vec![], None, out.commit.clone(), errors_before);
        if branch_tip.is_some() {
            if let Err(e) = proposals::close_branch(&st.dir, spaces_root, p) {
                crate::notice(&format!("warn  {} was merged, but its branch stays: {}", p.id, e));
            }
        }
    } else {
        // the branch: what is left, rebased onto the new main, by whoever made it
        if let (Some(b), Some(tip)) = (&p.branch, &branch_tip) {
            if let Ok(Some(repo)) = crate::branch::Repo::of(&st.dir, spaces_root) {
                let kind = if b.starts_with("imports/") { crate::branch::Kind::Import } else { crate::branch::Kind::Proposal };
                let set: Vec<(String, Option<String>)> = rest.iter().map(|f| (f.file.clone(), Some(f.content.clone()))).collect();
                let via = if p.via.trim().is_empty() { "agent" } else { p.via.as_str() };
                let message = format!("{}\n\nWhat is left after {} was accepted, on {} as it is now.", what, plan.words, repo.main);
                match crate::branch::rebase_rest(&repo, kind, &p.id, tip, &set, via, &message) {
                    Ok(t) => moved = Some(t),
                    Err(e) => crate::notice(&format!("warn  {} keeps its branch where it was: {}", p.id, e)),
                }
            }
        }
        if let Err(e) = proposals::keep_rest(&st.dir, &p.id, Some(rest.clone()), moved.clone(), record) {
            j["proposal_error"] = json!(e);
        }
    }
    let from = review::big::from_words(&p.via);
    let said = if rest.is_empty() { "nothing is left waiting".to_string() } else { format!("{} still wait", review::big::thousands(left)) };
    proposals::log(&st.dir, by, &format!("{} accepted {} out of {}'s {} ({})", name, plan.words, from, if p.kind == crate::bundle::IMPORT { "import" } else { "bundle" }, said), &out.file);
    crate::events::emit(&st.dir, crate::events::accepted(&p.id, by, out.commit.clone(), &plan.files, !rest.is_empty(), &st.ont));
    st.take_saved(kept);
    let rest_words = match (&p.branch, rest.is_empty()) {
        (_, true) => "Nothing of it is left waiting.".to_string(),
        (Some(b), false) => format!("{} of its changes still wait on {}, on main as it is now.", review::big::thousands(left), b),
        (None, false) => format!("{} of its changes still wait.", review::big::thousands(left)),
    };
    j["summary"] = json!(format!("Accepted {}. {}", plan.words, rest_words));
    j["accepted"] = json!({ "groups": groups, "words": plan.words, "files": plan.files.len(), "things": plan.things, "partial": plan.partial });
    j["rest"] = json!({ "files": rest.len(), "things": left, "branch": p.branch, "tip": moved.as_deref().map(|t| &t[..t.len().min(7)]) });
    j["git"] = edit::git_status(&st.dir).unwrap_or(Json::Null);
    j["stats"] = json!(st.ont.stats());
    j["trust"] = trust_json(&st.ont);
    j["by"] = json!(by);
    json_response_private(200, &j)
}

/// Take it back: history off puts the snapshot's texts back; history on is that commit's Undo.
fn take_back(st: &mut State<'_>, edit: EditConfig, spaces_root: &Path, p: &proposals::Proposal, by: &str, name: &str) -> Resp {
    if p.status != "accepted" {
        return json_response_private(409, &json!({ "error": format!("{} is {}, so there is nothing to take back.", p.id, p.state_words()), "state": p.status }));
    }
    let (ok, why) = review::take_back_state(&st.ont, p, edit.commit);
    if !ok {
        return json_response_private(409, &json!({ "error": why.unwrap_or_else(|| "this can't be taken back".into()) }));
    }
    let changes = review::own_changes(&st.ont, p);
    let what = review::object_words(p, &changes);
    let summary = format!("Took back {}", what);
    // the errors the space had before Accept may come back with its files; nothing else may
    let mut baseline = crate::validate::Report { diags: st.report.diags.clone() };
    baseline.diags.extend(p.errors_before.iter().filter_map(review::known_diag));
    let out = match (&p.snapshot, &p.commit) {
        (Some(snap), _) => {
            let mut files: Vec<(String, Option<String>)> = snap.files.iter().filter(|f| f.before != f.after).map(|f| (f.file.clone(), f.before.clone())).collect();
            if snap.trust_before != snap.trust_after {
                files.push((crate::trust::FILE.to_string(), snap.trust_before.clone()));
            }
            edit::apply_files(&st.dir, edit, &baseline, &files, &Note { via: by, summary: &summary, keep_grades: true, ..Default::default() }, Some(("take back", &p.id)))
        }
        (None, Some(hash)) => edit::undo(&st.dir, edit, &baseline, hash, by),
        (None, None) => Outcome { refused: Some("nothing recorded to take back".into()), ..Default::default() },
    };
    let mut j = out.to_json();
    j["proposal_id"] = json!(p.id);
    if out.written {
        // a folder the Accept made and the take-back emptied goes too (remove_dir leaves a folder with anything in it)
        if let Some(snap) = &p.snapshot {
            for f in snap.files.iter().filter(|f| f.before.is_none()) {
                if let Some(parent) = st.dir.join(&f.file).parent().filter(|d| *d != st.dir.as_path()) {
                    let _ = std::fs::remove_dir(parent);
                }
            }
        }
        let _ = proposals::mark_taken_back(&st.dir, &p.id, by);
        // it waits again, so its branch is there again
        if let Err(e) = proposals::reopen_branch(&st.dir, spaces_root, p) {
            crate::notice(&format!("warn  {} waits again without its branch: {}", p.id, e));
        }
        proposals::log(&st.dir, by, &format!("{} took back {}", name, what), &p.file);
        crate::events::emit(&st.dir, crate::events::taken_back(&p.id, by, out.commit.clone(), if out.files.is_empty() { vec![out.file.clone()] } else { out.files.clone() }, &st.ont));
        st.reload();
        j["summary"] = json!(format!("{}; it waits for review again", summary));
        j["git"] = edit::git_status(&st.dir).unwrap_or(Json::Null);
        j["stats"] = json!(st.ont.stats());
        j["trust"] = trust_json(&st.ont);
        j["by"] = json!(by);
    }
    json_response_private(out.status(), &j)
}

/// `/s/<id>/rest` → (Some(id), "/rest"); anything else is left alone.
fn split_space(path: &str) -> (Option<String>, String) {
    if let Some(rest) = path.strip_prefix("/s/") {
        let (id, tail) = rest.split_once('/').unwrap_or((rest, ""));
        if !id.is_empty() {
            return (Some(percent_decode(id)), format!("/{}", tail));
        }
    }
    (None, path.to_string())
}

/// The picker: every space's line, worked out with the registry's lock held only to look up.
fn spaces_json(reg: &Mutex<Registry>, ctx: &Ctx) -> Json {
    let edit = ctx.edit;
    let spaces = crate::spaces::summaries(reg);
    let r = lock(reg);
    // what the switcher heads its list with (0.4.31): the workspace's first space's name, which is the workspace's,
    // else its folder's
    let first = crate::space_list::read(&r.root).ok().and_then(|l| l.first);
    let folder = r.root.file_name().and_then(|n| n.to_str()).map(str::to_string);
    let workspace = first.as_ref().and_then(|id| spaces.iter().find(|s| s["id"] == id.as_str()).and_then(|s| s["name"].as_str().map(str::to_string)).or(Some(id.clone()))).or_else(|| folder.clone());
    json!({
        "spaces": spaces,
        "workspace": workspace,
        // taken off before it is sent (`reached_spaces`): whose name the heading is, and the folder's for one who can't open it
        "workspace_space": first,
        "workspace_folder": folder,
        "default": r.default_id(),
        "root": r.root.display().to_string(),
        "single": r.single,
        "editable": edit.allow,
        "can_create": edit.allow && !r.single && !ctx.require_review,
        // the large examples this binary offers to download, for the New space screen (none
        // without the program: a server an app starts has no example downloads, #38)
        "examples": example_list(&r.root),
    })
}

#[cfg(feature = "cli")]
fn example_list(root: &Path) -> Json {
    json!(crate::examples::page_list(root))
}

#[cfg(not(feature = "cli"))]
fn example_list(_root: &Path) -> Json {
    json!([])
}

/// The example routes in a server an app starts (#38): it has no example downloads.
#[cfg(not(feature = "cli"))]
fn examples_api(_req: &Asked, _reg: &Mutex<Registry>, _ctx: &Ctx, _method: &Method, _path: &str, _body: &Json, _json_body: bool) -> Resp {
    json_response(404, &json!({ "error": "this build has no example downloads" }))
}

/// `GET /api/examples`: the large examples this binary offers. `POST /api/examples/add` with
/// `{"id": …}` fetches one, checks it against the list built into the binary and adds it as the
/// read-only `@<id>`. Only an id is read from the body: the address and the checksum come from the
/// list, never from the request. The download runs with no lock held.
#[cfg(feature = "cli")]
fn examples_api(req: &Asked, reg: &Mutex<Registry>, ctx: &Ctx, method: &Method, path: &str, body: &Json, json_body: bool) -> Resp {
    let edit = ctx.edit;
    let root = lock(reg).root.clone();
    match (method, path) {
        (Method::Get, "/api/examples") => {
            json_response(200, &json!({ "examples": crate::examples::page_list(&root), "can_download": edit.allow, "cache": crate::examples::cache_dir() }))
        }
        (Method::Post, "/api/examples/add") if !write_allowed(req) => json_response_private(403, &json!({ "error": WRITE_REFUSED })),
        (Method::Post, "/api/examples/add") if !json_body => json_response_private(415, &json!({ "error": "send the body as application/json" })),
        (Method::Post, "/api/examples/add") => {
            let id = str_field(body, "id").trim().trim_start_matches('@').to_string();
            let lock_ = crate::examples::catalogue();
            let Some(entry) = lock_.find(&id) else {
                return json_response_private(404, &json!({ "error": format!("no example called '{}' in this Lorefile's list", id) }));
            };
            if let Some(why) = entry.not_offered() {
                return json_response_private(400, &json!({ "error": why }));
            }
            let by_hand = format!("lorefile examples add ./{}", entry.file());
            if !edit.allow {
                return json_response_private(403, &json!({ "error": format!("edit mode is off. Add it in a terminal with `lorefile examples add {}`, or start the server with --allow-edit", entry.id), "editable": false }));
            }
            let archive = match crate::examples::fetch(entry, &crate::examples::cache_dir(), &mut |_| {}) {
                Ok(a) => a,
                Err(e) => {
                    let status = if e.offline { 503 } else { 502 };
                    return json_response_private(status, &json!({ "error": e.reason, "offline": e.offline, "command": by_hand, "file": entry.file() }));
                }
            };
            if let Err(e) = crate::spaces::own_path(&root, "examples") {
                return json_response_private(409, &json!({ "error": e.to_string() }));
            }
            let sha = entry.sha256.clone().unwrap_or_default();
            match crate::examples::install(entry, &sha, &archive, &crate::examples::examples_dir(&root)) {
                Ok(added) => {
                    let mut r = lock(reg);
                    r.list_downloaded();
                    let space = r.info(&format!("@{}", entry.id)).cloned();
                    drop(r);
                    let fresh = matches!(added, crate::examples::Added::New(..));
                    json_response_private(200, &json!({
                        "ok": true, "written": fresh, "space": space,
                        "summary": if fresh { format!("Added @{}: {}", entry.id, entry.title) } else { format!("@{} was already here", entry.id) },
                        "spaces": spaces_json(reg, ctx),
                    }))
                }
                Err(e) => json_response_private(500, &json!({ "error": e })),
            }
        }
        _ => json_response(405, &json!({ "error": "method not allowed" })),
    }
}

/// A request thread's stack. The rule parser recurses once per bracket, and in a debug build
/// each step is large: a rule at `rules::MAX_RULE_DEPTH` needs more than the 2 MB a spawned thread
/// gets by default (a release build needs far less). Memory is taken only as it is used.
pub(crate) const REQUEST_STACK: usize = 16 * 1024 * 1024;

/// The registry, held for a moment: to find a space, list the spaces or change the list. Never
/// held while a space loads, a request works or git runs.
fn lock(reg: &Mutex<Registry>) -> std::sync::MutexGuard<'_, Registry> {
    reg.lock().unwrap_or_else(|e| e.into_inner())
}

/// `+`, `/` and `=` would change meaning in a query string; base64url tokens have none.
pub(crate) fn url_token(t: &str) -> String {
    t.replace('+', "%2B").replace('/', "%2F").replace('=', "%3D")
}

/// What the command line said about OAuth for connectors.
#[derive(Default, Clone)]
pub struct OAuthFlags {
    /// `--no-oauth`
    pub off: bool,
    /// `--public-url`, checked and reduced to an origin
    pub public_url: Option<String>,
    /// `--oauth-redirect`, checked
    pub redirects: Vec<String>,
    /// `--require-review` (#108): no definition reaches main without another person's Accept.
    pub require_review: bool,
    /// `--suggestions-wait`: My branch off, so what a person's own AI saves waits as its own suggestion.
    pub suggestions_wait: bool,
}

/// What `/mcp` keeps in this server's memory between an AI app's requests (#116): the session
/// `initialize` hands out, and the notification stream a session opens on `GET /mcp`. Both are on
/// by default. An app whose requests reach many servers at one address turns sessions off, so any
/// server answers any request; one that can't hold a thread for each stream turns streams off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct McpHttp {
    /// Off (`--no-mcp-sessions`): `initialize` hands out no `Mcp-Session-Id`, and an id a request
    /// still sends is not looked at, so it is answered as if it sent none.
    pub sessions: bool,
    /// Off (`--no-mcp-streams`): `GET /mcp` opens no notification stream (405).
    pub streams: bool,
}

impl Default for McpHttp {
    fn default() -> McpHttp {
        McpHttp { sessions: true, streams: true }
    }
}

impl McpHttp {
    /// A notification stream is offered: it follows a session, so with sessions off there is none.
    fn streams_on(&self) -> bool {
        self.sessions && self.streams
    }

    /// The methods `/mcp` answers, for `Allow`.
    fn allow(&self) -> &'static str {
        if self.streams_on() { "GET, POST, DELETE" } else { "POST, DELETE" }
    }
}

/// Why OAuth is off: a word for the page, and the start-up line's words.
fn oauth_off_reason(login: &Login, flags: &OAuthFlags) -> Option<(&'static str, String)> {
    match &login.token {
        None => Some(("no-auth", "off (--no-auth): ChatGPT and Claude connect with \"No authentication\" (name the tunnel with --allow-host), so anyone with the address gets in".into())),
        Some(_) if flags.off => Some(("no-oauth", "off (--no-oauth)".into())),
        Some(t) if t.len() < oauth::MIN_LOGIN => Some(("short-token", format!("off: the login token is shorter than {} characters, too easy to guess on an approval page the internet can reach (`openssl rand -base64 32` makes a good one)", oauth::MIN_LOGIN))),
        Some(_) => None,
    }
}

fn plural_word(n: usize, word: &str) -> String {
    format!("{} {}{}", n, word, if n == 1 { "" } else { "s" })
}

/// How long a stopping server keeps answering connections that were open when it stopped (a
/// request still arriving) once nothing is being answered: #38, decision 4.
const STOP_QUIET: Duration = Duration::from_millis(500);

/// What a stopping server waits on: when it began to stop, how long it may take, and how many
/// requests are being answered.
struct Draining {
    /// `(since, until)` once `stop` (or a drop) began.
    stopping: Mutex<Option<(Instant, Instant)>>,
    /// Requests being answered: a `Busy` for each.
    busy: Mutex<usize>,
    /// How long it keeps reading the connections open at the stop once nothing is being answered.
    quiet: Duration,
}

/// One request being answered; dropped (also by a panic in the handler) it counts down.
struct Busy(Arc<Draining>);

impl Busy {
    fn new(d: &Arc<Draining>) -> Busy {
        *d.busy.lock().unwrap_or_else(|e| e.into_inner()) += 1;
        Busy(Arc::clone(d))
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        let mut n = self.0.busy.lock().unwrap_or_else(|e| e.into_inner());
        *n = n.saturating_sub(1);
    }
}

/// The facts the program's start-up lines print, worked out while the server started.
pub struct Facts {
    pub mine: usize,
    pub fetched: usize,
    pub shipped: usize,
    pub single: bool,
    pub root: PathBuf,
    pub named: usize,
}

/// A server started by `start`: the program's `run` waits on it, the library's `Server` stops it.
pub struct Running {
    server: Option<Arc<Server>>,
    /// A second handle on the listening socket: `stop` closes the listener through it, so a new
    /// connection is refused while the ones already open are answered.
    gate: Option<std::net::TcpListener>,
    accept: Option<std::thread::JoinHandle<()>>,
    draining: Arc<Draining>,
    /// The address it is bound to, with the real port.
    pub addr: std::net::SocketAddr,
    pub facts: Facts,
    ctx: Arc<Ctx>,
}

impl Running {
    /// The login token (the page's password) and the agent token it runs with; `None` with no login.
    pub fn tokens(&self) -> (Option<&str>, Option<&str>) {
        (self.ctx.token.as_deref(), self.ctx.agent.as_deref())
    }

    /// Begin to stop: accept no new connection, and answer the open ones for at most `wait`.
    fn begin_stop(&mut self, wait: Duration) {
        {
            let mut s = self.draining.stopping.lock().unwrap_or_else(|e| e.into_inner());
            if s.is_none() {
                let now = Instant::now();
                *s = Some((now, now + wait));
            }
        }
        // close the listener: with the socket non-blocking, tiny_http's accept takes the one
        // connection below, finds no other and lets the listener go; this handle goes too
        if let Some(gate) = self.gate.take() {
            let _ = gate.set_nonblocking(true);
            let ip = match self.addr.ip() {
                std::net::IpAddr::V4(v) if v.is_unspecified() => std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST),
                std::net::IpAddr::V6(v) if v.is_unspecified() => std::net::IpAddr::V6(std::net::Ipv6Addr::LOCALHOST),
                ip => ip,
            };
            let _ = std::net::TcpStream::connect_timeout(&std::net::SocketAddr::new(ip, self.addr.port()), Duration::from_secs(1));
        }
        if let Some(server) = &self.server {
            server.unblock();
        }
        // the notification streams end, so a stop does not wait on them
        self.ctx.changes.stop();
    }

    /// Stop: accept nothing new, answer what is being answered and what the connections open at
    /// the stop still send, for at most `wait`. `Err` with how many requests were still being
    /// answered when the wait ran out; the listener is closed either way.
    pub fn stop(mut self, wait: Duration) -> std::result::Result<(), usize> {
        self.begin_stop(wait);
        if let Some(accept) = self.accept.take() {
            let _ = accept.join();
        }
        let left = *self.draining.busy.lock().unwrap_or_else(|e| e.into_inner());
        // the last handle: tiny_http closes the connections' reading side; a request already taken
        // is still answered
        self.server.take();
        // people's views of its spaces go with it, as the page's did when they were its own (0.4.24)
        drop(crate::mine::forget_views(&self.ctx.root));
        if left == 0 { Ok(()) } else { Err(left) }
    }

    /// Wait until the server ends by itself (its listener failed): what `lorefile serve` does.
    pub fn wait(mut self) {
        if let Some(accept) = self.accept.take() {
            let _ = accept.join();
        }
    }
}

impl Drop for Running {
    /// Dropped without `stop`: it stops accepting and does not wait.
    fn drop(&mut self) {
        if self.accept.is_some() {
            self.begin_stop(Duration::ZERO);
        }
    }
}

/// A space a host answers without a port (#117): no listener and no thread of its own. `host.rs` keeps
/// one for each open space and hands it each request on one of the host's threads. Dropped once no
/// request holds it, it lets go of everything the space holds open (a bucket's folder lock).
pub(crate) struct Opened {
    reg: Arc<Mutex<Registry>>,
    ctx: Arc<Ctx>,
}

/// What `Opened::answer` gives: the status, Lorefile's own headers and the body.
pub(crate) type Answer = (u16, Vec<(String, String)>, Vec<u8>);

impl Opened {
    /// `cookie_end`: what the page's cookie name ends with when no bucket names it. `Err` in the words a
    /// server's start would give.
    pub(crate) fn new(setup: Setup, cookie_end: String) -> std::result::Result<Opened, String> {
        let (reg, ctx, _) = prepare(setup, None, cookie_end).map_err(|e| format!("{:#}", e))?;
        let (reg, ctx) = (Arc::new(Mutex::new(reg)), Arc::new(ctx));
        usage_timer(&ctx, &reg);
        team_tools_routes::log_timer(&ctx, &reg);
        Ok(Opened { reg, ctx })
    }

    /// A request's first half, on one of the host's threads: who sends it, and whether they come in. `Begun::Done`
    /// is the answer already (turned away, or no body to read); `Begun::Body` a request let in, whose body
    /// the app's own thread reads (`Pending::read`), so a slow sender holds none of the host's threads, and
    /// `finish` answers. A request for the notification stream is refused as a server with streams off
    /// refuses it (#116). `Err` for a method or a header HTTP can't carry.
    pub(crate) fn begin(&self, method: &str, target: &str, headers: &[(String, String)], peer: Option<std::net::IpAddr>) -> std::result::Result<Begun, String> {
        let asked = Asked::handed(method, target, headers, peer)?;
        let head = asked.method == Method::Head;
        Ok(within(&self.reg, &self.ctx, || match let_in(asked, &self.reg, &self.ctx) {
            Entry::Answered(Answered::Send(resp)) => Begun::Done(answer_of(resp, head)),
            // a host turns streams off in its spaces (`host.rs`): what a server with streams off says
            Entry::Answered(Answered::Stream(asked, _)) => Begun::Done(answer_of(stream_refused(&asked, &self.ctx).unwrap_or_else(|| json_response(405, &json!({ "error": NO_STREAMS })).with_header(header("Allow", "POST, DELETE"))), head)),
            Entry::In(l) if !reads_body(&l.asked, &l.door) => Begun::Done(answer_of(answer_in(l, &self.reg, &self.ctx), head)),
            Entry::In(l) => Begun::Body(Box::new(Pending { l: *l, uploads: self.ctx.uploads, head })),
        }))
    }

    /// The request's second half, on one of the host's threads, once its body is read: the answer.
    pub(crate) fn finish(&self, p: Pending) -> Answer {
        let Pending { l, head, .. } = p;
        within(&self.reg, &self.ctx, || answer_of(answer_in(Box::new(l), &self.reg, &self.ctx), head))
    }
}

/// What `Opened::begin` found.
pub(crate) enum Begun {
    Done(Answer),
    Body(Box<Pending>),
}

/// A request a host let in, whose body is read on the app's own thread (`read`), then answered (`finish`).
pub(crate) struct Pending {
    l: LetIn,
    uploads: Uploads,
    head: bool,
}

impl Pending {
    /// Read the body: within its limit, its time (`in_time`) and what bodies may hold at once
    /// (`BODIES_AT_ONCE`). `Err` is the answer to one that is refused.
    pub(crate) fn read(&mut self, from: &mut dyn Read, len: Option<usize>) -> std::result::Result<(), Answer> {
        read_body(from, len, &mut self.l.asked, &self.l.door, self.uploads).map_err(|resp| answer_of(resp, self.head))
    }
}

/// An answer as a host hands it back: as a connection is answered, a HEAD's has no body.
fn answer_of(resp: Resp, head: bool) -> Answer {
    let status = resp.status_code().0;
    let headers = resp.headers().iter().map(|h| (h.field.as_str().as_str().to_string(), h.value.as_str().to_string())).collect();
    let bytes = if head { Vec::new() } else { resp.into_reader().into_inner() };
    (status, headers, bytes)
}

/// What a host says when its threads are all taken and its queue is full, or a request waited too long
/// for one (#117): nothing was done, send it again.
pub(crate) fn host_busy() -> Answer {
    answer_of(json_response_private(503, &json!({ "error": "This server is answering as many requests as it can just now, so this one was not answered. Send it again in a moment." })).with_header(header("Retry-After", "2")), false)
}

/// The most JSON-RPC messages one POST to `/mcp` may hold.
const MAX_BATCH: usize = 100;

/// What a request for the notification stream is told before one opens: a page on another site is
/// refused, and with streams or sessions off (#116) there is none, 405. `None`: one may open.
fn stream_refused(asked: &Asked, ctx: &Ctx) -> Option<Resp> {
    if !origin_matches(asked) {
        return Some(json_response(403, &json!({ "error": "cross-site requests are refused: the Origin does not match the Host" })));
    }
    if !ctx.mcp.streams_on() {
        return Some(json_response(405, &json!({ "error": NO_STREAMS })).with_header(header("Allow", ctx.mcp.allow())));
    }
    None
}

/// The accept loop: a thread per request, as always. Once stopping, it keeps taking what the
/// connections open at the stop still send, until nothing is being answered and nothing came for
/// `quiet`, or the wait runs out.
fn accept_loop(server: Arc<Server>, reg: Arc<Mutex<Registry>>, ctx: Arc<Ctx>, draining: Arc<Draining>) {
    let mut last = Instant::now();
    // the port connections come in on, to find a connection by (`time_out_reads`)
    let port = server.server_addr().to_ip().map(|a| a.port());
    loop {
        let stopping = *draining.stopping.lock().unwrap_or_else(|e| e.into_inner());
        let got = match stopping {
            None => server.recv().map(Some),
            Some((since, until)) => {
                let now = Instant::now();
                let idle = *draining.busy.lock().unwrap_or_else(|e| e.into_inner()) == 0;
                if now >= until || (idle && now.duration_since(last.max(since)) >= draining.quiet) {
                    break;
                }
                server.recv_timeout(Duration::from_millis(20))
            }
        };
        match got {
            Ok(Some(req)) => {
                last = Instant::now();
                let (reg, ctx, busy) = (Arc::clone(&reg), Arc::clone(&ctx), Busy::new(&draining));
                // a thread per request: a slow or stalled client holds its own thread, not the server
                let _ = std::thread::Builder::new().stack_size(REQUEST_STACK).spawn(move || {
                    let _busy = busy;
                    within(&reg, &ctx, || handle(req, &reg, &ctx, port));
                });
            }
            Ok(None) => {}
            // the listener closed: by `stop` (then keep draining), or by itself (the server ends)
            Err(_) if draining.stopping.lock().unwrap_or_else(|e| e.into_inner()).is_some() => {}
            Err(_) => break,
        }
    }
}

/// What one request runs inside, however it came, from its first byte to its answer sent: what it
/// emits is told to the host once it is answered (#74).
fn within<T>(reg: &Arc<Mutex<Registry>>, ctx: &Ctx, f: impl FnOnce() -> T) -> T {
    // lane B: rule functions (the ones `app(…)` may call during this request, #114)
    let f = || crate::rules::with_app_functions(Some(&ctx.functions), f);
    match &ctx.events {
        Some(hook) => crate::events::scoped(Some(hook), Some(space_namer(Arc::clone(reg))), f),
        None => f(),
    }
}

/// A space's id for a host's event, from its folder, as the server's addresses name it
/// (`/s/<id>/`): looked up once the request is done, with no other lock held.
fn space_namer(reg: Arc<Mutex<Registry>>) -> crate::events::Namer {
    Arc::new(move |root: &Path| {
        let r = lock(&reg);
        if let Some(s) = r.spaces.values().find(|s| s.dir == root) {
            return Some(s.id.clone());
        }
        let real = root.canonicalize().ok()?;
        r.spaces.values().find(|s| s.dir.canonicalize().ok().as_ref() == Some(&real)).map(|s| s.id.clone())
    })
}

/// What a running space is made of, apart from how its requests reach it: the program's
/// `lorefile serve`, the library's `Server` (`api::setup_of`) and a host's spaces start from one.
pub struct Setup {
    pub reg: Registry,
    pub edit: EditConfig,
    pub login: Login,
    pub flags: OAuthFlags,
    pub tools: crate::mcp::ToolSet,
    /// `--examples` (#57).
    pub examples: bool,
    /// A host's own sign-in (#73); the program sets none.
    pub identify: Option<Identify>,
    pub events: Option<crate::events::Hook>,
    /// The bucket the space is kept in (#110).
    pub home: Option<crate::bucket::Home>,
    // lane A: page
    /// The page's menu links (#112), checked (`menu_link`); none: the page as it is.
    pub menu: Vec<MenuLink>,
    /// The page's own items replaced or hidden (#137), checked (`page_item`); none: as they are.
    pub items: Vec<PageItem>,
    // lane B: rule functions
    /// The functions a guardrail reads with `app("name", …)` (#114); the program gives none.
    pub functions: crate::rules::AppFunctions,
    // lane C: bucket
    // lane E: mcp
    /// Whether `/mcp` hands out sessions and opens notification streams (#116): both, by default.
    pub mcp: McpHttp,
    /// How large an upload may be (#128): today's limits, by default.
    pub uploads: Uploads,
    // lane D: host
    /// The name the app that runs Lorefile inside it gave this space, when a host opened it (#117): what
    /// its sign-in sees as `HostRequest::space`.
    pub host_space: Option<String>,
    /// What AIs read (0.4.23): whether this server counts it, on unless `--no-usage` / `ServeOptions::usage(false)`.
    pub usage: bool,
    /// The team's other tools through this server (`--team-tools`, `ServeOptions::team_tools`); none: there are none.
    #[cfg(feature = "team-tools")]
    pub team_tools: Option<crate::TeamTools>,
}

impl Setup {
    /// The spaces, edit mode and login, with everything else as the program's defaults: OAuth on,
    /// every tool, no examples, no host sign-in, no events, no bucket.
    pub fn new(reg: Registry, edit: EditConfig, login: Login) -> Setup {
        Setup {
            reg,
            edit,
            login,
            flags: OAuthFlags::default(),
            tools: crate::mcp::ToolSet::All,
            examples: false,
            identify: None,
            events: None,
            home: None,
            // lane A: page
            menu: Vec::new(),
            items: Vec::new(),
            // lane B: rule functions
            functions: Default::default(),
            // lane C: bucket
            // lane E: mcp
            mcp: McpHttp::default(),
            uploads: Uploads::default(),
            // lane D: host
            host_space: None,
            usage: true,
            #[cfg(feature = "team-tools")]
            team_tools: None,
        }
    }
}

/// Start the server: bind, build what every request reads, and answer on threads of its own
/// (#38, decisions 2 and 3). It prints nothing: the program's `run` says the start-up lines, and
/// `lorefile::Server` is this in an app. A port that can't be bound is the error.
pub fn start(setup: Setup, host: &str, port: u16) -> Result<Running> {
    start_quiet(setup, host, port, STOP_QUIET)
}

fn start_quiet(setup: Setup, host: &str, port: u16, quiet: Duration) -> Result<Running> {
    let addr = format!("{}:{}", host, port);
    let listener = std::net::TcpListener::bind(&addr).map_err(|e| anyhow::anyhow!("cannot bind {}: {}", addr, e))?;
    let bound = listener.local_addr().map_err(|e| anyhow::anyhow!("cannot bind {}: {}", addr, e))?;
    let gate = listener.try_clone().ok();
    let server = Server::from_listener(listener, None).map_err(|e| anyhow::anyhow!("cannot bind {}: {}", addr, e))?;
    let (reg, ctx, facts) = prepare(setup, Some(host), bound.port().to_string())?;
    let reg = Arc::new(Mutex::new(reg));
    let ctx = Arc::new(ctx);
    usage_timer(&ctx, &reg);
    team_tools_routes::log_timer(&ctx, &reg);
    let server = Arc::new(server);
    let draining = Arc::new(Draining { stopping: Mutex::new(None), busy: Mutex::new(0), quiet });
    let accept = {
        let (server, ctx, draining) = (Arc::clone(&server), Arc::clone(&ctx), Arc::clone(&draining));
        std::thread::Builder::new().name("lorefile-accept".into()).spawn(move || accept_loop(server, reg, ctx, draining)).map_err(|e| anyhow::anyhow!("cannot start the server's thread: {}", e))?
    };
    Ok(Running { server: Some(server), gate, accept: Some(accept), draining, addr: bound, facts, ctx })
}

/// What every request of a running space reads, made from its setup: the spaces, and the rest in a
/// `Ctx`. `bound`: the address a server listens on, a name a request may give as `Host` with no login
/// (a host's spaces have none). `cookie_end`: what the page's cookie name ends with when no bucket
/// names it.
fn prepare(setup: Setup, bound: Option<&str>, cookie_end: String) -> Result<(Registry, Ctx, Facts)> {
    let Setup {
        mut reg,
        edit,
        login,
        flags,
        tools,
        examples,
        identify,
        events,
        home,
        // lane A: page
        menu,
        items,
        // lane B: rule functions
        functions,
        // lane C: bucket
        // lane E: mcp
        mcp,
        uploads,
        // lane D: host
        host_space,
        usage,
        #[cfg(feature = "team-tools")]
        team_tools,
    } = setup;
    let login = &login;
    let flags = &flags;
    let mine = reg.user_spaces().len();
    let fetched = reg.spaces.values().filter(|s| s.downloaded).count();
    let facts = Facts { mine, fetched, shipped: reg.spaces.len() - mine - fetched, single: reg.single, root: reg.root.clone(), named: 0 };
    // named agent tokens (#43): read now, and again whenever the file changes
    let team = Arc::new(team::Live::open(&reg.root));
    let named = tokens::Live::open(&reg.root, Arc::clone(&team));
    let facts = Facts { named: named.count(), ..facts };
    let oauth_off = oauth_off_reason(login, flags);
    let oauth_srv = match (&oauth_off, &login.token) {
        (None, Some(t)) => {
            let link_note = match &login.from {
                Some(TokenFrom::Env) => Some(format!("sign in with the token in {}", TOKEN_ENV)),
                Some(TokenFrom::Flag) => Some("sign in with the token given to --token".to_string()),
                _ => None,
            };
            let cfg = oauth::Config { login: t.clone(), pinned: flags.public_url.clone(), extra_redirects: flags.redirects.clone(), edit_allowed: edit.allow, link_note, shared: home.is_some(), team: Arc::clone(&team) };
            Some(Arc::new(oauth::Server::open(&reg.root, cfg, oauth::Clock::system())))
        }
        _ => None,
    };
    let root_s = std::fs::canonicalize(&reg.root).unwrap_or_else(|_| reg.root.clone()).display().to_string();
    let single = reg.single;

    // with no login, the Host names that may reach it: the bound address (not 0.0.0.0, which is
    // every address) and --allow-host; this machine's own names always
    let mut hosts = login.hosts.clone();
    if let Some(host) = bound.filter(|h| !matches!(*h, "0.0.0.0" | "::" | "[::]")) {
        hosts.extend(allowed_host(host).ok());
    }
    // the team's other tools: refused here when nobody signs in, before anything is served
    #[cfg(feature = "team-tools")]
    let team_tools = {
        let own = hosts.iter().cloned().chain(flags.public_url.as_deref().and_then(|u| u.split("://").nth(1)).map(|h| h.split('/').next().unwrap_or(h).to_string())).collect();
        // `--host` and its port: what a call must never come back to
        let port = bound.and(cookie_end.parse().ok());
        team_tools.map(|set| team_tools_routes::On::new(set, &reg.root, login.token.is_some(), home.is_some(), own, port, host_space.as_deref())).transpose().map_err(|e| anyhow::anyhow!(e))?
    };
    #[cfg(feature = "team-tools")]
    let tools_page = team_tools.is_some();
    #[cfg(not(feature = "team-tools"))]
    let tools_page = false;
    let page_key = Mutex::new(login.token.as_deref().map(|t| page_cookie(t, &read_sign_out(&reg.root))));
    // a request that finds a space's files changed wakes the notification streams (#61)
    let changes = Arc::new(Changes::default());
    {
        let changes = Arc::clone(&changes);
        reg.on_change(Arc::new(move |id: &str| changes.space(id)));
    }
    // a host's callback (#74) never takes a request's thread down with it: its panic is caught
    let events = events.map(|h| {
        let f = h.sink;
        let people = Arc::clone(&team);
        let sink: crate::events::Sink = Arc::new(move |e: &crate::api::Event| {
            let e = who_can_act(e, &people);
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(&e)));
        });
        crate::events::Hook { sink, private: h.private }
    });
    let ctx = Ctx {
        edit,
        root: reg.root.clone(),
        root_s,
        single,
        token: login.token.clone(),
        agent: login.agent.clone(),
        page_key,
        hosts,
        cookie: format!("lorefile-{}", home.as_ref().map(|h| h.mark()).unwrap_or(cookie_end)),
        oauth: oauth_srv,
        oauth_off,
        tokens: named,
        team,
        require_review: flags.require_review,
        person_branches: !flags.suggestions_wait,
        tools,
        examples,
        identify,
        ghosts: Mutex::new(HashMap::new()),
        drafts: Mutex::new(Drafts::default()),
        sessions: Mutex::new(Sessions::default()),
        changes,
        streams: Default::default(),
        planes: Mutex::new(HashMap::new()),
        events,
        home,
        token_told: Mutex::new(HashMap::new()),
        // lane A: page
        page: menu_page(&menu, &items, tools_page).map_err(|e| anyhow::anyhow!(e))?,
        page_frames: page_frames(&menu, &items),
        // lane B: rule functions
        functions,
        // lane C: bucket
        // lane E: mcp
        mcp,
        uploads,
        // lane D: host
        host_space,
        usage: usage.then(|| Arc::new(crate::usage::Book::new())),
        #[cfg(feature = "team-tools")]
        team_tools,
    };
    Ok((reg, ctx, facts))
}

/// An event as it is told (access per space, Part 7): who a suggestion or a review waits for (`waits_for`) names
/// only people who can accept in its space, so nobody is told of, or emailed about, something they can't open or
/// act on. A name that is nobody on the team ("Sales lead", the owner's typed name) stays, as the ontology says it.
fn who_can_act(e: &crate::api::Event, team: &team::Live) -> crate::api::Event {
    use crate::api::Event;
    let mut e = e.clone();
    let space = e.space().unwrap_or("").to_string();
    if let Event::ProposalCreated { waits_for, .. } | Event::ReviewAsked { waits_for, .. } = &mut e {
        waits_for.retain(|n| match team.named(n) {
            Some(p) => team.access_of(&p.id).and_then(|a| a.role_in(&space)).is_some_and(|r| r >= Role::Editor),
            None => true,
        });
    }
    e
}

/// `open`: the page address the start-up line links to (`/s/%40airport/` after the first run
/// picked an example); `None` is the page's root, which lands on your first space. `events_said`:
/// the start-up line's words for the host's events.
pub fn run(setup: Setup, host: &str, port: u16, open: Option<String>, events_said: Option<String>) -> Result<()> {
    // what the start-up lines say, kept before the server takes its setup
    let (edit, login, flags, tools) = (setup.edit, setup.login.clone(), setup.flags.clone(), setup.tools.clone());
    let running = start(setup, host, port)?;
    let f = &running.facts;
    let (mine, fetched, shipped) = (f.mine, f.fetched, f.shipped);
    // the address to open from this machine: 0.0.0.0 listens everywhere, 127.0.0.1 reaches it
    let shown = if host == "0.0.0.0" || host == "::" || host == "[::]" { "127.0.0.1".to_string() } else { host.to_string() };
    let base = format!("http://{}:{}", shown, port);
    let page = format!("{}{}", base, open.as_deref().unwrap_or("/"));
    let examples = match (shipped, fetched) {
        (0, 0) => String::new(),
        (n, 0) => format!(", plus {} shipped examples", n),
        (n, f) => format!(", plus {} shipped examples and {} downloaded", n, f),
    };
    let what = if f.single { format!("one ontology folder, {}{}", f.root.display(), examples) } else { format!("{} space{} of yours in {}{}", mine, if mine == 1 { "" } else { "s" }, f.root.display(), examples) };
    eprintln!("Lorefile {} · {} · edit mode {}", env!("CARGO_PKG_VERSION"), what, if edit.allow { "on" } else { "off" });
    let mcp_url = format!("{}/mcp", base);
    let named_count = f.named;
    let named_words = |n: usize| if n == 1 { "1 named token".to_string() } else { format!("{} named tokens", n) };
    match (&login.token, &login.from) {
        (Some(t), Some(from)) => {
            let (open, note) = match from {
                TokenFrom::Env => (page.clone(), format!("sign in with the login token in {}", TOKEN_ENV)),
                TokenFrom::Flag => (page.clone(), "sign in with the login token given to --token".to_string()),
                TokenFrom::File(p) => (format!("{}?token={}", page, url_token(t)), format!("(login token from {})", p.display())),
                TokenFrom::New(p) => (format!("{}?token={}", page, url_token(t)), format!("(first run: login token saved to {})", p.display())),
                TokenFrom::Unsaved(p, e) => (format!("{}?token={}", page, url_token(t)), format!("(could not save the login token to {}: {}; it lasts until the server stops)", p.display(), e)),
            };
            // one line for all the sign-in's files, when there is something to say of them
            let told: Vec<Told> = login.told.iter().cloned().chain(running.ctx.tokens.told()).chain(running.ctx.team.told()).chain(running.ctx.oauth.iter().flat_map(|o| o.told.clone())).collect();
            if let Some(s) = crate::signin::line(&f.root, &told, login.first, login.unsaved.as_deref()) {
                eprintln!("Login   {}", s);
            }
            eprintln!("Open    {}   {}", open, note);
            eprintln!("        the login token is the page's password, where Accept is: never give it to an agent");
            // agents connect with their own token (0.3.6), which can't sign in to the page
            let (agent, agent_note) = match (&login.agent, &login.agent_from) {
                (Some(_), Some(TokenFrom::Env)) => (format!("${}", AGENT_TOKEN_ENV), format!("(the agent token in {})", AGENT_TOKEN_ENV)),
                (Some(_), Some(TokenFrom::Flag)) => ("<the token given to --agent-token>".to_string(), "(the agent token given to --agent-token)".to_string()),
                (Some(a), Some(TokenFrom::File(p))) => (a.clone(), format!("(agent token from {})", p.display())),
                (Some(a), Some(TokenFrom::New(p))) => (a.clone(), format!("(agent token made and saved to {})", p.display())),
                (Some(a), Some(TokenFrom::Unsaved(p, e))) => (a.clone(), format!("(could not save the agent token to {}: {}; it lasts until the server stops)", p.display(), e)),
                _ => ("<agent token>".to_string(), String::new()),
            };
            eprintln!("Agents  {}   Authorization: Bearer {}   {}", mcp_url, agent, agent_note);
            eprintln!("        claude mcp add --transport http lorefile {} --header \"Authorization: Bearer {}\"", mcp_url, agent);
            let people = running.ctx.team.names();
            if !people.is_empty() {
                eprintln!("Team    {} can sign in to the page, and accept, with a link of their own: {}. Is one of them a stranger? lorefile team remove <name>", if people.len() == 1 { "1 person".to_string() } else { format!("{} people", people.len()) }, people.join(", "));
                if running.ctx.team.any_limited() {
                    eprintln!("        some open some spaces only, each with a role (lorefile team list); their AI apps follow them");
                }
            }
            if named_count > 0 {
                eprintln!("Tokens  {} (lorefile token list); the agent token above is the owner's, with full rights", named_words(named_count));
            }
            if t.chars().count() < MIN_AGENT_TOKEN {
                eprintln!("Warning: the login token is shorter than {} characters, so it is easy to guess; `openssl rand -base64 32` makes a good one (an agent token that short is refused)", MIN_AGENT_TOKEN);
            }
        }
        _ => {
            eprintln!("Open    {}", page);
            eprintln!("Login   off (--no-auth): anyone who can reach this port can read these spaces{}", if edit.allow { " and, with edit mode on, change them" } else { "" });
            let mut names: Vec<String> = vec!["localhost".into(), "127.0.0.1".into(), "[::1]".into()];
            names.extend(login.hosts.iter().cloned());
            if !matches!(host, "0.0.0.0" | "::" | "[::]") && !is_loopback(host) {
                names.extend(allowed_host(host).ok());
            }
            eprintln!("Hosts   answers only to {} (--allow-host <name> adds the name a proxy or Docker uses)", names.join(", "));
            eprintln!("MCP     {}", mcp_url);
            eprintln!("        claude mcp add --transport http lorefile {}", mcp_url);
            if named_count > 0 {
                eprintln!("Tokens  {} {} not used: with --no-auth every caller is the owner", named_words(named_count), if named_count == 1 { "is" } else { "are" });
            }
            // access per space means nothing without a sign-in (Part 13, watch 1)
            if running.ctx.team.any_limited() {
                eprintln!("Access  not used: the team's file says who opens which space, and with --no-auth everybody is the owner of every space");
            }
        }
    }
    // the working copy of a space kept in a bucket is this server's alone to write (#110)
    if running.ctx.home.is_none() {
        eprintln!("        or over stdio on this machine: lorefile mcp --dir {}", f.root.display());
    }
    // a small tool set (#40): what every agent is offered, unless a named token has its own
    if tools != crate::mcp::ToolSet::All {
        let names: Vec<String> = match &tools {
            crate::mcp::ToolSet::Core => crate::mcp::CORE_TOOLS.iter().map(|t| t.to_string()).collect(),
            crate::mcp::ToolSet::Stable => crate::mcp::STABLE_TOOLS.iter().map(|t| t.to_string()).collect(),
            crate::mcp::ToolSet::Only(n) => n.clone(),
            crate::mcp::ToolSet::All => Vec::new(),
        };
        let lead = match &tools {
            crate::mcp::ToolSet::Only(_) => String::new(),
            t => format!("{}: ", t.words()),
        };
        eprintln!("Tools   {}{} (--tools)", lead, names.join(", "));
    }
    for (i, l) in team_tools_routes::start_lines(&running.ctx).iter().enumerate() {
        eprintln!("{}{}", if i == 0 { "MCPs    " } else { "        " }, l);
    }
    match (&running.ctx.oauth, &running.ctx.oauth_off) {
        (Some(o), _) => {
            let n = o.connection_count();
            let count = if n == 0 { "no connections yet".to_string() } else { plural_word(n, "connection") };
            match o.pinned() {
                Some(pin) => eprintln!("OAuth   on at {} only (--public-url): give ChatGPT or Claude {}/mcp · {}", pin, pin, count),
                None => eprintln!("OAuth   on for any HTTPS address that reaches this server (a tunnel or a proxy): give ChatGPT or Claude <that address>/mcp · {}", count),
            }
            if o.dropped > 0 {
                eprintln!("        the login token changed: {} {} disconnected", plural_word(o.dropped, "connection"), if o.dropped == 1 { "was" } else { "were" });
            }
            if let Some(e) = &o.load_error {
                eprintln!("        {}", e);
            }
        }
        (None, Some((_, why))) => eprintln!("OAuth   {}{}", why, if flags.public_url.is_some() { "; --public-url is not used" } else { "" }),
        (None, None) => {}
    }
    if let Some(said) = events_said {
        eprintln!("Events  {}", said);
    }
    if let Some(home) = &running.ctx.home {
        eprintln!("Bucket  {}", home.line());
        if [&login.from, &login.agent_from].iter().any(|f| !matches!(f, None | Some(TokenFrom::Env) | Some(TokenFrom::Flag))) {
            eprintln!("        the login token and the agent token are only on this server: set {} and {}, so a server that takes its place has the same ones", TOKEN_ENV, AGENT_TOKEN_ENV);
        }
    }
    if flags.require_review {
        eprintln!("Review  required: another person accepts every change before it is on main (Undo and grades excepted)");
    }
    if edit.allow {
        let commits = match edit.policy {
            edit::CommitPolicy::Auto => " and saves each change to the space's git history (a space inside another repository stays uncommitted)",
            edit::CommitPolicy::Always => " and commits each change (--commit-edits)",
            edit::CommitPolicy::Never => " (changes stay uncommitted: --no-commit-edits)",
        };
        if flags.require_review {
            eprintln!("Edit    on: edits on the page wait on drafts, and what agents suggest waits too, until another person accepts");
        } else {
            eprintln!("Edit    on: the page and agents write YAML into the spaces{}", commits);
        }
    } else {
        eprintln!("Edit    off (start with --allow-edit to edit from the page)");
    }
    // answer until the listener fails, as always
    running.wait();
    Ok(())
}

/// What every request handler needs besides the registry.
struct Ctx {
    edit: EditConfig,
    /// The folder served, where `.lorefile/` is.
    root: PathBuf,
    root_s: String,
    single: bool,
    /// The login token; `None` with `--no-auth`.
    token: Option<String>,
    /// The agent token (0.3.6): `/mcp` takes it, the page never does.
    agent: Option<String>,
    /// The page cookie's value, derived from the login token (`page_cookie`); Sign out changes it.
    page_key: Mutex<Option<String>>,
    /// With no login, the `Host` names besides this machine's own that may reach it (`host_allowed`).
    hosts: Vec<String>,
    /// The page's cookie name, `lorefile-<port>`; with a bucket the same on each of its servers (#110).
    cookie: String,
    /// The OAuth sign-in for connectors; `None` when it is off.
    oauth: Option<Arc<oauth::Server>>,
    /// Why it is off: a word for the page and the start-up line's words.
    oauth_off: Option<(&'static str, String)>,
    /// Named agent tokens (#43), from `.lorefile/tokens.json`: they open `/mcp` and nothing else.
    tokens: tokens::Live,
    /// The people (#108), from `.lorefile/team.json`: each opens the page as themselves.
    team: Arc<team::Live>,
    /// `--require-review` (#108).
    require_review: bool,
    /// My branch (specs/2026-12-15-my-branch.md): a person's own AI saves to their branch; off with
    /// `--suggestions-wait` (`ServeOptions::person_branches(false)`).
    person_branches: bool,
    /// The tools every agent is offered (`--tools`, #40), unless a named token has its own.
    tools: crate::mcp::ToolSet,
    /// `--examples` (#57): a `core` caller is offered the built-in examples too.
    examples: bool,
    /// A host's own sign-in (#73, the library's `ServeOptions::identify`): asked first about every
    /// request to `/mcp`, and about every request of the page (#113, `ask_host`). The program sets none.
    identify: Option<Identify>,
    /// The page with the app's menu links and items in it (#112, #137, `menu_page`); `None`: the page
    /// as it is.
    page: Option<String>,
    /// Whether the page shows a page of the app's inside itself (#136, `page_frames`).
    page_frames: bool,
    /// The home page's ghosts of waiting proposals, by space, proposal and the space's files,
    /// so a refresh does not compile them again.
    ghosts: Mutex<HashMap<String, Json>>,
    /// Each space's drafts and each person's draft view (`Drafts`).
    drafts: Mutex<Drafts>,
    /// MCP sessions over HTTP (`Mcp-Session-Id`, #61): whose each is, the name its agent gave in
    /// `initialize`, and what it last read of each space.
    sessions: Mutex<Sessions>,
    /// Whether `/mcp` hands out sessions and opens notification streams (#116).
    mcp: McpHttp,
    /// How large an upload may be (#128).
    uploads: Uploads,
    /// The app's name for this space, when a host opened it (#117): `HostRequest::space`.
    host_space: Option<String>,
    /// What wakes the notification streams (#61), and what a host's events can wait on (#74).
    changes: Arc<Changes>,
    /// The notification streams open now: `MAX_STREAMS` in all, `MAX_STREAMS_EACH` for one token
    /// or connection.
    streams: Mutex<Streams>,
    /// Each space's whole plane, kept with the version it was worked out for: a large space's
    /// first plane, its areas and entities by name, and the List's pages are all cut from it.
    planes: Mutex<HashMap<String, (String, Arc<Json>)>>,
    /// The host's events (#74): `ServeOptions::on_event`, `--events-log`, `--events-webhook`. Each
    /// request collects what it emits and tells it here once its answer is sent (`accept_loop`).
    events: Option<crate::events::Hook>,
    /// The bucket the space is kept in (`--bucket`, #110): then every answer goes through `kept_answer`.
    home: Option<crate::bucket::Home>,
    /// When `token_used` was last told for each named token or connection: at each session's
    /// first request, else at most every `tokens::USE_SAVE_EVERY` seconds.
    token_told: Mutex<HashMap<(String, String), Instant>>,
    // lane B: rule functions
    /// The functions a guardrail reads with `app("name", …)` (#114), set for each request by `within`.
    functions: crate::rules::AppFunctions,
    /// What AIs read (0.4.23): each space's counts, kept in memory and written now and then; `None` with
    /// `--no-usage`.
    usage: Option<Arc<crate::usage::Book>>,
    /// The team's other tools (`--team-tools`); none: no page, no tool and no key of theirs.
    #[cfg(feature = "team-tools")]
    team_tools: Option<team_tools_routes::On>,
}

/// What AIs read (0.4.23): once a minute, the counts that waited 10 minutes are written (a bucket gets them with one
/// save), so a server stopped without warning, or an instance recycled while nobody asks, loses at most about 10
/// minutes of them. The thread ends with the server, or when a host closes the space.
fn usage_timer(ctx: &Arc<Ctx>, reg: &Arc<Mutex<Registry>>) {
    if ctx.usage.is_none() {
        return;
    }
    let (weak, reg) = (Arc::downgrade(ctx), Arc::downgrade(reg));
    let tick = ctx.usage.as_ref().map(|b| b.tick()).unwrap_or(std::time::Duration::from_secs(60));
    let _ = std::thread::Builder::new().name("lorefile-usage".into()).spawn(move || loop {
        std::thread::sleep(tick);
        let (Some(ctx), Some(reg)) = (weak.upgrade(), reg.upgrade()) else { return };
        let Some(book) = ctx.usage.as_ref() else { return };
        match &ctx.home {
            // in the bucket's own save, under its gate, only when something waited. What the save brings in from
            // other servers (a sign-out, a connection removed) is taken in here as a request's look takes it in; a
            // save that doesn't go in puts the folder back, and its counts are counted again.
            Some(home) if book.due() => {
                let taken: std::cell::RefCell<Vec<(PathBuf, crate::usage::Taken)>> = std::cell::RefCell::new(Vec::new());
                let back = || taken.take().into_iter().for_each(|(root, t)| book.put_back(&root, t));
                let told = |moved: crate::bucket::Moved| folder_moved(moved, &reg, &ctx);
                let saved = home.write(&told, |_| {
                    back();
                    *taken.borrow_mut() = book.flush_for_save();
                });
                if saved.is_err() {
                    back();
                }
            }
            Some(_) => {}
            None => drop(book.flush_due()),
        }
    });
}

/// A server stopped, or a space a host closed (0.4.23): what it counted and has not written yet is written, and a
/// bucket gets it with one save.
impl Drop for Ctx {
    fn drop(&mut self) {
        let Some(book) = self.usage.take() else { return };
        let wrote = book.flush_all();
        if let (Some(home), false) = (&self.home, wrote.is_empty()) {
            let _ = home.write(&|_| {}, |_| ());
        }
    }
}

impl Ctx {
    /// The page cookie's value now; `None` with `--no-auth`.
    fn page_key(&self) -> Option<String> {
        self.page_key.lock().map(|k| k.clone()).unwrap_or_else(|e| e.into_inner().clone())
    }

    /// The person a typed name would be taken for. With `--no-auth` there is no sign-in, so nobody's
    /// name is theirs alone.
    fn person_named(&self, name: &str) -> Option<Person> {
        self.token.as_ref().and_then(|_| self.team.named(name))
    }

    /// Everybody signed in with the login token counts as one person, the owner, whatever name they
    /// type: once there are people to tell apart, or a review is required.
    fn one_owner(&self) -> bool {
        self.token.is_some() && (self.require_review || self.team.any())
    }

    /// Sign out (polish after the 0.3.6 re-check): the cookie every browser holds stops working, a copy
    /// of it too, and the new one lasts through a restart. A failed save keeps it until the server stops.
    fn sign_out(&self) {
        let Some(login) = &self.token else { return };
        let Ok(value) = new_token() else { return };
        if let Err(e) = write_sign_out(&self.root, &value) {
            crate::notice(&format!("warn  signed out, but {} could not be saved ({}): after a restart, cookies from before work again", sign_out_file(&self.root).display(), e));
        }
        let key = page_cookie(login, &value);
        match self.page_key.lock() {
            Ok(mut k) => *k = Some(key),
            Err(e) => *e.into_inner() = Some(key),
        }
    }
}

/// At most this many MCP sessions over HTTP are kept; past it, the one used longest ago goes.
const MAX_SESSIONS: usize = 10_000;

/// At most this many sessions for one named token or OAuth connection; past it, its own session
/// used longest ago goes, so one caller's flood of `initialize` never ends another's session.
/// The owner has no share of its own: only `MAX_SESSIONS`.
const MAX_SESSIONS_EACH: usize = 200;

/// At most this many notification streams are open at once: each holds a thread.
const MAX_STREAMS: usize = 32;

/// At most this many streams for one named token or OAuth connection, so one caller can't hold
/// them all. The owner has no share of its own: only `MAX_STREAMS`.
const MAX_STREAMS_EACH: usize = 4;

/// What the stream past `MAX_STREAMS` is told (503).
const STREAMS_FULL: &str = "this server holds 32 notification streams; close one, or ask without a stream: every answer carries a note when files changed";

/// What a token's or connection's stream past `MAX_STREAMS_EACH` is told (503).
const STREAMS_FULL_EACH: &str = "this token or connection already holds 4 notification streams; close one, or ask without a stream: every answer carries a note when files changed";

/// A session id this caller has no session under (404, as MCP says): the client starts again.
const UNKNOWN_SESSION: &str = "no such MCP session here: it ended, the server restarted, or it belongs to another connection. Send initialize without an Mcp-Session-Id to start a new one";

/// `GET /mcp` that does not ask for the stream (405): an old client's probe reads where the stream is.
const NO_STREAM_ASKED: &str = "GET /mcp opens a session's notification stream: send Accept: text/event-stream with the Mcp-Session-Id that initialize gave. POST JSON-RPC messages to /mcp";

/// `GET /mcp` on a server that opens no notification stream (#116): 405, as MCP says.
const NO_STREAMS: &str = "this server opens no notification stream on GET /mcp: POST each JSON-RPC message to /mcp";

/// A notification stream sends a keep-alive comment this often, so proxies keep it open, and
/// checks that its session, token or connection still stands. It reads no file: a change reaches
/// it only through a request that read the changed files (`Changes`).
const STREAM_TICK: Duration = Duration::from_secs(15);

/// A notification stream ends after this long; the client opens another.
const STREAM_LIFE: Duration = Duration::from_secs(24 * 3600);

/// The one notification a stream carries.
const LIST_CHANGED: &str = r#"{"jsonrpc":"2.0","method":"notifications/resources/list_changed"}"#;

/// `STREAM_TICK`, or in a debug build `LOREFILE_TEST_STREAM_TICK_MS`, so a test need not wait
/// 15 seconds for a keep-alive (as `LOREFILE_TEST_PORT` moves the first run's port).
fn stream_tick() -> Duration {
    #[cfg(debug_assertions)]
    if let Some(ms) = std::env::var("LOREFILE_TEST_STREAM_TICK_MS").ok().and_then(|v| v.parse::<u64>().ok()).filter(|ms| *ms > 0) {
        return Duration::from_millis(ms);
    }
    STREAM_TICK
}

/// Whom an MCP session over HTTP belongs to (#61): the owner, a named token (its name and when it
/// was made), or an OAuth connection (its id). Never the bearer itself: an OAuth access token
/// changes when it is refreshed, mid-session. A token revoked and made again under the same name
/// in the same second is the same holder: only the new token's owner could use the old session,
/// and only with its id.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Holder {
    Owner,
    Token(String, i64),
    Connection(String),
    /// A caller a host verified (#73): who verified it and its name.
    Host(String, String),
}

impl Holder {
    fn of(who: &Caller) -> Holder {
        match who {
            Caller::Owner => Holder::Owner,
            Caller::Token(g) => Holder::Token(g.name.clone(), g.created),
            Caller::Connection(g) => Holder::Connection(g.id.clone()),
            Caller::Host(g) => Holder::Host(g.verified_by.clone(), g.name.clone()),
        }
    }

    /// Still let in: a named token not revoked (by the page, or `lorefile token revoke` from
    /// another process, seen once `tokens.json` changed), a connection not disconnected.
    fn alive(&self, ctx: &Ctx) -> bool {
        match self {
            Holder::Owner => true,
            Holder::Token(name, made) => ctx.tokens.has(name, *made),
            Holder::Connection(id) => ctx.oauth.as_ref().is_some_and(|o| o.alive(id)),
            // the host is asked again at each request; between them its session stands
            Holder::Host(..) => true,
        }
    }
}

/// One MCP session over HTTP, from `initialize` until `DELETE /mcp`, a restart or the cap: in
/// memory only, a cache of what one client last saw (nothing on disk).
struct Session {
    holder: Holder,
    /// The name the agent gave in `initialize`: an agent on the agent token is named by it in
    /// proposals and history.
    client: Option<String>,
    /// Each space's fingerprint as this session last read it (`Hub::seen`).
    seen: HashMap<String, crate::spaces::Fingerprint>,
    /// The files changed since its last call and no tool answer has said so yet (`Hub::changed`).
    pending: bool,
    /// Its last request: past the cap, the session used longest ago goes.
    last: Instant,
}

/// The sessions by id: at most `MAX_SESSIONS`, and `MAX_SESSIONS_EACH` for one token or connection.
#[derive(Default)]
struct Sessions(HashMap<String, Session>);

impl Sessions {
    fn add(&mut self, id: String, s: Session) {
        // a token or connection over its share loses its own oldest session, never another caller's
        if s.holder != Holder::Owner {
            while self.0.values().filter(|o| o.holder == s.holder).count() >= MAX_SESSIONS_EACH {
                let Some(oldest) = self.0.iter().filter(|(_, o)| o.holder == s.holder).min_by_key(|(_, o)| o.last).map(|(k, _)| k.clone()) else { break };
                self.0.remove(&oldest);
            }
        }
        self.0.insert(id, s);
        while self.0.len() > MAX_SESSIONS {
            let Some(oldest) = self.0.iter().min_by_key(|(_, s)| s.last).map(|(k, _)| k.clone()) else { break };
            self.0.remove(&oldest);
        }
    }

    /// The session `id`, if it is `holder`'s: another caller's session is unknown to this one.
    fn mine(&mut self, id: &str, holder: &Holder) -> Option<&mut Session> {
        self.0.get_mut(id).filter(|s| &s.holder == holder)
    }

    /// `DELETE /mcp`: end `holder`'s session `id`; `false` when it has none under that id.
    fn end(&mut self, id: &str, holder: &Holder) -> bool {
        if self.mine(id, holder).is_none() {
            return false;
        }
        self.0.remove(id).is_some()
    }
}

/// What wakes the notification streams (#61): a count per space, raised each time a request (any
/// session's, or the page's) finds the space's files changed and keeps the new state, or saves it
/// (`Registry::on_change`); and a count for what else may end a stream (a session ended, a token
/// revoked, a connection disconnected). Nothing watches files: a change is learned only from a
/// request that read the changed files, so on a quiet server a stream says nothing until one
/// comes. A host's events (#74) can wait on the same counts.
#[derive(Default)]
struct Changes {
    counts: Mutex<ChangeCounts>,
    cond: std::sync::Condvar,
}

#[derive(Default, Clone)]
struct ChangeCounts {
    /// Everything counted so far: what a waiter compares.
    total: u64,
    /// Each space's new states so far.
    spaces: HashMap<String, u64>,
    /// The rest so far.
    other: u64,
    /// The server is stopping: every stream ends.
    stopping: bool,
}

impl Changes {
    fn lock(&self) -> std::sync::MutexGuard<'_, ChangeCounts> {
        self.counts.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn bump(&self, f: impl FnOnce(&mut ChangeCounts)) {
        {
            let mut c = self.lock();
            c.total += 1;
            f(&mut c);
        }
        self.cond.notify_all();
    }

    /// A new state of space `id` was kept.
    fn space(&self, id: &str) {
        self.bump(|c| *c.spaces.entry(id.to_string()).or_default() += 1);
    }

    /// Something besides a space changed that may end a stream.
    fn other(&self) {
        self.bump(|c| c.other += 1);
    }

    fn stop(&self) {
        self.bump(|c| c.stopping = true);
    }

    fn now(&self) -> ChangeCounts {
        self.lock().clone()
    }

    /// The counts once something was counted after `since` (a `total`), the server stops, or
    /// `timeout` passed.
    fn wait(&self, since: u64, timeout: Duration) -> ChangeCounts {
        let c = self.lock();
        let (c, _) = self.cond.wait_timeout_while(c, timeout, |c| c.total == since && !c.stopping).unwrap_or_else(|e| e.into_inner());
        c.clone()
    }
}

/// Who is calling `/mcp`: the owner (the agent token, Claude Code's header), a named agent token
/// (#43), a connection that signed in with OAuth, or a caller the host's own sign-in verified
/// (#73, `ServeOptions::identify`).
enum Caller {
    Owner,
    Token(tokens::Grant),
    Connection(oauth::Grant),
    Host(HostGrant),
}

/// What a host's sign-in hook sees of a request to `/mcp` (#73, decision 3), or of the page's (#113): its method, its path
/// and its headers, never its body and never one of Lorefile's own tokens (the agent token, the
/// login token, a named token, an OAuth token: an `Authorization` that carries one is left out, and
/// so is the page's cookie). The library's `HostRequest` reads it.
pub struct HostAsk<'a> {
    pub method: &'a str,
    pub path: &'a str,
    pub headers: Vec<(String, String)>,
    /// The space a host was asked for, by the app's name for it (#117); `None` on a server.
    pub space: Option<&'a str>,
}

/// A caller a host's sign-in verified (#73): its name, who verified it and when, and what it may
/// do, as a named token's grant says it. On the page it is a person by that name (#113, `HostMe`).
#[derive(Debug, Clone)]
pub struct HostGrant {
    pub name: String,
    pub verified_by: String,
    pub at: String,
    /// The sign-in that names this caller as the person `name` (`Verified::person_of`, My branch): what it
    /// saves goes to that person's branch. `None`: not known to be a person.
    pub person_of: Option<String>,
    pub level: tokens::Level,
    pub private: bool,
    pub tools: Option<crate::mcp::ToolSet>,
    /// The spaces it reaches (#78), by id; `None`: every space.
    pub spaces: Option<Vec<String>>,
    /// Which spaces its person opens, and as what (`HostCaller::access`, access per space); `None`: every space.
    pub access: Option<Access>,
    /// Who it is to the team's other tools, as the app says; None: nobody.
    #[cfg(feature = "team-tools")]
    pub team_tools: Option<crate::TeamToolsCaller>,
}

impl HostGrant {
    /// `agent via MCP (host "acme-sign-in")`: the author in proposals and history, before the
    /// caller's name (`… as support-agent`, #68). The quote marks can't come from a `verified_by`, whose
    /// characters are a-z, 0-9, `-`, `_` and `.`.
    pub fn label(&self) -> String {
        format!("{} (host \"{}\")", crate::mcp::VIA, self.verified_by)
    }
}

/// A host's sign-in hook, as the server holds it (#73): `None` lets the request through to the
/// agent token, the named tokens and OAuth; `Err` refuses it with the host's words (a tool set
/// that doesn't read).
pub type Identify = Arc<dyn Fn(&HostAsk) -> Option<Result<HostGrant, String>> + Send + Sync>;


/// What a read-only host caller is told when it calls a propose tool (#73).
const HOST_READ_ONLY: &str = "this caller may only read: the app that signed it in made it so";

/// One of Lorefile's own tokens, which a host's hook never sees: the agent token, the login token,
/// and anything with the prefix of a named token or an OAuth token or client.
fn lorefile_bearer(given: &str, ctx: &Ctx) -> bool {
    ctx.agent.as_deref().is_some_and(|a| same_token(given, a)) || ctx.token.as_deref().is_some_and(|t| same_token(given, t)) || [tokens::PREFIX, team::PREFIX, "lfa_", "lfr_", "lfc_", "lfs_"].iter().any(|p| given.starts_with(p))
}

/// The request as a host's hook sees it (`HostAsk`): every header but an `Authorization` that
/// carries one of Lorefile's own tokens, and the page's cookie taken out of `Cookie`.
fn host_ask<'a>(req: &Asked, ctx: &'a Ctx, method: &'a str, path: &'a str) -> HostAsk<'a> {
    let mut headers = Vec::new();
    for h in &req.headers {
        let (name, value) = (h.field.as_str().as_str().to_string(), h.value.as_str().to_string());
        if name.eq_ignore_ascii_case("Authorization") {
            let own = value.trim().split_once(' ').is_some_and(|(scheme, rest)| scheme.eq_ignore_ascii_case("bearer") && lorefile_bearer(rest.trim(), ctx));
            if own {
                continue;
            }
        }
        if name.eq_ignore_ascii_case("Cookie") {
            let kept: Vec<&str> = value.split(';').map(str::trim).filter(|p| !p.is_empty() && p.split_once('=').is_none_or(|(k, _)| k.trim() != ctx.cookie)).collect();
            if !kept.is_empty() {
                headers.push((name, kept.join("; ")));
            }
            continue;
        }
        headers.push((name, value));
    }
    HostAsk { method, path, headers, space: ctx.host_space.as_deref() }
}

/// The host's sign-in first (#73), then the agent token, a named token, and an OAuth access token
/// issued for exactly this MCP address on the public address this request came through. The login
/// token is the page's password and is not taken here (0.3.6): an agent that holds it could sign in
/// to the page and accept. With `--no-auth` everyone is the owner, so a named token means nothing
/// there. `Err`: the host's hook answered with something the server can't take.
fn caller(req: &Asked, ctx: &Ctx, public: Option<&str>, space: Option<&str>, method: &str, path: &str) -> Result<Option<Caller>, String> {
    if let Some(identify) = &ctx.identify {
        if let Some(answer) = identify(&host_ask(req, ctx, method, path)) {
            return answer.map(|g| Some(Caller::Host(g)));
        }
    }
    if ctx.token.is_none() {
        return Ok(Some(Caller::Owner));
    }
    let Some(given) = bearer(req) else { return Ok(None) };
    if ctx.agent.as_deref().is_some_and(|a| same_token(&given, a)) {
        return Ok(Some(Caller::Owner));
    }
    if let Some(g) = ctx.tokens.check(&given) {
        // a key-making key reads no space (customer keys, Part 3.2): it is sent to /api/keys only
        if g.makes_keys {
            return Err(MAKER_ON_MCP.to_string());
        }
        return Ok(Some(Caller::Token(g)));
    }
    let (Some(o), Some(origin)) = (ctx.oauth.as_ref(), public) else { return Ok(None) };
    let resource = match space {
        None => oauth::Resource::All,
        Some(id) => oauth::Resource::Space(id.to_string()),
    };
    Ok(o.check(&given, origin, &resource).map(Caller::Connection))
}

fn reply_response(r: oauth::Reply) -> Resp {
    let mut resp = Response::from_string(r.body).with_status_code(StatusCode(r.status));
    for (k, v) in &r.headers {
        if let Ok(h) = Header::from_bytes(k.as_bytes(), v.as_bytes()) {
            resp = resp.with_header(h);
        }
    }
    resp
}

/// Settings › Connections: the named tokens (#43). `GET /api/tokens` lists them, never a hash or a
/// token; `POST /api/tokens/<name>/revoke` takes one out, from the page only (its cookie and write
/// header: any bearer is refused). With `--no-auth` they are listed as not used.
/// "Connect my AI" (#108): `POST /api/tokens` with `{"app": "Claude", "level": "propose"}`, by one of the
/// people for an app of their own; the token is in the answer, once. Each sees and revokes their own.
fn tokens_api(req: &Asked, reg: &Mutex<Registry>, ctx: &Ctx, method: &Method, path: &str, body: &Json) -> Resp {
    let answer = |ok: bool| {
        let mut j = ctx.tokens.json(req.me.id());
        j["used"] = json!(ctx.token.is_some());
        if ok {
            j["ok"] = json!(true);
        }
        j
    };
    match method {
        Method::Get if path == "/api/tokens" => json_response_private(200, &answer(false)),
        Method::Post if path == "/api/tokens" => {
            if !write_allowed(req) {
                return json_response_private(403, &json!({ "error": WRITE_REFUSED }));
            }
            let Some(p) = req.me.person() else {
                return json_response_private(403, &json!({ "error": "This makes a token for one of the people's own AI apps. The owner's AI apps use the agent token (Agents › Connect), or one from the command line: lorefile token add." }));
            };
            let level = match str_field(body, "level") {
                "" | "propose" => tokens::Level::Propose,
                "read" => tokens::Level::Read,
                "direct" => tokens::Level::Direct,
                other => return json_response_private(400, &json!({ "error": format!("level is read or propose, not `{}`", other) })),
            };
            match tokens::add_theirs(&ctx.root, p, str_field(body, "app"), level) {
                Ok((name, token)) => {
                    let mut j = answer(true);
                    j["made"] = json!({ "name": name, "token": token });
                    json_response_private(200, &j)
                }
                Err(tokens::Fail::Refused(e)) => json_response_private(400, &json!({ "error": e })),
                Err(tokens::Fail::Io(e)) => json_response_private(500, &json!({ "error": e })),
            }
        }
        // "May use the team's tools", a person's own AI app's switch: Off or Read
        #[cfg(feature = "team-tools")]
        Method::Post if path.ends_with("/team_tools") && ctx.team_tools.is_some() => {
            if !write_allowed(req) {
                return json_response_private(403, &json!({ "error": WRITE_REFUSED }));
            }
            let name = path.strip_prefix("/api/tokens/").and_then(|r| r.strip_suffix("/team_tools")).map(percent_decode).unwrap_or_default();
            let on = match team_tools_word(body) {
                Ok(on) => on,
                Err(no) => return no,
            };
            match tokens::set_team_tools(&ctx.root, &name, req.me.id(), on) {
                Ok(()) => {
                    ctx.changes.other();
                    json_response_private(200, &answer(true))
                }
                Err(e) => json_response_private(400, &json!({ "error": e.to_string() })),
            }
        }
        Method::Post if path.ends_with("/revoke") => {
            if !write_allowed(req) {
                return json_response_private(403, &json!({ "error": WRITE_REFUSED }));
            }
            let name = path.strip_prefix("/api/tokens/").and_then(|r| r.strip_suffix("/revoke")).map(percent_decode).unwrap_or_default();
            if name.is_empty() || name.contains('/') {
                return json_response_private(400, &json!({ "error": "say which token: POST /api/tokens/<name>/revoke" }));
            }
            let id = team_tools_routes::key_id(ctx, &name);
            // in an app the owner is one of its people too: a key of the Tools page is no person's own, and theirs to end
            let of = if team_tools_routes::ends_key(req, ctx, &name) { None } else { req.me.id() };
            match ctx.tokens.revoke(&name, of) {
                Ok(gone) => {
                    // the team's other tools it could use are nobody's now
                    team_tools_routes::key_gone(reg, ctx, &owner_name(req, &Json::Null), &name, &id);
                    // a customer key or a key-making key revoked here is a line in the team's log and an event, as on
                    // `/api/keys`
                    crate::keys::told_gone(&ctx.root, &format!("{} via page", owner_name(req, &Json::Null)), &name, &gone);
                    // the streams of its sessions close now (#61)
                    ctx.changes.other();
                    json_response_private(200, &answer(true))
                }
                Err(e) => json_response_private(400, &json!({ "error": e })),
            }
        }
        _ => json_response(405, &json!({ "error": "method not allowed" })),
    }
}

/// Settings › Team (#108). `GET /api/team`: who is on it; the owner also sees when each was last here.
/// `POST /api/team` with `{"name": "Sam"}` adds a person and answers with their sign-in token, once;
/// `POST /api/team/<name>/remove` ends their sign-in, their AI apps' tokens and their connections.
fn team_api(req: &Asked, reg: &Mutex<Registry>, ctx: &Ctx, method: &Method, path: &str, body: &Json) -> Resp {
    let owner = req.me == Me::Owner;
    let answer = |ok: bool| {
        let mut j = ctx.team.json(owner);
        j["owner"] = json!(owner);
        j["me"] = json!(req.me.person().map(|p| p.name.as_str()));
        j["review_required"] = json!(ctx.require_review);
        // with no login everybody is the owner: there is nobody to tell apart
        j["used"] = json!(ctx.token.is_some());
        // access per space: what a person opens themselves; for the owner, the workspace's spaces, whether
        // anybody is limited (the invite's "Choose spaces and roles" starts open then, decision 3), and the log
        if let Me::Person(p) = &req.me {
            j["mine"] = json!(ctx.team.access_of(&p.id));
        }
        // New space's "who opens it" (Part 10), for whoever may make a space: who opens every space already, with
        // their role, and who could be added
        if ctx.token.is_some() && !matches!(req.me, Me::Host(_)) && req.reach(ctx).may_make_space() {
            let all = ctx.team.everyone();
            let every: Vec<Json> = all.iter().filter_map(|(p, a)| a.every_role().map(|r| json!({ "name": p.name, "role": r.word() }))).collect();
            let others: Vec<&str> = all.iter().filter(|(_, a)| a.every_role().is_none()).map(|(p, _)| p.name.as_str()).collect();
            j["new_space"] = json!({ "every": every, "others": others });
        }
        if owner {
            j["spaces"] = json!(lock(reg).user_spaces().iter().map(|s| s.id.clone()).collect::<Vec<_>>());
            j["any_limited"] = json!(ctx.team.any_limited());
            j["log"] = json!(team::read_log(&ctx.root, None).into_iter().take(50).collect::<Vec<_>>());
        }
        if ok {
            j["ok"] = json!(true);
        }
        j
    };
    // who a change is by, in the log and its event: the owner's typed name, or "the owner"
    let by = || usable_name(body, req).map(|n| crate::trust::who_said(&n)).filter(|n| !n.is_empty() && n != "a person").unwrap_or_else(|| "the owner".to_string());
    // event: no activity line in a space: who opens what is the workspace's, a line in its team log (team::log)
    let told = |c: &team::Changed| crate::events::emit(&ctx.root, crate::events::access_changed(&c.person.name, &format!("{} via page", by()), &c.spaces, &c.said));
    // the access a body gives, as team.json keeps it: `{"every": {"role": "editor"}}` or `{"spaces": {…}}`; none:
    // every space as an Editor, as before
    let given = |b: &Json| -> Result<Option<Access>, Resp> {
        match b.get("access").filter(|a| !a.is_null()) {
            None => Ok(None),
            Some(a) => serde_json::from_value::<Access>(a.clone()).map(Some).map_err(|e| json_response_private(400, &json!({ "error": format!("access is {{\"every\": {{\"role\": \"editor\"}}}} or {{\"spaces\": {{\"<id>\": {{\"role\": \"reader\"}}}}}}: {}", e) }))),
        }
    };
    let failed = |f: tokens::Fail| match f {
        tokens::Fail::Refused(e) => json_response_private(400, &json!({ "error": e })),
        tokens::Fail::Io(e) => json_response_private(500, &json!({ "error": e })),
    };
    if req.me == Me::Nobody {
        return json_response_private(403, &json!({ "error": "The team is for the page: sign in with a browser." }));
    }
    match method {
        Method::Get if path == "/api/team" => json_response_private(200, &answer(false)),
        Method::Post if !write_allowed(req) => json_response_private(403, &json!({ "error": WRITE_REFUSED })),
        Method::Post if !owner => json_response_private(403, &json!({ "error": OWNER_ONLY })),
        Method::Post if ctx.token.is_none() => json_response_private(409, &json!({ "error": "This server runs with --no-auth, so everybody who reaches it is the owner. Start it with a login to add people." })),
        Method::Post if path == "/api/team" => {
            let name = str_field(body, "name");
            let mine = crate::trust::who_said(&page_by(body));
            if mine != "a person" && team::same_person(&mine, name) {
                return json_response_private(400, &json!({ "error": format!("{} is the name you use yourself, as the owner. Change yours first (press your name at the top), or add a family name or an initial.", mine) }));
            }
            let access = match given(body) {
                Ok(a) => a,
                Err(r) => return r,
            };
            // "Only these" needs at least one tick (Part 3)
            if access.as_ref().and_then(|a| a.spaces()).is_some_and(|l| l.is_empty()) {
                return json_response_private(400, &json!({ "error": "Tick at least one space, or choose Every space." }));
            }
            match team::add_with(&ctx.root, name, access.as_ref(), &by()) {
                Ok((p, token)) => {
                    let opens = access.clone().unwrap_or_else(|| Access::every(Role::Editor));
                    told(&team::Changed { person: p.clone(), spaces: opens.spaces().unwrap_or_default().into_iter().map(|(k, _)| k).collect(), said: format!("added {}: {}", p.name, team::opens_words(&opens)) });
                    let mut j = answer(true);
                    // a draft is kept by its author's name: one that is there becomes this person's
                    let (root, dirs) = {
                        let r = lock(reg);
                        (r.root.clone(), r.user_spaces().iter().map(|s| (s.id.clone(), s.dir.clone())).collect::<Vec<_>>())
                    };
                    j["drafts"] = json!(crate::branch::drafts_of(&root, &dirs, &p.name));
                    j["added"] = json!({ "name": p.name, "token": token, "path": format!("/?token={}", url_token(&token)) });
                    j["notes"] = json!(team_base_notes(ctx, &p));
                    json_response_private(200, &j)
                }
                Err(f) => failed(f),
            }
        }
        Method::Post if path.ends_with("/access") => {
            let name = path.strip_prefix("/api/team/").and_then(|r| r.strip_suffix("/access")).map(percent_decode).unwrap_or_default();
            let access = match given(body) {
                Ok(a) => a,
                Err(r) => return r,
            };
            if access.as_ref().and_then(|a| a.spaces()).is_some_and(|l| l.is_empty()) {
                return json_response_private(400, &json!({ "error": "Tick at least one space, or choose Every space. To take every space away, remove the person." }));
            }
            match team::set_access(&ctx.root, &name, access.as_ref(), &by()) {
                Ok(c) => {
                    told(&c);
                    // their AI apps' streams look again now
                    ctx.changes.other();
                    let mut j = answer(true);
                    j["said"] = json!(c.said);
                    j["notes"] = json!(team_base_notes(ctx, &c.person));
                    json_response_private(200, &j)
                }
                Err(f) => failed(f),
            }
        }
        Method::Post if path.ends_with("/remove") => {
            let name = path.strip_prefix("/api/team/").and_then(|r| r.strip_suffix("/remove")).map(percent_decode).unwrap_or_default();
            let had = ctx.team.named(&name).and_then(|p| ctx.team.access_of(&p.id));
            match team::remove_by(&ctx.root, &name, &by()) {
                Ok(p) => {
                    if let Some(a) = had {
                        told(&team::Changed { person: p.clone(), spaces: a.spaces().unwrap_or_default().into_iter().map(|(k, _)| k).collect(), said: format!("removed {} (was: {})", p.name, team::opens_words(&a)) });
                    }
                    ctx.team.forget(&p.id);
                    team_tools_routes::person_gone(reg, ctx, &by(), &p);
                    // refused already, as they are gone from the team: this takes them off the list
                    if let Some(o) = &ctx.oauth {
                        let _ = o.disconnect("all", Some(&p.id));
                    }
                    // the notification streams of their AI apps close now (#61)
                    ctx.changes.other();
                    json_response_private(200, &answer(true))
                }
                Err(f) => failed(f),
            }
        }
        _ => json_response(405, &json!({ "error": "method not allowed" })),
    }
}

/// Customer keys (specs/2026-12-19-client-data-with-context.md, Part 3.2), for a key-making key (its bearer: the one
/// write a bearer makes, M5's one exception) or the workspace's owner on the page:
/// - `POST /api/keys` `{"name", "space", "tools"?}` makes one: the key, once, what it sees, and any note;
/// - `GET /api/keys` lists them, never a key; `GET /api/keys/<name>` says what one sees now;
/// - `POST /api/keys/preview` `{"space", "tools"?}` says what one would see, making nothing;
/// - `POST /api/keys/<name>/revoke` takes one out: its next call is 401;
/// - `/api/keys/makers` and its revoke make and take out key-making keys, the owner's alone (`makers_api`), and the
///   owner's `GET /api/keys` lists them as `makers`.
///
/// A key-making key reaches the spaces of its own list, or every one; one outside it is one that isn't there, to it.
/// Each make and revoke is a line in the team's log and an event (`key_made`, `key_revoked`).
fn keys_api(req: &Asked, reg: &Mutex<Registry>, ctx: &Ctx, who: Option<&Caller>, method: &Method, path: &str, body: &Json) -> Resp {
    // key-making keys themselves: the owner's alone (`/api/keys/makers/revoke`, and a GET of `/api/keys/makers`, stay a
    // customer key named `makers`)
    if makers_route(method, path) {
        return makers_api(req, ctx, who, path, body);
    }
    let (maker, reach): (Option<&tokens::Grant>, Option<Vec<String>>) = match who {
        Some(Caller::Token(g)) if g.makes_keys => (Some(g), g.spaces.clone()),
        _ if req.me == Me::Owner && matches!(req.host, HostSaid::Nobody | HostSaid::Unasked) => (None, None),
        _ => return json_response_private(403, &json!({ "error": "Only the workspace's owner, or a key-making key, makes, lists and revokes customer keys." })),
    };
    // the page's owner writes as every page write does (M5): the cookie and the page's header, no bearer
    if maker.is_none() && *method == Method::Post && !write_allowed(req) {
        return json_response_private(403, &json!({ "error": WRITE_REFUSED }));
    }
    // with no login, whoever reaches the server is the owner: no lasting key is made that way (the 0.4.30 security review)
    if maker.is_none() && *method == Method::Post && path == "/api/keys" && ctx.token.is_none() {
        return json_response_private(409, &json!({ "error": KEY_NO_AUTH }));
    }
    let (made_by, by) = match maker {
        Some(g) => (g.name.clone(), format!("{} via API", g.name)),
        None => {
            let n = owner_name(req, body);
            (n.clone(), format!("{} via page", n))
        }
    };
    // the owner is told which internal space a space builds on, and why the list can't be read; a key-making key never
    // (the 0.4.29 security review, S4)
    let asker = if maker.is_some() { crate::keys::Asker::Maker } else { crate::keys::Asker::Owner };
    let reaches = |id: &str| crate::keys::maker_reaches(reach.as_deref(), id);
    let no_space = |id: &str| json_response_private(404, &json!({ "error": format!("no space named '{}'", id) }));
    let tools_of = |b: &Json| -> Vec<String> { b.get("tools").and_then(|t| t.as_array()).map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default() };
    let rows = || -> Vec<tokens::Row> { tokens::list(&ctx.root).unwrap_or_default().into_iter().filter(|r| r.kind == Some("customer") && r.spaces.as_ref().and_then(|s| s.first()).is_some_and(|s| reaches(s))).collect() };
    // a key-making key is told which keys it made, never who made the others: another key-making key's name, or the
    // owner's (the 0.4.30 security review, N4)
    let made_by_of = |r: &tokens::Row| -> Option<String> {
        match maker {
            Some(g) if r.made_by.as_deref() != Some(g.name.as_str()) => r.made_by.as_ref().map(|_| crate::keys::SOMEONE_ELSE.to_string()),
            _ => r.made_by.clone(),
        }
    };
    let row_json = |r: &tokens::Row| json!({ "name": r.name, "space": r.spaces.as_ref().and_then(|s| s.first()), "tools": r.tools.as_deref().map(|t| t.split(',').collect::<Vec<_>>()), "made_by": made_by_of(r), "made_at": r.created, "last_used": r.last_used });
    let space_of = |asked: &str| -> Result<String, Resp> {
        // a space made since the server started: looked for again before giving up
        let found = lock(reg).resolve(Some(asked.trim()));
        let found = found.or_else(|_| {
            let mut r = lock(reg);
            r.rescan();
            r.resolve(Some(asked.trim()))
        });
        let id = found.map_err(|_| no_space(asked.trim()))?;
        if !reaches(&id) {
            return Err(no_space(asked.trim()));
        }
        Ok(id)
    };
    let refused = |e: String| {
        let status = if e.contains(" exists") || e.contains("internal") {
            409
        } else if e.contains("can't be read") {
            503
        } else if e.starts_with("no space named") {
            404
        } else {
            400
        };
        json_response_private(status, &json!({ "error": e }))
    };
    let name = path.strip_prefix("/api/keys/").map(|r| r.trim_end_matches("/revoke")).map(percent_decode).unwrap_or_default();
    match (method, path) {
        (Method::Get, "/api/keys") => {
            let mut j = json!({ "keys": rows().iter().map(row_json).collect::<Vec<_>>() });
            // the key-making keys, for the owner only: a key-making key never learns of another
            if maker.is_none() {
                j["makers"] = json!(maker_rows(ctx));
            }
            json_response_private(200, &j)
        }
        (Method::Post, "/api/keys") => {
            let key_name = str_field(body, "name").trim().to_string();
            let id = match space_of(str_field(body, "space")) {
                Ok(id) => id,
                Err(r) => return r,
            };
            let tools = tools_of(body);
            if let Some(why) = crate::keys::refusal(&ctx.root, &id, asker) {
                return refused(why);
            }
            match tokens::add_customer(&ctx.root, &key_name, &id, &tools, Some(&made_by)) {
                Ok(key) => {
                    crate::keys::told(&ctx.root, &by, &key_name, &id, true);
                    let sees = crate::keys::preview(&ctx.root, &id, &tools, Some(&key_name), Some(&made_by), asker).unwrap_or_else(|e| json!({ "error": e }));
                    let warnings = sees["warnings"].clone();
                    json_response_private(200, &json!({ "name": key_name, "space": id, "key": key, "tools": sees["reads"]["tools"], "sees": sees, "warnings": warnings }))
                }
                // a name another token holds, one this key-making key can't list: said without telling it is a token's
                Err(tokens::Fail::Refused(e)) if maker.is_some() && e.ends_with(" exists") && !rows().iter().any(|r| r.name == key_name) => json_response_private(409, &json!({ "error": format!("the name {} can't be used: pick another", key_name) })),
                Err(tokens::Fail::Refused(e)) => refused(e),
                Err(tokens::Fail::Io(e)) => json_response_private(500, &json!({ "error": e })),
            }
        }
        (Method::Post, "/api/keys/preview") => {
            let id = match space_of(str_field(body, "space")) {
                Ok(id) => id,
                Err(r) => return r,
            };
            if let Some(why) = crate::keys::refusal(&ctx.root, &id, asker) {
                return refused(why);
            }
            match crate::keys::preview(&ctx.root, &id, &tools_of(body), None, None, asker) {
                Ok(sees) => json_response_private(200, &sees),
                Err(e) => refused(e),
            }
        }
        (Method::Get, _) if !name.is_empty() && !name.contains('/') => match rows().into_iter().find(|r| r.name == name) {
            Some(r) => {
                let space = r.spaces.as_ref().and_then(|s| s.first()).cloned().unwrap_or_default();
                let tools: Vec<String> = r.tools.as_deref().map(|t| t.split(',').map(str::to_string).collect()).unwrap_or_default();
                match crate::keys::preview(&ctx.root, &space, &tools, Some(&r.name), made_by_of(&r).as_deref(), asker) {
                    Ok(mut sees) => {
                        sees["made_at"] = json!(r.created);
                        sees["last_used"] = json!(r.last_used);
                        json_response_private(200, &sees)
                    }
                    Err(e) => refused(e),
                }
            }
            None => json_response_private(404, &json!({ "error": format!("no customer key named {}", name) })),
        },
        (Method::Post, _) if path.ends_with("/revoke") && !name.is_empty() && !name.contains('/') => {
            if !rows().iter().any(|r| r.name == name) {
                return json_response_private(404, &json!({ "error": format!("no customer key named {}", name) }));
            }
            match tokens::revoke_customer(&ctx.root, &name) {
                Ok(space) => {
                    crate::keys::told(&ctx.root, &by, &name, &space, false);
                    // its sessions' streams close now (#61)
                    ctx.changes.other();
                    json_response_private(200, &json!({ "ok": true, "revoked": name, "space": space }))
                }
                Err(tokens::Fail::Refused(e)) => json_response_private(404, &json!({ "error": e })),
                Err(tokens::Fail::Io(e)) => json_response_private(500, &json!({ "error": e })),
            }
        }
        _ => json_response(405, &json!({ "error": "method not allowed" })),
    }
}

/// The key-making key a revoke names: `/api/keys/makers/<name>/revoke`, `<name>` as sent (percent-encoded).
fn maker_named(path: &str) -> Option<&str> {
    path.strip_prefix("/api/keys/makers/").and_then(|r| r.strip_suffix("/revoke"))
}

/// The key-making keys, as `GET /api/keys` lists them for the owner: each one's name, the spaces of its own list (`null`:
/// every space that isn't internal), when it was made and last used. Never a key, never a hash.
fn maker_rows(ctx: &Ctx) -> Vec<Json> {
    let rows = tokens::list(&ctx.root).unwrap_or_default();
    rows.into_iter().filter(|r| r.kind == Some("makes_keys")).map(|r| json!({ "name": r.name, "spaces": r.spaces, "gone": r.gone, "made_at": r.created, "last_used": r.last_used })).collect()
}

/// Key-making keys (specs/2026-12-19-client-data-with-context.md, Part 3.2: "or on the page: Settings › Connections, the
/// owner only"), for a workspace whose owner has no command line (an app that runs Lorefile on a host without one):
/// - `POST /api/keys/makers` `{"name", "spaces"?: [...]}` makes one: the key, once, and the spaces it makes keys for;
/// - `POST /api/keys/makers/<name>/revoke` takes one out: its next call is 401, and the customer keys it made go on
///   working;
/// - `GET /api/keys` lists them as `makers`, for the owner only.
///
/// The workspace's owner alone, signed in on the page, writing as every page write does (M5): the cookie and the page's
/// header. Any bearer is refused, a key-making key's too, so no key makes another or takes one out. The revoke takes out a
/// key-making key only: a name that is a customer key's or an AI app's is one that isn't there, so the wrong kind is never
/// taken out by it (`POST /api/tokens/<name>/revoke` takes out any token, from Settings › Connections). Each make and
/// revoke is a line in the team's log and an event (`key_maker_made`, `key_maker_revoked`). Both are writes (`does`), so
/// on a workspace kept in a bucket the new `tokens.json` is in the bucket before the answer leaves.
fn makers_api(req: &Asked, ctx: &Ctx, who: Option<&Caller>, path: &str, body: &Json) -> Resp {
    if who.is_some() || bearer(req).is_some() {
        return json_response_private(403, &json!({ "error": MAKER_BY_BEARER }));
    }
    if req.me != Me::Owner || !matches!(req.host, HostSaid::Nobody | HostSaid::Unasked) {
        return json_response_private(403, &json!({ "error": MAKER_OWNER_ONLY }));
    }
    if !write_allowed(req) {
        return json_response_private(403, &json!({ "error": WRITE_REFUSED }));
    }
    // a revoke is safe anywhere; a make, only where the owner is somebody (the 0.4.30 security review, S1)
    if maker_named(path).is_none() && ctx.token.is_none() {
        return json_response_private(409, &json!({ "error": KEY_NO_AUTH }));
    }
    let by = format!("{} via page", owner_name(req, body));
    if let Some(sent) = maker_named(path) {
        let name = percent_decode(sent);
        if name.is_empty() || name.contains('/') {
            return json_response_private(400, &json!({ "error": "say which key-making key: POST /api/keys/makers/<name>/revoke" }));
        }
        return match tokens::revoke_maker(&ctx.root, &name) {
            Ok(spaces) => {
                crate::keys::told_maker(&ctx.root, &by, &name, spaces.as_deref(), false);
                json_response_private(200, &json!({ "ok": true, "revoked": name, "makers": maker_rows(ctx) }))
            }
            Err(tokens::Fail::Refused(e)) => json_response_private(404, &json!({ "error": e })),
            Err(tokens::Fail::Io(e)) => json_response_private(500, &json!({ "error": e })),
        };
    }
    let name = str_field(body, "name").trim().to_string();
    // its own list, or none for every space that isn't internal; an empty list is no list, so a script that worked one
    // out to nothing never makes a key for every space
    let spaces: Vec<String> = match body.get("spaces") {
        None | Some(Json::Null) => Vec::new(),
        Some(Json::Array(a)) if !a.is_empty() && a.iter().all(|x| x.as_str().is_some_and(|s| !s.trim().is_empty())) => a.iter().filter_map(|x| x.as_str().map(|s| s.trim().to_string())).collect(),
        Some(_) => return json_response_private(400, &json!({ "error": "spaces is a list of the spaces' ids, like [\"customer-globex\"]: leave it out for every space that isn't internal" })),
    };
    match tokens::add_key_maker(&ctx.root, &name, &spaces) {
        Ok(key) => {
            let spaces = tokens::list(&ctx.root).ok().and_then(|l| l.into_iter().find(|t| t.name == name)).and_then(|t| t.spaces);
            crate::keys::told_maker(&ctx.root, &by, &name, spaces.as_deref(), true);
            let says = format!("{} makes, lists, shows and revokes customer keys on /api/keys, for {}. It reads no space itself. Your own server keeps it and sends it as Authorization: Bearer {}…; it is shown once.", name, crate::keys::maker_reach_words(spaces.as_deref()), tokens::PREFIX);
            json_response_private(200, &json!({ "name": name, "key": key, "spaces": spaces, "says": says, "makers": maker_rows(ctx) }))
        }
        Err(tokens::Fail::Refused(e)) if e.contains(" exists") => json_response_private(409, &json!({ "error": format!("a token named {} exists: pick another name", name) })),
        Err(tokens::Fail::Refused(e)) if e.starts_with("no space named") => json_response_private(404, &json!({ "error": e })),
        Err(tokens::Fail::Refused(e)) if e.contains("internal") => json_response_private(409, &json!({ "error": e })),
        Err(tokens::Fail::Refused(e)) => json_response_private(400, &json!({ "error": e })),
        Err(tokens::Fail::Io(e)) => json_response_private(500, &json!({ "error": e })),
    }
}

/// Who changes the workspace's spaces, in its log and events: the person, else the owner's typed name, else
/// "the owner".
fn owner_name(req: &Asked, body: &Json) -> String {
    match &req.me {
        Me::Person(p) => p.name.clone(),
        _ => usable_name(body, req).map(|n| crate::trust::who_said(&n)).filter(|n| !n.is_empty() && n != "a person").unwrap_or_else(|| "the owner".to_string()),
    }
}

/// Settings › House rules (0.4.34): `GET /api/house-rules` gives the workspace's house rules to anybody signed in here
/// (every member's AI reads them), and to its owner what AIs suggested; `POST /api/house-rules` `{rules: [words, …],
/// version}` sets the whole list in its order, over the version read; `POST /api/house-rules/suggested/add` and
/// `/not_now` `{id}` decide an AI's suggestion. Only the workspace's owner, or whoever owns every space as the owner
/// does (an app's own sign-in passes its owner so, 0.4.32), changes them. An AI's token never reaches this route.
fn house_rules_api(req: &Asked, ctx: &Ctx, method: &Method, path: &str, body: &Json) -> Resp {
    // an AI's token, where the page lets one through (a server with nobody to sign in): an AI reads the rules when it
    // connects, never here, and never what other AIs suggested (the 0.4.34 security review, N1)
    if !matches!(req.me, Me::Host(_)) && bearer(req).is_some_and(|t| !ctx.token.as_deref().is_some_and(|want| same_token(&t, want))) {
        return json_response_private(403, &json!({ "error": "An AI reads the house rules when it connects, and at the top of summary: this route is the page's." }));
    }
    let owner = matches!(req.me, Me::Owner | Me::Nobody) || req.reach(ctx).owns_every_space();
    let root = &ctx.root;
    let listing = || {
        let mut j = match crate::house_rules::read(root) {
            Ok((r, v)) => json!({ "rules": r.rules, "version": v }),
            // why, to the owner, who can fix it; never a server's path to anybody else (security review, N4)
            Err(e) if owner => json!({ "rules": [], "version": null, "error": e }),
            Err(_) => json!({ "rules": [], "version": null, "error": "The house rules can't be read right now: the workspace's owner sees why here." }),
        };
        j["may_edit"] = json!(owner);
        j["max_rules"] = json!(crate::house_rules::MAX_RULES);
        j["max_chars"] = json!(crate::house_rules::MAX_CHARS);
        if owner {
            j["suggested"] = json!(crate::house_rules::suggested(root).iter().map(|s| s.json()).collect::<Vec<_>>());
        }
        j
    };
    let done = |r: Result<String, String>| match r {
        Ok(said) => {
            ctx.changes.other();
            let mut j = listing();
            j["ok"] = json!(true);
            j["said"] = json!(said);
            json_response_private(200, &j)
        }
        Err(e) => json_response_private(crate::house_rules::status_of(&e), &json!({ "error": e })),
    };
    match method {
        Method::Get if path == "/api/house-rules" => json_response_private(200, &listing()),
        Method::Get => json_response(404, &json!({ "error": "not found" })),
        Method::Post if !owner => json_response_private(403, &json!({ "error": "Only the workspace's owner changes the house rules, and adds or sets aside what an AI suggested." })),
        Method::Post if !write_allowed(req) => json_response_private(403, &json!({ "error": WRITE_REFUSED })),
        Method::Post if path == "/api/house-rules" => {
            let Some(list) = body.get("rules").and_then(|r| r.as_array()) else {
                return json_response_private(400, &json!({ "error": "rules is the whole list, in order: [\"One space per customer.\", …]" }));
            };
            let Some(texts) = list.iter().map(|t| t.as_str().map(str::to_string)).collect::<Option<Vec<String>>>() else {
                return json_response_private(400, &json!({ "error": "each house rule is a line of text" }));
            };
            // the version read: absent, the list as it is now; null, there must be none yet
            let was = match body.get("version") {
                None => None,
                Some(Json::Null) => Some(None),
                Some(Json::String(v)) => Some(Some(v.as_str())),
                Some(_) => return json_response_private(400, &json!({ "error": "version is the one GET /api/house-rules gave, or null when there are none yet" })),
            };
            done(crate::house_rules::set(root, &texts, &owner_name(req, body), was))
        }
        Method::Post if path == "/api/house-rules/suggested/add" || path == "/api/house-rules/suggested/not_now" => done(crate::house_rules::decide(root, str_field(body, "id"), path.ends_with("/add"), &owner_name(req, body))),
        _ => json_response(404, &json!({ "error": "not found" })),
    }
}

/// Settings › Team's note when a person is given a space without a base it builds on (customer keys, Part 4.2):
/// "Priya will also read 36 definitions from customer-base, through customer-globex." None for somebody who opens every
/// space.
fn team_base_notes(ctx: &Ctx, p: &Person) -> Vec<String> {
    let Some(access) = ctx.team.access_of(&p.id) else { return Vec::new() };
    let Some(spaces) = access.spaces() else { return Vec::new() };
    let ids: Vec<String> = spaces.into_iter().map(|(k, _)| k).collect();
    crate::keys::person_notes(&ctx.root, &p.name, &ids, &|b| access.role_in(b).is_some())
}

/// Settings › Workspace › Spaces (Part 14), for the workspace's owner only: `GET /api/workspace/spaces` lists each
/// space with its name and what builds on it, and the archived ones; `POST /api/workspace/spaces/<id>/archive`
/// and `/restore`. Archive refuses a space another space builds on, naming them. Each is a line in the team's log
/// and an event (`space_archived`, `space_restored`).
fn workspace_spaces(req: &Asked, reg: &Mutex<Registry>, ctx: &Ctx, method: &Method, path: &str, body: &Json) -> Resp {
    // putting the internal mark on only closes a space to customer keys, and whoever owns every space may make a new one
    // internal already (0.4.38); taking it off opens it again, so that stays the workspace's owner's
    let marks_on = path.ends_with("/internal") && body.get("on").and_then(|v| v.as_bool()).unwrap_or(true) && *method == Method::Post && matches!(req.me, Me::Person(_) | Me::Host(_)) && req.reach(ctx).owns_every_space();
    if req.me != Me::Owner && !marks_on {
        let does = if path.ends_with("/delete") {
            "deletes a space for good"
        } else if path.ends_with("/restore") {
            "restores an archived space"
        } else if path.ends_with("/archive") {
            "archives a space"
        } else if path.ends_with("/internal") {
            "marks a space internal"
        } else {
            "lists the workspace's spaces, with the archived ones"
        };
        return json_response_private(403, &json!({ "error": format!("Only the workspace's owner, who signs in with the login token, {}.", does) }));
    }
    let listing = || {
        let (root, single, spaces) = {
            let r = lock(reg);
            (r.root.clone(), r.single, r.user_spaces().iter().map(|s| (s.id.clone(), s.dir.clone())).collect::<Vec<_>>())
        };
        let gone = crate::workspace::archived(&root);
        let is_gone = |id: &str| gone.as_ref().is_ok_and(|g| g.iter().any(|a| a.id == id));
        // what builds on each, in one pass over the spaces (never once per space: that grew with their square)
        let on = if single { Default::default() } else { crate::workspace::built_on_all(&root) };
        // customer keys (Part 4.1): which spaces are internal, and how many customer keys read each
        // in one look at the folder and one read of the tokens' file, never once per space
        let internal = crate::workspace::internal(&root).unwrap_or_default();
        let reads = crate::workspace::reads_internal_all(&root).unwrap_or_default();
        let keys = tokens::customer_key_counts(&root);
        let open: Vec<Json> = spaces.iter().filter(|(id, _)| !is_gone(id)).map(|(id, dir)| json!({ "id": id, "name": crate::workspace::space_name(dir), "built_on_by": on.get(id).cloned().unwrap_or_default(), "internal": internal.contains(id), "customer_keys": keys.get(id).copied().unwrap_or(0), "reads_internal": reads.get(id).filter(|(i, _)| i != id).map(|(i, _)| i.clone()) })).collect();
        let archived: Vec<Json> = gone.as_ref().map(|g| g.iter().map(|a| json!({ "id": a.id, "at": a.at, "by": a.by, "name": spaces.iter().find(|(id, _)| *id == a.id).map(|(_, d)| crate::workspace::space_name(d)) })).collect()).unwrap_or_default();
        let mut j = json!({ "spaces": open, "archived": archived, "single": single });
        if let Err(e) = &gone {
            j["error"] = json!(format!("{}: everybody but you is refused every space until it is fixed or deleted", e));
        }
        j
    };
    match method {
        Method::Get if path == "/api/workspace/spaces" => json_response_private(200, &listing()),
        Method::Post if !write_allowed(req) => json_response_private(403, &json!({ "error": WRITE_REFUSED })),
        // delete for good (Part 14): from Archived only, the space's name typed
        Method::Post if path.ends_with("/delete") => {
            let id = path.strip_prefix("/api/workspace/spaces/").and_then(|r| r.strip_suffix("/delete")).map(percent_decode).unwrap_or_default();
            let by = owner_name(req, body);
            let (root, dir) = {
                let r = lock(reg);
                (r.root.clone(), r.info(&id).map(|s| s.dir.clone()))
            };
            match crate::workspace::delete(&root, &id, str_field(body, "confirm"), &by) {
                Ok(said) => {
                    lock(reg).rescan();
                    forget_drafts(ctx, &id);
                    if let Some(dir) = dir {
                        // event: no activity line in a space: the space is gone; the workspace's team log has the line (workspace::delete)
                        crate::events::emit(&dir, crate::events::space_deleted(&id, &format!("{} via page", by)));
                    }
                    ctx.changes.other();
                    let mut j = listing();
                    j["ok"] = json!(true);
                    j["said"] = json!(said);
                    json_response_private(200, &j)
                }
                Err(e) => json_response_private(400, &json!({ "error": e })),
            }
        }
        // customer keys (Part 4.1): `{"on": true}` marks the space internal, `false` takes the mark off
        Method::Post if path.ends_with("/internal") => {
            let id = path.strip_prefix("/api/workspace/spaces/").and_then(|r| r.strip_suffix("/internal")).map(percent_decode).unwrap_or_default();
            let on = body.get("on").and_then(|v| v.as_bool()).unwrap_or(true);
            let by = owner_name(req, body);
            let root = lock(reg).root.clone();
            match crate::workspace::set_internal(&root, &id, on, &by) {
                Ok(said) => {
                    ctx.changes.other();
                    // the workspace's whole list, its archived spaces too, is its owner's
                    let mut j = if req.me == Me::Owner { listing() } else { json!({}) };
                    j["ok"] = json!(true);
                    j["said"] = json!(said);
                    json_response_private(200, &j)
                }
                Err(e) => json_response_private(400, &json!({ "error": e })),
            }
        }
        Method::Post if path.ends_with("/archive") || path.ends_with("/restore") => {
            let restore = path.ends_with("/restore");
            let id = path.strip_prefix("/api/workspace/spaces/").and_then(|r| r.rsplit_once('/')).map(|(id, _)| percent_decode(id)).unwrap_or_default();
            let by = owner_name(req, body);
            let root = lock(reg).root.clone();
            let done = if restore { crate::workspace::restore(&root, &id, &by) } else { crate::workspace::archive(&root, &id, &by) };
            match done {
                Ok(said) => {
                    if let Some(dir) = lock(reg).info(&id).map(|s| s.dir.clone()) {
                        // event: no activity line in a space: archive is the workspace's, a line in its team log (workspace::archive)
                        crate::events::emit(&dir, crate::events::space_archived(&format!("{} via page", by), restore));
                    }
                    // the notification streams look again now
                    ctx.changes.other();
                    let mut j = listing();
                    j["ok"] = json!(true);
                    j["said"] = json!(said);
                    json_response_private(200, &j)
                }
                Err(e) => json_response_private(400, &json!({ "error": e })),
            }
        }
        _ => json_response(405, &json!({ "error": "method not allowed" })),
    }
}

/// Who a new space opens for besides its maker, the workspace's owner and everybody set to every space (access per
/// space, Part 10): `"open": [{"name": "Lee", "role": "owner"}]` on `POST /api/spaces`, people already on the team,
/// each with a role there. Somebody set to every space opens it anyway, and is passed over. Checked before
/// anything is made: a name nobody on the team has, or a role that isn't one, refuses the whole request. An app's
/// person is never asked this (the app keeps its own members screen), nor a server with `--no-auth`.
fn new_space_people(req: &Asked, ctx: &Ctx, body: &Json) -> Result<Vec<(Person, Role)>, Resp> {
    let list = match body.get("open") {
        None | Some(Json::Null) => return Ok(Vec::new()),
        Some(Json::Array(a)) if a.is_empty() => return Ok(Vec::new()),
        Some(Json::Array(a)) => a.clone(),
        Some(_) => return Err(json_response_private(400, &json!({ "error": "open is a list: [{\"name\": \"Lee\", \"role\": \"owner\"}]" }))),
    };
    if matches!(req.me, Me::Host(_)) {
        return Err(json_response_private(403, &json!({ "error": "You signed in through the app that runs Lorefile: it keeps who opens which space, on its own members screen." })));
    }
    if ctx.token.is_none() {
        return Err(json_response_private(409, &json!({ "error": "This server runs with --no-auth, so everybody who reaches it is the owner of every space: there is nobody to add." })));
    }
    let mut out: Vec<(Person, Role)> = Vec::new();
    for e in list {
        let name = e.get("name").and_then(|n| n.as_str()).unwrap_or("").trim().to_string();
        let Some(role) = e.get("role").and_then(|r| r.as_str()).and_then(Role::parse) else {
            return Err(json_response_private(400, &json!({ "error": format!("say {}'s role in the new space: reader, suggester, editor or owner", if name.is_empty() { "each person" } else { name.as_str() }) })));
        };
        let Some(p) = ctx.team.named(&name) else {
            return Err(json_response_private(400, &json!({ "error": format!("nobody named {} is on the team. Add them in Settings › Team first.", name) })));
        };
        if ctx.team.access_of(&p.id).is_some_and(|a| a.every_role().is_some()) || out.iter().any(|(q, _)| q.id == p.id) {
            continue;
        }
        out.push((p, role));
    }
    Ok(out)
}

/// Who still lists an id no space has now: people, tokens and connections by their own lists of spaces.
struct Listed {
    people: Vec<String>,
    tokens: Vec<String>,
    connections: usize,
    /// The team's other tools whose owner gave them to everybody at a role in it, by name.
    mcps: Vec<String>,
}

impl Listed {
    /// Err: one of the lists can't be read, so nobody can say who a space of that id would open to.
    fn of(ctx: &Ctx, id: &str) -> Result<Listed, String> {
        Ok(Listed { people: team::listing(&ctx.root, id)?, tokens: tokens::listing(&ctx.root, id)?, connections: ctx.oauth.as_ref().map(|o| o.listing(id)).unwrap_or(0), mcps: team_tools_routes::listing(ctx, id)? })
    }

    /// What is said then.
    fn unread(id: &str, why: &str) -> String {
        format!("{}. So nobody can say who a new space called {} would open to, and it was not made. Once that can be read again, make it.", why.trim_end_matches('.'), id)
    }

    fn count(&self) -> usize {
        self.people.len() + self.tokens.len() + self.connections + self.mcps.len()
    }

    fn any(&self) -> bool {
        self.count() > 0
    }

    fn many(&self) -> bool {
        self.count() > 1
    }

    /// "2 people and 1 token"
    fn words(&self) -> String {
        let parts: Vec<String> = [(self.people.len(), "person", "people"), (self.tokens.len(), "token", "tokens"), (self.connections, "connection", "connections"), (self.mcps.len(), "MCP", "MCPs")].iter().filter(|(n, _, _)| *n > 0).map(|(n, one, many)| format!("{} {}", n, if *n == 1 { one } else { many })).collect();
        match parts.as_slice() {
            [one] => one.clone(),
            [first @ .., last] => format!("{} and {}", first.join(", "), last),
            [] => String::new(),
        }
    }
}

/// An id a new space would take that is still on somebody's list (access per space, Part 10): `Some` asks first,
/// 409 with `"ask": "listed"`, until the body says `"listed": "clear"` or `"keep"`. The owner is told who; anybody
/// else who makes a space, how many.
fn still_listed(req: &Asked, ctx: &Ctx, id: &str, body: &Json) -> Option<Resp> {
    let l = match Listed::of(ctx, id) {
        Ok(l) => l,
        Err(why) => return Some(json_response_private(503, &json!({ "error": Listed::unread(id, &why) }))),
    };
    if !l.any() {
        return None;
    }
    match str_field(body, "listed") {
        // who keeps them gives the team's other tools to everybody who opens the new space: the owner alone may
        "keep" if !l.mcps.is_empty() && req.me != Me::Owner => return Some(json_response_private(403, &json!({ "error": format!("Everybody who opened {} could use some of the team's other tools, and only the workspace's owner keeps that for a new space: clear them, or give the new space another name.", id) }))),
        "clear" | "keep" => return None,
        "" => {}
        other => return Some(json_response_private(400, &json!({ "error": format!("listed is clear or keep, not `{}`", other) }))),
    }
    let (said, many) = (l.words(), l.many());
    let Listed { people, tokens, connections, mcps } = l;
    // a customer key reads one space, so taking it off the key's list is a revoke: said before it is done
    let keys = tokens::customer_keys_of(&ctx.root, id);
    let ends = match (keys.as_slice(), req.me == Me::Owner) {
        ([], _) => String::new(),
        ([one], true) => format!(" Clearing them revokes the customer key {}, which reads {} only.", one, id),
        ([_], false) => format!(" Clearing them revokes a customer key, which reads {} only.", id),
        (many, true) => format!(" Clearing them revokes the customer keys {}, which read {} only.", many.join(", "), id),
        (many, false) => format!(" Clearing them revokes {} customer keys, which read {} only.", many.len(), id),
    };
    let mut j = json!({ "error": format!("{} still list{} {}. Clear them, or keep them?{}", said, if many { "" } else { "s" }, id, ends), "ask": "listed", "id": id, "listed": { "people": people.len(), "tokens": tokens.len(), "connections": connections } });
    if !mcps.is_empty() {
        j["listed"]["mcps"] = json!(mcps.len());
    }
    if req.me == Me::Owner {
        if !mcps.is_empty() {
            j["listed"]["mcp_names"] = json!(mcps);
        }
        j["listed"]["names"] = json!(people);
        j["listed"]["token_names"] = json!(tokens);
    }
    Some(json_response_private(409, &j))
}

/// Who makes a new space on the page, as its log names them.
fn space_maker(req: &Asked, body: &Json) -> String {
    match &req.me {
        Me::Person(p) => p.name.clone(),
        _ => usable_name(body, req).map(|n| crate::trust::who_said(&n)).filter(|n| !n.is_empty() && n != "a person").unwrap_or_else(|| "the owner".to_string()),
    }
}

/// Before a new space is made (access per space, Part 10): its id cleared from the lists that still name it, when its maker
/// said so. A line in the log and an `access_changed` event each; how many, for the answer.
/// Err: somebody may still be on one of them, so the space isn't made.
fn clear_listed(req: &Asked, reg: &Mutex<Registry>, ctx: &Ctx, id: &str, body: &Json) -> Result<Json, String> {
    let by = space_maker(req, body);
    // event: no activity line in a space: who opens what is the workspace's, a line in its team log (team::log)
    let told = |c: &team::Changed| crate::events::emit(&ctx.root, crate::events::access_changed(&c.person.name, &format!("{} via page", by), &c.spaces, &c.said));
    let mut cleared = json!(null);
    if str_field(body, "listed") == "clear" {
        let not = |why: String| Listed::unread(id, &why);
        let mcps = team_tools_routes::space_gone(reg, ctx, &by, id).map_err(not)?;
        let gone = team::drop_space(&ctx.root, id, &by).map_err(|e| not(e.to_string()))?;
        for name in &gone {
            if let Some(p) = ctx.team.named(name) {
                told(&team::Changed { person: p, spaces: vec![id.to_string()], said: format!("took {} away from {}: a new space took its id", id, name) });
            }
        }
        let tokens::Dropped { lists: tokens, revoked } = tokens::drop_space(&ctx.root, id).map_err(|e| not(e.to_string()))?;
        for (key, gone) in &revoked {
            crate::keys::told_gone(&ctx.root, &by, key, gone); // event: the team's log has the line
        }
        let connections = ctx.oauth.as_ref().map(|o| o.drop_space(id)).transpose().map_err(not)?.unwrap_or(0);
        cleared = json!({ "people": gone.len(), "tokens": tokens, "connections": connections });
        if mcps > 0 {
            cleared["mcps"] = json!(mcps);
        }
        if !revoked.is_empty() {
            cleared["keys_revoked"] = json!(revoked.len());
            if req.me == Me::Owner {
                cleared["key_names"] = json!(revoked.iter().map(|(n, _)| n).collect::<Vec<_>>());
            }
        }
    }
    Ok(cleared)
}

/// Once a new space is made: each person added on the screen given their role in it, a line in the log and an
/// `access_changed` event each. Who opens it now, for the answer.
fn open_new_space(req: &Asked, ctx: &Ctx, id: &str, body: &Json, people: &[(Person, Role)], cleared: Json) -> Json {
    let by = space_maker(req, body);
    // event: no activity line in a space: who opens what is the workspace's, a line in its team log (team::log)
    let told = |c: &team::Changed| crate::events::emit(&ctx.root, crate::events::access_changed(&c.person.name, &format!("{} via page", by), &c.spaces, &c.said));
    let mut opened: Vec<Json> = Vec::new();
    let mut not: Vec<String> = Vec::new();
    for (p, role) in people {
        match team::set_role(&ctx.root, &p.name, id, Some(*role), &by, false) {
            Ok(c) => {
                told(&c);
                opened.push(json!({ "name": p.name, "role": role.word() }));
            }
            Err(e) => not.push(format!("{}: {}", p.name, e)),
        }
    }
    ctx.changes.other();
    json!({ "people": opened, "not": not, "cleared": cleared })
}

/// "Who opens this space" (access per space, Part 3, decision 9), `GET` and `POST /s/<id>/api/access`: for the
/// workspace's owner, and for an Owner of this space among the people (never somebody an app signed in, whose
/// app keeps its own members screen). Each person's role here, who could be added, two hints (an area's steward
/// who can't accept here; a policy that asks for more approvers than can accept), and this space's log lines.
/// `POST {"name": "Priya", "role": "reader"}` gives a role here; `"role": null` takes the space away.
fn space_people(req: &Asked, reg: &Mutex<Registry>, ctx: &Ctx, slot: &Slot, space_id: &str, method: &Method, body: &Json) -> Resp {
    let owner = matches!(req.me, Me::Owner);
    let space_owner = matches!(req.me, Me::Person(_)) && req.here == Some(Role::Owner);
    if !owner && !space_owner {
        return json_response_private(403, &json!({ "error": format!("Only the workspace's owner, or an Owner of {}, says who opens it.", space_id) }));
    }
    if ctx.token.is_none() {
        return json_response_private(409, &json!({ "error": "This server runs with --no-auth, so everybody who reaches it is the owner, and every space is theirs." }));
    }
    let by = match &req.me {
        Me::Person(p) => p.name.clone(),
        _ => usable_name(body, req).map(|n| crate::trust::who_said(&n)).filter(|n| !n.is_empty() && n != "a person").unwrap_or_else(|| "the owner".to_string()),
    };
    if *method == Method::Post {
        if !write_allowed(req) {
            return json_response_private(403, &json!({ "error": WRITE_REFUSED }));
        }
        let role = match body.get("role") {
            None | Some(Json::Null) => None,
            Some(v) => match v.as_str().and_then(Role::parse) {
                Some(r) => Some(r),
                None => return json_response_private(400, &json!({ "error": "role is reader, suggester, editor or owner; null takes the space away" })),
            },
        };
        let name = str_field(body, "name");
        // an Editor can't raise themselves, and an Owner of one space never changes their own role there
        if req.me.person().is_some_and(|p| team::same_person(&p.name, name)) {
            return json_response_private(403, &json!({ "error": "You can't change your own role here: the workspace's owner, or another Owner of this space, can." }));
        }
        if let Some(why) = space_owner.then(|| team_tools_routes::not_by_a_space_owner(reg, ctx, name, space_id, role)).flatten() {
            return json_response_private(403, &json!({ "error": why }));
        }
        match team::set_role(&ctx.root, name, space_id, role, &by, space_owner) {
            Ok(c) => {
                // event: no activity line in a space: who opens what is the workspace's, a line in its team log (team::set_role)
                crate::events::emit(&ctx.root, crate::events::access_changed(&c.person.name, &format!("{} via page", by), &c.spaces, &c.said));
                ctx.changes.other();
            }
            Err(tokens::Fail::Refused(e)) => return json_response_private(400, &json!({ "error": e })),
            Err(tokens::Fail::Io(e)) => return json_response_private(500, &json!({ "error": e })),
        }
    } else if *method != Method::Get {
        return json_response(405, &json!({ "error": "method not allowed" }));
    }
    let everyone = ctx.team.everyone();
    let mut people = vec![json!({ "name": "the workspace's owner", "role": "owner", "fixed": true, "why": "the workspace's owner, always" })];
    let mut others: Vec<String> = Vec::new();
    for (p, a) in &everyone {
        match a.role_in(space_id) {
            Some(r) => people.push(json!({ "name": p.name, "role": r.word(), "every": a.every_role().is_some() })),
            None => others.push(p.name.clone()),
        }
    }
    // the two hints (Part 3): stewards who can't accept here, and approvers a policy asks for
    let role_of = |name: &str| ctx.team.named(name).map(|p| everyone.iter().find(|(q, _)| q.id == p.id).and_then(|(_, a)| a.role_in(space_id)));
    let mut hints: Vec<String> = Vec::new();
    if let Ok((l, _)) = slot.read() {
        for d in &l.ont.manifest.domains {
            for (word, who) in [("owner", &d.owner), ("reviewer", &d.reviewer)] {
                let Some(name) = who.as_deref() else { continue };
                if let Some(r) = role_of(name).filter(|r| r.is_none_or(|r| r < Role::Editor)) {
                    let can = match r {
                        Some(Role::Suggester) => "can suggest here, not accept",
                        Some(_) => "can read here, not accept",
                        None => "doesn't open this space",
                    };
                    hints.push(format!("\"{}\" is the {} of the area {} here, and {}.", name, word, d.name, can));
                }
            }
        }
        if crate::policy::is_on(&l.ont) {
            if let Some(n) = l.ont.manifest.policy.iter().filter_map(|r| r.approvers).max().filter(|n| *n > 1) {
                let mut can: Vec<String> = vec!["the workspace's owner".into()];
                can.extend(everyone.iter().filter(|(_, a)| a.role_in(space_id).is_some_and(|r| r >= Role::Editor)).map(|(p, _)| p.name.clone()));
                let more = if (can.len() as u32) < n { " A suggestion that needs them never lands until more people can accept here." } else { "" };
                hints.push(format!("This space's policy asks for {} approvers. {} can accept here: {}.{}", n, can.len(), can.join(", "), more));
            }
        }
    }
    let mut j = json!({ "space": space_id, "people": people, "others": others, "hints": hints, "log": team::read_log(&ctx.root, Some(space_id)).into_iter().take(50).collect::<Vec<_>>() });
    if *method == Method::Post {
        j["ok"] = json!(true);
    }
    json_response_private(200, &j)
}

/// Every caller name an action or a function of the user's own spaces lists in `may_be_called_by`
/// (#42), for the "Acts as" suggestions: without `nobody`, one of each (`approvals::same_name`),
/// sorted, at most 50. Shipped examples are left out, and a space that doesn't load is skipped.
/// The registry's lock is held only to look the spaces up.
fn caller_names(reg: &Mutex<Registry>, reach: &Reach) -> Vec<String> {
    let slots: Vec<Arc<Slot>> = {
        let mut r = lock(reg);
        // from the spaces its sender opens only (access per space, Part 13)
        let ids: Vec<String> = r.user_spaces().iter().map(|s| s.id.clone()).filter(|id| reach.lists(id)).collect();
        ids.iter().filter_map(|id| r.slot(id).ok()).collect()
    };
    let mut all: Vec<String> = Vec::new();
    for slot in slots {
        let Ok((l, _)) = slot.read() else { continue };
        let lists = l.ont.actions.values().map(|a| &a.may_be_called_by).chain(l.ont.functions.values().map(|f| &f.may_be_called_by));
        all.extend(lists.flatten().map(|n| n.trim()).filter(|n| !n.is_empty() && !n.eq_ignore_ascii_case(crate::schema::NOBODY)).map(str::to_string));
    }
    // sorted first, so which spelling of one name is kept doesn't hang on the order files load in
    all.sort_by(|a, b| a.to_lowercase().cmp(&b.to_lowercase()).then_with(|| a.cmp(b)));
    let mut out: Vec<String> = Vec::new();
    for name in all {
        if !out.iter().any(|o| crate::approvals::same_name(o, &name)) {
            out.push(name);
        }
    }
    out.truncate(50);
    out
}

/// `{"team_tools": "read"}` or `"off"`.
#[cfg(feature = "team-tools")]
fn team_tools_word(body: &Json) -> Result<bool, Resp> {
    match str_field(body, "team_tools") {
        "read" => Ok(true),
        "off" => Ok(false),
        _ => Err(json_response_private(400, &json!({ "error": "send {\"team_tools\": \"read\"} or {\"team_tools\": \"off\"}" }))),
    }
}

/// Settings › Connections: list, Disconnect (one, or `all`), and each connection's settings; and
/// the caller names "Acts as" suggests (#42).
fn oauth_api(req: &Asked, reg: &Mutex<Registry>, ctx: &Ctx, method: &Method, path: &str, body: &Json) -> Resp {
    let list = path == "/api/oauth/connections";
    let Some(o) = &ctx.oauth else {
        let (reason, why) = ctx.oauth_off.clone().unwrap_or(("off", "off".into()));
        return if list && *method == Method::Get {
            json_response(200, &json!({ "on": false, "reason": reason, "why": why, "connections": [] }))
        } else {
            json_response_private(404, &json!({ "error": format!("OAuth is {}", why) }))
        };
    };
    // a person sees and changes their own connections (#108): another's is one that isn't there
    let of = req.me.id();
    if let (Some(of), Method::Post, Some(id)) = (of, method, path.strip_prefix("/api/oauth/connections/").and_then(|r| r.split('/').next()).map(percent_decode)) {
        if id != "all" && !o.is_theirs(&id, of) {
            return json_response_private(400, &json!({ "error": format!("no connection {}", id) }));
        }
    }
    match method {
        Method::Get if list => {
            let mut j = o.connections_json(of);
            // where a person's AI's saves go on this server (My branch): their branch, or suggestions that wait
            j["branches"] = json!(ctx.person_branches && ctx.edit.allow && ctx.edit.policy != crate::edit::CommitPolicy::Never);
            json_response(200, &j)
        }
        // behind the page's sign-in, like every /api/* route: an OAuth access token never opens it
        Method::Get if path == "/api/oauth/callers" => json_response_private(200, &json!({ "callers": caller_names(reg, &req.reach(ctx)) })),
        // "Acts as" (#42): only a person on the page names a connection's caller
        Method::Post if path.ends_with("/acts_as") && path.starts_with("/api/oauth/connections/") => {
            if !write_allowed(req) {
                return json_response_private(403, &json!({ "error": WRITE_REFUSED }));
            }
            let id = path.strip_prefix("/api/oauth/connections/").and_then(|r| r.strip_suffix("/acts_as")).map(percent_decode).unwrap_or_default();
            if id.is_empty() || id.contains('/') {
                return json_response_private(400, &json!({ "error": "say which connection: POST /api/oauth/connections/<id>/acts_as" }));
            }
            let Some(text) = body.get("acts_as").and_then(|v| if v.is_null() { Some("") } else { v.as_str() }) else {
                return json_response_private(400, &json!({ "error": "send {\"acts_as\": \"support-agent\"}, or \"\" for no caller name" }));
            };
            match o.set_acts_as(&id, text) {
                Ok(()) => {
                    let mut j = o.connections_json(of);
                    j["ok"] = json!(true);
                    json_response_private(200, &j)
                }
                Err(e) => json_response_private(400, &json!({ "error": e })),
            }
        }
        // "Whose AI is this?" (My branch, decision 4): an owner's connection's saves go to that name's branch
        Method::Post if path.ends_with("/whose") && path.starts_with("/api/oauth/connections/") => {
            if !write_allowed(req) {
                return json_response_private(403, &json!({ "error": WRITE_REFUSED }));
            }
            let id = path.strip_prefix("/api/oauth/connections/").and_then(|r| r.strip_suffix("/whose")).map(percent_decode).unwrap_or_default();
            if id.is_empty() || id.contains('/') {
                return json_response_private(400, &json!({ "error": "say which connection: POST /api/oauth/connections/<id>/whose" }));
            }
            let Some(text) = body.get("whose").and_then(|v| if v.is_null() { Some("") } else { v.as_str() }) else {
                return json_response_private(400, &json!({ "error": "send {\"whose\": \"Priya Shah\"}, or \"\" for nobody's" }));
            };
            if let Some(p) = ctx.person_named(text) {
                return json_response_private(400, &json!({ "error": format!("{} is on the team and connects their own AI apps: an owner's connection can't save to {}'s branch", p.name, p.name) }));
            }
            match o.set_whose(&id, text) {
                Ok(()) => {
                    let mut j = o.connections_json(of);
                    j["ok"] = json!(true);
                    json_response_private(200, &j)
                }
                Err(e) => json_response_private(400, &json!({ "error": e })),
            }
        }
        Method::Post if path.ends_with("/writes") && !list => {
            if !write_allowed(req) {
                return json_response_private(403, &json!({ "error": WRITE_REFUSED }));
            }
            let id = path.strip_prefix("/api/oauth/connections/").and_then(|r| r.strip_suffix("/writes")).map(percent_decode).unwrap_or_default();
            if id.is_empty() || id.contains('/') {
                return json_response_private(400, &json!({ "error": "say which connection: POST /api/oauth/connections/<id>/writes" }));
            }
            match o.set_writes(&id, str_field(body, "writes")) {
                Ok(()) => {
                    let mut j = o.connections_json(of);
                    j["ok"] = json!(true);
                    json_response_private(200, &j)
                }
                Err(e) => json_response_private(400, &json!({ "error": e })),
            }
        }
        // "May use the team's tools": Off or Read, by whoever allowed it
        #[cfg(feature = "team-tools")]
        Method::Post if path.ends_with("/team_tools") && !list && ctx.team_tools.is_some() => {
            if !write_allowed(req) {
                return json_response_private(403, &json!({ "error": WRITE_REFUSED }));
            }
            let id = path.strip_prefix("/api/oauth/connections/").and_then(|r| r.strip_suffix("/team_tools")).map(percent_decode).unwrap_or_default();
            let on = match team_tools_word(body) {
                Ok(on) => on,
                Err(no) => return no,
            };
            match o.set_team_tools(&id, of, on) {
                Ok(()) => {
                    ctx.changes.other();
                    let mut j = o.connections_json(of);
                    j["ok"] = json!(true);
                    json_response_private(200, &j)
                }
                Err(e) => json_response_private(400, &json!({ "error": e })),
            }
        }
        // "May read private definitions" (format 5 spec, M2): only a person on the page switches it
        Method::Post if path.ends_with("/private") && !list => {
            if !write_allowed(req) {
                return json_response_private(403, &json!({ "error": WRITE_REFUSED }));
            }
            let id = path.strip_prefix("/api/oauth/connections/").and_then(|r| r.strip_suffix("/private")).map(percent_decode).unwrap_or_default();
            if id.is_empty() || id.contains('/') {
                return json_response_private(400, &json!({ "error": "say which connection: POST /api/oauth/connections/<id>/private" }));
            }
            let Some(on) = body.get("private").and_then(|v| v.as_bool()) else {
                return json_response_private(400, &json!({ "error": "send {\"private\": true} or {\"private\": false}" }));
            };
            match o.set_private(&id, on) {
                Ok(()) => {
                    let mut j = o.connections_json(of);
                    j["ok"] = json!(true);
                    json_response_private(200, &j)
                }
                Err(e) => json_response_private(400, &json!({ "error": e })),
            }
        }
        Method::Post if path.ends_with("/revoke") && !list => {
            if !write_allowed(req) {
                return json_response_private(403, &json!({ "error": WRITE_REFUSED }));
            }
            // /api/oauth/connections/<id>/revoke, with one non-empty id (or `all`)
            let id = path.strip_prefix("/api/oauth/connections/").and_then(|r| r.strip_suffix("/revoke")).map(percent_decode).unwrap_or_default();
            if id.is_empty() || id.contains('/') {
                return json_response_private(400, &json!({ "error": "say which connection: POST /api/oauth/connections/<id>/revoke, or all" }));
            }
            match o.disconnect(&id, of) {
                Ok(n) => {
                    // the streams of its sessions close now (#61)
                    ctx.changes.other();
                    let mut j = o.connections_json(of);
                    j["ok"] = json!(true);
                    j["disconnected"] = json!(n);
                    json_response_private(200, &j)
                }
                Err(e) => json_response_private(400, &json!({ "error": e })),
            }
        }
        _ => json_response(405, &json!({ "error": "method not allowed" })),
    }
}

/// A request as it was read off its connection. Answering takes this and nothing of the connection
/// itself, so an answer can be worked out, and worked out again, before anything is sent.
struct Asked {
    method: Method,
    /// The address without its query, and the same without its `/s/<id>`.
    full_path: String,
    path: String,
    /// The `<id>` of `/s/<id>/…`.
    space: Option<String>,
    params: HashMap<String, String>,
    headers: Vec<Header>,
    /// Who the connection is from.
    peer: Option<std::net::IpAddr>,
    /// Empty until `door` let the request in and `read_body` read it.
    body: String,
    /// Who its browser is (`settle_name`).
    me: Me,
    /// The name it gave that is one of the people's and not its own: taken off the request.
    taken: Option<String>,
    /// Once a sign-in has its turn with a bucket's folder (#110): whether the bucket could be asked who is
    /// on the team.
    sure: Option<bool>,
    /// The body's share of what bodies may hold in memory at once (`BODIES_AT_ONCE`), for as long as the
    /// request is answered.
    held: Held,
    /// What the app's own sign-in said about it (#113, `ask_host`): asked once, kept for every later look.
    host: HostSaid,
    /// What its sender reaches, and its role in the space it names (access per space), worked out right
    /// before it is answered (`settle_here`); `None` for the role when that space isn't there to them.
    reach: Option<Reach>,
    here: Option<Role>,
}

impl Asked {
    fn of(req: &Request) -> Asked {
        Asked::from_parts(req.method().clone(), req.url(), req.headers().to_vec(), req.remote_addr().map(|a| a.ip()))
    }

    /// A request a host was handed (#117), read as `of` reads one off a connection. `Err` for a method or a
    /// header HTTP can't carry; a header's value is never repeated.
    fn handed(method: &str, target: &str, headers: &[(String, String)], peer: Option<std::net::IpAddr>) -> std::result::Result<Asked, String> {
        let method: Method = method.parse().map_err(|_| format!("`{}` is not an HTTP method", method.escape_debug()))?;
        let headers = headers
            .iter()
            .map(|(k, v)| Header::from_bytes(k.as_bytes(), v.as_bytes()).map_err(|_| format!("the header `{}` can't be sent over HTTP: its name and its value must be ASCII", k.escape_debug())))
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(Asked::from_parts(method, target, headers, peer))
    }

    fn from_parts(method: Method, url: &str, headers: Vec<Header>, peer: Option<std::net::IpAddr>) -> Asked {
        let (full_path, params) = query_params(url);
        let (space, path) = split_space(&full_path);
        Asked { method, full_path, path, space, params, headers, peer, body: String::new(), me: Me::Nobody, taken: None, sure: None, host: HostSaid::Unasked, held: Held::default(), reach: None, here: None }
    }

    /// The request as it came, before anything settled who sends it or read its body: what `of` gave.
    fn unsettled(&self) -> Asked {
        Asked { method: self.method.clone(), full_path: self.full_path.clone(), path: self.path.clone(), space: self.space.clone(), params: self.params.clone(), headers: self.headers.clone(), peer: self.peer, body: String::new(), me: Me::Nobody, taken: None, sure: None, host: HostSaid::Unasked, held: Held::default(), reach: None, here: None }
    }

    fn is_page(&self) -> bool {
        self.method == Method::Get && (self.path == "/" || self.path == "/index.html" || self.path.is_empty())
    }

    /// Whether its sender may suggest and no more in the space it names (access per space: a Suggester; an
    /// app's person at `propose`, #113): their edits wait on their branch for somebody else's Accept.
    fn suggests_only(&self) -> bool {
        self.here == Some(Role::Suggester)
    }

    /// Whether its sender may accept, publish and the rest in the space it names: an Editor or an Owner there.
    fn accepts_here(&self) -> bool {
        self.here.is_some_and(|r| r >= Role::Editor)
    }

    /// What its sender reaches (`settle_here`), else what the page's sign-in says now.
    fn reach(&self, ctx: &Ctx) -> Reach {
        self.reach.clone().unwrap_or_else(|| page_reach(self, ctx))
    }

    /// The token this request signs in with: its link's, or the one typed into the form (which is here once
    /// the body is).
    fn signs_in_with(&self) -> Option<String> {
        if self.is_page() {
            return self.params.get("token").cloned();
        }
        (self.method == Method::Post && self.path == "/api/login").then(|| self.typed_token())
    }

    fn is_form(&self) -> bool {
        header_value(self, "Content-Type").is_some_and(|c| c.to_ascii_lowercase().contains("application/x-www-form-urlencoded"))
    }

    fn typed_token(&self) -> String {
        match self.is_form() {
            true => query_params(&format!("?{}", self.body)).1.remove("token").unwrap_or_default(),
            false => str_field(&serde_json::from_str(&self.body).unwrap_or(json!({})), "token").to_string(),
        }
    }

    /// `GET /mcp` that asks for its session's notification stream (#61).
    fn wants_stream(&self) -> bool {
        self.method == Method::Get && self.path == "/mcp" && header_value(self, "Accept").is_some_and(|a| a.to_ascii_lowercase().contains("text/event-stream"))
    }
}

/// What `door` found out about a request it let in.
struct Door {
    /// Who is calling `/mcp`; `None` on every other address.
    who: Option<Caller>,
    /// The public address the request came through, when OAuth answers on it.
    public: Option<String>,
    /// One of OAuth's own addresses, which check for themselves who may do what.
    oauth: bool,
}

/// One request off its connection: `respond` answers it, and only then is the answer sent. The
/// notification stream is the exception: it writes to the connection for as long as it is open.
fn handle(mut req: Request, reg: &Mutex<Registry>, ctx: &Ctx, port: Option<u16>) {
    // a body that stops coming is given up after `body_idle`, not held for as long as its sender likes
    if let (Some(port), Some(peer), true) = (port, req.remote_addr().copied(), matches!(req.method(), Method::Post | Method::Put | Method::Delete)) {
        time_out_reads(port, peer, body_idle());
    }
    let asked = Asked::of(&req);
    let len = req.body_length();
    let answered = respond(asked, &mut Later(&mut req), len, reg, ctx);
    match answered {
        Answered::Send(resp) => {
            let _ = req.respond(resp);
        }
        Answered::Stream(asked, who) => mcp_stream(req, &asked, reg, ctx, &who),
    }
}

/// A request's body, taken from its connection only once something reads it: tiny_http says
/// `100 Continue` to `Expect: 100-continue` when the body is first asked for, so a request turned
/// away is never told to send it.
struct Later<'a>(&'a mut Request);

impl Read for Later<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.0.as_reader().read(buf)
    }
}

/// What `respond` worked out: the answer to send, or the notification stream the request asked for,
/// which keeps its connection.
enum Answered {
    Send(Resp),
    Stream(Box<Asked>, Caller),
}

/// One request: let in or turned away, its body read and answered. Nothing here touches a
/// connection: `body` is the request's body, read only once the request is let in, and `len` the
/// length its headers say, if they say one.
fn respond(asked: Asked, body: &mut dyn Read, len: Option<usize>, reg: &Mutex<Registry>, ctx: &Ctx) -> Answered {
    match let_in(asked, reg, ctx) {
        Entry::Answered(a) => a,
        Entry::In(mut l) => Answered::Send(match read_body(body, len, &mut l.asked, &l.door, ctx.uploads) {
            Err(resp) => resp,
            Ok(()) => answer_in(l, reg, ctx),
        }),
    }
}

/// A request let in, its body not read yet.
struct LetIn {
    asked: Asked,
    /// The request as it came (`Asked::unsettled`), for `settle_again`.
    first: Asked,
    door: Door,
}

/// What `let_in` found: the answer already, or a request let in.
#[allow(clippy::large_enum_variant)] // one per request, never kept: an answer's size is fine where it stands
enum Entry {
    Answered(Answered),
    In(Box<LetIn>),
}

/// The request's first half, before its body: who sends it, and whether they come in.
fn let_in(mut asked: Asked, reg: &Mutex<Registry>, ctx: &Ctx) -> Entry {
    let first = asked.unsettled();
    settle_name(&mut asked, ctx);
    let mut let_in = door(&asked, ctx);
    // a sign-in nobody here knows may be one another server of the bucket made a moment ago (#110): a
    // browser's next request can land on any of them
    if let (Err(resp), Some(home)) = (&let_in, &ctx.home) {
        let shows_one = asked.params.contains_key("token") || bearer(&asked).is_some() || !cookie_values(&asked, &ctx.cookie).is_empty();
        if resp.status_code() == StatusCode(401) && shows_one && !can_sign_in(&asked, ctx) && home.look_soon(&|moved| folder_moved(moved, reg, ctx)).access {
            settle_name(&mut asked, ctx);
            let_in = door(&asked, ctx);
        }
    }
    match let_in {
        Err(resp) => Entry::Answered(Answered::Send(sure_sign_in(&mut asked, resp, reg, ctx))),
        Ok(d) if asked.wants_stream() => Entry::Answered(Answered::Stream(Box::new(asked), d.who.unwrap_or(Caller::Owner))),
        Ok(d) => Entry::In(Box::new(LetIn { asked, first, door: d })),
    }
}

/// The request's second half, once its body is read: who sends it settled again, then the answer.
fn answer_in(l: Box<LetIn>, reg: &Mutex<Registry>, ctx: &Ctx) -> Resp {
    let LetIn { mut asked, first, door } = *l;
    match settle_again(&first, &mut asked, door, ctx) {
        Err(resp) => resp,
        Ok(d) => kept_answer(&mut asked, d, reg, ctx),
    }
}

/// What a request does to what a bucket keeps (#110).
#[derive(Debug, PartialEq)]
enum Does {
    Read,
    /// An app's sign-in, or Sign out: it goes on when the bucket doesn't answer, as reading does.
    SignIn,
    Write,
    /// A change of a workspace's spaces on a branch: several saves, each of one space, that the route makes itself
    /// (`structure_routes`), so the request isn't one save.
    Steps,
    /// It may call another server (the team's other tools): never inside a save, which runs a request again when somebody
    /// else saved first, and holds everybody else's. What it reads and saves, it does by itself.
    Calls,
}

/// How many decided suggestions `/api/proposals` lists, newest first, after every one that waits: the Agents screen
/// shows the last 10 (0.4.24).
const RECENTLY_DECIDED: usize = 50;

/// Every request that isn't known to read may write.
fn does(req: &Asked) -> Does {
    if matches!(req.method, Method::Get | Method::Head) {
        return Does::Read;
    }
    if oauth::is_route(&req.full_path) || req.path == "/api/logout" {
        return Does::SignIn;
    }
    if req.path.starts_with("/api/structure/") {
        return Does::Steps;
    }
    let body: Json = serde_json::from_str(&req.body).unwrap_or(Json::Null);
    let reads = match req.path.as_str() {
        "/mcp" => !crate::mcp::proposes(&body),
        // a download into .lorefile/examples, which no bucket keeps
        "/api/examples/add" => true,
        path => reads_by_post(path, &body),
    };
    if reads { Does::Read } else { Does::Write }
}

/// Whether a read comes from somebody who can save, and so may expect to see a save they made a moment ago
/// through another server on the same bucket (0.4.29): a person signed in on the page, or an AI or app whose
/// key can suggest or write. A read-only key, and nobody at all, read at `LOOK`'s pace.
fn reads_own_saves(req: &Asked, first: &Door) -> bool {
    if req.me != Me::Nobody {
        return true;
    }
    match &first.who {
        None => false,
        Some(Caller::Token(g)) => g.level != tokens::Level::Read,
        Some(Caller::Connection(g)) => g.can_propose(),
        Some(Caller::Host(g)) => g.level != tokens::Level::Read,
        Some(Caller::Owner) => true,
    }
}

/// `answer`, and on a server whose space is kept in a bucket (#110) only once the bucket has what it
/// changed: an answer that leaves here was saved.
fn kept_answer(req: &mut Asked, first: Door, reg: &Mutex<Registry>, ctx: &Ctx) -> Resp {
    settle_here(req, reg, ctx);
    let Some(home) = &ctx.home else {
        let resp = answer(req, first, reg, ctx);
        // what AIs read (0.4.23) is written with every save the server makes, and once it has waited 10 minutes
        match (&ctx.usage, does(req)) {
            (Some(book), Does::Write) => drop(book.flush_all()),
            (Some(book), _) => drop(book.flush_due()),
            _ => {}
        }
        return resp;
    };
    let does = if team_tools_routes::calls_out(req, ctx) { Does::Calls } else { does(req) };
    let space = bucket_space(req);
    // the one space a write changes, and its folder: only it (and the first space) is touched (the release's review, S5)
    let target = (does == Does::Write).then(|| write_target(req, space.as_deref(), reg, ctx)).flatten();
    let target_dir = target.as_deref().and_then(|id| lock(reg).info(id).map(|s| s.dir.clone()));
    if req.path == "/api/login" {
        if !can_sign_in(req, ctx) {
            home.look_soon(&|moved| folder_moved(moved, reg, ctx));
        }
        let resp = answer(req, first, reg, ctx);
        return sure_sign_in(req, resp, reg, ctx);
    }
    // who asks is looked up again right before each answer, with the bucket's news in: they may have been
    // removed, here or on another server, since this request came through the door. An app's own sign-in
    // (#73) is asked once for each request, and its word stands for every try
    // somebody who may have saved a moment ago through another server reads it here too (0.4.29)
    let own = does == Does::Read && reads_own_saves(req, &first);
    let mut run = |_: crate::bucket::Moved| match &first.who {
        Some(Caller::Host(g)) => answer(req, Door { who: Some(Caller::Host(g.clone())), public: first.public.clone(), oauth: false }, reg, ctx),
        _ => answer_again(req, reg, ctx),
    };
    let told = |moved: crate::bucket::Moved| folder_moved(moved, reg, ctx);
    // what AIs read (0.4.23) goes into the save the request makes anyway, no extra write; a save that doesn't go in
    // puts the folder back as it was, and what it held is counted again
    let taken: std::cell::RefCell<Vec<(std::path::PathBuf, crate::usage::Taken)>> = std::cell::RefCell::new(Vec::new());
    let back = || {
        if let Some(book) = &ctx.usage {
            taken.take().into_iter().for_each(|(root, t)| book.put_back(&root, t));
        }
    };
    let mut saved = |moved: crate::bucket::Moved| {
        back();
        let resp = run(moved);
        if let Some(book) = &ctx.usage {
            *taken.borrow_mut() = match (&target, &target_dir) {
                (None, _) => book.flush_for_save(),
                (Some(_), Some(dir)) => book.flush_for_save_in(Some(dir)),
                (Some(_), None) => Vec::new(),
            };
        }
        resp
    };
    // counts that waited 10 minutes reach the bucket with the next save, or the timer's (`usage_timer`)
    match does {
        // a person signed in on the page, or an AI whose key can suggest; a read-only key keeps LOOK's pace
        Does::Read if own => home.read_in_now(space.as_deref(), &told, run),
        Does::Read => home.read_in(space.as_deref(), &told, run),
        Does::SignIn => home.access(&told, run),
        // every space's news in first; each of its saves brings in what came since
        Does::Steps => {
            home.read_in(None, &told, |_| ());
            run(crate::bucket::Moved::default())
        }
        // who may come in, as the bucket has it now; then outside its gate
        Does::Calls => {
            home.read_in_now(None, &told, |_| ());
            run(crate::bucket::Moved::default())
        }
        Does::Write => match home.write_in(target.as_deref(), &told, &mut saved) {
            Ok(resp) => resp,
            Err(why) => {
                back();
                if req.path == "/mcp" {
                    json_response(200, &crate::mcp::not_saved(&req.body, &why))
                } else {
                    json_response_private(503, &json!({ "error": why, "written": false, "not_saved": true }))
                }
            }
        },
    }
}

/// What a request's sender reaches, and its role in the space the request names (access per space): worked
/// out once, right before it is answered, from the team list as it is now.
fn settle_here(req: &mut Asked, reg: &Mutex<Registry>, ctx: &Ctx) {
    let reach = page_reach(req, ctx);
    req.here = reached_space(req, reg, &reach).and_then(|id| reach.open_as(&id));
    req.reach = Some(reach);
}

/// The space a page request names (`/s/<id>/`, `?space=`), else the default when its sender opens it, else
/// the first space they do: a bare `/api/…` never names a space they can't open. `None` when there is none.
fn reached_space(req: &Asked, reg: &Mutex<Registry>, reach: &Reach) -> Option<String> {
    if let Some(named) = req.space.clone().or_else(|| req.params.get("space").cloned()) {
        return Some(named);
    }
    let r = lock(reg);
    // never an archived space (Part 14): the owner opens one from Archived, by its address
    match r.default_id() {
        Some(d) if reach.lists(&d) => Some(d),
        // the first of their own spaces, then of every space (a shipped example, for somebody with every space)
        _ => r.user_spaces().iter().map(|s| s.id.clone()).find(|id| reach.lists(id)).or_else(|| r.spaces.keys().find(|id| reach.lists(id)).cloned()),
    }
}

/// The space a request to a workspace kept in a bucket reads (slice B): the one its address or its body names. `None`:
/// it names none, and every space's news is brought in.
fn bucket_space(req: &Asked) -> Option<String> {
    let named = req.space.clone().or_else(|| req.params.get("space").cloned());
    named.or_else(|| (req.path == "/mcp").then(|| serde_json::from_str::<Json>(&req.body).ok()).flatten().and_then(|b| b["params"]["arguments"]["space"].as_str().map(str::to_string)))
}

/// The space a write to a workspace kept in a bucket changes (slice B; the release's review, S5): the one it names, by
/// id or name, else, for a page's request, the one the page opens for its sender. `None` (every space is touched, as
/// before): an AI app's call that names none, which its token's own list may pick.
fn write_target(req: &Asked, named: Option<&str>, reg: &Mutex<Registry>, ctx: &Ctx) -> Option<String> {
    match named {
        // a space an AI makes is a folder of its own, whatever space the call names beside it (0.4.38)
        Some(_) if req.path == "/mcp" && serde_json::from_str::<Json>(&req.body).is_ok_and(|b| b["params"]["name"] == "make_space") => None,
        Some(s) => Some(lock(reg).resolve(Some(s)).unwrap_or_else(|_| s.to_string())),
        None if req.path == "/mcp" => None,
        None => reached_space(req, reg, &req.reach(ctx)),
    }
}

/// The request from the door on, with whoever sends it looked up again.
fn answer_again(req: &mut Asked, reg: &Mutex<Registry>, ctx: &Ctx) -> Resp {
    settle_name(req, ctx);
    settle_here(req, reg, ctx);
    match door(req, ctx) {
        Ok(d) => answer(req, d, reg, ctx),
        Err(resp) => resp,
    }
}

/// Whether the token a request signs in with is the owner's or one of the people's, as far as this server
/// knows. Nothing is written.
fn can_sign_in(req: &Asked, ctx: &Ctx) -> bool {
    let Some(t) = req.signs_in_with() else { return false };
    ctx.token.as_deref().is_some_and(|want| same_token(t.trim(), want) || ctx.team.knows(t.trim()))
}

/// A sign-in on one of a bucket's servers (#110) has the folder to itself, and the bucket is asked before
/// the browser gets its cookie: so nobody who was removed on another server a moment ago comes in here, or
/// goes back on the list by coming in, and the other servers learn who signed in. Any other answer stays as
/// it is, so a wrong token holds nobody up.
fn sure_sign_in(req: &mut Asked, resp: Resp, reg: &Mutex<Registry>, ctx: &Ctx) -> Resp {
    let Some(home) = ctx.home.as_ref().filter(|_| can_sign_in(req, ctx)) else { return resp };
    home.sign_in(&|moved| folder_moved(moved, reg, ctx), |sure| {
        req.sure = Some(sure);
        answer_again(req, reg, ctx)
    })
}

/// The folder changed under the server: news from the bucket, or a save put back (#110). What is kept in
/// memory is read again.
fn folder_moved(moved: crate::bucket::Moved, reg: &Mutex<Registry>, ctx: &Ctx) {
    if moved.access {
        if let Some(o) = &ctx.oauth {
            o.reload();
        }
        if let Some(login) = &ctx.token {
            *ctx.page_key.lock().unwrap_or_else(|e| e.into_inner()) = Some(page_cookie(login, &read_sign_out(&ctx.root)));
        }
        ctx.changes.other();
    }
    if moved.space {
        // a workspace kept in a bucket may have a space more, or one less, than a moment ago (slice B)
        if ctx.home.is_some() {
            lock(reg).rescan();
        }
        let ids: Vec<String> = lock(reg).user_spaces().iter().map(|s| s.id.clone()).collect();
        for id in ids {
            forget_drafts(ctx, &id);
            let slot = {
                let mut r = lock(reg);
                r.touched(&id);
                r.slot(&id)
            };
            let _ = slot.and_then(|s| s.read().map(|_| ()));
        }
    }
}

/// Once the body is here: who is asking, settled anew. A body can take its time, and its sender may have
/// been removed, signed out or had a token revoked meanwhile: then the request is turned away as a new
/// one would be. A caller an app's own sign-in vouched for is not asked about twice, on `/mcp` or the
/// page (#113): what the app said is kept with the request.
fn settle_again(first: &Asked, asked: &mut Asked, d: Door, ctx: &Ctx) -> Result<Door, Resp> {
    if !matches!(asked.method, Method::Post | Method::Delete | Method::Put) || matches!(d.who, Some(Caller::Host(_))) || matches!(asked.host, HostSaid::Caller(_)) {
        return Ok(d);
    }
    let (body, host, held) = (std::mem::take(&mut asked.body), std::mem::replace(&mut asked.host, HostSaid::Unasked), std::mem::take(&mut asked.held));
    *asked = Asked { body, host, held, ..first.unsettled() };
    settle_name(asked, ctx);
    door(asked, ctx)
}

/// Whoever signed in on the page still is: asked again once a write has the space to itself, as it may
/// have waited for that. `Some` turns it away.
fn signed_out_since(req: &Asked, ctx: &Ctx) -> Option<Resp> {
    (Me::of(req, ctx) != req.me).then(|| json_response_private(401, &json!({ "error": sign_in_first(ctx) })))
}

/// How long a body may take: a minute, and for a long one as long as 8 KB a second needs, so a large
/// bundle over a slow line arrives, and a request nobody finishes is worth nothing later. Never more
/// than ten minutes, however long it says it is: a body that trickles in holds a thread all along.
const BODY_WAIT: Duration = Duration::from_secs(60);
const BODY_PER_SEC: u64 = 8 * 1024;
const BODY_MOST_WAIT: Duration = Duration::from_secs(10 * 60);
const BODY_IDLE: Duration = Duration::from_secs(30);
const BODY_BROKEN: &str = "The request's body could not be read to its end, so nothing was done with it. Send it again.";
const BODY_TOO_SLOW: &str = "The request's body took too long to arrive, so nothing was done with it. Send it again.";

/// A minute, or less in a debug build's tests.
fn body_wait() -> Duration {
    if cfg!(debug_assertions) { std::env::var("LOREFILE_TEST_BODY_MS").ok().and_then(|v| v.parse().ok()).map(Duration::from_millis).unwrap_or(BODY_WAIT) } else { BODY_WAIT }
}

/// The longest a body may go without a byte (`BODY_IDLE`, less in a debug build's tests): then the request
/// is answered 408, and what it read is let go.
pub(crate) fn body_idle() -> Duration {
    BODY_IDLE.min(body_wait())
}

/// Whether `got` bytes after `since` is in time.
fn in_time(since: Instant, got: usize) -> bool {
    let wait = body_wait();
    since.elapsed() <= (wait + Duration::from_secs(got as u64 / BODY_PER_SEC)).min(BODY_MOST_WAIT.max(wait))
}

/// Give the connection a request came on a read timeout (`body_idle`): tiny_http sets none, so a body that
/// stops coming would hold its thread, and what it holds of the bodies' memory, for as long as its sender
/// keeps the connection open. The connection is found among this process's open files by its two
/// addresses, the port it came in on and the sender's. (Elsewhere than Unix, nothing is done.)
#[cfg(unix)]
fn time_out_reads(port: u16, peer: std::net::SocketAddr, after: Duration) {
    use std::os::fd::{FromRawFd, RawFd};
    let listed = if cfg!(target_os = "linux") { "/proc/self/fd" } else { "/dev/fd" };
    let Ok(rd) = std::fs::read_dir(listed) else { return };
    let fds: Vec<RawFd> = rd.flatten().filter_map(|e| e.file_name().to_str()?.parse().ok()).collect();
    for fd in fds {
        // SAFETY: the descriptor is looked at, never taken: `ManuallyDrop` never closes it, and one that is
        // no socket, or was closed meanwhile, only makes the calls below fail
        let s = std::mem::ManuallyDrop::new(unsafe { std::net::TcpStream::from_raw_fd(fd) });
        if s.peer_addr().ok() == Some(peer) && s.local_addr().is_ok_and(|a| a.port() == port) {
            let _ = s.set_read_timeout(Some(after));
            return;
        }
    }
}

#[cfg(not(unix))]
fn time_out_reads(_port: u16, _peer: std::net::SocketAddr, _after: Duration) {}

/// What the request bodies being answered may hold in memory at once, in this process, whichever server
/// or host answers them: the bytes read, and what reading them as JSON makes of them (`json_cost`). A
/// body that would go past it is refused, 503 while others hold it, 413 when it could never fit.
const BODIES_AT_ONCE: usize = 512 * 1024 * 1024;
static BODIES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
const BODIES_BUSY: &str = "Other uploads fill this server's memory just now, so this one was not read. Send it again in a moment.";

/// A request body's share of `BODIES_AT_ONCE`, given back when the request is done.
#[derive(Debug, Default)]
struct Held(usize);

impl Held {
    /// `n` bytes more, if they fit.
    fn more(&mut self, n: usize) -> bool {
        use std::sync::atomic::Ordering::SeqCst;
        let mut now = BODIES.load(SeqCst);
        loop {
            let Some(then) = now.checked_add(n).filter(|t| *t <= BODIES_AT_ONCE) else { return false };
            match BODIES.compare_exchange_weak(now, then, SeqCst, SeqCst) {
                Ok(_) => {
                    self.0 += n;
                    return true;
                }
                Err(seen) => now = seen,
            }
        }
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        BODIES.fetch_sub(self.0, std::sync::atomic::Ordering::SeqCst);
    }
}

/// What reading `bytes` as JSON may take in memory besides the bytes themselves: its text once more,
/// and each value (a number, a string, an array's or an object's entry) about 80 bytes. `[0,0,0,…]` makes
/// forty times its size of values; a bundle, which is mostly text, about once.
fn json_cost(bytes: &[u8]) -> usize {
    let (mut values, mut in_string, mut escaped) = (1usize, false, false);
    for b in bytes {
        match (in_string, escaped, b) {
            (true, true, _) => escaped = false,
            (true, false, b'\\') => escaped = true,
            (true, false, b'"') => in_string = false,
            (true, false, _) => {}
            (false, _, b'"') => in_string = true,
            (false, _, b',' | b':' | b'[' | b'{') => values += 1,
            _ => {}
        }
    }
    bytes.len().saturating_add(values.saturating_mul(80))
}

/// Whether a request let in has a body that is read.
fn reads_body(asked: &Asked, door: &Door) -> bool {
    if door.oauth { asked.method == Method::Post } else { matches!(asked.method, Method::Post | Method::Delete | Method::Put) }
}

/// Read the request's body into `asked`, or refuse one over its limit (before reading when it says its
/// length, `len`, else as soon as it passes the limit) or past its time (`in_time`).
fn read_body(from: &mut dyn Read, len: Option<usize>, asked: &mut Asked, door: &Door, uploads: Uploads) -> Result<(), Resp> {
    if !reads_body(asked, door) {
        return Ok(());
    }
    let (cap, words) = uploads.body_cap(door.oauth, &asked.path);
    let busy = || json_response_private(503, &json!({ "error": BODIES_BUSY })).with_header(header("Retry-After", "5"));
    let long = len.is_some_and(|n| n > cap) || {
        let (since, mut bytes, mut part) = (Instant::now(), Vec::new(), [0u8; 16 * 1024]);
        let mut held = Held::default();
        let mut from = from.take(cap as u64 + 1);
        loop {
            match from.read(&mut part) {
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Ok(n @ 1..) => {
                    // what arrives counts as it arrives: a slow body holds its bytes too
                    if !held.more(n) {
                        return Err(busy());
                    }
                    bytes.extend_from_slice(&part[..n]);
                }
                Ok(_) => break,
                // no byte within `body_idle`, or a connection that broke: half a body is never taken for one
                Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => return Err(json_response(408, &json!({ "error": BODY_TOO_SLOW }))),
                Err(_) => return Err(json_response(400, &json!({ "error": BODY_BROKEN }))),
            }
            if !in_time(since, bytes.len()) {
                return Err(json_response(408, &json!({ "error": BODY_TOO_SLOW })));
            }
        }
        // counted before it is read as text: one cut at the limit may end inside a character
        let long = bytes.len() > cap;
        if !long {
            // and what reading it as JSON will make of it, before anything does
            let cost = json_cost(&bytes);
            if bytes.len().saturating_add(cost) > BODIES_AT_ONCE {
                return Err(json_response(413, &json!({ "error": format!("the request body holds too many values to be read: {} of text is read as {} at most", crate::bundle::size_words(bytes.len()), crate::bundle::size_words(BODIES_AT_ONCE)) })));
            }
            if !held.more(cost) {
                return Err(busy());
            }
        }
        asked.body = String::from_utf8(bytes).unwrap_or_default();
        asked.held = held;
        long
    };
    match long {
        false => Ok(()),
        true if door.oauth => Err(json_response(413, &json!({ "error": "invalid_request", "error_description": format!("the body is larger than {}", words) }))),
        true => Err(json_response(413, &json!({ "error": format!("the request body is larger than {}", words) }))),
    }
}

/// Before the body is read: who may come in. `Err` is the answer to a request that needs no body or
/// is turned away.
fn door(req: &Asked, ctx: &Ctx) -> Result<Door, Resp> {
    let Asked { method, full_path, params, space: prefix_space, path, .. } = req;
    let is_page = req.is_page();

    // open to everyone: the health check, and signing in and out
    if *method == Method::Get && full_path == "/healthz" {
        return Err(json_response(200, &json!({ "ok": true })));
    }
    // no login: a page on another site can point its own name at this machine (DNS rebinding) and
    // then read and write as if it were this page. Only the names this server answers to pass.
    if ctx.token.is_none() {
        if let Some(h) = header_value(req, "Host").filter(|h| !host_allowed(h, &ctx.hosts)) {
            let words = format!("this server runs with --no-auth, so it answers only to localhost, 127.0.0.1, [::1] and the address it is bound to, not to `{}`. Behind a proxy or in Docker, start it with --allow-host {}", h.trim(), host_only(&h).to_ascii_lowercase());
            let resp = if is_page { text_response(403, "text/plain; charset=utf-8", words) } else { json_response(403, &json!({ "error": words })) };
            return Err(resp);
        }
    }
    // the app's own sign-in answered with something the server can't take (#113): its words, and nothing else
    if let HostSaid::Refused(why) = &req.host {
        return Err(if is_page { text_response(403, "text/plain; charset=utf-8", why.clone()) } else { json_response(403, &json!({ "error": why })) });
    }
    // OAuth for connectors: the public address this request came through, when OAuth answers
    // on it (HTTPS-marked, or the pinned address). Plain http://127.0.0.1 gets None and no new routes.
    let public = ctx.oauth.as_ref().and_then(|o| o.public_origin(&|name| header_value(req, name)));
    if public.is_some() && oauth::is_route(full_path) {
        return Ok(Door { who: None, public, oauth: true });
    }
    // a discovery address Lorefile does not serve (openid-configuration and the like): 404 for
    // everyone, before the login. A 401 here tells a client to sign in to learn how to sign in.
    if full_path.starts_with("/.well-known/") || path.starts_with("/.well-known/") {
        return Err(json_response(404, &json!({ "error": "not found" })));
    }
    if *method == Method::Get && path == "/api/auth" {
        // whether a login is needed and whether this browser has it, never the token itself: any
        // script on the page could read this answer (the token is `POST /api/auth/reveal`)
        let mut j = json!({ "required": ctx.token.is_some(), "signed_in": signed_in(req, ctx, true) });
        // who a signed-in browser is (#108), so the page types no name for a person
        match &req.me {
            Me::Nobody => {}
            me => {
                j["owner"] = json!(*me == Me::Owner);
                j["me"] = json!(me.person().map(|p| p.name.as_str()));
                j["team"] = json!(ctx.token.is_some() && ctx.team.any());
                j["review_required"] = json!(ctx.require_review);
            }
        }
        team_tools_routes::tell_page(req, ctx, &mut j);
        // somebody the app that runs Lorefile inside it signed in (#113): no name to type, no sign-out here,
        // and what the app lets them do. Their edits wait for somebody else when they may suggest only
        if let Some(h) = req.me.host() {
            j["app_sign_in"] = json!(true);
            j["level"] = json!(h.level);
            j["team"] = json!(true);
            j["review_required"] = json!(ctx.require_review || h.level == tokens::Level::Propose);
        }
        return Err(json_response(200, &j));
    }
    // the link the terminal printed: keep the token as a cookie and take it out of the address bar
    if is_page && ctx.token.is_some() {
        if let Some(t) = params.get("token") {
            return Err(match sign_in_with(t, req, ctx) {
                Ok(cookie) => redirect(full_path).with_header(cookie_header(req, ctx, Some(&cookie))),
                Err(why) => login_page(ctx, full_path, Some(why)),
            });
        }
    }
    let is_login = *method == Method::Post && path == "/api/login";
    let is_logout = *method == Method::Post && path == "/api/logout";
    let mut who = None;
    if path == "/mcp" {
        // MCP clients send the bearer header (the agent token, or an OAuth access token); the page's cookie does not open it
        who = match caller(req, ctx, public.as_deref(), prefix_space.as_deref(), method.as_str(), full_path) {
            Ok(w) => w,
            Err(why) => {
                return Err(json_response(403, &json!({ "error": why })));
            }
        };
        // the page's password sent here: say which token agents use and where it is, never echo either
        if who.is_none() && ctx.token.as_deref().is_some_and(|want| bearer(req).is_some_and(|t| same_token(&t, want))) {
            return Err(json_response(401, &json!({ "error": LOGIN_TOKEN_ON_MCP })).with_header(header("WWW-Authenticate", "Bearer")));
        }
        if who.is_none() && bearer(req).is_some_and(|t| t.starts_with(team::PREFIX)) {
            return Err(json_response(401, &json!({ "error": PERSON_ON_MCP })).with_header(header("WWW-Authenticate", "Bearer")));
        }
        // a named token that is no token (revoked, or never made): said without the product's name or its files, so a
        // customer key revoked reads no more of Lorefile than one that works (the 0.4.29 security review, S5)
        if who.is_none() && bearer(req).is_some_and(|t| t.starts_with(tokens::PREFIX)) {
            return Err(json_response(401, &json!({ "error": NO_SUCH_KEY })).with_header(header("WWW-Authenticate", "Bearer")));
        }
        if who.is_none() {
            let resp = match (&ctx.oauth, &public) {
                // on an OAuth address the 401 says where to sign in (RFC 9728)
                (Some(o), Some(origin)) => json_response(401, &json!({ "error": "sign in: ChatGPT and Claude connect here with OAuth; Claude Code can also send Authorization: Bearer <agent token>, the agent token the server printed when it started, or a named token (lorefile token add)" }))
                    .with_header(header("WWW-Authenticate", &o.challenge(origin, full_path, bearer(req).is_some())))
                    .with_header(header("Vary", "Host, X-Forwarded-Host, X-Forwarded-Proto, Forwarded")),
                _ => json_response(401, &json!({ "error": "send Authorization: Bearer <agent token>, the agent token the server printed when it started (saved as agent_token in .lorefile/auth.toml, or in LOREFILE_AGENT_TOKEN), or a named token (lorefile token add)" })).with_header(header("WWW-Authenticate", "Bearer")),
            };
            return Err(resp);
        }
    } else if keys_path(path) && bearer(req).is_some() {
        // customer keys (Part 3.2): `/api/keys` takes a key-making key as its bearer, the one write a bearer makes; the
        // page's owner reaches it with the cookie, as every other page route
        let given = bearer(req).unwrap_or_default();
        // making or revoking a key-making key takes no bearer at all: whichever it is, it is told so (the 0.4.30 reviews)
        if makers_route(&req.method, path) {
            return Err(json_response_private(403, &json!({ "error": MAKER_BY_BEARER })));
        }
        match ctx.tokens.check(&given) {
            Some(g) if g.makes_keys => who = Some(Caller::Token(g)),
            _ => return Err(json_response(401, &json!({ "error": KEYS_BEARER })).with_header(header("WWW-Authenticate", "Bearer"))),
        }
    } else if !is_login && !is_logout && !signed_in(req, ctx, true) {
        // checked before the body is read: no one without the token gets 4 MB of our time
        // the page's address keeps a review link's `?review=<id>` through the sign-in form
        let next = match params.get("review").filter(|r| r.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')) {
            Some(r) => format!("{}?review={}", full_path, r),
            None => full_path.clone(),
        };
        let why = match bearer(req) {
            Some(t) if t.starts_with(team::PREFIX) => PERSON_BEARER,
            Some(t) if t.starts_with(tokens::PREFIX) || t.starts_with("lfa_") => AI_TOKEN_ON_PAGE,
            Some(t) if ctx.agent.as_deref().is_some_and(|a| same_token(&t, a)) => AGENT_TOKEN_TEAM,
            _ => sign_in_first(ctx),
        };
        let resp = if is_page { login_page(ctx, &next, None) } else { json_response(401, &json!({ "error": why })).with_header(header("WWW-Authenticate", "Bearer")) };
        return Err(resp);
    }
    Ok(Door { who, public, oauth: false })
}

/// An OAuth address's answer (`oauth::Server::handle`).
fn oauth_answer(req: &Asked, origin: &str, o: &oauth::Server, reg: &Mutex<Registry>, ctx: &Ctx) -> Resp {
    let get = |name: &'static str| header_value(req, name);
    // only a person signed in on the page approves (0.3.6): the page's cookie, sent from this
    // server's own page (an Origin that matches), never a token in a header or typed into the form
    let from_here = get("Origin").is_some_and(|o| o.trim().eq_ignore_ascii_case(origin));
    // the person's own spaces, for the Allow page's boxes (#78): only for a browser signed in on
    // the page, so a visitor who has not signed in learns no space's name (0.4.5 review, B1)
    let signed_in = ctx.token.is_some() && page_signed_in(req, ctx) && bearer(req).is_none();
    let approver = (signed_in && from_here).then_some("signed-in browser");
    let peer = peer_of(req.peer, get("X-Forwarded-For"));
    // a person's own spaces only (access per space, Part 5): no grant is ever made for one they can't open
    let reach = req.reach(ctx);
    let spaces: Vec<String> = if signed_in { lock(reg).user_spaces().iter().map(|s| s.id.clone()).filter(|id| reach.lists(id)).collect() } else { Vec::new() };
    let r = oauth::Req { method: req.method.as_str(), path: &req.full_path, query: &req.params, header: &get, body: &req.body, origin, approver, peer: &peer, spaces: &spaces, signed_in, person: req.me.person(), limited: signed_in && reach.limited() };
    reply_response(o.handle(&r))
}

/// The answer to a request that was let in, its body read. Nothing is sent here.
fn answer(req: &Asked, door: Door, reg: &Mutex<Registry>, ctx: &Ctx) -> Resp {
    let Door { who, public, oauth } = door;
    if let (true, Some(o), Some(origin)) = (oauth, &ctx.oauth, &public) {
        return oauth_answer(req, origin, o, reg, ctx);
    }
    // a list of spaces that can't be read hides nothing silently: whatever asks for the workspace's spaces is told why
    if let Some(no) = list_unread(req, ctx) {
        return no;
    }
    let (edit, single) = (ctx.edit, ctx.single);
    let root_s: &str = &ctx.root_s;
    let (method, path, params, prefix_space, body_text) = (req.method.clone(), req.path.clone(), &req.params, &req.space, &req.body);
    // whoever asks reads a space beside another, through its `uses:` or a reference, only as they open it, and saves
    // none they can't open (access per space): a page request as its sender, `/mcp` as its caller
    let reading = if path == "/mcp" { caller_reach(who.as_ref().unwrap_or(&Caller::Owner), ctx) } else { req.reach(ctx) };
    let _reading = crate::rules::Reading::set(Some(std::rc::Rc::new(move |id: &str| reading.open_as(id).is_some())));
    let is_page = req.is_page();
    let is_login = method == Method::Post && path == "/api/login";
    let is_logout = method == Method::Post && path == "/api/logout";
    let has_body = method == Method::Post || method == Method::Delete || method == Method::Put;
    let mut body: Json = if has_body { serde_json::from_str(body_text).unwrap_or(json!({})) } else { json!({}) };
    let content_type = header_value(req, "Content-Type").map(|c| c.to_ascii_lowercase()).unwrap_or_default();
    let json_body = content_type.contains("application/json");
    // the page sends its name on every request; a write whose body does not say `by` is by that name.
    // A signed-in person is always their own name (#108)
    if let Err(e) = settle_by(req, ctx, &mut body) {
        if has_body && !reads_by_post(&path, &body) {
            return json_response_private(403, &json!({ "error": e, "name_needed": true, "name_taken": true }));
        }
    }
    // a write from the page says who is making it (decision 6); scripts keep today's behaviour
    if (method == Method::Post || method == Method::Delete || method == Method::Put) && from_page(req) && !reads_by_post(&path, &body) && usable_name(&body, req).is_none() {
        return json_response_private(400, &json!({ "error": SAY_WHO, "name_needed": true }));
    }
    // and the name it gives is a person's or a team's, from the page or a script
    if (method == Method::Post || method == Method::Delete || method == Method::Put) && !reads_by_post(&path, &body) {
        if let Some(e) = agent_name_refusal(&body) {
            return json_response_private(400, &json!({ "error": e, "name_needed": true }));
        }
    }
    // customer keys (Part 3.2): made, listed, shown and revoked by a key-making key, or by the owner on the page
    if keys_path(&path) {
        return keys_api(req, reg, ctx, who.as_ref(), &method, &path, &body);
    }
    // the team's other tools: the owner's page of them, which says itself who may do what
    if let Some(resp) = team_tools_routes::api(req, reg, ctx, &method, &path, &body) {
        return resp;
    }
    // somebody the app signed in does what the level it gave them allows (#113), and one of the people what their
    // role in this space allows (access per space)
    if let Some(no) = host_refusal(req, &body) {
        return no;
    }
    if let Some(no) = person_refusal(req, reached_space(req, reg, &req.reach(ctx)).as_deref(), &body) {
        return no;
    }
    // an archived space is read-only, for the owner too (Part 14): restore it to change it. Said only to somebody
    // who opens it, the owner: to everybody else it is a space that isn't there, and the route answers so (S1)
    if matches!(method, Method::Post | Method::Put | Method::Delete) && !reads_by_post(&path, &body) && space_write(&path) {
        let reach = req.reach(ctx);
        if let Some(id) = reached_space(req, reg, &reach).filter(|id| reach.is_archived(id) && reach.open_as(id).is_some()) {
            return json_response_private(403, &json!({ "error": format!("{} is archived, so it is read-only. Restore it in Settings › Workspace › Spaces to change it.", id), "archived": true }));
        }
    }

    // sign in: the login screen's form (a redirect back), or a script's JSON (a JSON answer)
    if is_login || is_logout {
        let form = req.is_form();
        let fields = if form { query_params(&format!("?{}", body_text)).1 } else { HashMap::new() };
        let next = fields.get("next").map(|n| local_path(n)).unwrap_or_else(|| "/".to_string());
        let resp = if is_logout {
            // a browser signed in changes the cookie for everyone (they share one login token), so a copy
            // stops working; anyone else only clears their own. A page on another origin (another port on
            // this machine, a sibling subdomain: the same site, so the cookie goes with it) changes nothing
            // at all (0.3.6 review of #23, T5)
            if !origin_matches(req) {
                return json_response_private(403, &json!({ "error": "Sign out comes from the page itself: this request came from another origin, so nobody was signed out" }));
            }
            // one of the people ends their own sign-in only (#108)
            if let Me::Person(p) = &req.me {
                if let Err(e) = ctx.team.sign_out(&p.id) {
                    return json_response_private(500, &json!({ "error": e }));
                }
            }
            let ended = ctx.token.is_some() && req.me == Me::Owner;
            if ended {
                ctx.sign_out();
            }
            let r = if form { redirect("/") } else { json_response_private(200, &json!({ "ok": true, "signed_in": false, "every_browser_signed_out": ended })) };
            r.with_header(cookie_header(req, ctx, None))
        } else {
            match ctx.token.as_ref().map(|_| sign_in_with(&req.typed_token(), req, ctx)) {
                None => if form { redirect(&next) } else { json_response_private(200, &json!({ "ok": true, "required": false })) },
                Some(Ok(cookie)) => {
                    let r = if form { redirect(&next) } else { json_response_private(200, &json!({ "ok": true, "signed_in": true })) };
                    r.with_header(cookie_header(req, ctx, Some(&cookie)))
                }
                Some(Err(why)) => if form { login_page(ctx, &next, Some(why)) } else { json_response_private(401, &json!({ "error": why })) },
            }
        };
        return resp;
    }

    // the agent token, when a person presses "Show the agent token" (Agents › Connect): signed in, with
    // the page's write header and a matching Origin, so no other site and no plain GET gets it
    if path == "/api/auth/reveal" {
        let resp = if method != Method::Post {
            json_response(405, &json!({ "error": "POST /api/auth/reveal, with the page's X-Lorefile header" })).with_header(header("Allow", "POST"))
        } else if !write_allowed(req) {
            json_response_private(403, &json!({ "error": WRITE_REFUSED }))
        } else if req.me != Me::Owner {
            json_response_private(403, &json!({ "error": "Only the owner sees the agent token. Your AI apps get tokens of their own: Settings › Connect my AI." }))
        } else {
            // the agent token (0.3.6): what a person gives an agent; the login token is never handed out
            json_response_private(200, &json!({ "required": ctx.token.is_some(), "token": ctx.agent, "agent_token": ctx.agent }))
        };
        return resp;
    }

    // Settings › Storage (#110): the bucket the space is kept in, and nothing of its key
    if method == Method::Get && path == "/api/storage" {
        return json_response(200, &ctx.home.as_ref().map(|h| h.json()).unwrap_or(json!({ "bucket": null })));
    }

    // Settings › Connections: named agent tokens (#43), listed and revoked; the command line makes them
    if path == "/api/tokens" || path.starts_with("/api/tokens/") {
        return tokens_api(req, reg, ctx, &method, &path, &body);
    }

    // Settings › Workspace › Spaces (Part 14): each space, what builds on it, Archive and Restore, for the owner
    if path == "/api/workspace/spaces" || path.starts_with("/api/workspace/spaces/") {
        return workspace_spaces(req, reg, ctx, &method, &path, &body);
    }

    // Settings › House rules (0.4.34): read by everybody signed in, changed by the workspace's owner
    if path == "/api/house-rules" || path.starts_with("/api/house-rules/") {
        return house_rules_api(req, ctx, &method, &path, &body);
    }

    // Settings › Team (#108)
    if path == "/api/team" || path.starts_with("/api/team/") {
        return team_api(req, reg, ctx, &method, &path, &body);
    }

    // Settings › Connections: the agents that signed in with OAuth, and the names "Acts as" suggests
    if path == "/api/oauth/connections" || path.starts_with("/api/oauth/connections/") || path == "/api/oauth/callers" {
        return oauth_api(req, reg, ctx, &method, &path, &body);
    }

    // the page itself, for any space: with the app's menu links and items in it when it gave some (#112,
    // #137), else exactly as it is; a frame in it shows this site alone when it opens the app's pages
    // inside itself (#136)
    if is_page {
        let page = ctx.page.clone().unwrap_or_else(|| page_html(team_tools_routes::shown(ctx)).to_string());
        return packed(req, if ctx.page_frames { framing_page(page) } else { html_response(200, page) });
    }

    // MCP over Streamable HTTP: one JSON-RPC message or a batch per POST, answered as plain JSON;
    // a session's notification stream on GET (#61)
    if path == "/mcp" {
        let who = who.as_ref().unwrap_or(&Caller::Owner);
        let resp = match method {
            Method::Post => {
                // where a person opens the page from here: the public address, else this machine's own
                let base = public.clone().or_else(|| header_value(req, "Host").filter(|h| is_loopback(host_only(h))).map(|h| format!("http://{}", h)));
                // the message is read again as JSON-RPC: one copy of it in memory at a time (`json_cost`)
                drop(body);
                mcp_http(req, reg, ctx, prefix_space.as_deref(), json_body, body_text, who, base)
            }
            Method::Get => json_response(405, &json!({ "error": if ctx.mcp.streams_on() { NO_STREAM_ASKED } else { NO_STREAMS } })).with_header(header("Allow", ctx.mcp.allow())),
            // with sessions off (#116) there is none to end: whatever id it names, it is gone
            Method::Delete if !ctx.mcp.sessions => Response::from_string(String::new()).with_status_code(StatusCode(204)),
            Method::Delete => match header_value(req, "Mcp-Session-Id").map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
                // the agent ends its session: its name and what it last read are forgotten, and its stream closes
                Some(sid) => {
                    let ended = sessions(ctx).end(&sid, &Holder::of(who));
                    if ended {
                        ctx.changes.other();
                        Response::from_string(String::new()).with_status_code(StatusCode(204))
                    } else {
                        json_response(404, &json!({ "error": UNKNOWN_SESSION }))
                    }
                }
                None => Response::from_string(String::new()).with_status_code(StatusCode(204)),
            },
            _ => json_response(405, &json!({ "error": "method not allowed" })).with_header(header("Allow", ctx.mcp.allow())),
        };
        return resp;
    }

    // changing a workspace's spaces on a branch: on the person's branch in each space, so a required review
    // holds at its Publish, which the route refuses
    if path == "/api/structure" || path.starts_with("/api/structure/") {
        return structure_routes::api(req, reg, ctx, &method, &path, &body, json_body, prefix_space.as_deref());
    }

    // a required review (#108): what would write past it stops here, whatever the route does
    if ctx.require_review && writes_past_review(req, &body) {
        return if write_allowed(req) { review_first(if path == "/api/spaces" { REVIEW_NEW_SPACE } else if moves_to_private(&path, &body) { REVIEW_PRIVATE } else { REVIEW_FIRST }) } else { json_response_private(403, &json!({ "error": WRITE_REFUSED })) };
    }

    // everything from here touches the registry, held only long enough to find the space; the
    // request then works on its own copy of the space (an `Arc`), so a slow one, git included,
    // never holds up another request or another space. Bodies are already read.

    // a new space, or an example added, only by somebody who may make one (access per space, decision 14), and a
    // copy only of a space they open (Part 13)
    if method == Method::Post && (path == "/api/spaces" || path == "/api/examples/add") && write_allowed(req) {
        let reach = req.reach(ctx);
        if !reach.may_make_space() {
            let why = if matches!(req.me, Me::Host(_)) { HOST_NO_NEW_SPACE } else { crate::access::NO_NEW_SPACE };
            return json_response_private(403, &json!({ "error": why }));
        }
        let from = str_field(&body, "from").trim().to_string();
        // a copy of a space (not blank, the starter or templates): of one they open only
        let copy = !(from.is_empty() || from == "blank" || from == "starter" || from.starts_with("template:"));
        let found = if copy { Some(lock(reg).resolve(Some(&from)).unwrap_or_else(|_| from.clone())) } else { None };
        if path == "/api/spaces" && found.is_some_and(|id| reach.open_as(&id).is_none()) {
            return json_response_private(400, &json!({ "error": format!("nothing to copy: no space named '{}'", from) }));
        }
        // what it builds on ("Builds on", 0.4.32): spaces they open only
        if path == "/api/spaces" {
            if let Err(e) = bases_named(reg, &reach, &body) {
                return json_response_private(400, &json!({ "error": e }));
            }
        }
    }
    // who opens a new space besides its maker, the owner and everybody set to every space (Part 10), checked
    // before anything is made; and an id still on somebody's list is not reused quietly
    let mut opens_new: Vec<(Person, Role)> = Vec::new();
    if method == Method::Post && path == "/api/spaces" && write_allowed(req) && edit.allow {
        opens_new = match new_space_people(req, ctx, &body) {
            Ok(o) => o,
            Err(no) => return no,
        };
        let id = crate::spaces::slug(str_field(&body, "name"));
        // an id an archived space still holds asks first (Part 14): its folder is there, so restore it or pick another
        if req.reach(ctx).is_archived(&id) {
            let words = if req.me == Me::Owner { format!("{} is archived: restore it (Settings › Workspace › Spaces), or give the new space another name.", id) } else { format!("a space called '{}' already exists: give the new space another name.", id) };
            return json_response_private(409, &json!({ "error": words, "ask": "archived", "id": id }));
        }
        if !id.is_empty() && !lock(reg).spaces.contains_key(&id) {
            if let Some(ask) = still_listed(req, ctx, &id, &body) {
                return ask;
            }
        }
    }

    // the list of spaces, and creating one
    // what waits in each space for this person, worked out when the switcher opens, never on a page load (0.4.31)
    if path == "/api/spaces/pending" && method == Method::Get {
        return json_response_private(200, &structure_routes::spaces_pending(req, reg, ctx));
    }
    if path == "/api/spaces" {
        let resp = match method {
            Method::Get => {
                let mut j = reached_spaces(spaces_json(reg, ctx), &req.reach(ctx), &req.me);
                // which space is internal: told to the workspace's owner only (0.4.29), now in the switcher too, and to
                // whoever owns every space as the owner does, as an app's own sign-in passes its workspace's owner (0.4.32)
                if matches!(req.me, Me::Owner | Me::Nobody) || req.reach(ctx).owns_every_space() {
                    j["can_mark_internal"] = json!(true);
                    let marked = crate::workspace::internal(&ctx.root).unwrap_or_default();
                    for s in j["spaces"].as_array_mut().into_iter().flatten() {
                        if s["id"].as_str().is_some_and(|id| marked.iter().any(|m| m == id)) {
                            s["internal"] = json!(true);
                        }
                    }
                }
                json_response(200, &j)
            }
            Method::Post if !write_allowed(req) => json_response_private(403, &json!({ "error": WRITE_REFUSED })),
            Method::Post if !json_body => json_response_private(415, &json!({ "error": "send the body as application/json" })),
            Method::Post if !edit.allow => json_response_private(403, &json!({ "error": "edit mode is off; start the server with --allow-edit to create spaces", "editable": false })),
            Method::Post => {
                // the folder is taken under the lock; writing it and starting its history happen
                // without it. Two statements: a guard lives to the end of its statement, so one
                // chain would hold the lock through the copy, the compile and `git commit`
                let bases = bases_named(reg, &req.reach(ctx), &body).unwrap_or_default();
                let about = str_field(&body, "description").split_whitespace().collect::<Vec<_>>().join(" ");
                if about.chars().count() > crate::mcp::SPACE_ABOUT_MAX {
                    return json_response_private(400, &json!({ "error": format!("What the space is for is at most {} characters", crate::mcp::SPACE_ABOUT_MAX) }));
                }
                let internal = body.get("internal").and_then(Json::as_bool) == Some(true);
                if internal && !(matches!(req.me, Me::Owner | Me::Nobody) || req.reach(ctx).owns_every_space()) {
                    return json_response_private(403, &json!({ "error": "Only the workspace's owner marks a space internal: make it without the mark, and ask the owner (Settings › Workspace › Spaces)." }));
                }
                let plan = lock(reg).plan_space(str_field(&body, "name"), str_field(&body, "from")).map(|p| p.building_on(&bases).described(&about));
                let by = usable_name(&body, req).unwrap_or_else(|| PAGE.to_string());
                // before anything can list it: its mark, nothing said of an older one of its name, and nobody an old list
                // still let in (0.4.38 reviews)
                let mut cleared = json!(null);
                let made = plan.and_then(|plan| {
                    let id = plan.id().to_string();
                    if internal {
                        if let Err(e) = crate::workspace::internal_from_the_start(&ctx.root, &id) {
                            plan.give_up();
                            return Err(format!("It can't be marked internal, so it was not made: {}", e));
                        }
                    }
                    crate::advice::forget(&ctx.root, &id);
                    cleared = match clear_listed(req, reg, ctx, &id, &body) {
                        Ok(did) => did,
                        Err(why) => {
                            plan.give_up();
                            if internal {
                                crate::workspace::not_made(&ctx.root, &id);
                            }
                            return Err(why);
                        }
                    };
                    let made = plan.make_by(&by);
                    if made.is_err() && internal {
                        crate::workspace::not_made(&ctx.root, &id);
                    }
                    made
                });
                match made {
                    Ok(space) => {
                        let space = lock(reg).add_space(space);
                        proposals::log(&space.dir, &by, &format!("created the space {}{}", space.id, if str_field(&body, "from").is_empty() { String::new() } else { format!(" from {}", str_field(&body, "from")) }), "ontology.yaml");
                        crate::events::emit(&space.dir, crate::events::saved(&by, &[("ontology.yaml".to_string(), None)], &format!("Created the space {}", space.id), None, &[]));
                        if internal {
                            team::log_line(&ctx.root, &by, "", std::slice::from_ref(&space.id), &format!("made {} internal: no customer key reads it, or a space built on it", space.id));
                        }
                        // who opens it (access per space, Part 10): the people added on the screen get their role in it
                        let opened = open_new_space(req, ctx, &space.id, &body, &opens_new, cleared);
                        // the AI's suggestion it answers (0.4.38) leaves Needs you, for somebody who sees it
                        structure_routes::made_suggested(req, ctx, &by, str_field(&body, "suggested"), &space.id);
                        json_response_private(200, &json!({ "ok": true, "written": true, "internal": internal, "space": space, "history": space.history, "summary": format!("Created the space {}", space.id), "spaces": reached_spaces(spaces_json(reg, ctx), &req.reach(ctx), &req.me), "opened": opened }))
                    }
                    Err(e) => json_response_private(400, &json!({ "error": e })),
                }
            }
            _ => json_response(405, &json!({ "error": "method not allowed" })),
        };
        return resp;
    }

    // examples on request: the list, and adding one a person picked on the New space screen
    if path == "/api/examples" || path == "/api/examples/add" {
        return examples_api(req, reg, ctx, &method, &path, &body, json_body);
    }

    // the business templates a new space can start from (experimental): the same in every build
    if path == "/api/space_templates" {
        return match method {
            Method::Get => json_response(200, &crate::templates::list_json()),
            _ => json_response(405, &json!({ "error": "method not allowed" })),
        };
    }

    // which space does this request mean? Found under the lock, worked on without it.
    // a space its sender can't open is one that isn't there, to them (access per space, Part 4; #113, #78): the
    // same answer as an unknown space, before the space is looked up or loaded. A bare `/api/…` names the first
    // space they open
    let reach = req.reach(ctx);
    let want = reached_space(req, reg, &reach);
    let (space_id, space, spaces_root, slot) = {
        let mut r = lock(reg);
        let Some(space_id) = want else {
            return json_response(404, &json!({ "error": "no space yet: create one in the page (or start the server on an ontology folder)", "no_spaces": true }));
        };
        // a space deleted while this server held it is one that isn't there (the 0.4.35 security review, S2)
        r.forget_if_gone(&space_id);
        let Some(space) = reach.open_as(&space_id).and_then(|_| r.info(&space_id).cloned()) else {
            let ids: Vec<&String> = r.spaces.keys().filter(|id| reach.open_as(id).is_some()).collect();
            return json_response(404, &json!({ "error": format!("no space named '{}'", space_id), "spaces": ids }));
        };
        let slot = match r.slot(&space_id) {
            Ok(s) => s,
            Err(e) => {
                return json_response(500, &json!({ "error": format!("{} could not be loaded: {:#}", space_id, e), "space": space_id }));
            }
        };
        (space_id, space, r.root.clone(), slot)
    };
    let touched = || lock(reg).touched(&space_id);
    // a space (or a base it uses) in a newer format: every read and write answers with E019's one
    // sentence, never with what this Lorefile reads of it (the page shows it as the space's banner)
    // (`/api/reload` is the page's `validate`: it answers with the report, which says E019)
    if path.starts_with("/api/") && path != "/api/reload" {
        if let Ok((l, reread)) = slot.read() {
            if reread {
                touched();
            }
            if let Some(sentence) = l.ont.newer_refusal() {
                return json_response(409, &json!({ "error": sentence, "code": "E019", "space": space_id }));
            }
        }
    }
    // the space as its files are now, to read; `touched` when it was read again
    let read = |slot: &Slot| {
        let r = slot.read();
        if matches!(r, Ok((_, true))) {
            touched();
        }
        r.map(|(l, _)| l)
    };
    // shipped examples never take writes, whatever the flags say
    let base_edit = if space.builtin { EditConfig::default() } else { edit };
    // what the flags mean for this space (commit or not) asks git, so it is only worked out where it matters
    let space_edit = || if base_edit.allow { base_edit.for_space(&space.dir, &spaces_root) } else { base_edit };

    // named releases: the list, what changed since one, Mark, Remove, Go back (specs/2026-12-16-releases-and-email.md)
    if path == "/api/releases" || path.starts_with("/api/releases/") {
        let resp = releases_api(req, ctx, &slot, &space, &space_id, &spaces_root, space_edit(), &method, &path, params, &body, json_body);
        if method == Method::Post {
            touched();
            forget_drafts(ctx, &space_id);
        }
        return resp;
    }
    // Read it: while the page reads a release, nothing it sends writes (the page's buttons are off too), and no
    // check is answered from it: checks answer from main
    if reading_release(req).is_some() && matches!(method, Method::Post | Method::Put | Method::Delete) {
        if !reads_by_post(&path, &body) {
            return json_response_private(403, &json!({ "error": crate::releases::READING, "reading_release": true }));
        }
        if path == "/api/check" || (path == "/api/tool" && matches!(str_field(&body, "name"), "validate" | "check" | "constraints_for")) {
            return json_response_private(403, &json!({ "error": crate::releases::CHECKS_FROM_MAIN, "reading_release": true }));
        }
    }

    // history: start it, commit, undo a change, share with a remote, push and pull
    if method == Method::Post && path.starts_with("/api/git/") {
        let what = path["/api/git/".len()..].to_string();
        let resp = if !write_allowed(req) {
            json_response_private(403, &json!({ "error": WRITE_REFUSED }))
        } else if !json_body {
            json_response_private(415, &json!({ "error": "send the body as application/json" }))
        } else if space.builtin {
            json_response_private(403, &json!({ "error": SHIPPED_READ_ONLY, "editable": false, "builtin": true }))
        } else if !base_edit.allow {
            json_response_private(403, &json!({ "error": "edit mode is off; start the server with --allow-edit", "editable": false }))
        } else if what == "undo" {
            let cfg = space_edit();
            match slot.write() {
                Ok(_) if Me::of(req, ctx) != req.me => return signed_out_since(req, ctx).unwrap_or_else(|| json_response_private(401, &json!({ "error": sign_in_first(ctx) }))),
                Ok(_) if ctx.require_review && edit::on_main(&space.dir, str_field(&body, "hash")) != Ok(true) => review_first("This server requires a review, so Undo takes back a change that is on main, and this is not one of them: History lists them."),
                Ok(mut st) => {
                    let by = usable_name(&body, req).unwrap_or_else(|| PAGE.to_string());
                    let out = edit::undo(&st.dir, cfg, &st.report, str_field(&body, "hash"), &by);
                    let mut j = out.to_json();
                    if out.written {
                        j["summary"] = json!(format!("Put back how things were before '{}'", out.name));
                        // event: space_changed, from the save (edit::undo goes through apply_files)
                        proposals::log(&st.dir, &by, &format!("undid '{}'", out.name), &out.file);
                        st.reload();
                        j["git"] = edit::git_status(&st.dir).unwrap_or(Json::Null);
                        j["stats"] = json!(st.ont.stats());
                    }
                    json_response_private(out.status(), &j)
                }
                Err(e) => json_response_private(500, &json!({ "error": format!("{} could not be loaded: {:#}", space_id, e) })),
            }
        } else {
            // one change to the space's history at a time; readers go on meanwhile
            let mut writer = slot.write().ok();
            // Push anyway (#60): `{ "anyway": true, "by": "Sam" }`, by a person's name (the body's
            // `by` or the page's header; the gate above already refused an agent's or a stand-in's)
            let anyway = what == "push" && body.get("anyway").and_then(|v| v.as_bool()).unwrap_or(false);
            let decided_by = if anyway { usable_name(&body, req) } else { None };
            // what a refused Push would have carried, for the Share card's list
            let mut carried: Option<Json> = None;
            // what Sync did (#66): its counts and lists, and the items it waits on a person for
            let mut synced: Option<crate::sync::Done> = None;
            let r = match what.as_str() {
                "init" => match edit::init_space(&space.dir, &spaces_root, &usable_name(&body, req).unwrap_or_else(|| PAGE.to_string())).as_str() {
                    "on" => Ok("History is on: every change from now on is saved as a commit".to_string()),
                    edit::HISTORY_UNKNOWN => Err(edit::git_silent_save()),
                    other => Err(format!("history is {}", other)),
                },
                "commit" => edit::git_commit_all(&space.dir, str_field(&body, "message")).map(|h| format!("Committed {}", h)),
                "push" if anyway && decided_by.is_none() => Err(agent_name_refusal(&body).unwrap_or_else(|| SAY_WHO.to_string())),
                // a token the page sends for this one press: used for it, never written or logged
                "push" => edit::git_push_with(&space.dir, edit::NetAsk { token: body.get("token").and_then(|t| t.as_str()), anyway: decided_by.as_deref() }).map_err(|e| {
                    carried = e.travel.as_deref().map(edit::Travel::json);
                    e.words
                }),
                // a token the owner types for Push or Pull goes to this address
                "remote" if req.me.person().is_some() => Err("Only the owner of this server sets the address it shares with: whoever pushes sends their token there. Ask them to change it in Settings › Share this space.".to_string()),
                "remote" => edit::git_set_remote(&space.dir, &spaces_root, str_field(&body, "url")),
                "pull" => edit::git_pull_with(&space.dir, &spaces_root, edit::NetAsk { token: body.get("token").and_then(|t| t.as_str()), anyway: None }),
                // `{ "keep": [{ "item": "entity Invoice", "keep": "theirs" }], "seen": "…", "status": false }`:
                // `seen` is the answer's own, from the list the person was shown
                "sync" => sync_answers(&body).and_then(|keep| {
                    let ask = crate::sync::Ask { token: body.get("token").and_then(|t| t.as_str()), status: body.get("status").and_then(|v| v.as_bool()).unwrap_or(false), keep: &keep, seen: body.get("seen").and_then(|v| v.as_str()), include_private: true };
                    crate::sync::run(&space.dir, &spaces_root, &ask).map(|done| {
                        let said = done.said.clone();
                        synced = Some(done);
                        said
                    })
                }),
                _ => Err(format!("unknown git action `{}`", what)),
            };
            match r {
                // Sync's --status: counts and conflicts only, nothing written or logged
                Ok(s) if what == "sync" && body.get("status").and_then(|v| v.as_bool()).unwrap_or(false) => json_response_private(200, &json!({ "ok": true, "written": false, "summary": s, "sync": synced })),
                // Sync stopped at items both copies changed: nothing written, the items for the card
                Ok(s) if synced.as_ref().is_some_and(|d| !d.conflicts.is_empty() && !d.written) => json_response_private(409, &json!({ "error": s, "conflicts": synced.as_ref().map(|d| json!(d.conflicts)).unwrap_or(Json::Null), "sync": synced })),
                Ok(s) => {
                    // a Push anyway wrote its own activity line, with the counts only (#60)
                    // Sync's line has counts only too: a change's own words can name a private definition (#66)
                    let line = synced.as_ref().map(|d| d.line.clone()).unwrap_or_else(|| s.clone());
                    if decided_by.is_none() && !line.is_empty() {
                        let who = usable_name(&body, req).unwrap_or_else(|| PAGE.to_string());
                        proposals::log(&space.dir, &who, &line, "");
                        // a Pull (or a Sync that wrote) brings in another copy's changes; the rest change no file
                        if (what == "pull" && !s.starts_with("Already")) || synced.as_ref().is_some_and(|d| d.written) {
                            crate::events::emit(&space.dir, crate::events::saved(&who, &[], &line, None, &[]));
                        }
                    }
                    if what == "pull" || synced.as_ref().is_some_and(|d| d.written) {
                        // the files changed under us: read them again now rather than on the next request
                        if let Some(st) = writer.as_mut() {
                            st.reload();
                        }
                    }
                    let mut j = json!({ "ok": true, "written": true, "summary": s });
                    if let Some(d) = &synced {
                        j["written"] = json!(d.written);
                        j["sync"] = json!(d);
                    }
                    json_response_private(200, &j)
                }
                Err(e) => {
                    let mut j = json!({ "error": e });
                    match carried {
                        // Push refused: the items, as the Share card lists them (#60)
                        Some(items) => j["private"] = items,
                        None if anyway && decided_by.is_none() => j["name_needed"] = json!(true),
                        None => {}
                    }
                    json_response_private(400, &j)
                }
            }
        };
        touched();
        forget_drafts(ctx, &space_id);
        return resp;
    }

    // a person's draft: its state, Publish, Discard, Update my draft
    if path == "/api/draft" || path.starts_with("/api/draft/") {
        let resp = draft_api(req, ctx, &slot, &space, &spaces_root, space_edit(), &method, &path, &body, json_body);
        touched();
        return resp;
    }

    if method == Method::Post && path == "/api/reload" {
        // folders added or removed outside the server, then this space read again
        let slot = {
            let mut r = lock(reg);
            r.rescan();
            r.touched(&space_id);
            r.slot(&space_id)
        };
        let resp = match slot.and_then(|slot| slot.write().map(|mut st| {
            st.reload();
            json!({ "ok": st.report.ok(), "stats": st.ont.stats(), "diagnostics": st.report.diags })
        })) {
            Ok(j) => json_response(200, &j),
            Err(e) => json_response(500, &json!({ "error": e.to_string() })),
        };
        return resp;
    }

    // Promote (#75): one definition of this space queued in the inbox of a space it builds on, found
    // through the registry (never a path from the request). Nothing in this space is written.
    if method == Method::Post && path == "/api/promote" {
        let resp = if !write_allowed(req) {
            json_response_private(403, &json!({ "error": WRITE_REFUSED }))
        } else if !json_body {
            json_response_private(415, &json!({ "error": "send the body as application/json" }))
        } else {
            let to = str_field(&body, "to").trim().to_string();
            let reach = req.reach(ctx);
            let (target, root) = {
                let r = lock(reg);
                // a space its sender can't open is one that isn't there (access per space)
                (r.resolve(Some(&to)).ok().filter(|id| reach.open_as(id).is_some()).and_then(|id| r.info(&id).cloned()), r.root.clone())
            };
            // Suggester or better in both spaces (decision 8); a base this space's own files name says so by name
            let names_base = read(&slot).is_ok_and(|st| st.ont.manifest.uses.iter().any(|u| u.space.as_deref().map(str::trim) == Some(to.as_str())));
            let cant = |id: &str| json_response_private(403, &json!({ "error": crate::access::promote_refusal(Some(reach.person.as_deref().unwrap_or("You")), id) }));
            if !matches!(req.me, Me::Owner | Me::Nobody) {
                if req.here.is_none_or(|r| r < Role::Suggester) {
                    return cant(&space_id);
                }
                match &target {
                    Some(t) if reach.open_as(&t.id).is_none_or(|r| r < Role::Suggester) => return cant(&t.id),
                    None if names_base => return cant(&to),
                    _ => {}
                }
            }
            match (target, read(&slot)) {
                (Some(t), Ok(st)) => {
                    let from_id = st.dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| space_id.clone());
                    let by = page_by(&body);
                    let decision = Some(str_field(&body, "decision").trim()).filter(|d| !d.is_empty());
                    let ask = crate::promote::Ask { kind: str_field(&body, "kind"), name: str_field(&body, "name"), decision, reason: str_field(&body, "reason"), via: &by, include_private: body.get("include_private").and_then(|v| v.as_bool()).unwrap_or(false) };
                    let target = crate::promote::Target { id: &t.id, dir: &t.dir, shipped: t.builtin };
                    match crate::promote::promote(&st.ont, &from_id, &target, &root, &ask) {
                        Ok(p) => {
                            let mut j = crate::promote::answer(&p, &t.id);
                            j["ok"] = json!(true);
                            json_response_private(200, &j)
                        }
                        Err(e) => json_response_private(409, &json!({ "error": format!("{} (nothing was queued)", e) })),
                    }
                }
                (None, _) => json_response_private(404, &json!({ "error": format!("there is no space `{}` here: promote goes up into a space this server holds that {} builds on (nothing was queued)", to, space_id) })),
                (_, Err(e)) => json_response(500, &json!({ "error": format!("{} could not be loaded: {:#}", space_id, e), "space": space_id })),
            }
        };
        touched();
        return resp;
    }

    // rename (Part 14): the space's name only; its id and address stay. It is an edit of the manifest like any
    // other, through `/api/edit`, so whoever edits or suggests in the space renames it, where their edits go: on
    // their branch, then Publish, a Suggester's Ask for review, and a review where one is required; everybody else
    // reads the old name until then. A Reader was refused above, with the sentence that says what they may do. A
    // token has no branch: the command line and the library queue a rename as a suggestion instead
    if path == "/api/space/rename" {
        if method != Method::Post {
            return json_response(405, &json!({ "error": "method not allowed" }));
        }
        if matches!(req.me, Me::Nobody) {
            return json_response_private(403, &json!({ "error": format!("A rename is a person's edit, on their branch: anybody who edits or suggests in {} renames it on the page (Settings › This space's name). From a token, queue it as a suggestion with `lorefile space rename`.", space_id) }));
        }
        let (file, text) = match crate::workspace::renamed_manifest(&spaces_root, &space_id, str_field(&body, "name")) {
            Ok(Some(f)) => f,
            Ok(None) => return json_response_private(200, &json!({ "ok": true, "written": false, "summary": format!("{} is called that already", space_id) })),
            Err(e) => return json_response_private(400, &json!({ "error": e })),
        };
        let mut edit = req.unsettled();
        edit.path = "/api/edit".into();
        edit.full_path = format!("/s/{}/api/edit", space_id);
        edit.space = Some(space_id.clone());
        let mut b = json!({ "file": file, "content": text, "summary": format!("Renamed the space to {}", str_field(&body, "name").split_whitespace().collect::<Vec<_>>().join(" ")) });
        if let Some(by) = body.get("by") {
            b["by"] = by.clone();
        }
        edit.body = b.to_string();
        (edit.me, edit.host, edit.taken, edit.sure, edit.reach, edit.here) = (req.me.clone(), req.host.clone(), req.taken.clone(), req.sure, req.reach.clone(), req.here);
        return answer(&edit, Door { who: None, public, oauth: false }, reg, ctx);
    }

    // the space's own people (access per space, Part 3 and decision 9): who opens this space and as what, for the
    // workspace's owner and an Owner of this space; they change it among the people already on the team
    if path == "/api/access" {
        return space_people(req, reg, ctx, &slot, &space_id, &method, &body);
    }

    // the People screen: names from this space, plus (on the page only) names from the other spaces
    // this server serves, never shipped examples
    if method == Method::Get && (path == "/api/people" || path == "/api/people/plan") {
        // from the spaces its sender opens only (access per space, Part 13)
        let mut other: Vec<String> = if path == "/api/people" { crate::spaces::other_names_where(reg, &space_id, &|id| reach.lists(id)) } else { Vec::new() };
        let history_on = !space.builtin && space_edit().commit;
        let editable = base_edit.allow && !space.builtin;
        let resp = match read(&slot) {
            Ok(st) if path == "/api/people/plan" => match crate::people::rename_plan(&st.ont, params.get("from").map(|s| s.as_str()).unwrap_or(""), params.get("to").map(|s| s.as_str()).unwrap_or("")) {
                Ok(p) => json_response_private(200, &json!({ "from": p.from, "to": p.to, "merge": p.merge, "counts": p.counts, "counts_words": p.counts_words(), "lossy": p.lossy, "files": p.files.iter().map(|(f, _)| f.clone()).collect::<Vec<_>>() })),
                Err(e) => json_response_private(400, &json!({ "error": e })),
            },
            Ok(st) => {
                let d = people_derived(&st, history_on);
                // names other spaces have that this one has by no name or other spelling, looked up (0.4.24)
                let here: std::collections::HashSet<String> = d.people.iter().flat_map(|p| std::iter::once(&p.name).chain(p.also.iter())).map(|n| crate::people::fold(n)).collect();
                other.retain(|n| !here.contains(&crate::people::fold(n)));
                let mut j = d.to_json();
                j["other_spaces"] = json!(other);
                j["editable"] = json!(editable);
                j["builtin"] = json!(space.builtin);
                json_response_private(200, &j)
            }
            Err(e) => json_response(500, &json!({ "error": format!("{} could not be loaded: {:#}", space_id, e) })),
        };
        touched();
        return resp;
    }

    // "This answer is wrong" (0.4.22, specs/2026-12-16-usage-and-flags.md, Part 2)
    if path == "/api/flags" || path == "/api/flags/close" {
        let editable = base_edit.allow && !space.builtin;
        let resp = match read(&slot) {
            Ok(st) => flags_api(req, &st, &method, &path, params, &body, json_body, editable, space.builtin),
            Err(e) => json_response(500, &json!({ "error": format!("{} could not be loaded: {:#}", space_id, e), "space": space_id })),
        };
        touched();
        return resp;
    }

    // "Start from a template" on an empty space's home (experimental): suggested as one change a
    // person accepts, never written straight away, under a required review too
    if path == "/api/space_templates/suggest" {
        let resp = if method != Method::Post {
            json_response(405, &json!({ "error": "method not allowed" }))
        } else if !write_allowed(req) {
            json_response_private(403, &json!({ "error": WRITE_REFUSED }))
        } else if !json_body {
            json_response_private(415, &json!({ "error": "send the body as application/json" }))
        } else if space.builtin {
            json_response_private(403, &json!({ "error": SHIPPED_READ_ONLY, "editable": false, "builtin": true }))
        } else {
            match slot.write() {
                Ok(mut w) => match signed_out_since(req, ctx) {
                    Some(gone) => gone,
                    None => suggest_templates(req, &mut w, space_edit(), &body),
                },
                Err(e) => json_response(500, &json!({ "error": format!("{} could not be loaded: {:#}", space_id, e), "space": space_id })),
            }
        };
        touched();
        return resp;
    }

    // another MCP's tools, as AIs saw them (0.4.37, specs/2026-12-24-mcp-sources.md, Parts 4 and 5)
    // what a space is for, and a next step set aside (0.4.38)
    if path == "/api/next-steps/answers" || path == "/api/next-steps/not-now" {
        let resp = keep_advice(req, ctx, &space_id, &method, &path, &body, json_body, base_edit.allow, space.builtin);
        touched();
        return resp;
    }

    if path == "/api/mcp-tools" || path == "/api/mcp-tools/no-rule" {
        let editable = base_edit.allow && !space.builtin;
        let resp = match read(&slot) {
            Ok(st) => mcp_tools_api(req, &st, &method, &path, &body, json_body, editable, space.builtin),
            Err(e) => json_response(500, &json!({ "error": format!("{} could not be loaded: {:#}", space_id, e), "space": space_id })),
        };
        touched();
        return resp;
    }

    // what AIs read (0.4.23, specs/2026-12-16-usage-and-flags.md, Part 1)
    if path == "/api/usage" || path == "/api/usage/keep" {
        let editable = base_edit.allow && !space.builtin;
        let resp = match read(&slot) {
            Ok(st) => usage_api(req, ctx.usage.as_ref(), &st, &method, &path, &body, json_body, editable, space.builtin),
            Err(e) => json_response(500, &json!({ "error": format!("{} could not be loaded: {:#}", space_id, e), "space": space_id })),
        };
        touched();
        return resp;
    }

    let st = match read(&slot) {
        Ok(st) => st,
        Err(e) => {
            return json_response(500, &json!({ "error": format!("{} could not be loaded: {:#}", space_id, e), "space": space_id }));
        }
    };

    // writes: edit, create, delete, and propose_change through /api/tool. One writer per space at
    // a time; requests that only read go on with the space as it was until the write lands.
    // a decision a person writes through the page's edit route says so (#67): reported by a person,
    // confirmed on the page, and (preview origin-policy, #76) a person origin, unless they wrote those
    if method == Method::Post && path == "/api/patch" {
        crate::decisions::stamp_person_body(&mut body, crate::policy::is_on(&st.ont));
    }
    let as_tool = method == Method::Post && path == "/api/tool" && matches!(str_field(&body, "name"), "propose_change" | "propose_patch" | "learn_file" | "learn_run" | "propose_bundle" | "learn_schema");
    let is_write = as_tool
        || (method == Method::Post && (path == "/api/edit" || path == "/api/create" || path == "/api/patch" || path == "/api/proposals/accept" || path == "/api/proposals/accept_group" || path == "/api/proposals/dismiss" || path == "/api/proposals/reopen" || path == "/api/proposals/take_back" || path == "/api/proposals/sign" || path == "/api/trust" || path == "/api/people" || path == "/api/seen" || path == "/api/migrate" || path == "/api/remove_copy"))
        || (method == Method::Delete && path == "/api/file");
    if is_write {
        // a space in an older format is read, never saved to, until a person migrates it (W157);
        // setting a proposal aside or opening it again touches only `.lorefile/`, which the move asks
        // for, and the move itself is what the refusal asks for
        let older = st.ont.older_refusal().filter(|_| !matches!(path.as_str(), "/api/proposals/dismiss" | "/api/proposals/reopen" | "/api/migrate"));
        drop(st);
        let resp = if !write_allowed(req) {
            json_response_private(403, &json!({ "error": WRITE_REFUSED }))
        } else if let Some(sentence) = older {
            json_response_private(409, &json!({ "error": sentence, "code": "W157", "space": space_id }))
        } else if method == Method::Post && !json_body {
            json_response_private(415, &json!({ "error": "send the body as application/json" }))
        } else {
            // a branch that changes spaces is accepted as one, from its structure card (decision 9; engineering
            // review, B1): never in one space, where it could leave a definition in neither
            if path == "/api/proposals/accept" {
                if let Some(no) = crate::asks::draft_of(str_field(&body, "id")).and_then(|d| structure_routes::guard(ctx, d, &space_id)) {
                    touched();
                    return no;
                }
            }
            // somebody the app lets suggest only (#113): their edits go no further than their draft
            let cfg = if req.suggests_only() { EditConfig { reviewed: true, ..space_edit() } } else { space_edit() };
            // a person's edit from the page, where the space's history is its own: on their draft
            let drafted = if from_page(req) && is_edit(&method, &path) && !moves_to_private(&path, &body) && cfg.allow && cfg.commit && cfg.own && !space.builtin { usable_name(&body, req) } else { None };
            if edits_wait(req, ctx) && drafted.is_none() && is_edit(&method, &path) && cfg.allow && !space.builtin {
                touched();
                return review_first(no_draft(ctx, cfg.git_silent));
            }
            let held = slot.write();
            if let Some(gone) = signed_out_since(req, ctx) {
                return gone;
            }
            match (held, drafted) {
                (Ok(w), Some(by)) => match crate::branch::Repo::of(&space.dir, &spaces_root) {
                    Ok(Some(repo)) => {
                        let main = w.shared();
                        let id = draft_key(req, &by);
                        match crate::branch::draft(&repo, &id) {
                            Ok(d) => {
                                let view = view_for(ctx, &space_id, &space.dir, &spaces_root, main.clone(), &id);
                                draft_write(ctx, &space_id, &main, &view, &repo, d.as_ref(), cfg, &method, &path, params, &body, &by, &id)
                            }
                            Err(e) => json_response_private(409, &json!({ "error": if edit::is_silent(&e) { edit::git_silent_save() } else { e } })),
                        }
                    }
                    // no repository of its own after all (or git went quiet): today's save, straight to the files
                    Ok(None) if edits_wait(req, ctx) => review_first(no_draft(ctx, false)),
                    Ok(None) => {
                        let mut w = w;
                        mutate(req, ctx, &mut w, &space_id, space.builtin, cfg, &spaces_root, &method, &path, params, &body, as_tool)
                    }
                    Err(e) => json_response_private(409, &json!({ "error": if edit::is_silent(&e) { edit::git_silent_save() } else { e } })),
                },
                (Ok(mut w), None) => mutate(req, ctx, &mut w, &space_id, space.builtin, cfg, &spaces_root, &method, &path, params, &body, as_tool),
                (Err(e), _) => json_response(500, &json!({ "error": format!("{} could not be loaded: {:#}", space_id, e), "space": space_id })),
            }
        };
        touched();
        return resp;
    }

    // Accept this area's preview: what the write would grade, worked out on main, which is where
    // grades are written (a person's draft is never part of it), with nothing written
    if method == Method::Get && path == "/api/trust/area" {
        let area = params.get("area").map(|s| s.as_str()).unwrap_or("");
        let resp = match crate::trust::area_plan(&st.ont, area) {
            Ok(plan) => {
                let mut j = plan.to_json();
                // whether edits are on, without asking git: the write asks when it is made
                j["editable"] = json!(base_edit.allow && !space.builtin);
                if space.builtin {
                    j["refused"] = json!(SHIPPED_READ_ONLY);
                } else if !base_edit.allow {
                    j["refused"] = json!("edit mode is off; start the server with --allow-edit");
                }
                json_response_private(200, &j)
            }
            Err(e) => json_response_private(400, &json!({ "error": e })),
        };
        touched();
        return resp;
    }

    // the page, with a person's name: the space as they see it, their draft laid over main.
    // Everyone else (agents, other people, scripts with no name) reads main.
    // What waits for a review is compared with main, which is where Accept writes it: another person's
    // draft is never read through one's own (#108).
    let reviewing = path == "/api/proposals" || path.starts_with("/api/proposals/") || (path == "/api/graph" && params.contains_key("proposal")) || path == "/api/needs";
    // Read it (named releases): the space as the release has it, for whoever the page shows it to; never a draft over
    // it. What waits for a person (Needs you, suggestions and their reviews) is about main now, release or not.
    let reading = match reading_release(req).filter(|_| !reviewing) {
        Some(asked) => match release_read(&st, &space, &spaces_root, &asked) {
            Ok(x) => Some(x),
            Err(e) => {
                touched();
                return json_response(404, &json!({ "error": e, "reading_release": true }));
            }
        },
        None => None,
    };
    let mut branch_read: Option<(usize, bool)> = None;
    let st = match (&reading, header_name(req).filter(|_| !reviewing), space.builtin || !base_edit.allow) {
        (Some((v, _, _)), _, _) => v.clone(),
        (None, Some(n), false) => {
            // `summary` through the page's own tool says what the person reads: their branch, and how many of its
            // saves aren't published (0.4.34)
            if path == "/api/tool" && str_field(&body, "name") == "summary" {
                branch_read = page_branch_saves(ctx, &space_id, &space.dir, &spaces_root, &draft_key(req, &n));
            }
            view_for(ctx, &space_id, &space.dir, &spaces_root, st, &draft_key(req, &n))
        }
        _ => st,
    };

    let ont = &st.ont;
    let mcp = McpServer::with_data(ont, st.data()).with_history(if space.builtin { None } else { Some(spaces_root.clone()) }).with_private(&st).with_branch_read(branch_read);
    // the whole plane of this version of the space: kept per space, worked out once (WP 2, 5)
    let plane_conns = || -> Vec<Json> { ctx.oauth.as_ref().map(|o| o.connections_json(req.me.id())["connections"].as_array().cloned().unwrap_or_default()).unwrap_or_default() };
    let plane_version = || crate::plane::version(&st.dir, &st.fp, &plane_conns());
    let whole_plane = |version: &String| -> Arc<Json> {
        let conns = plane_conns();
        let kept = ctx.planes.lock().unwrap_or_else(|e| e.into_inner()).get(&space_id).filter(|(v, _)| v == version).map(|(_, p)| p.clone());
        match kept {
            Some(p) => p,
            None => {
                let history_on = !space.builtin && space_edit().commit;
                let git = if history_on { crate::plane::git_changed(&st.dir) } else { None };
                let props = proposals::list(&st.dir);
                let activity = proposals::activity(&st.dir, 500);
                let fp = format!("{:?}", st.fp);
                let pending: Vec<String> = props.iter().filter(|p| p.status == "pending").map(|p| format!("{}|{}|", space_id, p.id)).collect();
                // a proposal that left pending, or another version of the files: dropped. The cache
                // is held only to look up and to keep; a ghost is worked out without it, so planes of
                // two spaces never wait for each other
                ctx.ghosts.lock().unwrap_or_else(|e| e.into_inner()).retain(|k, _| !k.starts_with(&format!("{}|", space_id)) || pending.iter().any(|p| k.starts_with(p) && k.ends_with(&fp)));
                let inp = crate::plane::Input {
                    ont,
                    report: &st.report,
                    space: crate::plane::SpaceInfo { id: &space_id, name: &space.name, builtin: space.builtin, editable: space_edit().allow && !space.builtin },
                    proposals: &props,
                    activity: &activity,
                    connections: &conns,
                    git_changed: git.as_ref(),
                    today: chrono::Local::now().date_naive(),
                    version: version.clone(),
                };
                let mut ghost = |p: &proposals::Proposal| {
                    let key = format!("{}|{}|{}", space_id, p.id, fp);
                    if let Some(g) = ctx.ghosts.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
                        return g.clone();
                    }
                    let g = crate::plane::ghost(ont, &st.report, p);
                    ctx.ghosts.lock().unwrap_or_else(|e| e.into_inner()).entry(key).or_insert(g).clone()
                };
                let p = Arc::new(crate::plane::plane(&inp, &mut ghost));
                ctx.planes.lock().unwrap_or_else(|e| e.into_inner()).insert(space_id.clone(), (version.clone(), p.clone()));
                p
            }
        }
    };
    // what only the plane knows, for the Layers' light and "changed this week" (readiness WP 6)
    let layer_marks = |full: &Json, changed: bool| -> crate::plane::Marks {
        if !changed {
            return crate::plane::marks(full, ont, &st.report, None);
        }
        let git = if !space.builtin && space_edit().commit { crate::plane::git_changed(&st.dir) } else { None };
        let props = proposals::list(&st.dir);
        let recent = crate::plane::Recent { git: git.as_ref(), proposals: &props, today: chrono::Local::now().date_naive() };
        crate::plane::marks(full, ont, &st.report, Some(&recent))
    };
    // a draft waiting for a review, by the id Needs you gives it (#108)
    let draft_for = |id: &str| -> Option<crate::asks::Shown> {
        let draft = crate::asks::draft_of(id).filter(|_| !space.builtin)?;
        shown_draft(&st.dir, &spaces_root, draft).ok().flatten().map(|(_, s)| s)
    };
    let resp = match (method.clone(), path.as_str()) {
        (Method::Get, "/api/summary") => {
            let mut j = overview(&st, &space, root_s, single, space_edit());
            j["history"] = json!(if space.builtin { SHIPPED_HISTORY } else { edit::home(&st.dir, &spaces_root).word() });
            // the format this copy writes, and the older one the space says (W157), for the page's
            // "Move to format 5"
            j["format"] = json!(crate::schema::FORMAT);
            j["older_format"] = json!(ont.older_format);
            if let Some(h) = &ctx.home {
                j["storage"] = h.json();
            }
            // what its sender may do here (access per space): a Reader sees the space read-only, with a line that
            // says so; a Suggester asks for review and never publishes. The owner's page shows no role
            // an archived space, open to the owner alone: read-only (Part 14)
            if req.reach(ctx).is_archived(&space_id) {
                j["archived"] = json!(true);
                j["editable"] = json!(false);
            }
            if let (Some(r), false) = (req.here, matches!(req.me, Me::Owner | Me::Nobody)) {
                j["role"] = json!(r.word());
                if r == Role::Reader {
                    j["editable"] = json!(false);
                }
                if r == Role::Suggester {
                    j["review_required"] = json!(true);
                }
            }
            // the drafts other people asked a review of are in Needs you too (#108)
            let asks = if space.builtin || !base_edit.allow || !req.accepts_here() { vec![] } else { crate::asks::all(&st.dir) };
            if !asks.is_empty() {
                let tips = space_drafts(ctx, &space_id, &space.dir, &spaces_root).1;
                let me = header_name(req).unwrap_or_default();
                let n = asks.iter().filter(|a| a.not_now.is_none() && tips.contains_key(&a.draft) && draft_key(req, &me) != a.draft && structure_routes::guard(ctx, &a.draft, &space_id).is_none()).count();
                j["proposals_pending"] = json!(j["proposals_pending"].as_u64().unwrap_or(0) + n as u64);
            }
            // what one's own AI app suggested waits for somebody else (a required review)
            if ctx.require_review && req.me.person().is_some() {
                let own = proposals::waiting(&st.dir).iter().filter(|p| p.status == "pending" && own_suggestion(req, ctx, p).is_some()).count();
                j["proposals_pending"] = json!(j["proposals_pending"].as_u64().unwrap_or(0).saturating_sub(own as u64));
            }
            // the sidebar's seven Build counts and the Needs you sum, worked out in Rust (chat cards): the page, the
            // MCP `summary` and `needs_you`, and their cards read the same numbers
            j["build"] = json!(crate::needs::build(ont));
            // a space others build on (a shared base): its Sources page says each of them binds its own kinds, and never
            // asks for a customer's table here (0.4.34 review)
            if !space.builtin && !crate::compose::built_on(&ont.named).is_empty() {
                j["built_on"] = json!(true);
            }
            // known questions (preview `known-questions@1`): the sidebar's count, and whether the page keeps them
            if crate::questions::is_on(ont) {
                j["questions"] = json!(crate::questions::counts(ont));
            }
            let mut around = crate::needs::Around { waiting: j["proposals_pending"].as_u64().unwrap_or(0) as usize, ..Default::default() };
            if let (Some(me), false) = (header_name(req).or_else(|| req.me.person().map(|p| p.name.clone())), space.builtin) {
                if let Ok(Some(repo)) = crate::branch::Repo::of(&space.dir, &spaces_root) {
                    let id = draft_key(req, &me);
                    if let Ok(Some(d)) = crate::branch::draft(&repo, &id) {
                        let n = crate::mine::saves(&repo, &d).map(|s| crate::mine::unpublished(&s)).unwrap_or(0);
                        around.branch = Some((n, vec![]));
                    }
                    if let Some(nn) = crate::asks::get(&st.dir, &id).and_then(|a| a.not_now) {
                        around.back = Some(json!({ "by": crate::trust::who_said(&nn.by), "why": nn.why }));
                    }
                }
            }
            // answers flagged as wrong (0.4.22): the ones on what this person answers for first
            let me = header_name(req).or_else(|| req.me.person().map(|p| p.name.clone()));
            around.flags = crate::flags::needs_rows(&st.dir, ont, &crate::flags::Viewer { person: me.as_deref(), person_id: req.me.id(), hide: None });
            // definitions no AI has read in 30 days (0.4.23): one question, as MCP's needs_you asks it
            if let Some(book) = ctx.usage.as_ref().filter(|_| !space.builtin) {
                around.unread = book.counts(&st.dir).and_then(|c| crate::usage::unread(&c, st.public().map(|p| &p.ont).unwrap_or(ont), crate::usage::today()));
            }
            // a large space's page counts Needs you a page at a time, as before
            if !ont.is_large() {
                j["needs"] = crate::needs::of(ont, &st.report.diags, &around, 0);
            }
            json_response(200, &j)
        }
        (Method::Get, "/api/summary.md") => text_response(200, "text/markdown; charset=utf-8", ont.summary_markdown()),
        // what waits for the person asking, and why (0.4.23): theirs only
        (Method::Get, "/api/needs") => needs_for_me(req, ctx, &st, &space, &spaces_root, params, base_edit.allow),
        // what to do next, and what nobody said yet of this space (0.4.38), read on the caller's own branch
        (Method::Get, "/api/next-steps") => next_steps(req, reg, ctx, &st, &space, base_edit.allow),
        // one page of a list, filtered and sorted here (readiness WP 5)
        (Method::Get, "/api/list") => {
            let narrow = crate::page::Narrow::from_params(params);
            let marks = narrow.wants_marks().then(|| layer_marks(&whole_plane(&plane_version()), narrow.changed));
            match crate::page::list(&st, params, marks.as_ref()) {
                Ok(j) => json_response(200, &j),
                Err(e) => json_response(400, &json!({ "error": e })),
            }
        }
        // the Layers' counts, choices and tiles for one narrowing (readiness WP 6)
        (Method::Get, "/api/layers") => {
            let full = whole_plane(&plane_version());
            let narrow = crate::page::Narrow::from_params(params);
            let marks = narrow.wants_marks().then(|| layer_marks(&full, narrow.changed));
            match crate::page::layers(&st, &full, marks.as_ref(), params) {
                Ok(j) => json_response(200, &j),
                Err(e) => json_response(400, &json!({ "error": e })),
            }
        }
        (Method::Get, "/api/describe") => {
            let name = params.get("name").cloned().unwrap_or_default();
            match ont.describe(&name) {
                Some(mut j) => {
                    // a shared shape says who reads it (0.4.33, experimental)
                    if j["kind"] == "type" {
                        if let Some(s) = ont.shared_words(j["name"].as_str().unwrap_or(&name)) {
                            j["shared"] = json!(s);
                        }
                    }
                    // what only the rows and the proposals know, as MCP `describe` adds it (screen-gaps batch 3)
                    crate::sources::describe_more(ont, &st.data(), &crate::proposals::waiting(&st.dir), &mut j);
                    // the page shows everything, a private definition tagged (format 5 spec, B5)
                    crate::private::tag_described(&mut j, ont, st.private_set());
                    // a join a draft from a warehouse made and nobody checked (0.4.22): the Links tab's "Not checked"
                    crate::warehouse::put_unverified(ont, &mut j, false);
                    json_response(200, &j)
                }
                // an area by its name, when nothing else has it, as MCP describe answers
                None => match crate::areas::card(ont, &name, &proposals::activity(&st.dir, 2000)).filter(|j| j["name"].as_str().map(|n| n.eq_ignore_ascii_case(name.trim())).unwrap_or(false)) {
                    Some(j) => json_response(200, &j),
                    None => json_response(404, &json!({ "error": format!("nothing named {}", name) })),
                },
            }
        }
        (Method::Get, "/api/search") => {
            let q = params.get("q").cloned().unwrap_or_default();
            let limit = params.get("limit").and_then(|l| l.parse().ok()).unwrap_or(20);
            let narrowing = ["kind", "area", "owner", "grade", "severity"].iter().any(|k| params.get(*k).map(|v| !v.trim().is_empty()).unwrap_or(false));
            if params.get("fields").map(|v| v == "1").unwrap_or(false) && (narrowing || params.get("wrap").map(|v| v == "1").unwrap_or(false)) {
                // the jump list, narrowed (screen-gaps batch 5): MCP search's hits for the same filters
                // and the fields, how many in all and of each kind, for "See all N"
                match crate::page::found(ont, &q, params) {
                    Ok(all) => {
                        let mut by_kind = serde_json::Map::new();
                        for h in &all {
                            let k = h["kind"].as_str().unwrap_or("").to_string();
                            let n = by_kind.get(&k).and_then(|v| v.as_u64()).unwrap_or(0);
                            by_kind.insert(k, json!(n + 1));
                        }
                        let total = all.len();
                        json_response(200, &json!({ "query": q, "total": total, "counts": by_kind, "hits": all.into_iter().take(limit.max(1)).collect::<Vec<_>>() }))
                    }
                    Err(e) => json_response(400, &json!({ "error": e })),
                }
            } else if params.get("fields").map(|v| v == "1").unwrap_or(false) {
                // the page's jump list also lists fields ("Order.payment_status"); MCP's search never does
                let mut all: Vec<Json> = ont.search(&q, limit).into_iter().map(|h| json!(h)).collect();
                all.extend(ont.field_hits(&q, limit));
                all.sort_by(|a, b| b["score"].as_u64().cmp(&a["score"].as_u64()).then(a["name"].as_str().cmp(&b["name"].as_str())));
                all.truncate(limit.max(1));
                json_response(200, &json!(crate::page::search_rows(ont, all)))
            } else {
                json_response(200, &json!(ont.search(&q, limit)))
            }
        }
        (Method::Get, "/api/neighbors") => {
            let name = params.get("name").cloned().unwrap_or_default();
            let depth = params.get("depth").and_then(|d| d.parse().ok()).unwrap_or(1);
            match ont.neighbors(&name, depth) {
                Some(sg) => json_response(200, &json!(sg)),
                None => json_response(404, &json!({ "error": "unknown type" })),
            }
        }
        (Method::Get, "/api/rules") => {
            let name = params.get("name").cloned().unwrap_or_default();
            json_response(200, &json!(ont.constraints_for(&name)))
        }
        (Method::Get, "/api/where") => {
            let name = params.get("name").cloned().unwrap_or_default();
            let data = st.data();
            match data.where_is(&name) {
                Ok(j) => json_response(200, &j),
                Err(e) => json_response(404, &json!({ "error": e.to_string() })),
            }
        }
        (Method::Get, "/api/instances") => {
            let name = params.get("name").cloned().unwrap_or_default();
            let limit: usize = params.get("limit").and_then(|l| l.parse().ok()).unwrap_or(50);
            let data = st.data();
            match data.instances(&name) {
                Ok(rows) => {
                    let total = rows.len();
                    let mut shown: Vec<_> = rows.into_iter().take(limit).collect();
                    crate::data::mask_rows(&st.ont, &name, &mut shown);
                    let mut j = json!({ "type": name, "total": total, "rows": shown });
                    if let Some(n) = data.sample_note(&name) {
                        j["from_sample"] = json!(n);
                    }
                    json_response(200, &j)
                }
                Err(e) => json_response(404, &json!({ "error": e.to_string() })),
            }
        }
        (Method::Get, "/api/yaml") => {
            let file = params.get("file").cloned().unwrap_or_default();
            // the page asking for a person: their own draft's text, which a save from the editor goes back
            // to. A script (its saves go to main) and an agent read main, as every other person does
            // a release the page reads: the file as the release has it
            if let Some((_, r, repo)) = &reading {
                touched();
                return match edit::safe_rel_path(&file).map_err(|e| e.to_string()).and_then(|f| crate::releases::text_at(repo, r, &f)) {
                    Ok(Some(text)) => yaml_response(text),
                    Ok(None) => json_response(404, &json!({ "error": format!("{} has no {}", edit::sentence(&r.called()), file) })),
                    Err(e) => json_response(409, &json!({ "error": e })),
                };
            }
            let mine = header_name(req).filter(|_| from_page(req) && !space.builtin && base_edit.allow);
            let drafted = match mine.map(|n| drafted_text(ctx, &space_id, &space.dir, &spaces_root, &draft_key(req, &n), &file)).transpose() {
                Ok(d) => d.flatten(),
                Err(e) => {
                    touched();
                    return json_response_private(409, &json!({ "error": e }));
                }
            };
            match drafted {
                Some(Some(text)) => {
                    touched();
                    return yaml_response(text);
                }
                // taken out there, and still on main: main's text, which a save puts back. The draft names the
                // file, so it is one of the space's
                Some(None) => {
                    touched();
                    if let Some(text) = edit::safe_rel_path(&file).ok().and_then(|f| std::fs::read_to_string(space.dir.join(f)).ok()) {
                        let seen = back_seen(&text);
                        return yaml_seen(text, &seen);
                    }
                    return json_response_private(404, &json!({ "error": format!("Your branch takes {} out, and it is no longer on main either, so there is nothing to open.", file), "removed": true }));
                }
                None => {}
            }
            let safe = !file.contains("..") && (file.ends_with(".yaml") || file.ends_with(".yml")) && ont.files.contains(&file);
            if safe {
                match std::fs::read_to_string(ont.root.join(&file)) {
                    Ok(s) => yaml_response(s),
                    Err(e) => json_response(404, &json!({ "error": e.to_string() })),
                }
            } else {
                json_response(400, &json!({ "error": "unknown file" }))
            }
        }
        (Method::Get, "/api/templates") => json_response(200, &edit::templates()),
        (Method::Get, "/api/export") => {
            // private definitions are left out unless asked, then written marked (format 5 spec, B5)
            let include_private = params.get("include_private").is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
            let shown = crate::private::for_export(ont, include_private);
            let ont = shown.as_ref().map(|(o, _)| o).unwrap_or(ont);
            match params.get("format").map(|f| f.as_str()).unwrap_or("ossie") {
            "ossie" => match crate::ossie::export(ont) {
                Ok(mut ex) => {
                    if let Some((_, notes)) = &shown {
                        ex.notes.splice(0..0, notes.iter().cloned());
                    }
                    json_response(200, &ex.bundle()).with_header(header("Content-Disposition", &format!("attachment; filename=\"{}.ossie.json\"", ex.base)))
                }
                Err(e) => json_response(500, &json!({ "error": e.to_string() })),
            },
            #[cfg(feature = "rdf")]
            f @ ("turtle" | "ttl" | "jsonld" | "json-ld" | "ntriples" | "nt" | "rdfxml") => {
                let fmt = crate::rdf::Format::parse(f).unwrap_or(crate::rdf::Format::Turtle);
                match crate::rdf::export(ont).write(fmt) {
                    Ok(text) => text_response(200, fmt.mime(), text)
                        .with_header(header("Content-Disposition", &format!("attachment; filename=\"{}.{}\"", crate::iri::slug(&ont.manifest.name), fmt.extension()))),
                    Err(e) => json_response(500, &json!({ "error": e.to_string() })),
                }
            }
            other => json_response(400, &json!({ "error": format!("unknown export format `{}`: ossie (Apache Ossie), or turtle, jsonld, ntriples, rdfxml (OWL, SKOS and SHACL)", other) })),
            }
        }
        (Method::Get, "/api/git") if space.builtin => json_response(200, &json!({ "repo": false, "builtin": true, "history": SHIPPED_HISTORY, "commits": 0 })),
        (Method::Get, "/api/git") => {
            let mut j = edit::git_info(&st.dir, &spaces_root);
            // Share: what stays on this computer, and which private definitions travel (format 5 spec, B5)
            // and the files under private/ git would carry, asked only when there is a remote (#34)
            let carried = if j["remote"].is_null() { edit::Carried::default() } else { edit::private_carried(&st.dir) };
            j["private"] = crate::private::share_json(ont, st.private_set(), &carried);
            json_response(200, &j)
        }
        (Method::Get, "/api/git/log") | (Method::Get, "/api/git/show") | (Method::Get, "/api/git/changes") if space.builtin => json_response(403, &json!({ "error": SHIPPED_READ_ONLY, "builtin": true, "history": SHIPPED_HISTORY })),
        (Method::Get, "/api/git/log") => {
            let home = edit::home(&st.dir, &spaces_root);
            let limit = params.get("limit").and_then(|l| l.parse().ok()).unwrap_or(50);
            let (status, mut j) = match home {
                // why history is off, for the History page (0.4.6 lane F)
                edit::Home::Unreadable(ref why) => (200, json!({ "history": home.word(), "unreadable": why, "commits": [], "total": 0 })),
                edit::Home::NoGit | edit::Home::Nowhere | edit::Home::Unknown => (200, json!({ "history": home.word(), "commits": [], "total": 0 })),
                _ => match edit::git_log(&st.dir, limit, params.get("file").map(|f| f.as_str())) {
                    Ok(mut j) => {
                        j["history"] = json!(home.word());
                        // each commit's maker in the words every screen uses (0.4.21): "ChatGPT for Priya Shah"
                        let mut names = names_with(&st.ont, req);
                        // every sign-in History names: two that spell one person are tied to neither (0.4.21 review)
                        for c in j["commits"].as_array().into_iter().flatten() {
                            if let Some(a) = c["author"].as_str() {
                                crate::review::add_signin(&crate::branch::who_words(a), &mut names);
                            }
                        }
                        for c in j["commits"].as_array_mut().into_iter().flatten() {
                            if let Some(a) = c["author"].as_str() {
                                c["who"] = json!(crate::review::tie_who(&crate::branch::who_words(a), &names));
                            }
                        }
                        // History as lanes (0.4.14): each suggestion, import and draft beside main, where the
                        // space's history is its own; a lane that can't be read leaves the list as it was
                        if params.contains_key("lanes") && !params.contains_key("file") {
                            if let Ok(Some(repo)) = crate::branch::Repo::of(&st.dir, &spaces_root) {
                                let commits = j["commits"].as_array().cloned().unwrap_or_default();
                                // whose draft is whose as the drafts screen decides it: an app-signed-in person's own
                                let mine = match req.me.host() {
                                    Some(h) => Some(h.draft.clone()),
                                    None => header_name(req).map(|n| crate::branch::draft_id(&n)),
                                };
                                match crate::branch::lanes(&repo, &commits, &proposals::list(&st.dir), mine.as_deref()) {
                                    Ok((l, more)) => {
                                        j["lanes"] = json!(l);
                                        // "ChatGPT for Priya Shah": an app's sign-in tied to the person People names (0.4.21)
                                        crate::review::add_signins(&j["lanes"], &mut names);
                                        crate::review::tie_all(&mut j["lanes"], &names);
                                        if more > 0 {
                                            j["lanes_more"] = json!(more);
                                        }
                                    }
                                    Err(e) => j["lanes_error"] = json!(if edit::is_silent(&e) { edit::git_silent_save() } else { e }),
                                }
                            }
                        }
                        (200, j)
                    }
                    Err(e) => (400, json!({ "error": e, "history": home.word() })),
                },
            };
            // the past changes the space came with (#99), to read only: the newest, or `earlier=all`
            let mut past = if params.contains_key("file") { Vec::new() } else { crate::store::past::read(&st.dir).unwrap_or_default() };
            if !past.is_empty() {
                let total = past.len();
                if params.get("earlier").map(|v| v.as_str()) != Some("all") {
                    past.truncate(100);
                }
                j["earlier"] = json!({ "changes": past, "total": total });
            }
            json_response(status, &j)
        }
        (Method::Get, "/api/git/branches") | (Method::Get, "/api/git/branch") if space.builtin => json_response(403, &json!({ "error": SHIPPED_READ_ONLY, "builtin": true, "history": SHIPPED_HISTORY })),
        (Method::Get, "/api/git/branches") => match crate::branch::Repo::of(&st.dir, &spaces_root) {
            Ok(Some(repo)) => match crate::branch::listing(&repo, &proposals::list(&st.dir), header_name(req).as_deref()) {
                Ok(mut j) => {
                    j["on"] = json!(true);
                    json_response(200, &j)
                }
                Err(e) => json_response(200, &json!({ "on": true, "unknown": true, "error": if edit::is_silent(&e) { edit::git_silent_save() } else { e } })),
            },
            Ok(None) => json_response(200, &json!({ "on": false, "history": edit::home(&st.dir, &spaces_root).word(), "branches": [] })),
            Err(_) => json_response(200, &json!({ "on": false, "unknown": true, "history": edit::HISTORY_UNKNOWN, "branches": [] })),
        },
        (Method::Get, "/api/git/branch") => match crate::branch::Repo::of(&st.dir, &spaces_root) {
            Ok(Some(repo)) => match crate::branch::diff(&repo, params.get("name").map(|n| n.as_str()).unwrap_or("")) {
                Ok(j) => json_response(200, &j),
                Err(e) => json_response(404, &json!({ "error": e })),
            },
            _ => json_response(404, &json!({ "error": "this space has no branches: its history is not its own" })),
        },
        (Method::Get, "/api/git/show") => match edit::git_show_page(&st.dir, params.get("hash").map(|h| h.as_str()).unwrap_or(""), params.get("offset").and_then(|o| o.parse().ok()).unwrap_or(0), params.get("file").map(|f| f.as_str())) {
            Ok(j) => json_response(200, &j),
            Err(e) => json_response(404, &json!({ "error": e })),
        },
        // what one change did, as the list Publish draws (0.4.38): worked out when a person opens it
        (Method::Get, "/api/git/changes") => {
            let hash = params.get("hash").map(|h| h.as_str()).unwrap_or("");
            match crate::branch::Repo::of(&st.dir, &spaces_root) {
                Ok(Some(repo)) => match crate::releases::changes_in(&st, &repo, hash) {
                    Ok(j) => json_response(200, &j),
                    Err(e) => json_response(404, &json!({ "error": e })),
                },
                _ => json_response(404, &json!({ "error": "this space's history is not its own" })),
            }
        }
        (Method::Get, "/api/trust") => json_response(200, &trust_json(ont)),
        // Needs you › Move to format 5 (format 5 spec, E8): the dry run in words with its counts,
        // read from the space's files; nothing is written. `all=1` lists every file, as `--all` does
        (Method::Get, "/api/migrate") => match crate::migrate::plan(&space.dir) {
            Ok(plan) => {
                let all = params.get("all").map(|v| v == "1").unwrap_or(false);
                let to = crate::migrate::TO;
                let mut j = json!({
                    "space": space_id, "from": plan.from, "to": to, "older": plan.from < to,
                    "words": crate::migrate::dry_run_words(&plan, all), "all": all,
                    "files": plan.files.len() + usize::from(plan.trust.is_some()),
                    "errors_after": plan.errors_after, "warnings_after": plan.warnings_after, "new_errors": plan.new_errors,
                    "wants_you": plan.wants_you(), "may_change": plan.may_change, "waiting": plan.waiting.len(), "drafts": plan.drafts.len(),
                    "regraded": plan.regraded, "unmatched": plan.unmatched, "no_history": plan.no_history,
                    "editable": base_edit.allow && !space.builtin,
                });
                if space.builtin {
                    j["refused"] = json!(SHIPPED_READ_ONLY);
                } else if !base_edit.allow {
                    j["refused"] = json!("edit mode is off; start the server with --allow-edit");
                }
                json_response_private(200, &j)
            }
            Err(e) => json_response_private(409, &json!({ "error": e })),
        },
        // Settings › Previews: what this copy has, which the space turns on and where each is used
        (Method::Get, "/api/previews") => {
            let rows: Vec<Json> = crate::preview::table()
                .iter()
                .filter(|p| p.state == crate::preview::State::Current)
                .map(|p| json!({ "preview": format!("{}@{}", p.name, p.revision), "name": p.name, "about": p.about, "since": p.since, "on": ont.previews_on.iter().any(|n| n.name == p.name), "used": ont.preview_uses.iter().filter(|u| u.preview == p.name).map(|u| u.words()).collect::<Vec<_>>() }))
                .collect();
            json_response(200, &json!({ "previews": rows, "on": crate::preview::render(&ont.previews_on), "version": env!("CARGO_PKG_VERSION") }))
        }
        // the review board: every area's counts by grade, who accepted it and when, what is left,
        // its owner and reviewer (screen-gaps batch 4); the same rows MCP list(kind="area") says
        (Method::Get, "/api/areas") => json_response(200, &crate::areas::board_json(ont, &proposals::activity(&st.dir, 2000))),
        // the questions still to settle (0.4.19): how many and the first few, for Needs you and its count; the same
        // list the board's To settle shows and agents read with list(kind="decision", status="open")
        (Method::Get, "/api/settle") => {
            // `open=<entity>`: only the questions on it, its fields and its rows (the rows table, 0.4.19 review)
            let on = params.get("open").map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
            // `part=questions`: only the real questions; `part=rules`: only an AI's rules saved as questions (W184, 0.4.21)
            let part = params.get("part").map(|s| s.trim().to_ascii_lowercase()).unwrap_or_default();
            let all: Vec<crate::decisions::Row> = crate::decisions::to_settle(ont)
                .into_iter()
                .filter(|r| on.as_ref().is_none_or(|o| r.open == *o))
                .filter(|r| match part.as_str() {
                    "questions" => !crate::decisions::is_rule_like(r),
                    "rules" => crate::decisions::is_rule_like(r),
                    _ => true,
                })
                .collect();
            let limit = params.get("limit").and_then(|l| l.parse::<usize>().ok()).unwrap_or(5).clamp(1, 5000);
            json_response(200, &json!({ "total": all.len(), "rows": all.iter().take(limit).map(crate::decisions::settle_json).collect::<Vec<_>>() }))
        }
        // one area's card: what it holds, its links in and out, its stewards and its review (MCP describe)
        (Method::Get, "/api/area") => {
            let area = params.get("area").map(|s| s.as_str()).unwrap_or("");
            match crate::areas::card(ont, area, &proposals::activity(&st.dir, 2000)) {
                Some(j) => json_response(200, &j),
                None => json_response(404, &json!({ "error": match ont.resolve_area(area) { Ok(_) => format!("there is no area named '{}'", area.trim()), Err(near) => format!("there is no area named '{}'; the nearest are {}", area.trim(), near.join(", ")) } })),
            }
        }
        (Method::Get, "/api/proposals") => {
            let all = proposals::list(&st.dir);
            let history_on = space_edit().commit;
            let by = page_by(&body);
            let server = ctx;
            let ctx = review::Ctx { editable: base_edit.allow, history_on, space: &space_id, all: &all };
            let large_card = |p: &proposals::Proposal| review::big::card(p, review::big::loosens(ont, &st.report, &format!("{:?}", st.fp), p));
            // the short cards: what each waiting proposal adds, in words (decided ones keep their line);
            // a large one (readiness WP 10) is never compiled for its card, and is listed without its texts
            let mut cards: serde_json::Map<String, Json> = all
                .iter()
                .filter(|p| p.status == "pending" && p.check.is_none())
                .take(50)
                .map(|p| (p.id.clone(), if review::big::large_by_shape(p) { large_card(p) } else { review::card(ont, &st.report, p, &ctx) }))
                .collect();
            // the drafts people asked a review of (#108), first: each on its own branch
            let repo = if space.builtin || crate::asks::all(&st.dir).is_empty() { None } else { crate::branch::Repo::of(&st.dir, &spaces_root).ok().flatten() };
            let drafts = repo.map(|r| crate::asks::every(&st.dir, &r)).unwrap_or_default();
            let mut waiting: Vec<Json> = Vec::new();
            for s in &drafts {
                let p = &s.proposal;
                if p.status == "pending" {
                    let mut c = if review::big::large_by_shape(p) { large_card(p) } else { review::card(ont, &st.report, p, &ctx) };
                    if s.clash.is_some() {
                        c["chips"] = json!(["can't accept"]);
                    }
                    cards.insert(p.id.clone(), c);
                }
                let mut j = if review::big::large_by_shape(p) { review::big::slim(p) } else { serde_json::to_value(p).unwrap_or(Json::Null) };
                j["mine"] = json!(draft_key(req, &by) == s.ask.draft);
                j["own"] = json!(own_draft(req, server, s, &by));
                waiting.push(j);
            }
            // what waits, and the newest decided ones: the screen shows the last 10 (0.4.24: never every one ever made)
            let mut decided = 0;
            let shown = all.iter().filter(|p| {
                decided += usize::from(p.status != "pending");
                p.status == "pending" || decided <= RECENTLY_DECIDED
            });
            let listed: Vec<Json> = waiting
                .into_iter()
                .chain(shown.map(|p| {
                    let mut j = if review::big::large_by_shape(p) { review::big::slim(p) } else { serde_json::to_value(p).unwrap_or(Json::Null) };
                    // suggested by one's own AI app: somebody else accepts it
                    if p.status == "pending" && req.me.person().is_some() && own_suggestion(req, server, p).is_some() {
                        j["mine"] = json!(true);
                    }
                    j
                }))
                .collect();
            json_response(200, &json!({ "proposals": listed, "cards": cards, "activity": proposals::activity(&st.dir, 50), "editable": base_edit.allow, "history_on": history_on }))
        }
        (Method::Get, p) if p.starts_with("/api/proposals/") && p.ends_with("/review") => {
            let id = percent_decode(p.trim_start_matches("/api/proposals/").trim_end_matches("/review"));
            let all = proposals::list(&st.dir);
            let drafted = draft_for(&id);
            // a record that could not be read just now is said as that, never as "there is no proposal" (0.4.16):
            // right after Accept the page reads it again, and tries once more on this answer
            let found = match drafted.as_ref().map(|s| s.proposal.clone()) {
                Some(p) => Ok(Some(p)),
                None => proposals::lookup(&st.dir, &id),
            };
            // the reason stays in the server's log, never on the page (it may name where things are kept)
            let found = match found {
                Ok(f) => f,
                Err(proposals::Unread::NoAnswer(e)) => {
                    crate::notice(&format!("warn  suggestion {} could not be read just now: {}", id, e));
                    return json_response_private(503, &json!({ "error": format!("Couldn't read suggestion {} just now.", id), "retry": true, "id": id }));
                }
                Err(proposals::Unread::Damaged(e)) => {
                    crate::notice(&format!("warn  suggestion {}'s saved copy is damaged: {}", id, e));
                    return json_response_private(500, &json!({ "error": format!("Suggestion {}'s saved copy is damaged, so it can't be shown.", id), "damaged": true, "id": id }));
                }
            };
            match found {
                Some(prop) => {
                    let own = match &drafted {
                        Some(s) => own_draft(req, ctx, s, &page_by(&body)),
                        None => own_suggestion(req, ctx, &prop),
                    };
                    let ctx = review::Ctx { editable: base_edit.allow, history_on: space_edit().commit, space: &space_id, all: &all };
                    // a bundle, an import, or anything over about 50 changes opens on a summary,
                    // checked once per version of the proposal and the space (readiness WP 10)
                    let large = review::big::large_by_shape(&prop);
                    // a run's claims left out on the screen (`?leave_out=2,3`): the list is what Accept would write
                    let leave_out: Vec<usize> = params.get("leave_out").map(|v| v.split(',').filter_map(|n| n.trim().parse::<usize>().ok()).collect()).unwrap_or_default();
                    // signed by the person looking, as Accept signs a run's claims (0.3.6 review of #23, T8): the
                    // files show the `decided:` Accept would write
                    let typed = crate::trust::who_said(&page_by(&body));
                    let signer = (typed != "a person" && crate::run::person_ok(&typed).is_ok()).then(|| edit::sentence(&typed));
                    let mut j = if large { Json::Null } else { review::review_leaving(ont, &st.report, &prop, &ctx, &leave_out, signer.as_deref()) };
                    if large || j["changes"].as_array().map(|c| c.len() >= review::big::LARGE_CHANGES).unwrap_or(false) {
                        let b = review::big::get(ont, &st.report, &format!("{:?}", st.fp), &prop);
                        j = review::big::summary(&b, &prop, &ctx);
                        // accepted: Undo (or Take it back), as a single suggestion's review offers it (0.4.16)
                        if prop.status == "accepted" {
                            let (ok, why) = review::take_back_state(ont, &prop, ctx.history_on);
                            j["take_back"] = json!({ "possible": ok && ctx.editable, "why_not": why, "undo": prop.commit });
                        }
                    } else if prop.check.is_none() {
                        // the Picture tab (#139): the same sections Accept this section only takes, from
                        // the big review's one compile of this version; old fields as they were
                        let b = review::big::get_small(ont, &st.report, &format!("{:?}", st.fp), &prop);
                        j["picture"] = b.picture.clone();
                        j["accepted_groups"] = json!(prop.accepted_groups);
                        if j["can"].is_object() {
                            let ok = j["can"]["accept"] == true && review::big::by_group(&b, &prop);
                            j["can"]["groups"] = json!(ok);
                        }
                    }
                    if let Some(s) = &drafted {
                        j["fingerprint"] = json!(s.seen);
                        j["draft"] = json!({ "who": prop.name, "changes": s.draft.changes });
                        if let Some(notes) = j["notes"].as_array_mut() {
                            notes.extend(s.said.iter().map(|t| json!({ "kind": "lined", "text": format!("{}.", t.trim_end_matches('.')) })));
                        }
                    }
                    if let Some(why) = own.or_else(|| drafted.as_ref().and_then(|s| s.clash.clone())).filter(|_| prop.status == "pending") {
                        j["can"]["accept"] = json!(false);
                        if j["can"].get("groups").is_some() {
                            j["can"]["groups"] = json!(false);
                        }
                        j["can"]["why_not"] = json!(why);
                    }
                    // Accept merges its branch into main, the branch agents read
                    if let Some(b) = &prop.branch {
                        j["branch"] = json!(b);
                    }
                    json_response(200, &j)
                }
                None => json_response(404, &json!({ "error": format!("There is no proposal {} in {}.", id, space_id), "missing": true, "id": id })),
            }
        }
        // a large review's cards, 50 at a time, grouped by entity: all, or one group's (readiness WP 10)
        (Method::Get, p) if p.starts_with("/api/proposals/") && p.ends_with("/changes") => {
            let id = percent_decode(p.trim_start_matches("/api/proposals/").trim_end_matches("/changes"));
            match draft_for(&id).map(|s| s.proposal).or_else(|| proposals::get(&st.dir, &id)) {
                Some(prop) => {
                    let b = review::big::get_for(ont, &st.report, &format!("{:?}", st.fp), &prop);
                    let n = |k: &str, d: usize| params.get(k).and_then(|v| v.parse::<usize>().ok()).unwrap_or(d);
                    match params.get("of").filter(|o| !o.trim().is_empty()) {
                        // one card of the Picture tab's notes (#139)
                        Some(of) => json_response(200, &review::big::page_of(&b, of.trim())),
                        None => json_response(200, &review::big::page(&b, params.get("group").map(|g| g.as_str()), n("offset", 0), n("limit", review::big::CARDS))),
                    }
                }
                None => json_response(404, &json!({ "error": format!("There is no proposal {} in {}.", id, space_id), "missing": true, "id": id })),
            }
        }
        // what a suggestion changes, as the list Publish draws (0.4.38)
        (Method::Get, p) if p.starts_with("/api/proposals/") && p.ends_with("/changelist") => {
            let id = percent_decode(p.trim_start_matches("/api/proposals/").trim_end_matches("/changelist"));
            match draft_for(&id).map(|s| s.proposal).or_else(|| proposals::get(&st.dir, &id)) {
                Some(prop) => json_response(200, &json!({ "id": id, "changelist": review::big::get_for(ont, &st.report, &format!("{:?}", st.fp), &prop).changelist })),
                None => json_response(404, &json!({ "error": format!("There is no proposal {} in {}.", id, space_id), "missing": true, "id": id })),
            }
        }
        // a proposal's files, 200 at a time, and one file's texts when asked: never all of them at once
        (Method::Get, p) if p.starts_with("/api/proposals/") && p.ends_with("/files") => {
            let id = percent_decode(p.trim_start_matches("/api/proposals/").trim_end_matches("/files"));
            match draft_for(&id).map(|s| s.proposal).or_else(|| proposals::get(&st.dir, &id)) {
                Some(prop) => {
                    let offset = params.get("offset").and_then(|v| v.parse::<usize>().ok()).unwrap_or(0);
                    let j = review::big::files_page(&st.dir, &prop, offset, params.get("file").map(|f| f.as_str()));
                    json_response(if j.get("error").is_some() { 404 } else { 200 }, &j)
                }
                None => json_response(404, &json!({ "error": format!("There is no proposal {} in {}.", id, space_id), "missing": true, "id": id })),
            }
        }
        (Method::Get, "/api/plane") => {
            let version = plane_version();
            // a large space's plane in parts (readiness WP 5): entities by name or by area, the List's rows
            let wanted: Option<Vec<String>> = params.get("names").or_else(|| params.get("area")).map(|v| v.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect());
            let listing = params.contains_key("list");
            if wanted.is_none() && !listing && params.get("version").map(|v| *v == version).unwrap_or(false) {
                json_response(200, &json!({ "same": true, "version": version }))
            } else {
                let full = whole_plane(&version);
                if listing && params.get("found").map(|v| !v.trim().is_empty()).unwrap_or(false) {
                    // "See all N" from the jump list (screen-gaps batch 5, Find #4): the search's hits,
                    // narrowed as it was, as the List's rows; the Layers do not narrow a search
                    let n = |k: &str, d: usize| params.get(k).and_then(|v| v.parse::<usize>().ok()).unwrap_or(d);
                    match crate::page::found(ont, params.get("found").map(|s| s.as_str()).unwrap_or(""), params) {
                        Err(e) => json_response(400, &json!({ "error": e })),
                        Ok(hits) => {
                            let needs = hits.iter().any(|h| matches!(h["kind"].as_str(), Some("constraint") | Some("relationship")));
                            let marks = needs.then(|| layer_marks(&full, false));
                            json_response(200, &crate::plane::found_rows(&full, ont, marks.as_ref(), hits, params.get("sort").map(|s| s.as_str()).unwrap_or("found"), n("offset", 0), n("limit", crate::page::PAGE).clamp(1, crate::page::MOST)))
                        }
                    }
                } else if listing {
                    // the List view: the Layers' kinds (`show`) and narrowing; `q` is words in a row's name
                    let n = |k: &str, d: usize| params.get(k).and_then(|v| v.parse::<usize>().ok()).unwrap_or(d);
                    let q = params.get("q").map(|s| s.as_str()).filter(|s| !s.trim().is_empty());
                    let show: Option<Vec<String>> = params.get("show").map(|v| v.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect());
                    let mut narrow = crate::page::Narrow::from_params(params);
                    narrow.filter.q = None;
                    let needs = narrow.wants_marks() || show.as_ref().map(|s| s.iter().any(|k| k == "guardrail" || k == "link")).unwrap_or(false);
                    let marks = needs.then(|| layer_marks(&full, narrow.changed));
                    match ont.matcher(&narrow.filter) {
                        Err(e) => json_response(400, &json!({ "error": e })),
                        Ok(_) => json_response(200, &crate::plane::list_rows(&full, ont, marks.as_ref(), show.as_deref(), &narrow, q, params.get("sort").map(|s| s.as_str()).unwrap_or("light"), n("offset", 0), n("limit", crate::page::PAGE).clamp(1, crate::page::MOST))),
                    }
                } else if params.contains_key("every") {
                    // the whole graph (0.4.14): every entity and every link, small enough to draw at once
                    json_response(200, &crate::plane::every(&full))
                } else if let Some(w) = wanted {
                    let by_area = params.contains_key("area") && !params.contains_key("names");
                    let set: HashSet<String> = if by_area {
                        // an area brings its sub-areas' entities too (`Airside` holds `Airside / Stands`)
                        full["entities"].as_array().into_iter().flatten().filter(|e| w.iter().any(|a| e["area"].as_str().map(|x| crate::ontology::in_area(x, a)).unwrap_or(false))).filter_map(|e| e["name"].as_str().map(str::to_string)).collect()
                    } else {
                        w.into_iter().collect()
                    };
                    json_response(200, &crate::plane::slice(&full, &set))
                } else if ont.types.len() > crate::plane::FAR_ABOVE {
                    json_response(200, &crate::plane::far(&full))
                } else {
                    json_response(200, &full)
                }
            }
        }
        (Method::Get, "/api/graph") => match params.get("proposal").and_then(|id| draft_for(id).map(|s| s.proposal).or_else(|| proposals::get(&st.dir, id))) {
            Some(prop) => json_response(200, &review::graph(ont, &prop)),
            None => json_response(404, &json!({ "error": "say which proposal: /api/graph?proposal=<id>" })),
        },
        (Method::Get, "/api/activity") => json_response(200, &json!({ "activity": proposals::activity(&st.dir, 100) })),
        (Method::Get, "/api/tools") => json_response(200, &crate::mcp::tool_definitions()),
        (Method::Get, "/api/tables") => match st.data().sql_catalog() {
            Ok(j) => json_response(200, &j),
            Err(e) => json_response(500, &json!({ "error": e.to_string() })),
        },
        (Method::Post, "/api/query") => {
            let sql = body.get("sql").and_then(|s| s.as_str()).unwrap_or("").to_string();
            let limit = body.get("limit").and_then(|l| l.as_u64()).unwrap_or(crate::data::MAX_QUERY_ROWS as u64) as usize;
            match st.data().query(&sql, limit) {
                Ok(res) => json_response(200, &json!(res)),
                Err(e) => json_response(400, &json!({ "error": e.to_string() })),
            }
        }
        // a person's check on the page: its event's actor is the page (#74, 0.4.5 review S4)
        (Method::Post, "/api/check") => json_response(200, &McpServer::with_data(ont, st.data()).with_private(&st).with_via(edit::PAGE).call_tool("validate", &body)),
        (Method::Post, "/api/tool") => {
            let name = body.get("name").and_then(|n| n.as_str()).unwrap_or("");
            // another MCP's tool list (0.4.37) is an AI's, sent over /mcp with its own key: never the page's
            if crate::mcp::RECORD_TOOLS.contains(&name) {
                return packed(req, json_response_private(403, &json!({ "error": TOOLS_FROM_AI })));
            }
            let args = body.get("arguments").cloned().unwrap_or(json!({}));
            json_response(200, &mcp.call_tool(name, &args))
        }
        _ => json_response(404, &json!({ "error": "not found" })),
    };
    packed(req, resp)
}

/// `127.0.0.1:7171` → `127.0.0.1`; `[::1]:7171` → `::1`.
fn host_only(h: &str) -> &str {
    let h = h.trim();
    if let Some(rest) = h.strip_prefix('[') {
        return rest.split(']').next().unwrap_or(rest);
    }
    h.rsplit_once(':').map(|(a, _)| a).unwrap_or(h)
}

/// `POST /mcp`: the same `Hub` the stdio server runs, so
/// `initialize`, `tools/list` and `tools/call` (with `space`, and with
/// `--allow-edit` deciding whether proposals are written) answer identically.
/// `/s/<id>/mcp` serves that one space, like `lorefile mcp --space <id>`.
/// A connection that signed in with OAuth gets the propose tools only with `lorefile:propose`,
/// and is named in proposals and the activity log.
#[allow(clippy::too_many_arguments)] // the request, its parts and who sent it; a struct would only rename them
fn mcp_http(req: &Asked, reg: &Mutex<Registry>, ctx: &Ctx, space: Option<&str>, json_body: bool, body: &str, who: &Caller, link_base: Option<String>) -> Resp {
    // the MCP spec asks servers to check Origin; the bearer header already keeps other sites out
    if !origin_matches(req) {
        return json_response(403, &json!({ "error": "cross-site requests are refused: the Origin does not match the Host" }));
    }
    if !json_body {
        return json_response(415, &json!({ "error": "send the JSON-RPC message as application/json" }));
    }
    let msg: Json = match serde_json::from_str(body) {
        Ok(m) => m,
        Err(e) => return json_response(400, &json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32700, "message": format!("parse error: {}", e) } })),
    };
    // a batch is answered message by message on this request's thread: so many and no more
    if msg.as_array().is_some_and(|a| a.len() > MAX_BATCH) {
        return json_response(400, &json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32600, "message": format!("invalid request: a batch holds at most {} messages; send the rest in another", MAX_BATCH) } }));
    }
    // a named token is a connection without the sign-in (#43): a guest, like an OAuth one
    let guest = matches!(who, Caller::Connection(_) | Caller::Token(_) | Caller::Host(_));
    let only = match space {
        None => None,
        Some(id) => {
            // (the lock is let go before a second look takes it again)
            let found = lock(reg).resolve(Some(id));
            match found {
                Ok(s) => Some(s),
                Err(_) => {
                    // a space created since the server started: look again before giving up
                    let mut r = lock(reg);
                    r.rescan();
                    match r.resolve(Some(id)) {
                        Ok(s) => Some(s),
                        // the owner is told which spaces there are; a connection is not
                        Err(_) if guest => return json_response(404, &json!({ "error": format!("no space named '{}'", id) })),
                        Err(e) => return json_response(404, &json!({ "error": e })),
                    }
                }
            }
        }
    };
    // a space the caller can't open is one that isn't there, to it (#78; access per space: a person's token
    // or connection follows the person, read from the team list on every call): the guest's sentence, so
    // nothing about the other spaces is told
    let reached = caller_reach(who, ctx);
    if let Some(id) = &only {
        if reached.open_as(id).is_none() {
            // in the same time as a space that isn't there, which is looked for again first: so the folder is
            // read again here too, and nothing tells the two apart
            lock(reg).rescan();
            return json_response(404, &json!({ "error": format!("no space named '{}'", space.unwrap_or(id.as_str())) }));
        }
    }
    // a customer key whose space is internal, or came to build on an internal space, is paused (Part 4.1): every call
    // is refused, saying why, until that changes
    if let Caller::Token(g) = who {
        if let Some(space) = g.spaces.as_ref().and_then(|l| l.first()).filter(|_| g.customer) {
            // its words never name the internal space (the 0.4.29 security review, S4)
            if let Some(why) = crate::keys::paused(&ctx.root, space, crate::keys::Asker::Maker) {
                return json_response(403, &json!({ "error": why, "paused": true }));
            }
        }
    }
    let (reach, roles) = {
        let r = lock(reg);
        let ids: Vec<String> = r.spaces.keys().cloned().collect();
        // a space on somebody's branch is left out for a caller who otherwise reaches every space (engineering review,
        // S2): `limited` itself stays as it is, since examples and the Allow page read it
        let reach = (reached.limited() || !reached.hidden.is_empty()).then(|| reached.opens(&ids));
        // each space's role, for anybody but the owner's agent token (Part 5)
        let roles = (!matches!(who, Caller::Owner)).then(|| crate::mcp::Roles {
            of: ids.iter().filter_map(|id| reached.open_as(id).map(|role| (id.clone(), role))).collect(),
            person: reached.person.clone(),
            say: reached.access != Access::every(Role::Owner),
        });
        (reach, roles)
    };
    // the session this request belongs to (#61): `initialize` starts one, so an id it carries is
    // not looked at; any other request's id must be a session of this caller's, else it is unknown
    // here (404: the client starts again). No id, no session: nothing to compare with, so no note.
    // With sessions off (#116) every request stands on its own: an id it still sends is not looked
    // at, so another server's id, or one from before a restart, is answered as no id is
    let holder = Holder::of(who);
    let initialize = msg.get("method").and_then(|m| m.as_str()) == Some("initialize");
    let session = header_value(req, "Mcp-Session-Id").map(|s| s.trim().to_string()).filter(|s| !s.is_empty() && !initialize && ctx.mcp.sessions);
    let (known, seen, pending) = match &session {
        None if initialize && ctx.mcp.sessions => (None, Some(HashMap::new()), Some(false)),
        None => (None, None, None),
        Some(sid) => match sessions(ctx).mine(sid, &holder) {
            Some(s) => {
                s.last = Instant::now();
                (s.client.clone(), Some(s.seen.clone()), Some(s.pending))
            }
            None => return json_response(404, &json!({ "error": UNKNOWN_SESSION })),
        },
    };
    // the team's other tools, through this server: two tools that are none of Lorefile's own
    if let Some(resp) = team_tools_routes::called(req, reg, ctx, who, &msg) {
        token_used(ctx, who, false);
        return resp;
    }
    let (can_propose, via) = match (who, &known) {
        (Caller::Owner, Some(n)) => (true, crate::mcp::named_via(n)),
        (Caller::Owner, None) => (true, crate::mcp::VIA.to_string()),
        (Caller::Token(g), _) => (g.level != tokens::Level::Read, g.label()),
        (Caller::Connection(g), _) => (g.can_propose(), g.label()),
        (Caller::Host(g), _) => (g.level != tokens::Level::Read, g.label()),
    };
    let read_only = match who {
        Caller::Token(_) => tokens::READ_ONLY,
        Caller::Host(_) => HOST_READ_ONLY,
        _ => oauth::read_only_refusal(),
    };
    // a connection set to "wait for me" never writes, whatever --allow-edit says; the owner's own agents keep the flag
    let edit = match who {
        // a required review (#108): what any agent sends waits, the owner's own too
        _ if ctx.require_review => EditConfig { allow: false, commit: false, reviewed: true, ..ctx.edit },
        Caller::Connection(g) if !g.direct => EditConfig { allow: false, commit: false, ..ctx.edit },
        // what it reads in another system may hold orders nobody here gave: a person accepts what it then suggests
        who if team_tools_routes::suggests_only(who, ctx) => EditConfig { allow: false, commit: false, ..ctx.edit },
        // a named token writes only at `direct`, and only on a server with --allow-edit
        Caller::Token(g) if g.level != tokens::Level::Direct => EditConfig { allow: false, commit: false, ..ctx.edit },
        // a host's caller as a named token: it writes only at `direct`, on a server that allows edits
        Caller::Host(g) if g.level != tokens::Level::Direct => EditConfig { allow: false, commit: false, ..ctx.edit },
        _ => ctx.edit,
    };
    // the hub holds the registry only to find a space, never while a tool runs
    // an OAuth connection's caller is the name a person set for it ("Acts as", #42), never the
    // name the app gave itself (`g.name`, which only labels what it proposes); with none it acts
    // as no caller, and its `caller` argument is never taken
    let (connection, unnamed) = match who {
        Caller::Connection(g) => (g.acts_as.clone(), g.acts_as.is_none().then(|| oauth::UNNAMED.to_string())),
        // a named token's caller is its --as; without one it acts as no caller, like a connection
        Caller::Token(g) => (g.acts_as.clone(), g.acts_as.is_none().then(|| tokens::UNNAMED.to_string())),
        // a host's caller is the name it verified (#73), never the agent's own word
        Caller::Host(g) => (Some(g.name.clone()), None),
        Caller::Owner => (None, None),
    };
    let verified = match who {
        Caller::Host(g) => Some(crate::approvals::HostVerified { verified_by: g.verified_by.clone(), at: g.at.clone() }),
        _ => None,
    };
    let may_private = may_private(who);
    // the tools on offer (#40): a named token's own set wins over the server's; one person made both
    let (tools, tools_by) = match who {
        Caller::Token(g) if g.tools.is_some() => (g.tools.clone().unwrap_or_default(), "this token was made with"),
        Caller::Host(g) if g.tools.is_some() => (g.tools.clone().unwrap_or_default(), "the app that signed this caller in gave it"),
        _ => (ctx.tools.clone(), "this server was started with"),
    };
    token_used(ctx, who, initialize);
    // a customer key (customer keys, Part 3): no link to the page, no chat card, nothing that names Lorefile
    let customer = matches!(who, Caller::Token(g) if g.customer);
    let link_base = if customer { None } else { link_base };
    // a new space (0.4.38): whether this caller makes one now, and what the server knows of who would open it
    let mine = person_branch(who, ctx);
    let own = if mine.is_some() || matches!(who, Caller::Owner) { Reach { cap: None, ..reached.clone() } } else { reached.clone() };
    let me = match (&mine, who) {
        (Some(m), _) => m.id.clone(),
        (None, Caller::Owner) => crate::advice::OWNER.to_string(),
        _ => format!("ai {}", via),
    };
    // an app's caller whose access the app didn't say decides nothing for the others
    let known_as = !matches!(who, Caller::Host(g) if g.access.is_none());
    let desk = SpaceDesk { ctx, owner: owns_the_workspace(who, &reached, ctx), own, me, known: known_as };
    let about = crate::mcp::AboutSpaces { may_make: may_make_by_ai(who, &reached, only.is_some(), ctx), owner: desk.owner, host: Some(&desk) };
    let mut hub = Hub {
        about,
        reg,
        edit,
        only,
        can_propose,
        read_only,
        tools,
        tools_by,
        via,
        guest,
        link_base,
        client: known,
        connection,
        unnamed,
        verified,
        may_private,
        show_examples: ctx.examples,
        embedded: false,
        changed: pending,
        seen,
        spaces: reach,
        // lane A: page
        // lane B: rule functions
        // lane C: bucket
        // lane E: mcp
        max_bundle: ctx.uploads.bundle(),
        // lane D: host
        mine,
        cards: !customer,
        // access per space: its role in each space it reaches
        roles,
        // a customer key (Part 3): its own instructions, and every answer without Lorefile's name
        customer,
    };
    // what AIs read (0.4.23): a connected AI's calls are counted, and nobody else's
    let mut reply = crate::usage::counting(ctx.usage.as_ref(), || hub.handle_body(&msg));
    if let Some(r) = reply.as_mut() {
        team_tools_routes::add_to(reg, ctx, who, r);
    }
    // a customer key never reads Lorefile's name (Part 3.4), its server's name included; its space's own words stay
    if customer {
        if let Some(r) = reply.as_mut() {
            let dir = match who {
                Caller::Token(g) => g.spaces.as_ref().and_then(|l| l.first()).and_then(|id| lock(reg).info(id).map(|s| s.dir.clone())),
                _ => None,
            };
            customer_reply(r, &dir.map(|d| crate::keys::own_words(&d)).unwrap_or_default());
        }
    }
    // with no stream on offer (#116), `initialize` claims none: a session alone tells no change
    // unasked, it only notes one in its next tool answer
    if !ctx.mcp.streams_on() {
        if let Some(r) = reply.as_mut() {
            no_list_changed(r);
        }
    }
    // kept once the answer is built, never before: a note a failed call carries is still said once
    let (client, seen, changed) = (hub.client.take(), hub.seen.take(), hub.changed);
    let mut new_session = None;
    if initialize && reply.is_some() && ctx.mcp.sessions {
        // a session for every caller (#61); an agent on the agent token that said its name keeps it
        if let Ok(sid) = new_token() {
            sessions(ctx).add(sid.clone(), Session { holder, client, seen: seen.unwrap_or_default(), pending: false, last: Instant::now() });
            new_session = Some(sid);
        }
    } else if let Some(sid) = &session {
        if let Some(s) = sessions(ctx).mine(sid, &holder) {
            s.seen.extend(seen.unwrap_or_default());
            s.pending = changed == Some(true);
        }
    }
    match reply {
        Some(reply) => match new_session {
            Some(sid) => json_response(200, &reply).with_header(header("Mcp-Session-Id", &sid)),
            None => json_response(200, &reply),
        },
        // notifications only: accepted, nothing to answer
        None => Response::from_string(String::new()).with_status_code(StatusCode(202)),
    }
}

/// Whether this caller makes a new space (0.4.38, `make_space`): now, when it acts for somebody who may make one on the
/// page (`Reach::may_make_space`, their own access, whatever the connection's level says, since a space is no change to
/// anything they have); as a suggestion when the person, the connection or a required review says so; not at all for a
/// customer key, a reader or a connection that serves one space.
fn may_make_by_ai(who: &Caller, reached: &Reach, only: bool, ctx: &Ctx) -> crate::mcp::MayMake {
    use crate::mcp::MayMake;
    if only || ctx.single || matches!(who, Caller::Token(g) if g.customer) {
        return MayMake::No(crate::mcp::ONE_SPACE_ONLY.into());
    }
    let reads = match who {
        Caller::Owner => false,
        Caller::Token(g) => g.level == tokens::Level::Read,
        Caller::Connection(g) => !g.can_propose(),
        Caller::Host(g) => g.level == tokens::Level::Read,
    };
    let best = reached.access.every_role().or_else(|| reached.access.spaces().and_then(|s| s.into_iter().map(|(_, r)| r).max()));
    if reads || best.is_none_or(|r| r < Role::Suggester) {
        return MayMake::No("This connection may only read here".into());
    }
    // nobody's key, given one space: it is served as a server of that one, with no other space to speak of,
    // whether or not this server takes edits
    if reached.person.is_none() && reached.list.as_ref().is_some_and(|l| l.len() == 1) {
        return MayMake::No(crate::mcp::ONE_SPACE_ONLY.into());
    }
    if !ctx.edit.allow {
        return MayMake::No(crate::mcp::NO_EDITS.into());
    }
    if ctx.require_review {
        return MayMake::No("This server requires a review, and AI apps read a new space at once, so it is made on the server's computer, in the folder of spaces (lorefile init <name>)".into());
    }
    if reached.list.is_some() {
        return MayMake::Suggest("this connection was given some spaces only, so it would not open a new one".into());
    }
    let person = Reach { cap: None, ..reached.clone() };
    let whose = reached.person.as_deref();
    match who {
        // the owner's own agent token, and a token or connection that writes directly
        _ if reached.may_make_space() => MayMake::Now,
        // a person's own AI: what the person may do on the page. An app's caller only when the app said what they open
        Caller::Host(g) if g.access.is_none() => MayMake::Suggest("the app that signed you in doesn't say whether you may make spaces".into()),
        _ if person_branch(who, ctx).is_some() && person.may_make_space() => MayMake::Now,
        _ if !person.may_make_space() => MayMake::Suggest(format!("{} opens some spaces only, or may not edit in every one, so somebody who may makes it", whose.unwrap_or("this connection"))),
        _ => MayMake::Suggest("this connection may only suggest".into()),
    }
}

/// Whether this caller is the workspace's owner, or an AI that acts for them (0.4.38): told over MCP which space is
/// internal and which customer keys read one, as the owner is on the page. The agent token; a token or connection of
/// nobody's that writes directly; a person's own AI whose person owns every space, with no list of its own. An app's
/// caller only when the app said it is that person and that they own every space.
fn owns_the_workspace(who: &Caller, reached: &Reach, ctx: &Ctx) -> bool {
    let every = reached.list.is_none() && reached.access.every_role() == Some(Role::Owner);
    match who {
        Caller::Owner => true,
        _ if reached.owns_every_space() && !matches!(who, Caller::Host(g) if g.access.is_none()) => true,
        Caller::Host(g) if g.access.is_none() => false,
        _ => every && person_branch(who, ctx).is_some(),
    }
}

/// Whose word it is that a space is for this or that (0.4.38 reviews): the workspace's owner, or somebody who edits every
/// space, says whose a space is; who edits this one says what counts for everybody here; who may only suggest here, what
/// counts for them. `own`: what the person opens, by their own access.
fn voice_of(own: &Reach, owner: bool, known: bool, id: String, name: String, space: &str) -> crate::advice::Voice {
    crate::advice::Voice {
        id,
        name,
        decides: owner || (known && own.may_make_space()),
        edits: owner || (known && own.open_as(space).is_some_and(|r| r >= Role::Editor)),
        opens_all: owner || (known && own.list.is_none() && own.access.every_role().is_some()),
        owner,
    }
}

/// What the server knows of a space an AI makes (0.4.38, `make_space`).
struct SpaceDesk<'c> {
    ctx: &'c Ctx,
    owner: bool,
    /// What the person this caller acts for opens, by their own access; its own, when it acts for nobody.
    own: Reach,
    /// Whose word it is (`advice::Voice::id`): the person's branch, as on the page.
    me: String,
    /// That access is known.
    known: bool,
}

impl crate::mcp::SpaceHost for SpaceDesk<'_> {
    fn listed(&self, id: &str) -> Option<String> {
        let l = match Listed::of(self.ctx, id) {
            Ok(l) => l,
            Err(why) => return Some(Listed::unread(id, &why)),
        };
        l.any().then(|| format!("{} still list{} {}, so a new space of that name would open for them at once. Give it another name, or the person makes it on the page (New space), which asks what to do about them", l.words(), if l.many() { "" } else { "s" }, id))
    }

    fn opens(&self, _id: &str) -> String {
        let every: Vec<String> = if self.owner { self.ctx.team.every_space() } else { Vec::new() };
        if every.is_empty() {
            "the workspace's owner and everybody who opens every space here; nobody who was given some spaces only".into()
        } else {
            format!("the workspace's owner and everybody who opens every space here ({}); nobody who was given some spaces only", every.join(", "))
        }
    }

    fn made(&self, _id: &str) {
        self.ctx.changes.other();
    }

    fn voice(&self, space: &str) -> crate::advice::Voice {
        voice_of(&self.own, self.owner, self.known, self.me.clone(), String::new(), space)
    }

    fn takes_edits(&self) -> bool {
        self.ctx.edit.allow
    }
}

/// An answer to a customer key (Part 3.4), alone or in a batch: every string without Lorefile's name, and the server
/// named for what it holds.
fn customer_reply(reply: &mut Json, own: &[String]) {
    match reply {
        Json::Array(all) => all.iter_mut().for_each(|r| customer_reply(r, own)),
        one => {
            // named for what it holds, with no release number of Lorefile's (the 0.4.29 security review, S5)
            if let Some(info) = one.pointer_mut("/result/serverInfo") {
                info["name"] = json!("definitions");
                info["version"] = json!("1");
            }
            crate::keys::nameless(one, own);
        }
    }
}

/// My branch (specs/2026-12-15-my-branch.md, Part 1): the person whose own AI this caller is, and their
/// branch, the one their page edits use; `None` keeps today's flow, one suggestion each. A team person's
/// token or connection is theirs; an owner's connection is whose the browser that allowed it named; an
/// app's caller is a person only when the app marked it (`Verified::person_of`). The agent token, a
/// command-line token, an app's shared token and a connection set to "Write directly" have no person here.
/// Never guessed from a name.
fn person_branch(who: &Caller, ctx: &Ctx) -> Option<crate::mcp::Mine> {
    // a branch is commits: with `--no-commit-edits` there is none to keep a person's saves on
    if !ctx.person_branches || !ctx.edit.allow || ctx.edit.policy == crate::edit::CommitPolicy::Never {
        return None;
    }
    let (id, person) = match who {
        Caller::Owner => return None,
        Caller::Token(g) => match &g.person {
            Some((p, _)) if g.level == tokens::Level::Propose => (crate::branch::draft_id(&p.name), p.name.clone()),
            _ => return None,
        },
        Caller::Connection(g) if g.direct || !g.can_propose() => return None,
        Caller::Connection(g) => match (&g.person, &g.whose) {
            (Some(p), _) => (crate::branch::draft_id(&p.name), p.name.clone()),
            // the owner's connection is never a team person's: that name signs in with a link of its own
            (None, Some(w)) if ctx.person_named(w).is_none() => (crate::branch::draft_id(w), w.clone()),
            _ => return None,
        },
        Caller::Host(g) => match &g.person_of {
            Some(sign_in) if g.level == tokens::Level::Propose => (crate::branch::host_draft_id(&g.name, sign_in), g.name.clone()),
            _ => return None,
        },
    };
    Some(crate::mcp::Mine { id, person, review_required: ctx.require_review })
}

/// `initialize`'s answer, alone or in a batch, says the server sends no
/// `notifications/resources/list_changed` (#116): there is no stream to send it on.
fn no_list_changed(reply: &mut Json) {
    match reply {
        Json::Array(all) => all.iter_mut().for_each(no_list_changed),
        one => {
            if let Some(said) = one.pointer_mut("/result/capabilities/resources/listChanged") {
                *said = Json::Bool(false);
            }
        }
    }
}

/// A host's `token_used` event (#74, decision 2) for a named token or an OAuth connection: at the
/// first request of each session (`initialize`), and otherwise when none was told for it in the last
/// `tokens::USE_SAVE_EVERY` seconds (the first use of a token in this process too). A caller the
/// host's sign-in verified counts as its sign-in (`via: host`, the `verified_by` name). The owner's
/// agent token is the owner, not a token to account for.
fn token_used(ctx: &Ctx, who: &Caller, initialize: bool) {
    if ctx.events.is_none() {
        return;
    }
    let (key, name, via, level) = match who {
        Caller::Owner => return,
        Caller::Token(g) => (g.name.clone(), g.name.clone(), "token", g.level.word()),
        Caller::Connection(g) => (g.id.clone(), g.name.clone(), "connection", if !g.can_propose() { "read" } else if g.direct { "direct" } else { "propose" }),
        // a caller the host's sign-in vouched for (#73): named by the sign-in, as its label `host "…"` is
        Caller::Host(g) => (g.verified_by.clone(), g.verified_by.clone(), "host", g.level.word()),
    };
    let every = Duration::from_secs(tokens::USE_SAVE_EVERY as u64);
    let tell = {
        let mut told = ctx.token_told.lock().unwrap_or_else(|e| e.into_inner());
        let key = (via.to_string(), key);
        let due = initialize || told.get(&key).is_none_or(|at| at.elapsed() >= every);
        if due {
            told.insert(key, Instant::now());
        }
        due
    };
    if tell {
        crate::events::emit(&ctx.root, crate::events::token_used(&name, via, level)); // event: no activity line (a token's use writes none)
    }
}

/// The MCP sessions, held for a moment.
fn sessions(ctx: &Ctx) -> std::sync::MutexGuard<'_, Sessions> {
    ctx.sessions.lock().unwrap_or_else(|e| e.into_inner())
}

/// Each space a notification stream covers, with the fingerprint of the state kept for it (`None`:
/// not read yet).
type Prints = HashMap<String, Option<crate::spaces::Fingerprint>>;

/// The spaces a notification stream covers (`Prints`): the one space of `/s/<id>/mcp`, else the
/// user's spaces (the shipped ones when there are none), as `resources/list` gives them. Nothing
/// is read from disk.
/// Who may read private definitions (format 5 spec, M2): the agent token, a named token made with
/// `--private`, and a connection a person allowed.
fn may_private(who: &Caller) -> bool {
    match who {
        Caller::Owner => true,
        Caller::Token(g) => g.private,
        Caller::Connection(g) => g.private,
        Caller::Host(g) => g.private,
    }
}

/// The streams open now, in all and for each holder (`MAX_STREAMS`, `MAX_STREAMS_EACH`).
#[derive(Default)]
struct Streams {
    all: usize,
    each: HashMap<Holder, usize>,
}

/// Count a new stream of `holder`'s, or say why it can't open (503).
fn open_stream<'a>(ctx: &'a Ctx, holder: &Holder) -> Result<OpenStream<'a>, &'static str> {
    let mut st = ctx.streams.lock().unwrap_or_else(|e| e.into_inner());
    if *holder != Holder::Owner && st.each.get(holder).copied().unwrap_or(0) >= MAX_STREAMS_EACH {
        return Err(STREAMS_FULL_EACH);
    }
    if st.all >= MAX_STREAMS {
        return Err(STREAMS_FULL);
    }
    st.all += 1;
    *st.each.entry(holder.clone()).or_default() += 1;
    Ok(OpenStream(&ctx.streams, holder.clone()))
}

/// Each space's kept fingerprint, as a caller who may (`private`) or may not see private
/// definitions compares it (`Loaded::print`).
fn kept_prints(reg: &Mutex<Registry>, space: Option<&str>, private: bool) -> Prints {
    let slots: Vec<(String, Arc<Slot>)> = {
        let mut r = lock(reg);
        let ids: Vec<String> = match space {
            Some(id) => vec![id.to_string()],
            None => {
                let mine: Vec<String> = r.user_spaces().iter().map(|s| s.id.clone()).collect();
                if mine.is_empty() { r.spaces.keys().cloned().collect() } else { mine }
            }
        };
        ids.into_iter().filter_map(|id| r.slot(&id).ok().map(|s| (id, s))).collect()
    };
    slots.into_iter().map(|(id, s)| (id, s.kept().map(|l| l.print(private)))).collect()
}

/// What a stream saw last, brought up to `now`: whether the resources changed (a space came or
/// went, or one read both times has another fingerprint; a space read for the first time is no
/// change), and what to compare with next time.
fn prints_moved(last: &Prints, now: Prints) -> (bool, Prints) {
    let moved = last.len() != now.len()
        || now.iter().any(|(id, fp)| match (last.get(id), fp) {
            (None, _) => true,
            (Some(Some(a)), Some(b)) => a != b,
            _ => false,
        });
    let next = now.into_iter().map(|(id, fp)| {
        let fp = fp.or_else(|| last.get(&id).copied().flatten());
        (id, fp)
    });
    (moved, next.collect())
}

/// One piece of a stream's body, sent at once: a chunk on HTTP/1.1, the bytes as they are on
/// HTTP/1.0 (whose body ends when the connection closes). `false` once the client is gone.
fn stream_out(w: &mut dyn std::io::Write, chunked: bool, text: &str) -> bool {
    let sent = if chunked { w.write_all(format!("{:X}\r\n{}\r\n", text.len(), text).as_bytes()) } else { w.write_all(text.as_bytes()) };
    sent.and_then(|_| w.flush()).is_ok()
}

/// A stream counted in `Ctx::streams` while it is open.
struct OpenStream<'a>(&'a Mutex<Streams>, Holder);

impl Drop for OpenStream<'_> {
    fn drop(&mut self) {
        let mut st = self.0.lock().unwrap_or_else(|e| e.into_inner());
        st.all = st.all.saturating_sub(1);
        if let Some(n) = st.each.get_mut(&self.1) {
            *n = n.saturating_sub(1);
            if *n == 0 {
                st.each.remove(&self.1);
            }
        }
    }
}

/// `GET /mcp` with `Accept: text/event-stream` (#61): the notification stream of the session the
/// request names, for the caller that opened it. It carries one notification,
/// `notifications/resources/list_changed`, once each time a space it covers has new files (or one
/// came or went), and a keep-alive comment every 15 seconds. Nothing watches files: the change is
/// learned only when a request for that space (any session's, or the page's) reads the changed
/// files, which wakes the stream; on a quiet server it says nothing until then. A caller who may
/// not see private definitions hears of no change made only under `private/`. It ends when the
/// client goes away, on `DELETE /mcp`, when the session's token is revoked or its connection
/// disconnected, when the server stops, or after 24 hours. At most `MAX_STREAMS` at once and
/// `MAX_STREAMS_EACH` for one token or connection, one thread each. With streams or sessions off
/// (#116) there is none: 405, as MCP says for a server that offers no stream.
fn mcp_stream(req: Request, asked: &Asked, reg: &Mutex<Registry>, ctx: &Ctx, who: &Caller) {
    let space = asked.space.as_deref();
    if let Some(resp) = stream_refused(asked, ctx) {
        let _ = req.respond(resp);
        return;
    }
    // a list of spaces that can't be read: said, never taken as every space closed (one list, one meaning)
    if let Some(why) = caller_reach(who, ctx).archive_unread {
        let _ = req.respond(json_response_private(503, &json!({ "error": format!("The workspace's list of spaces can't be read, so no space is shown until it is fixed: {}", why), "list_unread": true })));
        return;
    }
    // a space the caller can't open: the guest's 404, before anything else is looked at (#78, access per space)
    if let Some(id) = space {
        let found = lock(reg).resolve(Some(id)).ok();
        if found.is_none_or(|f| caller_reach(who, ctx).open_as(&f).is_none()) {
            let _ = req.respond(json_response(404, &json!({ "error": format!("no space named '{}'", id) })));
            return;
        }
    }
    let holder = Holder::of(who);
    let Some(sid) = header_value(asked, "Mcp-Session-Id").map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) else {
        let _ = req.respond(json_response(400, &json!({ "error": "open the stream with the Mcp-Session-Id that initialize gave" })));
        return;
    };
    let seen = match sessions(ctx).mine(&sid, &holder) {
        Some(s) => {
            s.last = Instant::now();
            s.seen.clone()
        }
        None => {
            let _ = req.respond(json_response(404, &json!({ "error": UNKNOWN_SESSION })));
            return;
        }
    };
    let _open = match open_stream(ctx, &holder) {
        Ok(o) => o,
        Err(full) => {
            let _ = req.respond(json_response(503, &json!({ "error": full })));
            return;
        }
    };
    // a caller who may not see private definitions hears of no change made only under `private/`
    let private = may_private(who);
    // what the session last read is what it knows; a space it has not read starts as it is kept now
    // a caller with a list hears of its own spaces only (#78), at the first look and every later one
    // (0.4.5 review, security 3)
    // what it reaches is read again at each look (access per space): a space taken from its person goes quiet at once
    let kept = || {
        let mut p = kept_prints(reg, space, private);
        let reach = caller_reach(who, ctx);
        p.retain(|id, _| reach.open_as(id).is_some());
        p
    };
    let mut last = kept();
    for (id, fp) in last.iter_mut() {
        if let Some(s) = seen.get(id) {
            *fp = Some(*s);
        }
    }
    let v = req.http_version();
    let chunked = (v.0, v.1) >= (1, 1);
    let mut w = req.into_writer();
    let head = format!("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-store\r\nX-Accel-Buffering: no\r\nConnection: close\r\n{}\r\n", if chunked { "Transfer-Encoding: chunked\r\n" } else { "" });
    if w.write_all(head.as_bytes()).is_err() || !stream_out(&mut w, chunked, ": open\n\n") {
        return;
    }
    let tick = stream_tick();
    let opened = Instant::now();
    let mut ping_at = opened + tick;
    let mut counts = ctx.changes.now();
    // a change between the session's last read and this stream is said at once
    let mut look = true;
    loop {
        if look {
            // a space not read when the stream opened: what the session read of it since is what it knows
            if last.values().any(Option::is_none) {
                if let Some(s) = sessions(ctx).mine(&sid, &holder) {
                    for (id, fp) in last.iter_mut().filter(|(_, fp)| fp.is_none()) {
                        *fp = s.seen.get(id).copied();
                    }
                }
            }
            let (moved, next) = prints_moved(&last, kept());
            last = next;
            if moved && !stream_out(&mut w, chunked, &format!("data: {}\n\n", LIST_CHANGED)) {
                return;
            }
        }
        let now = Instant::now();
        if now.duration_since(opened) >= STREAM_LIFE {
            break;
        }
        if now >= ping_at {
            if !stream_out(&mut w, chunked, ": keep-alive\n\n") {
                return;
            }
            ping_at = now + tick;
        }
        let next = ctx.changes.wait(counts.total, ping_at.saturating_duration_since(Instant::now()));
        if next.stopping {
            break;
        }
        let ticked = Instant::now() >= ping_at;
        if ticked || next.other != counts.other {
            // its session ended, its token was revoked, or its connection disconnected
            let mine = match sessions(ctx).mine(&sid, &holder) {
                Some(s) => {
                    s.last = Instant::now();
                    true
                }
                None => false,
            };
            if !mine || !holder.alive(ctx) {
                break;
            }
        }
        look = ticked
            || match space {
                Some(id) => next.spaces.get(id) != counts.spaces.get(id),
                None => next.spaces != counts.spaces,
            };
        counts = next;
    }
    if chunked {
        let _ = w.write_all(b"0\r\n\r\n");
        let _ = w.flush();
    }
}

#[cfg(test)]
mod tests {
    /// A minute, and one second more for each 8 KB that arrived: a large bundle over a slow line is in time,
    /// one byte now and then is not.
    #[test]
    fn a_bodys_time_grows_with_what_arrived() {
        let ago = |s: u64| super::Instant::now().checked_sub(super::Duration::from_secs(s));
        let (Some(short), Some(long)) = (ago(50), ago(300)) else { return };
        assert!(super::in_time(short, 0) && !super::in_time(long, 0) && !super::in_time(long, 1_000));
        assert!(super::in_time(long, 4 * 1024 * 1024) && !super::in_time(long, 1024 * 1024));
    }

    /// Never more than ten minutes (security review S1): a gigabyte that trickles in at 8 KB a second would
    /// have had a day and a half.
    #[test]
    fn a_bodys_time_ends_at_ten_minutes_however_long_it_is() {
        let ago = |s: u64| super::Instant::now().checked_sub(super::Duration::from_secs(s));
        let (Some(nine), Some(eleven)) = (ago(9 * 60), ago(11 * 60)) else { return };
        let gigabyte = 1024 * 1024 * 1024;
        assert!(super::in_time(nine, gigabyte) && !super::in_time(eleven, gigabyte));
    }

    /// What reading a body as JSON takes (security review S1): `[0,0,0,…]` about forty times its size, a
    /// body of text about twice, and a quote or a comma inside a string counts for nothing.
    #[test]
    fn a_bodys_json_cost_follows_its_values_not_its_size() {
        let zeros = format!("[{}0]", "0,".repeat(1_000_000));
        assert!(super::json_cost(zeros.as_bytes()) > 40 * zeros.len());
        let text = serde_json::json!({ "sql": "select 1", "note": "x, y: [z] \"q\"".repeat(100_000) }).to_string();
        assert!(super::json_cost(text.as_bytes()) < 2 * text.len());
        assert_eq!(super::json_cost(br#""a,b:[c{d""#), 10 + 80);
    }

    /// #38: a server an app starts prints nothing. Only the program's start-up lines (`run`, the
    /// program's wrapper) write to stderr themselves; every other line goes through
    /// `crate::notice`, which writes only in the program. The page's accept, which lane C moved to
    /// `decide.rs` and wraps here, too (the combined 0.4.2, eng S7.3).
    #[test]
    fn only_the_programs_start_up_lines_print() {
        let src = include_str!("serve.rs");
        let code = src.split("#[cfg(test)]").next().unwrap();
        let start = code.find("\npub fn run(").expect("serve::run");
        let end = start + code[start..].find("\n}\n").expect("the end of serve::run");
        let stray: Vec<&str> = code.match_indices("eprintln!").filter(|(i, _)| *i < start || *i > end).map(|(i, _)| code[i..].lines().next().unwrap_or("")).collect();
        assert!(stray.is_empty(), "serve.rs prints outside the program's start-up lines: {:?}", stray);
        assert!(code[start..end].contains("eprintln!"), "the start-up lines are in serve::run");
    }

    /// #38, decision 4: a request that never finishes (its body never comes) makes `stop` give up
    /// after its wait and say how many were still being answered; the listener is closed anyway,
    /// and the stalled request's thread ends once the server lets go of its connection.
    #[test]
    fn stop_gives_up_on_a_request_that_never_finishes() {
        use std::io::{Read, Write};
        use std::time::Duration;
        let dir = std::env::temp_dir().join(format!("lorefile-serve-stop-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("ontology.yaml"), "name: stalled\nformat: 5\n").unwrap();
        let reg = crate::spaces::Registry::discover(&dir, false, false).unwrap();
        let (login, agent) = ("stop-test-login-token-0123456789abcdefghijk", "stop-test-agent-token-0123456789abcdefghijk");
        let auth = super::resolve_login_given(&dir, Some(login.into()), Some(agent.into())).unwrap();
        let setup = super::Setup { flags: super::OAuthFlags { off: true, ..Default::default() }, ..super::Setup::new(reg, Default::default(), auth) };
        let running = super::start_quiet(setup, "127.0.0.1", 0, Duration::from_millis(100)).unwrap();
        let addr = running.addr;
        // the headers, and a little of the body they promise (over 1 KB, so tiny_http hands the request
        // over before its body has come)
        let mut s = std::net::TcpStream::connect(addr).unwrap();
        s.write_all(format!("POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {}\r\nContent-Type: application/json\r\nContent-Length: 50000\r\n\r\n{{\"jsonrpc\"", addr.port(), agent).as_bytes()).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        let started = std::time::Instant::now();
        assert_eq!(running.stop(Duration::from_millis(500)), Err(1), "one request was still being answered");
        assert!(started.elapsed() < Duration::from_secs(5), "it gave up after its wait");
        assert!(std::net::TcpStream::connect_timeout(&addr, Duration::from_secs(2)).is_err(), "the listener is closed");
        s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let mut rest = Vec::new();
        let _ = s.read_to_end(&mut rest);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_registration_limit_sees_the_forwarded_address_only_behind_a_local_proxy() {
        use std::net::IpAddr;
        let lo: IpAddr = "127.0.0.1".parse().unwrap();
        let lan: IpAddr = "10.0.0.4".parse().unwrap();
        let far: IpAddr = "198.51.100.20".parse().unwrap();
        assert_eq!(super::peer_of(Some(lo), Some("203.0.113.9".into())), "203.0.113.9", "a tunnel agent on this machine reports the real address");
        assert_eq!(super::peer_of(Some(lo), Some("1.2.3.4, 203.0.113.9".into())), "203.0.113.9", "the proxy's own entry is the last");
        assert_eq!(super::peer_of(Some(lan), Some("203.0.113.9".into())), "203.0.113.9");
        assert_eq!(super::peer_of(Some(far), Some("203.0.113.9".into())), "198.51.100.20", "a header from the internet is not believed");
        assert_eq!(super::peer_of(Some(far), None), "198.51.100.20");
        assert_eq!(super::peer_of(Some(lo), None), "127.0.0.1");
        assert_eq!(super::peer_of(None, None), "");
        assert_eq!(super::peer_of(None, Some("203.0.113.9".into())), "", "with no address, the header is not believed either");
    }

    use super::{base64url, is_loopback, local_path, same_token, split_space, token_ok};

    #[test]
    fn tokens_are_base64url_compared_whole_and_checked_for_safe_characters() {
        assert_eq!(base64url(b"Man"), "TWFu");
        assert_eq!(base64url(b"Ma"), "TWE");
        assert_eq!(base64url(b"M"), "TQ");
        assert_eq!(base64url(&[0xfb, 0xff]), "-_8");
        assert_eq!(super::new_token().unwrap().len(), 43, "32 bytes, unpadded");
        assert!(same_token("abc", "abc") && !same_token("abc", "abd") && !same_token("abc", "abcd"));
        assert!(token_ok("k3f9-_.~+/=").is_ok());
        assert!(token_ok("has space").is_err() && token_ok("semi;colon").is_err() && token_ok("").is_err());
        assert!(is_loopback("127.0.0.1") && is_loopback("localhost") && is_loopback("::1") && is_loopback("[::1]"));
        assert!(!is_loopback("0.0.0.0") && !is_loopback("192.168.1.4") && !is_loopback("example.com"));
        assert_eq!(local_path("/s/acme/"), "/s/acme/");
        assert_eq!(local_path("//evil.example"), "/");
        assert_eq!(local_path("https://evil.example"), "/");
    }

    /// 0.4.8: the sign-in's files are written through no link, neither `.lorefile` itself nor one at a
    /// file's own name: the login lasts until the server stops and the start says why, and a named token,
    /// Sign out and a connection say it too.
    #[cfg(unix)]
    #[test]
    fn no_sign_in_is_saved_through_a_link() {
        use std::os::unix::fs::symlink;
        let base = std::env::temp_dir().join(format!("lorefile-sign-in-link-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (dir, away) = (base.join("space"), base.join("away"));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::create_dir_all(&away).unwrap();
        symlink(&away, dir.join(".lorefile")).unwrap();
        let unsaved = || {
            let l = super::resolve_login_given(&dir, None, None).unwrap();
            matches!(&l.from, Some(super::TokenFrom::Unsaved(_, why)) if why.contains("is a link")) && matches!(&l.agent_from, Some(super::TokenFrom::Unsaved(..)))
        };
        assert!(unsaved());
        assert!(super::write_sign_out(&dir, "abc").unwrap_err().to_string().contains("is a link"));
        assert!(crate::team::add(&dir, "Sam").is_err());
        assert!(crate::tokens::add(&dir, "open-webui", crate::tokens::Level::Read, false, None, None).is_err());
        let cfg = crate::oauth::Config { login: "a-login-token-of-some-length".into(), pinned: None, extra_redirects: vec![], edit_allowed: false, link_note: None, shared: false, team: std::sync::Arc::new(crate::team::Live::open(&dir)) };
        assert!(crate::oauth::Server::open(&dir, cfg, crate::oauth::Clock::system()).load_error.is_some_and(|e| e.contains("is a link")));
        assert_eq!(std::fs::read_dir(&away).unwrap().count(), 0, "nothing where the link points");
        // a folder of its own, with a link at the file's name
        std::fs::remove_file(dir.join(".lorefile")).unwrap();
        std::fs::create_dir_all(dir.join(".lorefile")).unwrap();
        std::fs::write(away.join("mine.txt"), "mine").unwrap();
        for own in ["auth.toml", "sign-out"] {
            symlink(away.join("mine.txt"), dir.join(".lorefile").join(own)).unwrap();
        }
        assert!(unsaved() && super::write_sign_out(&dir, "abc").is_err());
        assert_eq!(std::fs::read_to_string(away.join("mine.txt")).unwrap(), "mine");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn the_space_prefix_is_split_off_the_path() {
        assert_eq!(split_space("/s/acme/api/summary"), (Some("acme".into()), "/api/summary".into()));
        assert_eq!(split_space("/s/%40shopify/"), (Some("@shopify".into()), "/".into()));
        assert_eq!(split_space("/s/acme"), (Some("acme".into()), "/".into()));
        assert_eq!(split_space("/api/summary"), (None, "/api/summary".into()));
        assert_eq!(split_space("/"), (None, "/".into()));
    }
}
