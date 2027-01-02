//! OAuth sign-in for the connectors that cannot send a header: ChatGPT's custom
//! connectors and Claude's (claude.ai, Desktop, mobile). A small authorization
//! server inside Lorefile, as `specs/2026-11-27-oauth-connectors.md` describes.
//!
//! - It answers only for requests marked HTTPS, on the public address worked out
//!   from each request (`Forwarded`, `X-Forwarded-Host`, `Host`), or only on the
//!   address `--public-url` pins. A plain `http://127.0.0.1` request sees no change.
//! - Clients register themselves (DCR), but only with a return address on a short
//!   list: ChatGPT's, Claude's, this machine's loopback, and any `--oauth-redirect`.
//! - A person approves on a page, from a browser signed in to Lorefile with the login
//!   token (0.3.6: never a token typed or sent with the request, so no agent token or
//!   OAuth token can approve one). Approval is never automatic.
//! - Tokens are random and opaque (`lfa_` access, `lfr_` refresh), kept only as
//!   SHA-256 hashes in `<dir>/.lorefile/oauth.json`, each tied to the one MCP
//!   address (resource) and public address (issuer) it was approved on.
//!
//! Lorefile makes no outbound request here, holds no third-party credential, and
//! never logs a token or a code.

use crate::serve::{base64url, html_escape, is_loopback, query_params, same_token, url_token};
use crate::team::Person;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as Json};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};

pub const READ: &str = "lorefile:read";
pub const PROPOSE: &str = "lorefile:propose";
/// Listed in the metadata because OpenAI asks for it; asking for it changes nothing, since
/// refresh tokens are always issued and unknown scopes are ignored.
pub const OFFLINE: &str = "offline_access";
/// OAuth stays off with a shorter login token: the approval page is on the public internet.
pub const MIN_LOGIN: usize = 32;
/// Register, authorize, token and revoke bodies are small; anything larger is refused unread.
pub const MAX_BODY: usize = 16 * 1024;

const CODE_LIFE: i64 = 60;
/// A used code is remembered this long, so a second use can revoke what the first issued.
const CODE_MEMORY: i64 = 600;
const REQUEST_LIFE: i64 = 600;
const ACCESS_LIFE: i64 = 3600;
const REFRESH_IDLE: i64 = 30 * 24 * 3600;
/// An old refresh token still works this long after it was replaced: a client that retries after a dropped reply.
const GRACE: i64 = 60;
const CLIENT_UNUSED: i64 = 24 * 3600;
const MAX_CLIENTS: usize = 200;
/// Registrations one address may make in ten minutes; a connector registers once.
const MAX_REGISTER_PER_PEER: usize = 10;
const REGISTER_WINDOW: i64 = 600;
/// A registration that no sign-in link follows within this long is the first to give way.
const NEVER_ASKED: i64 = 90;
const MAX_REDIRECTS: usize = 10;
const MAX_NAME: usize = 100;
const MAX_STATE: usize = 1024;
/// The approval form sent by someone not signed in on the page (0.3.6).
/// The words a check ends with for a connection a person approved without "Acts as" (#42): its
/// `caller` is never taken, and a check of a limited action fails with this.
pub const UNNAMED: &str = "This connection acts as no caller: a person sets \"Acts as\" for it in Settings › Connections.";

const NOT_SIGNED_IN: &str = "Only a person signed in to Lorefile in this browser can allow this. Open Lorefile in another tab, sign in with the login token, then press Allow here again (or deny it).";
const MAX_SEEN: usize = 50;
/// Approval requests waiting at once, and per client: one app's flood cannot push out another's request.
const MAX_PENDING: usize = 5000;
const MAX_PENDING_PER_CLIENT: usize = 20;
const MAX_CODES: usize = 500;
const MAX_ACCESS: usize = 10;
const MAX_RETIRED: usize = 20;
/// `last_used` is written to the file at most this often; the page reads the live value.
const USE_SAVE_EVERY: i64 = 300;

const VARY: &str = "Host, X-Forwarded-Host, X-Forwarded-Proto, Forwarded";
const READ_ONLY_REFUSAL: &str = "this connection may only read; disconnect and connect again with 'suggest changes' ticked";

pub fn read_only_refusal() -> &'static str {
    READ_ONLY_REFUSAL
}

// ---------------------------------------------------------------------------
// The clock, injectable for tests
// ---------------------------------------------------------------------------

/// Unix seconds: the system clock, or (in tests) one that moves only when told to.
#[derive(Clone, Default)]
pub struct Clock(Option<Arc<AtomicI64>>);

impl Clock {
    pub fn system() -> Clock {
        Clock(None)
    }

    #[cfg(test)]
    pub fn fake(at: i64) -> (Clock, Arc<AtomicI64>) {
        let t = Arc::new(AtomicI64::new(at));
        (Clock(Some(Arc::clone(&t))), t)
    }

    pub fn now(&self) -> i64 {
        match &self.0 {
            Some(t) => t.load(Ordering::SeqCst),
            None => chrono::Utc::now().timestamp(),
        }
    }
}

/// RFC 3339 in UTC, to the second: what `oauth.json` and the page show.
pub fn stamp(t: i64) -> String {
    chrono::DateTime::from_timestamp(t, 0).map(|d| d.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)).unwrap_or_default()
}

mod at {
    use serde::{Deserialize, Deserializer, Serializer};
    pub fn serialize<S: Serializer>(t: &i64, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&super::stamp(*t))
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<i64, D::Error> {
        let s = String::deserialize(d)?;
        chrono::DateTime::parse_from_rfc3339(&s).map(|t| t.timestamp()).map_err(serde::de::Error::custom)
    }
}

mod at_opt {
    use serde::{Deserialize, Deserializer, Serializer};
    pub fn serialize<S: Serializer>(t: &Option<i64>, s: S) -> Result<S::Ok, S::Error> {
        match t {
            Some(t) => s.serialize_str(&super::stamp(*t)),
            None => s.serialize_none(),
        }
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<i64>, D::Error> {
        let s: Option<String> = Option::deserialize(d)?;
        match s {
            Some(s) => chrono::DateTime::parse_from_rfc3339(&s).map(|t| Some(t.timestamp())).map_err(serde::de::Error::custom),
            None => Ok(None),
        }
    }
}

// ---------------------------------------------------------------------------
// Small pieces: randomness, hashes, PKCE, encoding
// ---------------------------------------------------------------------------

fn random_bytes(bytes: usize) -> Option<Vec<u8>> {
    let mut b = vec![0u8; bytes];
    getrandom::getrandom(&mut b).ok()?;
    Some(b)
}

pub(crate) fn random(bytes: usize) -> Option<String> {
    random_bytes(bytes).map(|b| base64url(&b))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{:02x}", b)).collect()
}

/// What the file keeps instead of a token: a 256-bit random token needs no slow hash.
pub(crate) fn hash(token: &str) -> String {
    format!("sha256:{}", hex(&Sha256::digest(token.as_bytes())))
}

/// HMAC-SHA256 (RFC 2104).
pub(crate) fn hmac(key: &[u8], msg: &[u8]) -> [u8; 32] {
    let mut k = [0u8; 64];
    if key.len() > 64 {
        k[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let (mut ipad, mut opad) = ([0x36u8; 64], [0x5cu8; 64]);
    for i in 0..64 {
        ipad[i] ^= k[i];
        opad[i] ^= k[i];
    }
    let inner = Sha256::new().chain_update(ipad).chain_update(msg).finalize();
    Sha256::new().chain_update(opad).chain_update(inner).finalize().into()
}

/// The login token's fingerprint, so a changed token can be noticed without storing it: an
/// HMAC keyed by a random secret kept in its own file (`oauth.key`). A leaked `oauth.json`
/// alone gives nothing to test guesses against offline.
fn fingerprint(login: &str, key: &[u8]) -> String {
    format!("hmac-sha256:{}", hex(&hmac(key, login.as_bytes())))
}

fn hex_decode(s: &str) -> Option<Vec<u8>> {
    let s = s.trim();
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok()).collect()
}

/// PKCE S256 (RFC 7636): BASE64URL(SHA256(verifier)) must equal the challenge.
pub fn pkce_ok(verifier: &str, challenge: &str) -> bool {
    let shape = (43..=128).contains(&verifier.len()) && verifier.bytes().all(|c| c.is_ascii_alphanumeric() || b"-._~".contains(&c));
    shape && !challenge.is_empty() && same_token(&base64url(&Sha256::digest(verifier.as_bytes())), challenge)
}

/// Only S256, and a challenge of the right shape: `plain` and a missing challenge are refused.
pub fn challenge_ok(challenge: Option<&str>, method: Option<&str>) -> Result<(), &'static str> {
    let c = challenge.unwrap_or("");
    if c.is_empty() {
        return Err("code_challenge is required (PKCE with S256)");
    }
    if method != Some("S256") {
        return Err("code_challenge_method must be S256");
    }
    if !(43..=128).contains(&c.len()) || !c.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
        return Err("code_challenge is not a base64url S256 challenge");
    }
    Ok(())
}

/// Percent-encode everything but the unreserved characters (RFC 3986).
fn enc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

/// Standard or URL-safe base64, padding optional: the `Authorization: Basic` header.
fn b64_decode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let (mut buf, mut bits) = (0u32, 0u32);
    for c in s.trim().bytes() {
        if c == b'=' {
            break;
        }
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return None,
        } as u32;
        buf = (buf << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
            buf &= (1 << bits) - 1;
        }
    }
    Some(out)
}

// ---------------------------------------------------------------------------
// The public address, worked out from each request (spec 2.1)
// ---------------------------------------------------------------------------

/// A plain host name with an optional port: `quiet-otter.example`, `a.example:8443`,
/// `[2001:db8::1]:443`. Anything else (a slash, a space, `@`, a path) is not one.
pub fn host_name(v: &str) -> Option<String> {
    let v = v.trim();
    if v.is_empty() || v.len() > 260 {
        return None;
    }
    let (host, port) = if let Some(rest) = v.strip_prefix('[') {
        let (ip, after) = rest.split_once(']')?;
        ip.parse::<std::net::Ipv6Addr>().ok()?;
        let port = match after {
            "" => None,
            p => Some(p.strip_prefix(':')?),
        };
        (format!("[{}]", ip), port)
    } else {
        let mut parts = v.split(':');
        let host = parts.next()?;
        let port = parts.next();
        if parts.next().is_some() {
            return None;
        }
        let ok = !host.is_empty()
            && host.len() <= 253
            && host.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'.' || c == b'_')
            && !host.starts_with(['.', '-'])
            && !host.ends_with(['.', '-'])
            && !host.contains("..");
        if !ok {
            return None;
        }
        (host.to_string(), port)
    };
    if let Some(p) = port {
        let n: u32 = if !p.is_empty() && p.len() <= 5 && p.bytes().all(|c| c.is_ascii_digit()) { p.parse().ok()? } else { return None };
        if n == 0 || n > 65535 {
            return None;
        }
        return Some(format!("{}:{}", host.to_ascii_lowercase(), n));
    }
    Some(host.to_ascii_lowercase())
}

/// `a.example:8443` → `a.example`; `[::1]:7070` → `[::1]`.
fn host_only(name: &str) -> &str {
    if name.starts_with('[') {
        return name.split_once(']').map(|(h, _)| &name[..h.len() + 1]).unwrap_or(name);
    }
    name.split(':').next().unwrap_or(name)
}

fn loopback_name(name: &str) -> bool {
    let h = host_only(name);
    is_loopback(h) || h.ends_with(".localhost")
}

/// The first element of the first `Forwarded` header (RFC 7239), and its `key=` pair.
fn forwarded(get: &dyn Fn(&'static str) -> Option<String>, key: &str) -> Option<String> {
    let v = get("Forwarded")?;
    let first = v.split(',').next()?;
    first.split(';').find_map(|pair| {
        let (k, val) = pair.trim().split_once('=')?;
        k.trim().eq_ignore_ascii_case(key).then(|| val.trim().trim_matches('"').to_string())
    })
}

fn first_value(v: &str) -> &str {
    v.split(',').next().unwrap_or("").trim()
}

/// What a request says about the address it came through.
#[derive(Debug, PartialEq)]
pub struct Asked {
    pub name: Option<String>,
    pub https: bool,
}

/// The name: `Forwarded: host=`, then `X-Forwarded-Host`, then `Host`, first valid one wins.
/// HTTPS: `Forwarded: proto=`, then `X-Forwarded-Proto`, then `CF-Visitor`, else plain HTTP.
pub fn asked(get: &dyn Fn(&'static str) -> Option<String>) -> Asked {
    let name = forwarded(get, "host")
        .and_then(|v| host_name(&v))
        .or_else(|| get("X-Forwarded-Host").and_then(|v| host_name(first_value(&v))))
        .or_else(|| get("Host").and_then(|v| host_name(&v)));
    let proto = forwarded(get, "proto")
        .filter(|v| !v.is_empty())
        .or_else(|| get("X-Forwarded-Proto").map(|v| first_value(&v).to_string()).filter(|v| !v.is_empty()))
        .or_else(|| get("CF-Visitor").and_then(|v| serde_json::from_str::<Json>(&v).ok()).and_then(|j| j["scheme"].as_str().map(|s| s.to_string())));
    Asked { name, https: proto.map(|p| p.eq_ignore_ascii_case("https")).unwrap_or(false) }
}

/// `https://name`, without the default port.
fn origin_of(name: &str, https: bool) -> String {
    let (scheme, default) = if https { ("https", ":443") } else { ("http", ":80") };
    format!("{}://{}", scheme, name.strip_suffix(default).unwrap_or(name))
}

/// `--public-url`: `https://` and a host (or `http://` on loopback, for tests), no path, no query.
pub fn pin(url: &str) -> Result<String, String> {
    let u = url.trim();
    let (https, rest) = if let Some(r) = u.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = u.strip_prefix("http://") {
        (false, r)
    } else {
        return Err(format!("--public-url {} must start with https://", u));
    };
    let rest = rest.strip_suffix('/').unwrap_or(rest);
    if rest.contains(['/', '?', '#', '@']) {
        return Err(format!("--public-url {} must be just https:// and a host name: no path, no query (Lorefile has to sit at the root of its address)", u));
    }
    let name = host_name(rest).ok_or_else(|| format!("--public-url {}: `{}` is not a host name", u, rest))?;
    if !https && !loopback_name(&name) {
        return Err(format!("--public-url {} must be https://: ChatGPT and Claude only connect over HTTPS (http:// is allowed on 127.0.0.1, for tests)", u));
    }
    Ok(origin_of(&name, https))
}

// ---------------------------------------------------------------------------
// Return addresses (redirect URIs) and resources
// ---------------------------------------------------------------------------

const CHATGPT_STABLE: &str = "https://chatgpt.com/connector_platform_oauth_redirect";
const CHATGPT_LEGACY: &str = "https://chatgpt.com/connector/oauth/";
const CLAUDE: [&str; 2] = ["https://claude.ai/api/mcp/auth_callback", "https://claude.com/api/mcp/auth_callback"];

/// `http://localhost:<any port>/…`, `http://127.0.0.1:…`, `http://[::1]:…` (RFC 8252).
fn loopback_redirect(uri: &str) -> bool {
    let Some(rest) = uri.strip_prefix("http://") else { return false };
    let (authority, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, ""),
    };
    let host_ok = match host_name(authority) {
        Some(n) => n == authority.to_ascii_lowercase() && matches!(host_only(&n), "localhost" | "127.0.0.1" | "[::1]"),
        None => false,
    };
    host_ok && !path.contains('#') && path.bytes().all(|c| c.is_ascii_graphic() && c != b'\\')
}

/// Whether a client may register and use this return address: the documented
/// ChatGPT and Claude forms, loopback on any port, and `--oauth-redirect` ones, matched exactly.
pub fn redirect_allowed(uri: &str, extra: &[String]) -> bool {
    if uri.is_empty() || uri.len() > 2000 || uri.contains('#') || uri.bytes().any(|c| !c.is_ascii_graphic()) {
        return false;
    }
    if uri == CHATGPT_STABLE || CLAUDE.contains(&uri) || extra.iter().any(|e| e == uri) {
        return true;
    }
    if let Some(id) = uri.strip_prefix(CHATGPT_LEGACY) {
        return !id.is_empty() && id.len() <= 200 && id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_');
    }
    loopback_redirect(uri)
}

/// `--oauth-redirect`: an exact HTTPS address (or loopback HTTP), no fragment.
pub fn extra_redirect(uri: &str) -> Result<String, String> {
    let u = uri.trim();
    let shape = (u.starts_with("https://") && u.len() > "https://".len()) || loopback_redirect(u);
    if !shape || u.contains('#') || u.bytes().any(|c| !c.is_ascii_graphic()) {
        return Err(format!("--oauth-redirect {}: use an exact https:// address (or http:// on loopback), with no #fragment", u));
    }
    let host = u.trim_start_matches("https://").trim_start_matches("http://").split(['/', '?']).next().unwrap_or("");
    if host.contains('@') || host_name(host).is_none() {
        return Err(format!("--oauth-redirect {}: `{}` is not a host name", u, host));
    }
    Ok(u.to_string())
}

/// Which MCP address a token opens: `/mcp` (every space) or `/s/<id>/mcp` (one).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Resource {
    All,
    Space(String),
}

impl Resource {
    /// The canonical form, the one stored with a grant.
    pub fn url(&self, origin: &str) -> String {
        match self {
            Resource::All => format!("{}/mcp", origin),
            Resource::Space(id) => format!("{}/s/{}/mcp", origin, enc(id)),
        }
    }
}

/// A space id from a path segment: decoded, and nothing that could leave the segment.
fn space_segment(seg: &str) -> Option<String> {
    let id = crate::serve::percent_decode(seg);
    let ok = !id.is_empty() && id.chars().count() <= 200 && id != "." && id != ".." && !id.chars().any(|c| c == '/' || c == '\\' || c.is_control() || c.is_whitespace());
    ok.then_some(id)
}

/// A `resource` for the address this request came through: `<public>/mcp`, `<public>/s/<id>/mcp`
/// (a trailing slash ignored), or the bare origin, which means `/mcp`. Anything else is not ours.
pub fn parse_resource(origin: &str, s: &str) -> Option<Resource> {
    let s = s.trim();
    let head = s.get(..origin.len())?;
    if !head.eq_ignore_ascii_case(origin) {
        return None;
    }
    let rest = &s[origin.len()..];
    if rest.contains(['?', '#']) || !(rest.is_empty() || rest.starts_with('/')) {
        return None;
    }
    let rest = rest.strip_suffix('/').unwrap_or(rest);
    if rest.is_empty() || rest == "/mcp" {
        return Some(Resource::All);
    }
    let seg = rest.strip_prefix("/s/")?.strip_suffix("/mcp")?;
    if seg.contains('/') {
        return None;
    }
    space_segment(seg).map(Resource::Space)
}

/// The issuer a stored resource belongs to: everything before the path.
fn issuer_of(resource: &str) -> &str {
    let after = resource.find("://").map(|i| i + 3).unwrap_or(0);
    match resource[after..].find('/') {
        Some(i) => &resource[..after + i],
        None => resource,
    }
}

fn scope_list(scopes: &[String]) -> String {
    scopes.join(" ")
}

/// Ours, in a fixed order: read always, propose when asked for. Unknown scopes are ignored,
/// and a request that names none of ours asks for both (the page lets the person untick one).
fn requested_scopes(scope: Option<&str>) -> Vec<String> {
    let words: Vec<&str> = scope.unwrap_or("").split_whitespace().collect();
    let ours = words.iter().any(|w| *w == READ || *w == PROPOSE);
    let propose = !ours || words.contains(&PROPOSE);
    let mut out = vec![READ.to_string()];
    if propose {
        out.push(PROPOSE.to_string());
    }
    out
}

// ---------------------------------------------------------------------------
// The store: `<dir>/.lorefile/oauth.json`, hashes only
// ---------------------------------------------------------------------------

#[derive(Serialize, Deserialize, Default)]
struct Store {
    version: u32,
    /// Salted fingerprint of the login token these grants were approved under.
    #[serde(default)]
    login: String,
    #[serde(default)]
    clients: Vec<Client>,
    #[serde(default)]
    connections: Vec<Connection>,
}

#[derive(Serialize, Deserialize, Clone)]
struct Client {
    id: String,
    name: String,
    redirect_uris: Vec<String>,
    /// none, client_secret_post or client_secret_basic
    auth: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    secret: Option<String>,
    #[serde(with = "at")]
    registered: i64,
    /// Set once a sign-in link named this client: a registration nobody follows up gives way first.
    #[serde(default, skip_serializing)]
    asked: bool,
}

#[derive(Serialize, Deserialize, Clone)]
struct Connection {
    id: String,
    client: String,
    name: String,
    resource: String,
    scopes: Vec<String>,
    #[serde(with = "at")]
    approved: i64,
    approved_with: String,
    refresh: Refresh,
    #[serde(default)]
    access: Vec<Access>,
    #[serde(default, with = "at_opt", skip_serializing_if = "Option::is_none")]
    last_used: Option<i64>,
    /// What happens to what it suggests on a server with `--allow-edit`: `wait` for a person
    /// to accept (the default, also for connections approved before this setting existed), or
    /// `direct`: written straight away, graded proposed (unverified) until a person looks.
    /// Only the page changes it; the OAuth endpoints never do after approval.
    #[serde(default = "wait")]
    writes: String,
    /// "May read private definitions" (format 5 spec, M2): whether its calls may pass
    /// `include_private`. Off until a person switches it on in Settings › Connections, beside
    /// `writes`; never a key in the space, and the OAuth endpoints never change it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    private: bool,
    /// "Acts as" (#42): the caller name a person set for it, on the Allow page or in Settings ›
    /// Connections. A check reads this and never `name`, which is the app's own claim. `None`
    /// (also for every connection approved before 0.4.2) acts as no caller. Only a person sets it:
    /// the OAuth endpoints never change it after approval, a refresh included.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    acts_as: Option<String>,
    /// The spaces a person ticked for it on the Allow page (#78), by id; `None` (also for every
    /// connection approved before 0.4.5): every space. Its `resource` then ends with
    /// `SPACES_MARK`, so an older Lorefile, which reads no list, matches no address and refuses
    /// it rather than giving it every space.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    spaces: Option<Vec<String>>,
    /// The person who allowed it (#108); `None`: the owner. It ends when they leave the team, and its
    /// `resource` ends with `PERSON_MARK`, for the same reason a list of spaces has its mark.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    person: Option<Person>,
    /// Whose AI it is, for one the owner allowed (My branch, decision 4): the name typed in that browser
    /// when Allow was pressed, or answered later to "Whose AI is this?". Its saves go to that name's
    /// branch. `None` (every connection allowed before 0.4.20 until answered): they wait as suggestions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    whose: Option<String>,
    /// `read`: whoever allowed it lets it read with the team's other tools, as far as they may themselves (Part 4). None,
    /// as every connection starts, and for a word a later Lorefile writes: not at all.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    team_tools: Option<String>,
}

/// `oauth.json`'s version, and its version once a connection is a person's (#108).
const VERSION: u32 = 1;
const VERSION_PEOPLE: u32 = 2;

/// What a person's connection adds to its stored `resource` (#108). Lorefile 0.4.9 and earlier read
/// `oauth.json` whatever its version says, so the number alone would not stop one from taking the
/// connection for the owner's: the address it then compares matches none.
const PERSON_MARK: &str = "#person";

/// What a connection with a list of spaces adds to its stored `resource` (#78): the client's
/// address stays `/mcp` (decision 2); an older Lorefile compares the whole stored text and so
/// refuses the connection, never widening it to every space.
const SPACES_MARK: &str = "#spaces";

/// A connection's stored resource without `SPACES_MARK`: the address the client asked for. The
/// mark comes off only when the connection still carries its list: a file an older Lorefile
/// rewrote keeps the mark and drops the list, and that connection then matches no address and is
/// refused, never read as every space (0.4.5 review, security 1).
fn base_resource(c: &Connection) -> &str {
    let r = match c.person {
        Some(_) => c.resource.strip_suffix(PERSON_MARK).unwrap_or(&c.resource),
        None => &c.resource,
    };
    match c.spaces {
        Some(_) => r.strip_suffix(SPACES_MARK).unwrap_or(r),
        None => r,
    }
}

/// A connection whose list of spaces, or whose person, is gone (an older Lorefile rewrote the file):
/// it reaches nothing, and its refresh is refused, until a person connects it again.
fn lost_its_list(c: &Connection) -> bool {
    let person = c.resource.ends_with(PERSON_MARK);
    (c.person.is_none() && person) || (c.spaces.is_none() && c.resource.trim_end_matches(PERSON_MARK).ends_with(SPACES_MARK))
}

pub const WAIT: &str = "wait";
pub const DIRECT: &str = "direct";

fn wait() -> String {
    WAIT.to_string()
}

#[derive(Serialize, Deserialize, Clone)]
struct Refresh {
    hash: String,
    #[serde(with = "at")]
    expires: i64,
    /// Refresh tokens this one replaced: within the grace window they still work, after it they revoke.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    retired: Vec<Retired>,
}

#[derive(Serialize, Deserialize, Clone)]
struct Retired {
    hash: String,
    #[serde(with = "at")]
    replaced: i64,
}

#[derive(Serialize, Deserialize, Clone)]
struct Access {
    hash: String,
    #[serde(with = "at")]
    expires: i64,
}

impl Store {
    /// Drop what has run out: access tokens, connections idle for 30 days, clients with no
    /// connection after a day. Returns whether anything changed.
    fn prune(&mut self, now: i64) -> bool {
        let count = |s: &Store| (s.clients.len(), s.connections.len(), s.connections.iter().map(|c| c.access.len()).sum::<usize>());
        let before = count(self);
        for c in &mut self.connections {
            c.access.retain(|a| a.expires > now);
        }
        self.connections.retain(|c| c.refresh.expires > now);
        let used: HashSet<String> = self.connections.iter().map(|c| c.client.clone()).collect();
        self.clients.retain(|c| used.contains(&c.id) || now - c.registered < CLIENT_UNUSED);
        before != count(self)
    }
}

/// Written to a temporary file with mode 0600, then renamed into place.
fn write_store(file: &Path, store: &mut Store) -> std::io::Result<()> {
    store.version = if store.connections.iter().any(|c| c.person.is_some()) { VERSION_PEOPLE } else { VERSION };
    let text = serde_json::to_string_pretty(&*store).map_err(std::io::Error::other)? + "\n";
    write_private(file, &text)
}

pub(crate) fn write_private(file: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = file.parent() {
        crate::spaces::no_link(dir)?;
    }
    crate::edit::write_beside(file, text.as_bytes(), crate::edit::Perms::OwnerOnly)
}

// ---------------------------------------------------------------------------
// The server
// ---------------------------------------------------------------------------

pub struct Config {
    pub login: String,
    /// `--public-url`, as an origin: sign-ins answer only there.
    pub pinned: Option<String>,
    /// `--oauth-redirect`: return addresses allowed on top of the list.
    pub extra_redirects: Vec<String>,
    /// `--allow-edit`: what the approval page says happens to a suggestion.
    pub edit_allowed: bool,
    /// How the `Seen` line shows the sign-in link: `None` puts the token in it (a token from
    /// the file), `Some(words)` names where the token is (from `--token` or `LOREFILE_TOKEN`).
    pub link_note: Option<String>,
    /// Other servers have the same connections, from one bucket (#110): the file is written only for a change
    /// to one of them, never for when it was last used, so no check of a token is a save.
    pub shared: bool,
    /// The people (#108): a connection ends with the person who allowed it.
    pub team: Arc<crate::team::Live>,
}

/// One connection's rights, from a valid access token.
#[derive(Clone, Debug)]
pub struct Grant {
    /// The connection's own id (one approval), the same across refreshes: what an MCP session over
    /// HTTP is bound to (#61), never the access token, which changes when it is refreshed.
    pub id: String,
    pub name: String,
    pub scopes: Vec<String>,
    pub approved: i64,
    /// The person who approved it chose "go in straight away, marked unverified".
    pub direct: bool,
    /// A person switched on "May read private definitions" for it (format 5 spec, M2).
    pub private: bool,
    /// "Acts as" (#42): the caller every check names. `None`: it acts as no caller. `name` is the
    /// app's own claim and is never a caller.
    pub acts_as: Option<String>,
    /// The spaces a person ticked for it (#78), by id; `None`: every space.
    pub spaces: Option<Vec<String>>,
    /// The person who allowed it (#108); `None`: the owner.
    pub person: Option<Person>,
    /// Whose AI an owner's connection is (My branch, decision 4): its saves go to that name's branch.
    pub whose: Option<String>,
    /// It may read with the team's other tools, as far as its person may (or the owner).
    #[cfg_attr(not(feature = "team-tools"), allow(dead_code))]
    pub team_tools: bool,
}

impl Grant {
    pub fn can_propose(&self) -> bool {
        self.scopes.iter().any(|s| s == PROPOSE)
    }

    /// `agent via MCP (connection "ChatGPT", approved 27 Nov)`: the author in proposals,
    /// the activity log, commits and trust.yaml. One a person allowed ends `, for Sam)`.
    pub fn label(&self) -> String {
        let day = chrono::DateTime::from_timestamp(self.approved, 0).map(|d| d.format("%-d %b").to_string()).unwrap_or_default();
        format!("agent via MCP (connection \"{}\", approved {}{})", self.name, day, crate::mcp::for_words(self.person.as_ref().map(|p| p.name.as_str())))
    }
}

struct Pending {
    /// Order of arrival: many requests share a second, so this decides which is oldest.
    seq: u64,
    client: String,
    redirect: String,
    /// Whether authorize named the return address (else the client's only one was used).
    redirect_given: bool,
    challenge: String,
    resource: String,
    space: Option<String>,
    scopes: Vec<String>,
    state: Option<String>,
    origin: String,
    created: i64,
}

struct Code {
    client: String,
    redirect: String,
    redirect_given: bool,
    challenge: String,
    resource: String,
    scopes: Vec<String>,
    origin: String,
    created: i64,
    approved_with: String,
    /// The connection the first use created: a second use revokes it.
    used_by: Option<String>,
    /// `wait` or `direct`, as chosen on the approval page.
    writes: String,
    /// "Acts as", as typed on the approval page (#42).
    acts_as: Option<String>,
    /// The spaces ticked on the approval page (#78); `None`: every space.
    spaces: Option<Vec<String>>,
    /// The person who pressed Allow (#108); `None`: the owner.
    person: Option<Person>,
    /// The name typed in the browser that pressed Allow, for the owner's connection (My branch).
    whose: Option<String>,
}

#[derive(Default)]
struct State {
    store: Store,
    /// Clients that registered and have no connection yet: memory only, written to
    /// `oauth.json` with their first connection, so a registration costs no disk write.
    fresh: Vec<Client>,
    /// When each address last registered, for the per-address limit.
    registrations: Vec<(i64, String)>,
    pending: HashMap<String, Pending>,
    seq: u64,
    codes: HashMap<String, Code>,
}

impl State {
    fn client(&self, id: &str) -> Option<Client> {
        self.store.clients.iter().chain(self.fresh.iter()).find(|c| c.id == id).cloned()
    }
}

/// What has been printed once: kept apart from the store, so printing never waits on it.
#[derive(Default)]
struct Log {
    seen: Vec<String>,
    hinted: HashSet<&'static str>,
}

pub struct Server {
    file: PathBuf,
    cfg: Config,
    clock: Clock,
    state: Mutex<State>,
    log: Mutex<Log>,
    /// Connections dropped at start because the login token changed.
    pub dropped: usize,
    /// Why `oauth.json` could not be read, if it could not.
    pub load_error: Option<String>,
    /// What the server's first lines say of the two files (`signin`).
    #[cfg_attr(not(feature = "cli"), allow(dead_code))] // the program's lines
    pub told: Vec<crate::signin::Told>,
}

/// One OAuth request, as `serve` hands it over.
pub struct Req<'a> {
    pub method: &'a str,
    pub path: &'a str,
    pub query: &'a HashMap<String, String>,
    pub header: &'a dyn Fn(&'static str) -> Option<String>,
    pub body: &'a str,
    /// The public address this request came through.
    pub origin: &'a str,
    /// `Some("signed-in browser")` when a person signed in on the page sent it from this server's
    /// own page (the page's cookie and a matching Origin); `None` otherwise (0.3.6: never a token).
    pub approver: Option<&'static str>,
    /// Where the request came from, for the registration limit: the address a tunnel or proxy
    /// reports when there is one, else the peer's. Empty when unknown.
    pub peer: &'a str,
    /// The person's own spaces, by id, for a browser signed in on the page only (empty otherwise):
    /// the Allow page offers a box for each when a client asks for `/mcp` on a server of two or
    /// more (#78). A visitor who has not signed in is told no space's name (0.4.5 review, B1).
    pub spaces: &'a [String],
    /// The request carries the page's sign-in (its cookie, no bearer): the Allow page may name the
    /// spaces. Approving still needs `approver`.
    pub signed_in: bool,
    /// Who is signed in, when it is one of the people (#108); `None`: the owner, or nobody.
    pub person: Option<&'a Person>,
    /// The person signed in opens some spaces only (access per space): `spaces` are theirs, and a client that
    /// asks for one of the others is refused as one that isn't there.
    pub limited: bool,
}

/// What `serve` sends back.
pub struct Reply {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl Reply {
    fn new(status: u16, mime: &str, body: String) -> Reply {
        let headers = vec![("Content-Type".into(), mime.into()), ("Cache-Control".into(), "no-store".into()), ("Vary".into(), VARY.into())];
        Reply { status, headers, body }
    }

    fn json(status: u16, body: &Json) -> Reply {
        Reply::new(status, "application/json; charset=utf-8", serde_json::to_string(body).unwrap_or_default())
    }

    fn error(status: u16, code: &str, description: &str) -> Reply {
        Reply::json(status, &json!({ "error": code, "error_description": description }))
    }

    fn html(status: u16, body: String) -> Reply {
        Reply::new(status, "text/html; charset=utf-8", body).with("X-Frame-Options", "DENY").with("Content-Security-Policy", "frame-ancestors 'none'").with("Referrer-Policy", "same-origin")
    }

    fn redirect(to: String) -> Reply {
        Reply::new(302, "text/plain; charset=utf-8", String::new()).with("Location", &to)
    }

    fn with(mut self, k: &str, v: &str) -> Reply {
        self.headers.push((k.to_string(), v.to_string()));
        self
    }
}

/// The OAuth addresses Lorefile adds; `serve` routes them before the login gate.
pub fn is_route(path: &str) -> bool {
    path == "/.well-known/oauth-authorization-server" || path == "/.well-known/oauth-protected-resource" || path.starts_with("/.well-known/oauth-protected-resource/") || matches!(path, "/oauth/register" | "/oauth/authorize" | "/oauth/token" | "/oauth/revoke")
}

/// `{{name}}` → its value, in one pass: a value is never searched again, so a client's
/// name cannot pull in another field.
fn fill(template: &str, vars: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(template.len() + 4096);
    let mut rest = template;
    while let Some(i) = rest.find("{{") {
        out.push_str(&rest[..i]);
        let after = &rest[i + 2..];
        match after.find("}}") {
            Some(j) => {
                let key = &after[..j];
                match vars.iter().find(|(k, _)| *k == key) {
                    Some((_, v)) => out.push_str(v),
                    None => {
                        out.push_str("{{");
                        out.push_str(key);
                        out.push_str("}}");
                    }
                }
                rest = &after[j + 2..];
            }
            None => {
                out.push_str(&rest[i..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

/// What the Allow page's boxes mean (#78, 0.4.5 review N1): every box ticked is every space, later
/// ones too; one unticked is a fixed list. Said under the boxes.
const SPACES_MEAN: &str = "<p>With every box ticked it reaches every space, ones made later too. With one unticked it reaches the ticked ones only, and a space made later doesn't join them. To change its spaces, disconnect it and connect again.</p>";

/// What the Allow page says when every space box was unticked (#78).
const NO_SPACE_TICKED: &str = "Tick at least one space for it to reach, or press Deny.";

/// The values of a form's numbered fields `<prefix>0`, `<prefix>1`, … in their order (#78).
fn numbered(form: &HashMap<String, String>, prefix: &str) -> Vec<String> {
    let mut found: Vec<(usize, String)> = form.iter().filter_map(|(k, v)| k.strip_prefix(prefix).and_then(|n| n.parse::<usize>().ok()).map(|n| (n, v.clone()))).collect();
    found.sort();
    found.into_iter().map(|(_, v)| v).collect()
}

/// The return address with `params` added to its query.
fn back_to(redirect: &str, params: &[(&str, &str)]) -> String {
    let mut out = redirect.to_string();
    let mut sep = if redirect.contains('?') { '&' } else { '?' };
    for (k, v) in params {
        out.push(sep);
        out.push_str(&format!("{}={}", k, enc(v)));
        sep = '&';
    }
    out
}

fn redirect_host(uri: &str) -> String {
    uri.split_once("://").map(|(_, r)| r).unwrap_or(uri).split(['/', '?']).next().unwrap_or("").to_string()
}

/// A client's name, as it gave it: printable, short, no quotes or angle brackets.
fn clean_name(name: &str) -> String {
    let n: String = name.chars().filter(|c| !c.is_control() && !matches!(c, '"' | '<' | '>' | '\\' | '`')).take(MAX_NAME).collect();
    let n = n.trim().to_string();
    if n.is_empty() { "Unnamed client".to_string() } else { n }
}

/// The key the login token's fingerprint is made with, made now if there is none: every server of a bucket
/// (#110) needs the one key, or each would take the others' connections for ones under another login.
#[cfg_attr(not(feature = "bucket"), allow(dead_code))]
pub(crate) fn make_key(root: &Path) -> std::io::Result<()> {
    let at = crate::signin::place(root, "oauth.key", true);
    if at.read().ok().and_then(|t| hex_decode(&t)).is_some_and(|k| k.len() == 32) {
        return Ok(());
    }
    let key = random_bytes(32).ok_or_else(|| std::io::Error::other("no random bytes"))?;
    write_private(&at.to_write()?, &format!("{}\n", hex(&key)))
}

impl Server {
    /// Load `<root>/.lorefile/oauth.json` (or start empty), drop grants made under another
    /// login token, prune, and save.
    pub fn open(root: &Path, cfg: Config, clock: Clock) -> Server {
        // where the two files are (`signin`), and what the start says of them
        let (at, key_at) = (crate::signin::place(root, "oauth.json", true), crate::signin::place(root, "oauth.key", true));
        let told: Vec<crate::signin::Told> = [&at, &key_at].iter().filter_map(|p| p.told.clone()).collect();
        let mut said: Vec<String> = Vec::new();
        let file = at.path.clone();
        if let Err(e) = at.to_write() {
            said.push(format!("{} can't be written ({}): a connection lasts until the server stops.", file.display(), e));
        }
        // the fingerprint's key lives in its own file: without it, a stored fingerprint cannot be trusted
        let kept = key_at.read().ok().and_then(|t| hex_decode(&t)).filter(|k| k.len() == 32);
        let had_key = kept.is_some();
        let key = kept.unwrap_or_else(|| random_bytes(32).unwrap_or_default());
        if !had_key {
            let _ = key_at.to_write().and_then(|p| write_private(&p, &format!("{}\n", hex(&key))));
        }
        let mut store = match at.read() {
            Ok(text) => match serde_json::from_str::<Store>(&text).map_err(|e| e.to_string()).and_then(|s| if s.version <= VERSION_PEOPLE { Ok(s) } else { Err(format!("it is version {}, and this Lorefile reads versions {} and {}", s.version, VERSION, VERSION_PEOPLE)) }) {
                Ok(s) => s,
                Err(e) => {
                    said.push(format!("{} could not be read ({}); starting with no connections", file.display(), e));
                    Store::default()
                }
            },
            Err(_) => Store::default(),
        };
        let mut dropped = 0;
        let mut changed = false;
        // a person removed while the server was down (`lorefile team remove`)
        let all = store.connections.len();
        store.connections.retain(|c| c.person.as_ref().is_none_or(|p| cfg.team.has(&p.id)));
        changed |= store.connections.len() != all;
        let want = fingerprint(&cfg.login, &key);
        if !had_key || !same_token(&store.login, &want) {
            if !store.login.is_empty() {
                dropped = store.connections.len();
                store.connections.clear();
            }
            store.login = want;
            changed = true;
        }
        changed |= store.prune(clock.now());
        let load_error = (!said.is_empty()).then(|| said.join("\n        "));
        let srv = Server { file, cfg, clock, state: Mutex::new(State { store, ..Default::default() }), log: Mutex::new(Log::default()), dropped, load_error, told };
        if changed {
            let mut st = srv.lock();
            let _ = srv.save(&mut st);
        }
        srv
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The file was written under the server: another server's connections, from the bucket both keep the
    /// space in (#110). What is only in memory (a sign-in under way) stays.
    pub fn reload(&self) {
        let mut st = self.lock();
        if let Some(store) = std::fs::read_to_string(&self.file).ok().and_then(|t| serde_json::from_str(&t).ok()) {
            st.store = store;
        }
    }

    /// Whoever allowed it is still on the team; the owner always is.
    fn held(&self, c: &Connection) -> bool {
        c.person.as_ref().is_none_or(|p| self.cfg.team.has(&p.id))
    }

    fn save(&self, st: &mut State) -> Result<(), String> {
        write_store(&self.file, &mut st.store).map_err(|e| format!("could not save {}: {}", self.file.display(), e))
    }

    pub fn pinned(&self) -> Option<&str> {
        self.cfg.pinned.as_deref()
    }

    pub fn connection_count(&self) -> usize {
        self.lock().store.connections.len()
    }

    // --- the address -------------------------------------------------------

    /// The public address OAuth answers on for this request, or `None` (plain HTTP,
    /// a hidden name, or not the pinned address). Prints the one-time hints, and the
    /// `Seen` line for the pinned address. An address read from a request is printed
    /// only once someone holding the login token approved a connection on it.
    pub fn public_origin(&self, get: &dyn Fn(&'static str) -> Option<String>) -> Option<String> {
        let a = asked(get);
        let name = a.name?;
        if let Some(pin) = &self.cfg.pinned {
            let o = origin_of(&name, a.https);
            if o == *pin {
                self.seen_pinned(&o);
                return Some(o);
            }
            return None;
        }
        if !a.https {
            if !loopback_name(&name) {
                self.hint_once("http", "OAuth   a request reached this server over plain HTTP under a public name: ChatGPT and Claude need HTTPS, so OAuth answers only on an HTTPS address (a tunnel, or a proxy that sets X-Forwarded-Proto: https)".to_string());
            }
            return None;
        }
        if loopback_name(&name) {
            self.hint_once("proxy", "OAuth   a proxy is hiding the public address (a request marked HTTPS arrived for a loopback name); have it pass Host and X-Forwarded-Proto (nginx: proxy_set_header Host $host; proxy_set_header X-Forwarded-Proto $scheme;), or start with --public-url".to_string());
            return None;
        }
        Some(origin_of(&name, true))
    }

    fn log(&self) -> std::sync::MutexGuard<'_, Log> {
        self.log.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn hint_once(&self, key: &'static str, text: String) {
        if self.log().hinted.insert(key) {
            crate::notice(&text);
        }
    }

    /// Whether this address gets its `Seen` line now (once each, at most `MAX_SEEN`).
    fn first_sight(&self, origin: &str) -> bool {
        let mut log = self.log();
        if log.seen.iter().any(|s| s == origin) {
            return false;
        }
        if log.seen.len() >= MAX_SEEN {
            if log.hinted.insert("seen-cap") {
                crate::notice(&format!("Seen    more than {} addresses; not printing more", MAX_SEEN));
            }
            return false;
        }
        log.seen.push(origin.to_string());
        true
    }

    /// The first request on the pinned address: the operator named it (`--public-url`), so the
    /// sign-in link follows the start-up lines' rule (the token only when it came from the file).
    fn seen_pinned(&self, origin: &str) {
        if !self.first_sight(origin) {
            return;
        }
        let link = match &self.cfg.link_note {
            None => format!("{}/?token={}", origin, url_token(&self.cfg.login)),
            Some(words) => format!("{}/   {}", origin, words),
        };
        crate::notice(&format!("Seen    {}   connectors: {}/mcp (choose OAuth, leave the client ID empty)", origin, origin));
        crate::notice(&format!("        sign in there: {}", link));
    }

    /// The first approval on an address read from requests. It took the login token, so the
    /// address is real; the line never carries the token.
    fn approved_on(&self, origin: &str) {
        if self.cfg.pinned.is_none() && self.first_sight(origin) {
            crate::notice(&format!("Seen    {}   a connection was approved on this address; its connector URL is {}/mcp", origin, origin));
        }
    }

    /// The `WWW-Authenticate` value for a 401 from `/mcp` on an OAuth address.
    pub fn challenge(&self, origin: &str, mcp_path: &str, had_token: bool) -> String {
        format!(
            "Bearer resource_metadata=\"{}/.well-known/oauth-protected-resource{}\", scope=\"{} {}\"{}",
            origin,
            mcp_path,
            READ,
            PROPOSE,
            if had_token { ", error=\"invalid_token\"" } else { "" }
        )
    }

    // --- checking a token on /mcp -----------------------------------------

    /// The grant behind an access token, if it is ours, alive, and was issued for exactly
    /// this MCP address on this public address.
    pub fn check(&self, bearer: &str, origin: &str, resource: &Resource) -> Option<Grant> {
        if !bearer.starts_with("lfa_") {
            return None;
        }
        let now = self.clock.now();
        let (h, want) = (hash(bearer), resource.url(origin));
        let mut st = self.lock();
        let c = st.store.connections.iter_mut().find(|c| c.access.iter().any(|a| a.hash == h && a.expires > now) && self.held(c))?;
        // a connection with a list of spaces (#78) was approved for `/mcp` and opens `/s/<id>/mcp`
        // too: `serve` answers a space outside its list with the guest's 404
        let base = base_resource(c);
        let fits = base == want || (c.spaces.is_some() && matches!(resource, Resource::Space(_)) && base == Resource::All.url(origin));
        if !fits || c.refresh.expires <= now {
            return None;
        }
        let stale = c.last_used.map(|t| now - t >= USE_SAVE_EVERY).unwrap_or(true);
        c.last_used = Some(now);
        let grant = Grant { id: c.id.clone(), name: c.name.clone(), scopes: c.scopes.clone(), approved: c.approved, direct: c.writes == DIRECT, private: c.private, acts_as: c.acts_as.clone(), spaces: c.spaces.clone(), person: c.person.clone(), whose: c.whose.clone(), team_tools: c.team_tools.as_deref() == Some(crate::tokens::TOOLS_READ) };
        if stale && !self.cfg.shared {
            let _ = self.save(&mut st);
        }
        Some(grant)
    }

    /// Whether the connection `id` (`Grant::id`) is still there and may still refresh: an MCP
    /// session opened with it ends once a person disconnects it (#61).
    pub fn alive(&self, id: &str) -> bool {
        let now = self.clock.now();
        self.lock().store.connections.iter().any(|c| c.id == id && c.refresh.expires > now && self.held(c))
    }

    // --- Settings › Connections -------------------------------------------

    /// `of`: one person's own.
    pub fn connections_json(&self, of: Option<&str>) -> Json {
        let st = self.lock();
        let list: Vec<Json> = st
            .store
            .connections
            .iter()
            .filter(|c| self.held(c) && of.is_none_or(|id| c.person.as_ref().is_some_and(|p| p.id == id)))
            .map(|c| {
                let resource = base_resource(c).strip_suffix(SPACES_MARK).unwrap_or(base_resource(c));
                let issuer = issuer_of(resource);
                let space = parse_resource(issuer, resource).and_then(|r| match r {
                    Resource::Space(id) => Some(id),
                    Resource::All => None,
                });
                let mut j = json!({
                    "id": c.id, "name": c.name, "address": issuer, "resource": resource, "space": space,
                    // a connection whose list an older Lorefile dropped reaches no space (it is refused)
                    "spaces": if lost_its_list(c) { Some(Vec::new()) } else { c.spaces.clone() },
                    "scopes": c.scopes, "approved": stamp(c.approved), "approved_with": c.approved_with,
                    "last_used": c.last_used.map(stamp), "writes": c.writes, "private": c.private,
                    "acts_as": c.acts_as,
                    "whose": c.whose,
                });
                if let Some(p) = &c.person {
                    j["person"] = json!(p.name);
                }
                if let Some(t) = &c.team_tools {
                    j["team_tools"] = json!(t);
                }
                j
            })
            .collect();
        json!({ "on": true, "pinned": self.cfg.pinned, "edit_allowed": self.cfg.edit_allowed, "connections": list })
    }

    /// Settings › Connections: what happens to one connection's suggestions, `wait` or `direct`.
    pub fn set_writes(&self, id: &str, writes: &str) -> Result<(), String> {
        if writes != WAIT && writes != DIRECT {
            return Err(format!("writes is wait or direct, not `{}`", writes));
        }
        let mut st = self.lock();
        let c = st.store.connections.iter_mut().find(|c| c.id == id).ok_or_else(|| format!("no connection {}", id))?;
        if writes == DIRECT && !c.scopes.iter().any(|s| s == PROPOSE) {
            return Err("this connection may only read, so it suggests nothing".into());
        }
        if let Some(p) = c.person.as_ref().filter(|_| writes == DIRECT) {
            return Err(format!("this is {}'s AI app: what it suggests waits for a person to accept", p.name));
        }
        c.writes = writes.to_string();
        self.save(&mut st)
    }

    /// How many connections' own lists of spaces name the space `id` (access per space, Part 10: a new space
    /// that takes an id still on somebody's list asks first).
    pub fn listing(&self, id: &str) -> usize {
        self.lock().store.connections.iter().filter(|c| c.spaces.as_ref().is_some_and(|l| l.iter().any(|s| s == id))).count()
    }

    /// Take the space `id` out of every connection's own list: one whose list named it alone then reaches no
    /// space, until somebody connects it again. How many lists it was in.
    pub fn drop_space(&self, id: &str) -> Result<usize, String> {
        let mut st = self.lock();
        let mut n = 0;
        for c in st.store.connections.iter_mut() {
            if let Some(l) = c.spaces.as_mut() {
                let before = l.len();
                l.retain(|s| s != id);
                if l.len() != before {
                    n += 1;
                }
            }
        }
        if n > 0 {
            self.save(&mut st)?;
        }
        Ok(n)
    }

    /// Settings › Connections: "May read private definitions", on or off (format 5 spec, M2).
    pub fn set_private(&self, id: &str, on: bool) -> Result<(), String> {
        let mut st = self.lock();
        let c = st.store.connections.iter_mut().find(|c| c.id == id).ok_or_else(|| format!("no connection {}", id))?;
        if let Some(p) = c.person.as_ref().filter(|_| on) {
            return Err(format!("this is {}'s AI app, and a person's AI app never reads private definitions", p.name));
        }
        c.private = on;
        self.save(&mut st)
    }

    /// Settings › Connections: "Acts as", the caller name its checks carry (#42). Empty is none.
    pub fn set_acts_as(&self, id: &str, text: &str) -> Result<(), String> {
        let name = crate::approvals::acts_as(text)?;
        let mut st = self.lock();
        let c = st.store.connections.iter_mut().find(|c| c.id == id).ok_or_else(|| format!("no connection {}", id))?;
        c.acts_as = name;
        self.save(&mut st)
    }

    /// Settings › Connections: whether it may read with the team's other tools. Whoever allowed it says yes (`of`, None for
    /// the owner); the owner may switch anybody's off.
    #[cfg(feature = "team-tools")]
    pub fn set_team_tools(&self, id: &str, of: Option<&str>, on: bool) -> Result<(), String> {
        let mut st = self.lock();
        let c = st.store.connections.iter_mut().find(|c| c.id == id && of.is_none_or(|of| c.person.as_ref().is_some_and(|p| p.id == of))).ok_or_else(|| format!("no connection {}", id))?;
        if let (None, true, Some(p)) = (of, on, &c.person) {
            return Err(crate::tokens::only_theirs(&p.name));
        }
        c.team_tools = on.then(|| crate::tokens::TOOLS_READ.to_string());
        self.save(&mut st)
    }

    /// Settings › Connections: "Whose AI is this?" for one the owner allowed (My branch, decision 4). Empty is
    /// nobody's: its saves wait as suggestions again. A person's own connection is theirs already.
    pub fn set_whose(&self, id: &str, text: &str) -> Result<(), String> {
        let name = crate::approvals::acts_as(text)?;
        let mut st = self.lock();
        let c = st.store.connections.iter_mut().find(|c| c.id == id).ok_or_else(|| format!("no connection {}", id))?;
        if let Some(p) = &c.person {
            return Err(format!("this is {}'s AI app: its saves go to {}'s branch", p.name, p.name));
        }
        c.whose = name;
        self.save(&mut st)
    }

    /// Whether the connection `id` is the person `of`'s own: what a person may change.
    pub fn is_theirs(&self, id: &str, of: &str) -> bool {
        self.lock().store.connections.iter().any(|c| c.id == id && c.person.as_ref().is_some_and(|p| p.id == of))
    }

    /// Disconnect one connection, or `all` (`of`: a person's own). Returns how many went.
    pub fn disconnect(&self, id: &str, of: Option<&str>) -> Result<usize, String> {
        let mut st = self.lock();
        let before = st.store.connections.len();
        st.store.connections.retain(|c| !((id == "all" || c.id == id) && of.is_none_or(|of| c.person.as_ref().is_some_and(|p| p.id == of))));
        // a sign-in they allowed and the app has not finished yet goes too
        if let Some(of) = of.filter(|_| id == "all") {
            st.codes.retain(|_, c| c.person.as_ref().is_none_or(|p| p.id != of));
        }
        let gone = before - st.store.connections.len();
        if gone == 0 && id != "all" {
            return Err(format!("no connection {}", id));
        }
        self.save(&mut st)?;
        Ok(gone)
    }

    // --- the OAuth routes --------------------------------------------------

    pub fn handle(&self, r: &Req) -> Reply {
        let p = r.path;
        match (r.method, p) {
            ("GET", "/.well-known/oauth-authorization-server") => self.server_metadata(r.origin),
            ("GET", _) if p == "/.well-known/oauth-protected-resource" || p == "/.well-known/oauth-protected-resource/mcp" => self.resource_metadata(r.origin, &format!("{}/mcp", r.origin)),
            ("GET", _) if p.starts_with("/.well-known/oauth-protected-resource/s/") => {
                let tail = &p["/.well-known/oauth-protected-resource/s/".len()..];
                match tail.strip_suffix("/mcp").filter(|seg| !seg.contains('/') && space_segment(seg).is_some()) {
                    // the same shape whether or not the space exists: the metadata reveals no names
                    Some(seg) => self.resource_metadata(r.origin, &format!("{}/s/{}/mcp", r.origin, seg)),
                    None => Reply::json(404, &json!({ "error": "not found" })),
                }
            }
            ("POST", "/oauth/register") => self.register(r),
            ("GET", "/oauth/authorize") => self.authorize_page(r),
            ("POST", "/oauth/authorize") => self.authorize_decision(r),
            ("POST", "/oauth/token") => self.token(r),
            ("POST", "/oauth/revoke") => self.revoke(r),
            (_, "/oauth/authorize") => Reply::json(405, &json!({ "error": "method not allowed" })).with("Allow", "GET, POST"),
            (_, "/oauth/register" | "/oauth/token" | "/oauth/revoke") => Reply::json(405, &json!({ "error": "method not allowed" })).with("Allow", "POST"),
            ("GET", _) => Reply::json(404, &json!({ "error": "not found" })),
            _ => Reply::json(405, &json!({ "error": "method not allowed" })).with("Allow", "GET"),
        }
    }

    fn resource_metadata(&self, origin: &str, resource: &str) -> Reply {
        Reply::json(200, &json!({
            "resource": resource,
            "authorization_servers": [origin],
            "scopes_supported": [READ, PROPOSE, OFFLINE],
            "bearer_methods_supported": ["header"],
            "resource_name": "Lorefile",
        }))
        .with("Access-Control-Allow-Origin", "*")
    }

    fn server_metadata(&self, origin: &str) -> Reply {
        Reply::json(200, &json!({
            "issuer": origin,
            "authorization_endpoint": format!("{}/oauth/authorize", origin),
            "token_endpoint": format!("{}/oauth/token", origin),
            "registration_endpoint": format!("{}/oauth/register", origin),
            "revocation_endpoint": format!("{}/oauth/revoke", origin),
            "response_types_supported": ["code"],
            "grant_types_supported": ["authorization_code", "refresh_token"],
            "code_challenge_methods_supported": ["S256"],
            "token_endpoint_auth_methods_supported": ["none", "client_secret_post", "client_secret_basic"],
            "revocation_endpoint_auth_methods_supported": ["none", "client_secret_post", "client_secret_basic"],
            "scopes_supported": [READ, PROPOSE, OFFLINE],
            "authorization_response_iss_parameter_supported": true,
        }))
        .with("Access-Control-Allow-Origin", "*")
    }

    /// Dynamic client registration (RFC 7591): anyone may register, with a return address on the list.
    fn register(&self, r: &Req) -> Reply {
        let ct = (r.header)("Content-Type").unwrap_or_default().to_ascii_lowercase();
        if !ct.contains("application/json") {
            return Reply::error(400, "invalid_client_metadata", "send the registration as application/json");
        }
        let Ok(body) = serde_json::from_str::<Json>(r.body) else {
            return Reply::error(400, "invalid_client_metadata", "the body is not JSON");
        };
        let uris: Vec<String> = match body.get("redirect_uris").and_then(|v| v.as_array()) {
            Some(a) if !a.is_empty() && a.len() <= MAX_REDIRECTS => a.iter().map(|u| u.as_str().unwrap_or("").to_string()).collect(),
            Some(a) if a.len() > MAX_REDIRECTS => return Reply::error(400, "invalid_redirect_uri", "at most 10 redirect_uris"),
            _ => return Reply::error(400, "invalid_redirect_uri", "redirect_uris is required"),
        };
        if let Some(bad) = uris.iter().find(|u| !redirect_allowed(u, &self.cfg.extra_redirects)) {
            return Reply::error(400, "invalid_redirect_uri", &format!("{} is not an allowed return address: Lorefile accepts ChatGPT's, Claude's and this machine's loopback addresses (start the server with --oauth-redirect to add another)", bad));
        }
        let auth = body.get("token_endpoint_auth_method").and_then(|v| v.as_str()).unwrap_or("none").to_string();
        if !matches!(auth.as_str(), "none" | "client_secret_post" | "client_secret_basic") {
            return Reply::error(400, "invalid_client_metadata", "token_endpoint_auth_method is none, client_secret_post or client_secret_basic");
        }
        if let Some(g) = body.get("grant_types").and_then(|v| v.as_array()) {
            let words: Vec<&str> = g.iter().filter_map(|x| x.as_str()).collect();
            if !words.contains(&"authorization_code") || words.iter().any(|w| !matches!(*w, "authorization_code" | "refresh_token")) {
                return Reply::error(400, "invalid_client_metadata", "grant_types are authorization_code and refresh_token");
            }
        }
        if let Some(rt) = body.get("response_types").and_then(|v| v.as_array()) {
            if rt.iter().any(|x| x.as_str() != Some("code")) {
                return Reply::error(400, "invalid_client_metadata", "response_types is code");
            }
        }
        let name = clean_name(body.get("client_name").and_then(|v| v.as_str()).unwrap_or(""));
        let now = self.clock.now();
        let (Some(id), Some(secret)) = (random(16), random(32)) else { return Reply::error(500, "server_error", "no random bytes from the operating system") };
        let id = format!("lfc_{}", id);
        let secret = (auth != "none").then(|| format!("lfs_{}", secret));
        let mut st = self.lock();
        // one address registers a few times at most: a connector registers once per connection
        st.registrations.retain(|(t, _)| now - t < REGISTER_WINDOW);
        if st.registrations.iter().filter(|(_, p)| p == r.peer).count() >= MAX_REGISTER_PER_PEER {
            return Reply::error(429, "temporarily_unavailable", "this address has registered too many apps in the last ten minutes; try again later");
        }
        st.registrations.push((now, r.peer.to_string()));
        st.fresh.retain(|c| now - c.registered < CLIENT_UNUSED);
        if st.fresh.len() >= MAX_CLIENTS {
            // a registration no sign-in link followed gives way first, then a client past the
            // 10-minute sign-in window; one still signing in is never pushed out
            let gone = st.fresh.iter().position(|c| !c.asked && now - c.registered >= NEVER_ASKED).or_else(|| st.fresh.iter().position(|c| now - c.registered >= REQUEST_LIFE));
            match gone {
                Some(i) => {
                    let gone = st.fresh.remove(i);
                    st.pending.retain(|_, p| p.client != gone.id);
                }
                None => return Reply::error(429, "temporarily_unavailable", "too many apps are signing in to this server right now; try again in a few minutes"),
            }
        }
        // memory only: written to oauth.json with the client's first connection
        st.fresh.push(Client { id: id.clone(), name: name.clone(), redirect_uris: uris.clone(), auth: auth.clone(), secret: secret.as_deref().map(hash), registered: now, asked: false });
        let mut out = json!({
            "client_id": id, "client_id_issued_at": now, "client_name": name, "redirect_uris": uris,
            "grant_types": ["authorization_code", "refresh_token"], "response_types": ["code"],
            "token_endpoint_auth_method": auth, "scope": format!("{} {}", READ, PROPOSE),
        });
        if let Some(s) = secret {
            out["client_secret"] = json!(s);
            out["client_secret_expires_at"] = json!(0);
        }
        Reply::json(201, &out)
    }

    /// `GET /oauth/authorize`: the client and its return address are checked before
    /// anything else, and a bad one never redirects. Then the rest, then the page.
    fn authorize_page(&self, r: &Req) -> Reply {
        let q = |k: &str| r.query.get(k).map(|s| s.as_str());
        let now = self.clock.now();
        let mut st = self.lock();
        let Some(client) = q("client_id").and_then(|id| st.client(id)) else {
            return error_page(400, "This sign-in link names an app this server does not know (its client_id is unknown or was removed). Nothing was sent back. Add the connector again in ChatGPT or Claude.");
        };
        if let Some(c) = st.fresh.iter_mut().find(|c| c.id == client.id) {
            c.asked = true;
        }
        let redirect_given = q("redirect_uri").is_some();
        let redirect = match q("redirect_uri") {
            Some(u) => u.to_string(),
            None if client.redirect_uris.len() == 1 => client.redirect_uris[0].clone(),
            None => return error_page(400, "This sign-in link has no return address (redirect_uri). Nothing was sent back."),
        };
        if !client.redirect_uris.contains(&redirect) || !redirect_allowed(&redirect, &self.cfg.extra_redirects) {
            return error_page(400, "This sign-in link asks to send you back to an address the app did not register, or one this server does not allow. Nothing was sent back.");
        }
        let iss = r.origin;
        let state = q("state").map(|s| s.to_string());
        let fail = |code: &str, why: &str| {
            let mut p = vec![("error", code), ("error_description", why)];
            if let Some(s) = &state {
                p.push(("state", s.as_str()));
            }
            p.push(("iss", iss));
            Reply::redirect(back_to(&redirect, &p))
        };
        if q("response_type") != Some("code") {
            return fail("unsupported_response_type", "response_type must be code");
        }
        if let Err(why) = challenge_ok(q("code_challenge"), q("code_challenge_method")) {
            return fail("invalid_request", why);
        }
        if state.as_deref().map(|s| s.len() > MAX_STATE).unwrap_or(false) {
            return fail("invalid_request", "state is too long");
        }
        let resource = match q("resource").filter(|s| !s.trim().is_empty()) {
            None => Resource::All,
            Some(s) => match parse_resource(r.origin, s) {
                Some(res) => res,
                None => return fail("invalid_request", "resource is not an MCP address of this server"),
            },
        };
        let Some(id) = random(32) else { return error_page(500, "The operating system gave no random bytes. Try again.") };
        st.pending.retain(|_, p| now - p.created < REQUEST_LIFE);
        // one client keeps at most 20 waiting, its own oldest dropped first: a flood under one
        // client_id never pushes out another client's request
        let mine: Vec<(u64, String)> = st.pending.iter().filter(|(_, p)| p.client == client.id).map(|(k, p)| (p.seq, k.clone())).collect();
        if mine.len() >= MAX_PENDING_PER_CLIENT {
            if let Some((_, oldest)) = mine.into_iter().min() {
                st.pending.remove(&oldest);
            }
        }
        if st.pending.len() >= MAX_PENDING {
            return error_page(429, "Too many sign-ins are waiting on this server right now. Wait a few minutes, then press Connect again.");
        }
        st.seq += 1;
        let seq = st.seq;
        let space = match &resource {
            Resource::Space(s) => Some(s.clone()),
            Resource::All => None,
        };
        let pending = Pending {
            seq,
            client: client.id.clone(),
            redirect,
            redirect_given,
            challenge: q("code_challenge").unwrap_or("").to_string(),
            resource: resource.url(r.origin),
            space,
            scopes: requested_scopes(q("scope")),
            state,
            origin: r.origin.to_string(),
            created: now,
        };
        let page = self.approval_page(&pending, &id, &client.name, None, "", now, (r.spaces, r.signed_in, r.person.is_some(), r.limited));
        st.pending.insert(id, pending);
        page
    }

    /// The approval page; `error` comes back with its status (401 not signed in, 400 a bad "Acts
    /// as"), and `acts_as` is what was typed, shown again escaped.
    #[allow(clippy::too_many_arguments)] // the request, what to say again, and the spaces to offer
    fn approval_page(&self, p: &Pending, id: &str, client: &str, error: Option<(u16, &str)>, acts_as: &str, now: i64, (spaces, signed_in, person, limited): (&[String], bool, bool, bool)) -> Reply {
        // a person who opens some spaces only (access per space): their own, and a space outside them isn't there
        if limited {
            if let Some(s) = p.space.as_ref().filter(|s| !spaces.contains(s)) {
                return error_page(404, &format!("no space named '{}'", s));
            }
        }
        let what = match &p.space {
            None if limited && spaces.is_empty() => "read nothing yet: you open no space here".to_string(),
            None if limited && spaces.len() == 1 => format!("read only the space <b>{}</b>, the one you open here", html_escape(&spaces[0])),
            // the client asked for /mcp on a server of two or more spaces: one box each, all
            // ticked, as `/mcp` means today (#78)
            None if spaces.len() > 1 => {
                let boxes: String = spaces.iter().enumerate().map(|(i, s)| format!("<label><input type=\"checkbox\" name=\"space_{i}\" value=\"{v}\" checked> {v}</label><input type=\"hidden\" name=\"shown_{i}\" value=\"{v}\">", i = i, v = html_escape(s))).collect();
                format!("read these spaces on this server (untick the ones it should not reach):<div class=\"choices\">{}</div>{}", boxes, SPACES_MEAN)
            }
            // no name before sign-in: the boxes need the page's sign-in, as "Acts as" suggestions do
            None if !signed_in => "read every space on this server (sign in to Lorefile in this browser and reload this page to choose which spaces it reaches)".to_string(),
            None => "read every space on this server".to_string(),
            Some(s) => format!("read only the space <b>{}</b>", html_escape(s)),
        };
        let propose = if p.scopes.iter().any(|s| s == PROPOSE) {
            if person {
                "<li><label><input type=\"checkbox\" name=\"propose\" value=\"on\" checked> suggest changes, in your name (a person accepts them)</label></li>".to_string()
            } else if self.cfg.edit_allowed {
                // the person approving decides how far they trust it; waiting is the default
                "<li class=\"choice\"><label><input type=\"checkbox\" name=\"propose\" value=\"on\" checked> suggest changes</label>\
<div class=\"choices\">\
<label><input type=\"radio\" name=\"writes\" value=\"wait\" checked> wait for me to accept them</label>\
<label><input type=\"radio\" name=\"writes\" value=\"direct\"> go in straight away, marked unverified until a person looks</label></div></li>".to_string()
            } else {
                "<li><label><input type=\"checkbox\" name=\"propose\" value=\"on\" checked> suggest changes (they wait for a person to accept)</label></li>".to_string()
            }
        } else {
            String::new()
        };
        let err = error.map(|(_, e)| format!("<div class=\"err\">{}</div>", html_escape(e))).unwrap_or_default();
        let html = fill(
            APPROVE_HTML,
            &[
                ("style", crate::serve::PAGE_STYLE),
                ("logo", LOGO),
                ("error", &err),
                ("client", &html_escape(client)),
                ("what", &what),
                ("propose", &propose),
                ("host", &html_escape(&redirect_host(&p.redirect))),
                ("age", &(now - p.created).max(0).to_string()),
                ("request", &html_escape(id)),
                ("acts_as", &html_escape(acts_as)),
            ],
        );
        Reply::html(error.map(|(status, _)| status).unwrap_or(200), html)
    }

    /// `POST /oauth/authorize`: Allow or Deny, same-origin, with the one-time request ID.
    fn authorize_decision(&self, r: &Req) -> Reply {
        if let Some(o) = (r.header)("Origin") {
            if !o.trim().eq_ignore_ascii_case(r.origin) {
                return error_page(403, "This approval came from another site, so it was refused. Open the sign-in window from ChatGPT or Claude again.");
            }
        }
        let form = query_params(&format!("?{}", r.body)).1;
        let f = |k: &str| form.get(k).map(|s| s.as_str()).unwrap_or("");
        let now = self.clock.now();
        let mut st = self.lock();
        st.pending.retain(|_, p| now - p.created < REQUEST_LIFE);
        let id = f("request").to_string();
        let ok = st.pending.get(&id).map(|p| p.origin == r.origin).unwrap_or(false);
        if id.is_empty() || !ok {
            return error_page(403, "This approval request is unknown or expired (requests last 10 minutes). Press Connect again in ChatGPT or Claude.");
        }
        let back = |p: &Pending, params: &mut Vec<(&str, String)>| {
            if let Some(s) = &p.state {
                params.push(("state", s.clone()));
            }
            params.push(("iss", r.origin.to_string()));
            let refs: Vec<(&str, &str)> = params.iter().map(|(k, v)| (*k, v.as_str())).collect();
            back_to(&p.redirect, &refs)
        };
        if f("decision") != "allow" {
            let p = st.pending.remove(&id).expect("checked above");
            return Reply::redirect(back(&p, &mut vec![("error", "access_denied".into()), ("error_description", "the person denied the request".into())]));
        }
        let client_name = st.pending.get(&id).and_then(|p| st.client(&p.client)).map(|c| c.name).unwrap_or_default();
        // only a person signed in on the page approves (0.3.6): `serve` says so from the page's cookie
        // and an Origin that matches; a token typed into the form or sent in a header never does
        // nor does it give back an "Acts as" it was sent: only the signed-in page's own form keeps it
        let Some(approved_with) = r.approver else {
            return self.approval_page(&st.pending[&id], &id, &client_name, Some((401, NOT_SIGNED_IN)), "", now, (r.spaces, r.signed_in, r.person.is_some(), r.limited));
        };
        // a space the person can't open isn't there (access per space): no grant is made for it
        if r.limited {
            if let Some(s) = st.pending[&id].space.clone().filter(|s| !r.spaces.contains(s)) {
                st.pending.remove(&id);
                return error_page(404, &format!("no space named '{}'", s));
            }
        }
        // "Acts as" (#42): only the person approving names the caller; a bad name keeps the request
        let acts_as = match crate::approvals::acts_as(f("acts_as")) {
            Ok(a) => a,
            Err(why) => return self.approval_page(&st.pending[&id], &id, &client_name, Some((400, &format!("Acts as: {}", why))), f("acts_as"), now, (r.spaces, r.signed_in, r.person.is_some(), r.limited)),
        };
        // the spaces ticked (#78): only boxes the page showed, of spaces the server holds now; every
        // box ticked is every space, as `/mcp` means today; none ticked asks again
        let shown: Vec<String> = numbered(&form, "shown_").into_iter().filter(|s| r.spaces.contains(s)).collect();
        let ticked: Vec<String> = numbered(&form, "space_").into_iter().filter(|s| shown.contains(s)).collect();
        if !shown.is_empty() && ticked.is_empty() {
            return self.approval_page(&st.pending[&id], &id, &client_name, Some((400, NO_SPACE_TICKED)), f("acts_as"), now, (r.spaces, r.signed_in, r.person.is_some(), r.limited));
        }
        let spaces = (st.pending[&id].space.is_none() && shown.iter().any(|s| !ticked.contains(s))).then_some(ticked);
        let p = st.pending.remove(&id).expect("checked above");
        let mut scopes = vec![READ.to_string()];
        if p.scopes.iter().any(|s| s == PROPOSE) && f("propose") == "on" {
            scopes.push(PROPOSE.to_string());
        }
        // straight away only when it may suggest at all, and the server takes writes
        let writes = if scopes.iter().any(|s| s == PROPOSE) && self.cfg.edit_allowed && r.person.is_none() && f("writes") == DIRECT { DIRECT } else { WAIT };
        // whose AI the owner's connection is (My branch, decision 4): the name typed in this browser; a person's is theirs already
        let whose = if r.person.is_none() { crate::approvals::acts_as(f("whose")).ok().flatten() } else { None };
        let Some(code) = random(32) else { return error_page(500, "The operating system gave no random bytes. Try again.") };
        st.codes.retain(|_, c| now - c.created < CODE_MEMORY);
        if st.codes.len() >= MAX_CODES {
            if let Some(oldest) = st.codes.iter().min_by_key(|(_, c)| c.created).map(|(k, _)| k.clone()) {
                st.codes.remove(&oldest);
            }
        }
        st.codes.insert(hash(&code), Code { client: p.client.clone(), redirect: p.redirect.clone(), redirect_given: p.redirect_given, challenge: p.challenge.clone(), resource: p.resource.clone(), scopes, origin: p.origin.clone(), created: now, approved_with: approved_with.into(), used_by: None, writes: writes.to_string(), acts_as, spaces, person: r.person.cloned(), whose });
        let reply = Reply::redirect(back(&p, &mut vec![("code", code)]));
        drop(st);
        self.approved_on(r.origin);
        reply
    }

    /// Client authentication at the token and revoke endpoints: a public client names
    /// itself; a confidential one also proves its secret (form field or Basic header).
    fn client_of(&self, st: &State, form: &HashMap<String, String>, r: &Req) -> Result<Option<Client>, Reply> {
        let basic = (r.header)("Authorization").and_then(|v| {
            let (scheme, rest) = v.trim().split_once(' ')?;
            if !scheme.eq_ignore_ascii_case("basic") {
                return None;
            }
            let raw = String::from_utf8(b64_decode(rest)?).ok()?;
            let (id, secret) = raw.split_once(':')?;
            Some((crate::serve::percent_decode(id), crate::serve::percent_decode(secret)))
        });
        let id = basic.as_ref().map(|(i, _)| i.clone()).or_else(|| form.get("client_id").cloned());
        let Some(id) = id.filter(|i| !i.is_empty()) else { return Ok(None) };
        let unknown = || Reply::error(401, "invalid_client", "unknown client; add the connector again");
        let client = st.client(&id).ok_or_else(unknown)?;
        if let Some(want) = &client.secret {
            let given = basic.as_ref().map(|(_, s)| s.clone()).or_else(|| form.get("client_secret").cloned()).unwrap_or_default();
            if given.is_empty() || !same_token(&hash(&given), want) {
                let mut rep = Reply::error(401, "invalid_client", "the client secret is missing or wrong");
                if basic.is_some() {
                    rep = rep.with("WWW-Authenticate", "Basic realm=\"lorefile\"");
                }
                return Err(rep);
            }
        }
        Ok(Some(client))
    }

    fn form_of(r: &Req) -> Result<HashMap<String, String>, Reply> {
        let ct = (r.header)("Content-Type").unwrap_or_default().to_ascii_lowercase();
        if !ct.contains("application/x-www-form-urlencoded") {
            return Err(Reply::error(415, "invalid_request", "send the request form-encoded (application/x-www-form-urlencoded)"));
        }
        Ok(query_params(&format!("?{}", r.body)).1)
    }

    fn tokens_reply(access: &str, refresh: &str, scopes: &[String]) -> Reply {
        Reply::json(200, &json!({ "access_token": access, "token_type": "Bearer", "expires_in": ACCESS_LIFE, "refresh_token": refresh, "scope": scope_list(scopes) })).with("Pragma", "no-cache")
    }

    /// `POST /oauth/token`: a code for tokens, or a refresh token for new ones.
    fn token(&self, r: &Req) -> Reply {
        let form = match Self::form_of(r) {
            Ok(f) => f,
            Err(rep) => return rep,
        };
        let f = |k: &str| form.get(k).map(|s| s.as_str()).unwrap_or("");
        let now = self.clock.now();
        let mut st = self.lock();
        let client = match self.client_of(&st, &form, r) {
            Ok(Some(c)) => c,
            Ok(None) => return Reply::error(401, "invalid_client", "client_id is required"),
            Err(rep) => return rep,
        };
        let grant = || Reply::error(400, "invalid_grant", "the code or refresh token is invalid, expired, already used, or was issued to another client or address");
        match f("grant_type") {
            "authorization_code" => {
                let h = hash(f("code"));
                let Some(code) = st.codes.get(&h) else { return grant() };
                if let Some(conn) = code.used_by.clone() {
                    // a second use revokes what the first issued, but only when it is the same client
                    // with the right verifier: anyone else replaying a code just gets invalid_grant
                    if code.client == client.id && pkce_ok(f("code_verifier"), &code.challenge) {
                        st.store.connections.retain(|c| c.id != conn);
                        let _ = self.save(&mut st);
                    }
                    return grant();
                }
                let resource_ok = match form.get("resource").map(|s| s.trim()).filter(|s| !s.is_empty()) {
                    None => true,
                    Some(s) => parse_resource(r.origin, s).map(|res| res.url(r.origin) == code.resource).unwrap_or(false),
                };
                // redirect_uri must match when authorize named it; when it was left out there, it may be left out here
                let redirect_ok = match form.get("redirect_uri") {
                    Some(u) => *u == code.redirect,
                    None => !code.redirect_given,
                };
                let fresh = now - code.created < CODE_LIFE;
                if !fresh || code.client != client.id || !redirect_ok || code.origin != r.origin || !resource_ok || !pkce_ok(f("code_verifier"), &code.challenge) {
                    return grant();
                }
                // allowed by somebody removed since
                if code.person.as_ref().is_some_and(|p| !self.cfg.team.has(&p.id)) {
                    return grant();
                }
                let (Some(cid), Some(a), Some(rt)) = (random(6), random(32), random(32)) else { return Reply::error(500, "server_error", "no random bytes") };
                let (access, refresh) = (format!("lfa_{}", a), format!("lfr_{}", rt));
                let resource = format!("{}{}{}", code.resource, if code.spaces.is_some() { SPACES_MARK } else { "" }, if code.person.is_some() { PERSON_MARK } else { "" });
                let conn = Connection {
                    id: format!("c{}", cid),
                    client: client.id.clone(),
                    name: client.name.clone(),
                    resource,
                    scopes: code.scopes.clone(),
                    approved: code.created,
                    approved_with: code.approved_with.clone(),
                    refresh: Refresh { hash: hash(&refresh), expires: now + REFRESH_IDLE, retired: vec![] },
                    access: vec![Access { hash: hash(&access), expires: now + ACCESS_LIFE }],
                    last_used: None,
                    writes: code.writes.clone(),
                    private: false,
                    acts_as: code.acts_as.clone(),
                    spaces: code.spaces.clone(),
                    person: code.person.clone(),
                    whose: code.whose.clone(),
                    team_tools: None,
                };
                if let Some(c) = st.codes.get_mut(&h) {
                    c.used_by = Some(conn.id.clone());
                }
                // the client's first connection: now it is written to oauth.json
                if let Some(i) = st.fresh.iter().position(|c| c.id == client.id) {
                    let c = st.fresh.remove(i);
                    st.store.clients.push(c);
                }
                let scopes = conn.scopes.clone();
                st.store.connections.push(conn);
                if let Err(e) = self.save(&mut st) {
                    return Reply::error(500, "server_error", &e);
                }
                Self::tokens_reply(&access, &refresh, &scopes)
            }
            "refresh_token" => {
                let h = hash(f("refresh_token"));
                let Some(i) = st.store.connections.iter().position(|c| c.refresh.hash == h || c.refresh.retired.iter().any(|x| x.hash == h)) else { return grant() };
                let c = &st.store.connections[i];
                let resource_ok = match form.get("resource").map(|s| s.trim()).filter(|s| !s.is_empty()) {
                    None => true,
                    Some(s) => parse_resource(r.origin, s).map(|res| res.url(r.origin) == base_resource(c)).unwrap_or(false),
                };
                if c.client != client.id || issuer_of(&c.resource) != r.origin || !resource_ok || lost_its_list(c) || !self.held(c) {
                    return grant();
                }
                let current = c.refresh.hash == h;
                let dead = if current { c.refresh.expires <= now } else { c.refresh.retired.iter().find(|x| x.hash == h).map(|x| now - x.replaced > GRACE).unwrap_or(true) };
                if dead {
                    // idle too long, or an old refresh token used again: the connection goes
                    st.store.connections.remove(i);
                    let _ = self.save(&mut st);
                    return grant();
                }
                let (Some(a), Some(rt)) = (random(32), random(32)) else { return Reply::error(500, "server_error", "no random bytes") };
                let (access, refresh) = (format!("lfa_{}", a), format!("lfr_{}", rt));
                let c = &mut st.store.connections[i];
                let old = std::mem::replace(&mut c.refresh.hash, hash(&refresh));
                c.refresh.retired.push(Retired { hash: old, replaced: now });
                if c.refresh.retired.len() > MAX_RETIRED {
                    let extra = c.refresh.retired.len() - MAX_RETIRED;
                    c.refresh.retired.drain(..extra);
                }
                c.refresh.expires = now + REFRESH_IDLE;
                c.access.retain(|x| x.expires > now);
                c.access.push(Access { hash: hash(&access), expires: now + ACCESS_LIFE });
                if c.access.len() > MAX_ACCESS {
                    let extra = c.access.len() - MAX_ACCESS;
                    c.access.drain(..extra);
                }
                c.last_used = Some(now);
                let scopes = c.scopes.clone();
                if let Err(e) = self.save(&mut st) {
                    return Reply::error(500, "server_error", &e);
                }
                Self::tokens_reply(&access, &refresh, &scopes)
            }
            "" => Reply::error(400, "invalid_request", "grant_type is required"),
            _ => Reply::error(400, "unsupported_grant_type", "grant_type is authorization_code or refresh_token"),
        }
    }

    /// `POST /oauth/revoke` (RFC 7009): a client gives a token back. A refresh token ends
    /// the connection, an access token just itself. Always 200, known token or not.
    fn revoke(&self, r: &Req) -> Reply {
        let form = match Self::form_of(r) {
            Ok(f) => f,
            Err(rep) => return rep,
        };
        let mut st = self.lock();
        let client = match self.client_of(&st, &form, r) {
            Ok(c) => c,
            Err(rep) => return rep,
        };
        let h = hash(form.get("token").map(|s| s.as_str()).unwrap_or(""));
        let mine = |c: &Connection| client.as_ref().map(|cl| cl.id == c.client).unwrap_or(true) && issuer_of(&c.resource) == r.origin;
        let before = serde_json::to_string(&st.store.connections).unwrap_or_default();
        st.store.connections.retain(|c| !(c.refresh.hash == h && mine(c)));
        for c in st.store.connections.iter_mut() {
            if mine(c) {
                c.access.retain(|a| a.hash != h);
            }
        }
        if serde_json::to_string(&st.store.connections).unwrap_or_default() != before {
            let _ = self.save(&mut st);
        }
        Reply::new(200, "application/json; charset=utf-8", String::new())
    }
}

fn error_page(status: u16, message: &str) -> Reply {
    let html = fill(ERROR_HTML, &[("style", crate::serve::PAGE_STYLE), ("logo", LOGO), ("message", &html_escape(message))]);
    Reply::html(status, html)
}

const LOGO: &str = crate::serve::BRAND;

const ERROR_HTML: &str = r##"<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><meta name="color-scheme" content="light">
<title>Lorefile · sign-in problem</title>
<style>{{style}}</style></head>
<body><main>
{{logo}}
<div class="err">{{message}}</div>
<p>You can close this window.</p>
</main></body></html>
"##;

/// The approval page: Lorefile's login screen with the question on top.
const APPROVE_HTML: &str = r##"<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><meta name="color-scheme" content="light">
<title>Lorefile · connect {{client}}</title>
<style>{{style}}</style></head>
<body><main>
{{logo}}
{{error}}
<div class="ask">Connect “{{client}}” to Lorefile?</div>
<form method="post" action="/oauth/authorize" class="stack">
<input type="hidden" name="request" value="{{request}}">
<input type="hidden" name="whose" value="">
<p id="whose-said" hidden></p>
<div><b>It asks to:</b>
<ul>
<li><span class="tick">✓</span><span>{{what}}</span></li>
{{propose}}
</ul></div>
<details id="acts"><summary><b>Acts as</b> <span id="acts-now">no caller name</span></summary>
<input name="acts_as" list="callers" maxlength="60" autocomplete="off" value="{{acts_as}}" placeholder="no caller name">
<datalist id="callers"></datalist>
<p>The name its checks carry, for actions limited by <code>may_be_called_by</code>. You choose it; the app can't. Empty: it can't ask for those actions.</p>
</details>
<p>After you allow it, you go back to <b>{{host}}</b>.</p>
<div class="warn"><span id="age" data-age="{{age}}">Asked just now.</span> Only allow it if you pressed Connect yourself just now.</div>
<div id="signin" class="warn">Only a person signed in to Lorefile in this browser can allow it. <a href="/" target="_blank" rel="noopener">Open Lorefile</a> in another tab and sign in with the login token, then come back here and press Allow.</div>
<div id="signedin" class="ok" hidden>This browser is signed in to Lorefile.</div>
<div class="actions"><button type="submit" name="decision" value="allow">Allow</button><button type="submit" name="decision" value="deny" class="ghost">Deny</button></div>
</form>
<p>The app's name is its own claim, and no check trusts it. You can change "Acts as", or disconnect it, at any time in Lorefile's Settings › Connections.</p>
</main>
<script>
(function () {
  var el = document.getElementById('age'), base = +el.getAttribute('data-age') || 0, t0 = Date.now();
  function show() { var s = base + Math.round((Date.now() - t0) / 1000); el.textContent = s < 5 ? 'Asked just now.' : 'Asked ' + (s < 90 ? s + ' seconds' : Math.round(s / 60) + ' minutes') + ' ago.'; }
  show(); setInterval(show, 5000);
})();
// "Acts as": the summary says what is typed; a value given back with an error opens it
(function () {
  var box = document.querySelector('input[name=acts_as]'), now = document.getElementById('acts-now');
  function said() { var v = box.value.trim(); now.textContent = v || 'no caller name'; }
  box.addEventListener('input', said); said();
  if (box.value.trim()) document.getElementById('acts').open = true;
})();
// whose AI this is (My branch): the name this browser typed on Lorefile's page; its saves go to that name's branch
(function () { try { var n = localStorage.getItem('lorefile-name'); if (n) { document.querySelector('input[name=whose]').value = n; var p = document.getElementById('whose-said'); p.textContent = 'What it saves goes to the branch of ' + n + ', the name this browser uses on Lorefile’s page.'; p.hidden = false; } } catch (e) {} })();
// the popup arrives from another site without the SameSite=Strict cookie; ask from this page, where it is sent
(async function () { try {
  var r = await fetch('/api/auth', { credentials: 'same-origin' }); var j = await r.json();
  if (j.signed_in) {
    document.getElementById('signin').hidden = true; document.getElementById('signedin').hidden = false;
    // the space's caller names, only for a signed-in browser: the page itself carries none
    var c = await fetch('/api/oauth/callers', { credentials: 'same-origin' });
    if (c.ok) {
      var names = ((await c.json()).callers) || [], list = document.getElementById('callers');
      names.forEach(function (n) { var o = document.createElement('option'); o.value = n; list.appendChild(o); });
      if (names.length) document.getElementById('acts').open = true;
    }
  }
} catch (e) {} })();
</script>
</body></html>
"##;

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    const LOGIN: &str = "a-login-token-that-is-long-enough-0123456789";
    const ORIGIN: &str = "https://quiet-otter.example";
    const PEER: &str = "203.0.113.5";
    const VERIFIER: &str = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
    const CHALLENGE: &str = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";
    const LOOPBACK: &str = "http://127.0.0.1:33418/callback";

    fn headers(pairs: &[(&'static str, &str)]) -> impl Fn(&'static str) -> Option<String> {
        let owned: Vec<(&'static str, String)> = pairs.iter().map(|(k, v)| (*k, v.to_string())).collect();
        move |name: &'static str| owned.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.clone())
    }

    /// The sign-in's files are replaced by way of a new temporary one: a link at a name Lorefile once
    /// used for it is not written through, and only this user can read the file.
    #[cfg(unix)]
    #[test]
    fn a_link_at_an_old_temporary_name_gets_no_sign_in() {
        use std::os::unix::fs::PermissionsExt as _;
        let d = std::env::temp_dir().join(format!("lorefile-oauth-planted-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let (file, outside) = (d.join("oauth.json"), d.join("outside"));
        std::fs::write(&outside, "mine").unwrap();
        for n in 0..500 {
            std::os::unix::fs::symlink(&outside, d.join(format!("oauth.json.{}.{}.tmp", std::process::id(), n))).unwrap();
        }
        write_private(&file, "secret").unwrap();
        assert_eq!((std::fs::read_to_string(&file).unwrap(), std::fs::read_to_string(&outside).unwrap()), ("secret".into(), "mine".into()));
        assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn pkce_takes_the_rfc_7636_vector_and_refuses_plain_and_a_missing_challenge() {
        assert!(pkce_ok(VERIFIER, CHALLENGE));
        assert!(!pkce_ok("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXK", CHALLENGE), "one character off");
        assert!(!pkce_ok(VERIFIER, ""), "no challenge");
        assert!(!pkce_ok("short", CHALLENGE));
        assert!(challenge_ok(Some(CHALLENGE), Some("S256")).is_ok());
        assert!(challenge_ok(Some(VERIFIER), Some("plain")).is_err(), "plain is refused");
        assert!(challenge_ok(Some(CHALLENGE), None).is_err(), "the method must be named");
        assert!(challenge_ok(None, Some("S256")).is_err(), "a missing challenge is refused");
        assert!(challenge_ok(Some("has space and is long enough to pass the length check ok"), Some("S256")).is_err());
    }

    #[test]
    fn return_addresses_pass_only_in_their_exact_documented_forms() {
        let none: Vec<String> = vec![];
        for ok in [
            "https://chatgpt.com/connector_platform_oauth_redirect",
            "https://chatgpt.com/connector/oauth/abc_DEF-123",
            "https://claude.ai/api/mcp/auth_callback",
            "https://claude.com/api/mcp/auth_callback",
            "http://localhost:33418/callback",
            "http://127.0.0.1:1/callback",
            "http://[::1]:65535/callback",
            "http://localhost/callback",
        ] {
            assert!(redirect_allowed(ok, &none), "{} should pass", ok);
        }
        for bad in [
            "https://chatgpt.com.evil.example/connector_platform_oauth_redirect",
            "https://chatgpt.com@evil.example/connector_platform_oauth_redirect",
            "http://chatgpt.com/connector_platform_oauth_redirect",
            "https://chatgpt.com/connector_platform_oauth_redirect#fragment",
            "https://evil.example/?u=https://chatgpt.com",
            "http://192.168.1.5:3000/callback",
            "https://chatgpt.com/connector/oauth/",
            "https://chatgpt.com/connector/oauth/a/b",
            "https://claude.ai/api/mcp/auth_callback?x=1",
            "http://127.0.0.1@evil.example/callback",
            "http://127.0.0.1:99999/callback",
            "http://localhost.evil.example/callback",
            "https://localhost:3000/callback",
            "",
        ] {
            assert!(!redirect_allowed(bad, &none), "{} should be refused", bad);
        }
        let extra = vec!["https://agents.acme.example/oauth/cb".to_string()];
        assert!(redirect_allowed("https://agents.acme.example/oauth/cb", &extra));
        assert!(!redirect_allowed("https://agents.acme.example/oauth/cb2", &extra), "exact matching");
        assert!(extra_redirect("https://agents.acme.example/cb").is_ok());
        assert!(extra_redirect("http://evil.example/cb").is_err() && extra_redirect("https://a.example/cb#x").is_err() && extra_redirect("https://u@a.example/cb").is_err());
    }

    #[test]
    fn resources_are_mapped_or_refused() {
        assert_eq!(parse_resource(ORIGIN, "https://quiet-otter.example/mcp"), Some(Resource::All));
        assert_eq!(parse_resource(ORIGIN, "https://quiet-otter.example/mcp/"), Some(Resource::All));
        assert_eq!(parse_resource(ORIGIN, "https://Quiet-Otter.example/mcp"), Some(Resource::All), "the host ignores case");
        assert_eq!(parse_resource(ORIGIN, "https://quiet-otter.example/s/brand-two/mcp"), Some(Resource::Space("brand-two".into())));
        assert_eq!(parse_resource(ORIGIN, "https://quiet-otter.example/s/%40ecommerce/mcp"), Some(Resource::Space("@ecommerce".into())));
        assert_eq!(parse_resource(ORIGIN, "https://quiet-otter.example"), Some(Resource::All), "a bare origin means /mcp");
        assert_eq!(parse_resource(ORIGIN, "https://quiet-otter.example/"), Some(Resource::All));
        assert_eq!(parse_resource(ORIGIN, "https://other.example/mcp"), None, "another host");
        assert_eq!(parse_resource(ORIGIN, "https://quiet-otter.example.evil/mcp"), None);
        assert_eq!(parse_resource(ORIGIN, "https://quiet-otter.example/s/../mcp"), None);
        assert_eq!(parse_resource(ORIGIN, "https://quiet-otter.example/s/%2e%2e/mcp"), None);
        assert_eq!(parse_resource(ORIGIN, "https://quiet-otter.example/s/a/b/mcp"), None);
        assert_eq!(parse_resource(ORIGIN, "https://quiet-otter.example/api"), None);
        assert_eq!(parse_resource(ORIGIN, "https://quiet-otter.example/mcp?x=1"), None);
        assert_eq!(Resource::Space("@ecommerce".into()).url(ORIGIN), "https://quiet-otter.example/s/%40ecommerce/mcp");
        assert_eq!(issuer_of("https://quiet-otter.example/s/a/mcp"), ORIGIN);
    }

    #[test]
    fn the_address_comes_from_the_request_by_the_stated_order() {
        let a = |h: &[(&'static str, &str)]| asked(&headers(h));
        assert_eq!(a(&[("Host", "127.0.0.1:7070")]), Asked { name: Some("127.0.0.1:7070".into()), https: false });
        assert_eq!(a(&[("Host", "127.0.0.1"), ("X-Forwarded-Host", "q.example"), ("X-Forwarded-Proto", "https")]).name.as_deref(), Some("q.example"), "X-Forwarded-Host beats Host");
        let f = a(&[("Host", "h.example"), ("X-Forwarded-Host", "x.example"), ("X-Forwarded-Proto", "http"), ("Forwarded", "for=1.2.3.4;host=f.example;proto=https")]);
        assert_eq!(f, Asked { name: Some("f.example".into()), https: true }, "Forwarded beats both");
        assert!(a(&[("Host", "c.example"), ("CF-Visitor", "{\"scheme\":\"https\"}")]).https, "CF-Visitor counts");
        assert_eq!(a(&[("X-Forwarded-Host", "one.example, two.example"), ("X-Forwarded-Proto", "https, http")]), Asked { name: Some("one.example".into()), https: true }, "first values only");
        assert_eq!(a(&[("Forwarded", "host=a.example;proto=https, host=b.example;proto=http")]).name.as_deref(), Some("a.example"));
        assert_eq!(origin_of("q.example:443", true), "https://q.example", ":443 dropped");
        assert_eq!(origin_of("q.example:8443", true), "https://q.example:8443", "other ports kept");
        for bad in ["a.example/path", "a b.example", "user@a.example", "a.example:x", "a.example:0", "/", "a..example", ""] {
            assert_eq!(host_name(bad), None, "{:?} is not a host name", bad);
        }
        assert_eq!(a(&[("Host", "h.example"), ("X-Forwarded-Host", "evil.example/x")]).name.as_deref(), Some("h.example"), "an invalid value is ignored");
        assert_eq!(host_name("[2001:db8::1]:443").as_deref(), Some("[2001:db8::1]:443"));
        assert_eq!(host_name("Quiet-Otter.Example").as_deref(), Some("quiet-otter.example"));
        assert!(loopback_name("127.0.0.1:7070") && loopback_name("localhost") && loopback_name("[::1]:1") && loopback_name("app.localhost"));
        assert!(!loopback_name("q.example"));
        assert_eq!(pin("https://acme.fly.dev/").unwrap(), "https://acme.fly.dev");
        assert_eq!(pin("http://127.0.0.1:7123").unwrap(), "http://127.0.0.1:7123");
        assert!(pin("http://acme.fly.dev").is_err() && pin("https://acme.fly.dev/lorefile").is_err() && pin("https://acme.fly.dev?x=1").is_err() && pin("acme.fly.dev").is_err());
    }

    fn server(dir: &Path, login: &str, clock: Clock) -> Server {
        Server::open(dir, Config { login: login.into(), pinned: None, extra_redirects: vec![], edit_allowed: false, link_note: Some("test".into()), shared: false, team: Arc::new(crate::team::Live::open(dir)) }, clock)
    }

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("lorefile-oauth-unit-{}-{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    struct Call<'a> {
        srv: &'a Server,
    }

    impl Call<'_> {
        fn run(&self, method: &str, path: &str, query: &[(&str, &str)], hdrs: &[(&'static str, &str)], body: &str, signed_in: bool) -> Reply {
            self.run_from(PEER, method, path, query, hdrs, body, signed_in)
        }

        #[allow(clippy::too_many_arguments)]
        fn run_from(&self, peer: &str, method: &str, path: &str, query: &[(&str, &str)], hdrs: &[(&'static str, &str)], body: &str, signed_in: bool) -> Reply {
            let q: HashMap<String, String> = query.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
            let get = headers(hdrs);
            self.srv.handle(&Req { method, path, query: &q, header: &get, body, origin: ORIGIN, approver: if signed_in { Some("signed-in browser") } else { None }, peer, spaces: &[], signed_in, person: None, limited: false })
        }

        fn register_from(&self, peer: &str) -> Reply {
            self.run_from(peer, "POST", "/oauth/register", &[], &[("Content-Type", "application/json")], &json!({ "client_name": "ChatGPT", "redirect_uris": [LOOPBACK] }).to_string(), false)
        }

        /// One more app registering, each from an address of its own (one address may only register ten).
        fn register(&self) -> String {
            static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            let n = N.fetch_add(1, Ordering::SeqCst);
            let r = self.register_from(&format!("198.18.{}.{}", (n / 200) % 256, n % 200 + 1));
            assert_eq!(r.status, 201, "{}", r.body);
            serde_json::from_str::<Json>(&r.body).unwrap()["client_id"].as_str().unwrap().to_string()
        }

        /// GET the page, POST Allow with the token: the code.
        fn approve(&self, client: &str, resource: &str) -> String {
            let page = self.run("GET", "/oauth/authorize", &[("response_type", "code"), ("client_id", client), ("redirect_uri", LOOPBACK), ("code_challenge", CHALLENGE), ("code_challenge_method", "S256"), ("state", "xyz"), ("resource", resource)], &[], "", false);
            assert_eq!(page.status, 200, "{}", page.body);
            let id = page.body.split("name=\"request\" value=\"").nth(1).unwrap().split('"').next().unwrap().to_string();
            let r = self.run("POST", "/oauth/authorize", &[], &[("Origin", ORIGIN)], &format!("request={}&decision=allow&propose=on", id), true);
            assert_eq!(r.status, 302, "{}", r.body);
            let loc = r.headers.iter().find(|(k, _)| k == "Location").unwrap().1.clone();
            assert!(loc.contains("state=xyz") && loc.contains("iss=https%3A%2F%2Fquiet-otter.example"), "{}", loc);
            loc.split("code=").nth(1).unwrap().split('&').next().unwrap().to_string()
        }

        fn exchange(&self, client: &str, code: &str) -> Reply {
            self.run("POST", "/oauth/token", &[], &[("Content-Type", "application/x-www-form-urlencoded")], &format!("grant_type=authorization_code&code={}&redirect_uri={}&client_id={}&code_verifier={}", code, enc(LOOPBACK), client, VERIFIER), false)
        }

        fn refresh(&self, client: &str, rt: &str) -> Reply {
            self.run("POST", "/oauth/token", &[], &[("Content-Type", "application/x-www-form-urlencoded")], &format!("grant_type=refresh_token&refresh_token={}&client_id={}", rt, client), false)
        }
    }

    fn tokens(r: &Reply) -> (String, String) {
        let j: Json = serde_json::from_str(&r.body).unwrap();
        (j["access_token"].as_str().unwrap().to_string(), j["refresh_token"].as_str().unwrap().to_string())
    }

    #[test]
    fn the_store_keeps_hashes_only_saves_atomically_prunes_and_forgets_another_login() {
        let dir = scratch("store");
        let (clock, t) = Clock::fake(1_800_000_000);
        let srv = server(&dir, LOGIN, clock.clone());
        let call = Call { srv: &srv };
        let client = call.register();
        let code = call.approve(&client, &format!("{}/mcp", ORIGIN));
        let (access, refresh) = tokens(&call.exchange(&client, &code));
        assert!(access.starts_with("lfa_") && refresh.starts_with("lfr_"));
        let file = dir.join(".lorefile/oauth.json");
        let text = std::fs::read_to_string(&file).unwrap();
        for secret in [&access, &refresh, &code, &LOGIN.to_string()] {
            assert!(!text.contains(secret.as_str()), "{} is in the file", secret);
        }
        assert!(text.contains(&hash(&access)) && text.contains("\"approved_with\": \"signed-in browser\""), "{}", text);
        assert!(!dir.join(".lorefile/oauth.json.tmp").exists(), "the temporary file was renamed into place");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
        }
        assert!(srv.check(&access, ORIGIN, &Resource::All).is_some());
        drop(srv);

        // the same login: tokens survive a restart
        let srv = server(&dir, LOGIN, clock.clone());
        assert_eq!(srv.dropped, 0);
        assert!(srv.check(&access, ORIGIN, &Resource::All).is_some(), "survives a restart");
        // a client with no connection lives in memory only, and goes after a day
        let call = Call { srv: &srv };
        let before = std::fs::read_to_string(&file).unwrap();
        let idle = call.register();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), before, "a registration writes nothing to disk");
        assert!(srv.lock().fresh.iter().any(|c| c.id == idle));
        t.fetch_add(CLIENT_UNUSED + 1, Ordering::SeqCst);
        call.register();
        assert!(!srv.lock().fresh.iter().any(|c| c.id == idle), "an unused client is gone");
        assert!(srv.lock().store.clients.iter().any(|c| c.id == client), "a connected one was saved and stays");
        drop(srv);

        // another login token: every grant goes
        let srv = server(&dir, "another-login-token-that-is-long-enough-xyz", clock.clone());
        assert_eq!(srv.dropped, 1);
        assert_eq!(srv.connection_count(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_login_fingerprint_is_keyed_by_a_secret_in_its_own_file() {
        // RFC 4231, test case 2
        assert_eq!(hex(&hmac(b"Jefe", b"what do ya want for nothing?")), "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843");
        let dir = scratch("key");
        let (clock, _) = Clock::fake(1_800_000_000);
        let srv = server(&dir, LOGIN, clock.clone());
        let call = Call { srv: &srv };
        let client = call.register();
        let code = call.approve(&client, ORIGIN);
        assert_eq!(call.exchange(&client, &code).status, 200);
        drop(srv);
        let key_file = dir.join(".lorefile/oauth.key");
        let key = hex_decode(&std::fs::read_to_string(&key_file).unwrap()).unwrap();
        assert_eq!(key.len(), 32);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&key_file).unwrap().permissions().mode() & 0o777, 0o600);
        }
        let store: Json = serde_json::from_str(&std::fs::read_to_string(dir.join(".lorefile/oauth.json")).unwrap()).unwrap();
        let stored = store["login"].as_str().unwrap();
        assert_eq!(stored, fingerprint(LOGIN, &key), "an HMAC under the key");
        assert_ne!(stored, fingerprint(LOGIN, &[0u8; 32]), "without the key the fingerprint cannot be reproduced");
        assert!(!stored.contains(&hex(&Sha256::digest(LOGIN.as_bytes()))), "not a plain hash of the token");
        // the same token and key: connections stay
        let srv = server(&dir, LOGIN, clock.clone());
        assert_eq!((srv.dropped, srv.connection_count()), (0, 1));
        drop(srv);
        // the key file gone: the fingerprint cannot be trusted, so connections go (the safe side)
        std::fs::remove_file(&key_file).unwrap();
        let srv = server(&dir, LOGIN, clock);
        assert_eq!((srv.dropped, srv.connection_count()), (1, 0));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn templates_are_filled_in_one_pass() {
        assert_eq!(fill("a {{x}} b {{y}} c", &[("x", "{{y}}"), ("y", "Y")]), "a {{y}} b Y c", "a value is never searched again");
        assert_eq!(fill("{{unknown}} {{", &[]), "{{unknown}} {{");
        let dir = scratch("tpl");
        let (clock, _) = Clock::fake(1_800_000_000);
        let srv = server(&dir, LOGIN, clock);
        let call = Call { srv: &srv };
        let r = call.run("POST", "/oauth/register", &[], &[("Content-Type", "application/json")], &json!({ "client_name": "{{host}} {{request}} {{propose}}", "redirect_uris": [LOOPBACK] }).to_string(), false);
        let client = serde_json::from_str::<Json>(&r.body).unwrap()["client_id"].as_str().unwrap().to_string();
        let page = call.run("GET", "/oauth/authorize", &[("response_type", "code"), ("client_id", &client), ("redirect_uri", LOOPBACK), ("code_challenge", CHALLENGE), ("code_challenge_method", "S256")], &[], "", false);
        assert!(page.body.contains("Connect “{{host}} {{request}} {{propose}}” to Lorefile?"), "the name is shown as given: {}", page.body);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_replayed_code_revokes_only_for_its_own_client_with_the_right_verifier() {
        let dir = scratch("replay");
        let (clock, _) = Clock::fake(1_800_000_000);
        let srv = server(&dir, LOGIN, clock);
        let call = Call { srv: &srv };
        let client = call.register();
        let code = call.approve(&client, ORIGIN);
        let (access, _) = tokens(&call.exchange(&client, &code));
        // someone else replays it: another client, or the right client with a wrong verifier
        let other = call.register();
        assert_eq!(call.exchange(&other, &code).status, 400);
        let wrong = call.run("POST", "/oauth/token", &[], &[("Content-Type", "application/x-www-form-urlencoded")], &format!("grant_type=authorization_code&code={}&redirect_uri={}&client_id={}&code_verifier={}", code, enc(LOOPBACK), client, "x".repeat(43)), false);
        assert_eq!(wrong.status, 400);
        assert!(srv.check(&access, ORIGIN, &Resource::All).is_some(), "the connection survives both");
        // the same client with the right verifier: the code leaked from its own exchange, so what it issued goes
        assert_eq!(call.exchange(&client, &code).status, 400);
        assert!(srv.check(&access, ORIGIN, &Resource::All).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn floods_never_push_out_a_client_or_a_request_that_is_signing_in() {
        let dir = scratch("flood");
        let (clock, t) = Clock::fake(1_800_000_000);
        let srv = server(&dir, LOGIN, clock);
        let call = Call { srv: &srv };
        let victim = call.register();
        let page = |client: &str| call.run("GET", "/oauth/authorize", &[("response_type", "code"), ("client_id", client), ("redirect_uri", LOOPBACK), ("code_challenge", CHALLENGE), ("code_challenge_method", "S256")], &[], "", false);
        let request_id = |r: &Reply| r.body.split("name=\"request\" value=\"").nth(1).map(|s| s.split('"').next().unwrap().to_string()).unwrap_or_default();
        let waiting = request_id(&page(&victim));

        // pending requests: a flood under another client_id, and its own oldest go first
        let attacker = call.register();
        let first = request_id(&page(&attacker));
        for _ in 0..MAX_PENDING_PER_CLIENT {
            page(&attacker);
        }
        assert!(!srv.lock().pending.contains_key(&first), "the flooding client's own oldest request went");
        assert_eq!(srv.lock().pending.values().filter(|p| p.client == attacker).count(), MAX_PENDING_PER_CLIENT);
        let ok = call.run("POST", "/oauth/authorize", &[], &[], &format!("request={}&decision=allow", waiting), true);
        assert_eq!(ok.status, 302, "the other client's request survived the flood: {}", ok.body);

        // clients: 200 in ten minutes fill the room, and none of them is pushed out
        let victim = call.register();
        let waiting = request_id(&page(&victim));
        while srv.lock().fresh.len() < MAX_CLIENTS {
            call.register();
        }
        let refused = call.run("POST", "/oauth/register", &[], &[("Content-Type", "application/json")], &json!({ "client_name": "x", "redirect_uris": [LOOPBACK] }).to_string(), false);
        assert_eq!(refused.status, 429, "refused at the cap, nobody evicted: {}", refused.body);
        let ok = call.run("POST", "/oauth/authorize", &[], &[], &format!("request={}&decision=allow", waiting), true);
        assert_eq!(ok.status, 302, "the client signing in was kept");
        // past the 10-minute sign-in window, a registration no sign-in link followed makes room first
        t.fetch_add(REQUEST_LIFE, Ordering::SeqCst);
        let oldest = srv.lock().fresh[0].id.clone();
        let never_asked: Vec<String> = srv.lock().fresh.iter().filter(|c| !c.asked).map(|c| c.id.clone()).collect();
        call.register();
        assert!(srv.lock().client(&oldest).is_some(), "the oldest had a sign-in link open and stays");
        assert!(never_asked.iter().any(|id| srv.lock().client(id).is_none()), "a registration nobody followed up went");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn redirect_uri_may_be_left_out_at_the_token_endpoint_when_authorize_left_it_out() {
        let dir = scratch("redirect");
        let (clock, _) = Clock::fake(1_800_000_000);
        let srv = server(&dir, LOGIN, clock);
        let call = Call { srv: &srv };
        let client = call.register();
        let form = |code: &str, redirect: Option<&str>| {
            let ru = redirect.map(|u| format!("&redirect_uri={}", enc(u))).unwrap_or_default();
            call.run("POST", "/oauth/token", &[], &[("Content-Type", "application/x-www-form-urlencoded")], &format!("grant_type=authorization_code&code={}&client_id={}&code_verifier={}{}", code, client, VERIFIER, ru), false)
        };
        let approve_without = || {
            let page = call.run("GET", "/oauth/authorize", &[("response_type", "code"), ("client_id", &client), ("code_challenge", CHALLENGE), ("code_challenge_method", "S256")], &[], "", false);
            let id = page.body.split("name=\"request\" value=\"").nth(1).unwrap().split('"').next().unwrap().to_string();
            let r = call.run("POST", "/oauth/authorize", &[], &[], &format!("request={}&decision=allow", id), true);
            let loc = r.headers.iter().find(|(k, _)| k == "Location").unwrap().1.clone();
            loc.split("code=").nth(1).unwrap().split('&').next().unwrap().to_string()
        };
        assert_eq!(form(&approve_without(), None).status, 200, "left out at both");
        assert_eq!(form(&approve_without(), Some(LOOPBACK)).status, 200, "named only here, and it matches");
        assert_eq!(form(&approve_without(), Some("http://127.0.0.1:1/other")).status, 400, "named here, and wrong");
        // named at authorize: it must come back
        let code = call.approve(&client, ORIGIN);
        assert_eq!(form(&code, None).status, 400);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn lifetimes_follow_a_fake_clock() {
        let dir = scratch("life");
        let (clock, t) = Clock::fake(1_800_000_000);
        let srv = server(&dir, LOGIN, clock);
        let call = Call { srv: &srv };
        let client = call.register();

        // a code is good for 60 seconds
        let code = call.approve(&client, ORIGIN);
        t.fetch_add(CODE_LIFE, Ordering::SeqCst);
        assert_eq!(call.exchange(&client, &code).status, 400, "a 60-second-old code is refused");

        // access lasts an hour
        let code = call.approve(&client, ORIGIN);
        let (access, refresh) = tokens(&call.exchange(&client, &code));
        t.fetch_add(ACCESS_LIFE - 1, Ordering::SeqCst);
        assert!(srv.check(&access, ORIGIN, &Resource::All).is_some());
        t.fetch_add(1, Ordering::SeqCst);
        assert!(srv.check(&access, ORIGIN, &Resource::All).is_none(), "an hour later the access token is dead");

        // refresh: replaced on use, the old one works for 60 seconds, then revokes the connection
        let r1 = call.refresh(&client, &refresh);
        assert_eq!(r1.status, 200, "{}", r1.body);
        let (a2, _) = tokens(&r1);
        t.fetch_add(GRACE, Ordering::SeqCst);
        let retry = call.refresh(&client, &refresh);
        assert_eq!(retry.status, 200, "within the grace window an old refresh token still works: {}", retry.body);
        let (_, rt3) = tokens(&retry);
        assert!(srv.check(&a2, ORIGIN, &Resource::All).is_some(), "earlier access tokens live out their hour");
        t.fetch_add(1, Ordering::SeqCst);
        assert_eq!(call.refresh(&client, &refresh).status, 400, "61 seconds after it was replaced, the first refresh token is refused");
        assert_eq!(srv.connection_count(), 0, "and the connection is revoked");
        assert_eq!(call.refresh(&client, &rt3).status, 400, "so even the newest refresh token is dead");
        assert!(srv.check(&a2, ORIGIN, &Resource::All).is_none());

        // 30 idle days end a connection
        let code = call.approve(&client, ORIGIN);
        let (_, refresh) = tokens(&call.exchange(&client, &code));
        t.fetch_add(REFRESH_IDLE, Ordering::SeqCst);
        assert_eq!(call.refresh(&client, &refresh).status, 400, "30 days without use");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn tokens_open_only_their_own_address_and_scopes_follow_the_tick_box() {
        let dir = scratch("aud");
        let (clock, _) = Clock::fake(1_800_000_000);
        let srv = server(&dir, LOGIN, clock);
        let call = Call { srv: &srv };
        let client = call.register();
        let code = call.approve(&client, &format!("{}/s/brand-two/mcp", ORIGIN));
        let (access, _) = tokens(&call.exchange(&client, &code));
        assert!(srv.check(&access, ORIGIN, &Resource::Space("brand-two".into())).is_some());
        assert!(srv.check(&access, ORIGIN, &Resource::All).is_none(), "not every space");
        assert!(srv.check(&access, ORIGIN, &Resource::Space("other".into())).is_none(), "not another space");
        assert!(srv.check(&access, "https://b.example", &Resource::Space("brand-two".into())).is_none(), "not through another address");
        let g = srv.check(&access, ORIGIN, &Resource::Space("brand-two".into())).unwrap();
        assert!(g.can_propose() && g.label().starts_with("agent via MCP (connection \"ChatGPT\", approved "), "{}", g.label());

        // unticking "suggest changes" leaves read only
        let page = call.run("GET", "/oauth/authorize", &[("response_type", "code"), ("client_id", &client), ("redirect_uri", LOOPBACK), ("code_challenge", CHALLENGE), ("code_challenge_method", "S256")], &[], "", false);
        let id = page.body.split("name=\"request\" value=\"").nth(1).unwrap().split('"').next().unwrap().to_string();
        let r = call.run("POST", "/oauth/authorize", &[], &[], &format!("request={}&decision=allow", id), true);
        assert_eq!(r.status, 302, "a signed-in browser approves without the token");
        let loc = &r.headers.iter().find(|(k, _)| k == "Location").unwrap().1;
        let code = loc.split("code=").nth(1).unwrap().split('&').next().unwrap();
        let ok = call.exchange(&client, code);
        assert!(ok.body.contains("\"scope\":\"lorefile:read\""), "{}", ok.body);
        let (access, _) = tokens(&ok);
        assert!(!srv.check(&access, ORIGIN, &Resource::All).unwrap().can_propose());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_a_person_signed_in_on_the_page_approves_never_a_token() {
        // 0.3.6: a token typed into the form, or sent in a header, never approves; only `serve`'s
        // "signed-in browser" (the page's cookie, from this server's own page) does
        let dir = scratch("approver");
        let (clock, _t) = Clock::fake(1_800_000_000);
        let srv = server(&dir, LOGIN, clock);
        let call = Call { srv: &srv };
        let client = call.register();
        let page = call.run("GET", "/oauth/authorize", &[("response_type", "code"), ("client_id", &client), ("redirect_uri", LOOPBACK), ("code_challenge", CHALLENGE), ("code_challenge_method", "S256")], &[], "", false);
        assert!(!page.body.contains("name=\"token\""), "no box for a token on the approval page");
        let id = page.body.split("name=\"request\" value=\"").nth(1).unwrap().split('"').next().unwrap().to_string();
        for body in [format!("request={}&decision=allow&token={}", id, LOGIN), format!("request={}&decision=allow", id)] {
            let r = call.run("POST", "/oauth/authorize", &[], &[], &body, false);
            assert_eq!(r.status, 401, "{}", r.body);
            assert!(r.body.contains("signed in to Lorefile in this browser"), "{}", r.body);
        }
        let r = call.run("POST", "/oauth/authorize", &[], &[], &format!("request={}&decision=allow", id), true);
        assert_eq!(r.status, 302, "a person signed in on the page approves");
        let code = r.headers.iter().find(|(k, _)| k == "Location").unwrap().1.split("code=").nth(1).unwrap().split('&').next().unwrap().to_string();
        assert_eq!(call.exchange(&client, &code).status, 200);
        assert!(srv.lock().store.connections.iter().all(|c| c.approved_with == "signed-in browser"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn one_address_registers_ten_apps_in_ten_minutes_and_no_more() {
        let dir = scratch("register-limit");
        let (clock, t) = Clock::fake(1_700_000_000);
        let srv = server(&dir, LOGIN, clock);
        let c = Call { srv: &srv };
        for i in 0..MAX_REGISTER_PER_PEER {
            assert_eq!(c.register_from("198.51.100.7").status, 201, "registration {}", i + 1);
        }
        let r = c.register_from("198.51.100.7");
        assert_eq!(r.status, 429, "{}", r.body);
        assert!(r.body.contains("this address"), "{}", r.body);
        assert_eq!(c.register_from("198.51.100.8").status, 201, "another address is not held up");
        t.fetch_add(REGISTER_WINDOW, Ordering::SeqCst);
        assert_eq!(c.register_from("198.51.100.7").status, 201, "the window has passed");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_registration_nobody_follows_up_gives_way_after_ninety_seconds() {
        let dir = scratch("register-room");
        let (clock, t) = Clock::fake(1_700_000_000);
        let srv = server(&dir, LOGIN, clock);
        let c = Call { srv: &srv };
        // the waiting room fills from many addresses, none of which opens a sign-in link
        for i in 0..MAX_CLIENTS {
            let peer = format!("203.0.113.{}", 10 + i / MAX_REGISTER_PER_PEER);
            assert_eq!(c.register_from(&peer).status, 201, "registration {}", i + 1);
        }
        let r = c.register_from("198.51.100.9");
        assert_eq!(r.status, 429, "full, and nothing old enough to give way: {}", r.body);
        t.fetch_add(NEVER_ASKED, Ordering::SeqCst);
        let r = c.register_from("198.51.100.9");
        assert_eq!(r.status, 201, "a registration no link followed gave way: {}", r.body);
        // one that a sign-in link did name is kept for the full ten minutes
        let kept = serde_json::from_str::<Json>(&r.body).unwrap()["client_id"].as_str().unwrap().to_string();
        let page = c.run("GET", "/oauth/authorize", &[("response_type", "code"), ("client_id", &kept), ("redirect_uri", LOOPBACK), ("code_challenge", CHALLENGE), ("code_challenge_method", "S256"), ("resource", ORIGIN)], &[], "", false);
        assert_eq!(page.status, 200, "{}", page.body);
        t.fetch_add(NEVER_ASKED, Ordering::SeqCst);
        for i in 0..MAX_CLIENTS - 1 {
            let peer = format!("203.0.113.{}", 100 + i / MAX_REGISTER_PER_PEER);
            assert_eq!(c.register_from(&peer).status, 201, "refill {}", i + 1);
        }
        assert_eq!(c.register_from("198.51.100.11").status, 429, "the room is full again and the one with a link open is not pushed out");
        assert!(srv.lock().fresh.iter().any(|f| f.id == kept), "the client with a sign-in link open was not pushed out");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
