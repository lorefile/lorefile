//! An MCP source says how a person connects it (0.4.37, `specs/2026-12-24-mcp-sources.md`, Part 1). A source with
//! `kind: mcp` keeps three settings in its open `config` map, as a website keeps its own (`crate::site`), so no key is
//! new: `url`, where a person connects it; `sign_in`, how each person signs in (`each_person`, `shared` or `none`;
//! absent is `each_person`); and `connect`, one line in plain words. They may also sit under a `config:` map of their
//! own, as the spec writes them; a setting at the top of the file wins.
//!
//! Every recipe on such a source carries a `connect` block (`connect_block`): what the AI tells the person when it
//! doesn't have the server. Lorefile never calls the server and never keeps a login or a token. An address is cleaned
//! (`site::clean_address`: no login, query or fragment) and masked (`site::shown`) before it is shown; one with a login,
//! a line or any other setting that looks like a key or a token is left out of every answer and warned about (W130). A
//! shared sign-in is warned about (W198), and a setting that is not shaped right is kept as written (W158).

use crate::ontology::Ontology;
use crate::schema::SourceDef;
use crate::site;
use serde_json::{json, Value as Json};
use serde_yaml::Value as Yaml;

/// The words `sign_in` takes, in the order they are offered.
pub const SIGN_IN: [&str; 3] = ["each_person", "shared", "none"];

/// What an op says when it is offered a login, a key or a token: it keeps none of it.
const NEVER_KEPT: &str = "Lorefile never keeps a key or a token: leave it out; each person signs in in their own AI app";

/// What W130 adds for an MCP source's setting: take it out, nobody needs it here.
const TAKE_IT_OUT: &str = "Lorefile never shows it and never keeps a login or a token for an MCP server: take it out; each person signs in in their own AI app";

/// Is this an MCP source? Its kind is `mcp`, in any case.
pub fn is_mcp(s: &SourceDef) -> bool {
    s.kind.trim().eq_ignore_ascii_case("mcp")
}

/// How an MCP source is connected, as answers give it: with whatever looks like a login or a secret left out and marked
/// hidden.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Connect {
    pub connection: String,
    /// The server's name as agents have it configured (`server:`), masked; "" when missing (E011).
    pub server: String,
    /// Where a person connects it, cleaned and masked; `None` when missing, not an address (W158) or hidden.
    pub url: Option<String>,
    /// The address is not shown: it has a login before the host or looks like a secret (W130).
    pub url_hidden: bool,
    /// One of `SIGN_IN`; `each_person` when absent, hidden or another word (W158).
    pub sign_in: &'static str,
    /// The `connect` line, on one line; `None` when missing or hidden.
    pub line: Option<String>,
    /// The line is not shown: it looks like it holds a secret (W130).
    pub line_hidden: bool,
}

/// One of the three settings and the name it goes by in a message (`url`, or `config.url` under a `config:` map).
fn setting<'a>(s: &'a SourceDef, key: &str) -> Option<(String, &'a Yaml)> {
    if let Some(v) = s.config.get(key).filter(|v| !v.is_null()) {
        return Some((key.to_string(), v));
    }
    match s.config.get("config") {
        Some(Yaml::Mapping(m)) => m.get(key).filter(|v| !v.is_null()).map(|v| (format!("config.{}", key), v)),
        _ => None,
    }
}

/// Every setting of an MCP source, as (the name it goes by, its own name, its value): those under a `config:` map one by
/// one, the rest as written.
fn entries(s: &SourceDef) -> Vec<(String, String, &Yaml)> {
    let mut out = Vec::new();
    for (k, v) in &s.config {
        match (k.as_str(), v) {
            ("config", Yaml::Mapping(m)) => {
                for (ik, iv) in m {
                    let name = site::text(ik).unwrap_or_default();
                    out.push((format!("config.{}", if site::sayable(&name) { name.as_str() } else { "…" }), name, iv));
                }
            }
            _ => out.push((k.clone(), k.clone(), v)),
        }
    }
    out
}

/// A `sign_in` word, read without case, with a space or a `-` as `_` (`Each person` is `each_person`).
pub fn word(w: &str) -> Option<&'static str> {
    let w = w.trim().to_ascii_lowercase().replace([' ', '-'], "_");
    SIGN_IN.into_iter().find(|s| *s == w)
}

/// The part of an address before its path, however its scheme and its slashes are written (`https://`, `//`,
/// `https:/\`, `https:///`, or none): where a login would sit.
fn authority(u: &str) -> String {
    let u = u.trim().replace('\\', "/");
    // a scheme is letters (and `+`, `-`, `.`) before the first `:`, with no `/` before it
    let scheme = u.find(':').filter(|&i| u[..i].starts_with(|c: char| c.is_ascii_alphabetic()) && u[..i].chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.')));
    let rest = scheme.map_or(u.as_str(), |i| &u[i + 1..]);
    rest.trim_start_matches('/').split(['/', '?', '#']).next().unwrap_or("").to_string()
}

/// Why an address is never shown, if it isn't: a login before the host (`sam:pw@`, also percent-encoded, and however
/// the slashes before it are written), or what is left once it is cleaned and masked still looks like a secret.
/// Anything else is shown cleaned (no query, no fragment) and masked (`***`).
fn url_hidden_why(u: &str) -> Option<&'static str> {
    let u = u.trim();
    let at = authority(u);
    if at.contains('@') || at.to_ascii_lowercase().contains("%40") {
        return Some("has a login before the host");
    }
    site::note_secret(&site::shown(&site::clean_address(u))).map(|_| "looks like it holds a secret")
}

// --- a `connect` line --------------------------------------------------------------------------------------------

/// What W130 says of a `connect` line, and why it is never shown.
const HOLDS_HEADER: &str = "holds a sign-in header, a key or a token with its value";
const HOLDS_ADDRESS: &str = "holds an address with a login, or with a part that looks like a token or a key";
const HOLDS_TOKEN: &str = "holds a word that looks like a token or a key";
const HOLDS_ENCODED: &str = "holds a percent-encoded word, as a key or a token often is";

/// The punctuation a word of a sentence is wrapped in.
const WRAP: &[char] = &['"', '\'', '`', '(', ')', '[', ']', '{', '}', '<', '>', ',', ';', '.', '!', '?'];

/// The words that say how a sign-in header's value is read: the credential follows them (`Bearer abc…`).
const SCHEMES: [&str; 3] = ["bearer", "basic", "digest"];

/// The small words between a name and its value (`token is …`, `key: …`, `set it to …`).
const LINKS: [&str; 10] = ["is", "was", "to", "as", "of", "=", ":", "-", "–", "token"];

/// A word that stands for a value without being one: `<token>`, `{{key}}`, `[key]`, `$ACME_TOKEN`, `${ACME_TOKEN}`,
/// `YOUR_KEY`, `API_KEY`, `***`.
fn placeholder(raw: &str) -> bool {
    let r = raw.trim_matches([',', ';', '.', '!', '?', '"', '\'', '`', ')']);
    let t = r.trim_matches(WRAP);
    r.starts_with(['<', '{', '[', '$'])
        || t.is_empty()
        || !t.chars().any(|c| c.is_ascii_alphanumeric())
        || t.to_ascii_lowercase().contains("your")
        || (t.chars().all(|c| c.is_ascii_uppercase() || c == '_' || c == '-') && t.chars().any(|c| c.is_ascii_uppercase()))
}

/// A word that reads as a value rather than a word of the sentence: not a placeholder, 6 characters or more, and with a
/// digit, a capital after its first letter, one of `+ / = _`, or 20 characters or more.
fn value_like(raw: &str) -> bool {
    let t = raw.trim_matches(WRAP);
    let n = t.chars().count();
    !placeholder(raw) && n >= 6 && (t.chars().any(|c| c.is_ascii_digit()) || t.chars().skip(1).any(|c| c.is_ascii_uppercase()) || t.contains(['+', '/', '=', '_']) || n >= 20)
}

/// A word that is an address: one with `://`, one starting `//`, a login (`sam:pw@host`), or a host and a path
/// (`mcp.acme.example/k/…`).
fn is_address(t: &str) -> bool {
    let host = t.split(['/', '?', '#']).next().unwrap_or("");
    t.contains("://") || t.starts_with("//") || t.starts_with("\\\\") || (t.contains('@') && t[..t.find('@').unwrap_or(0)].contains(':')) || (host.contains('.') && host.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':')) && t.len() > host.len())
}

/// A name of a sign-in header, a key, a token or a secret: `Authorization`, `X-API-Key`, `client_secret`, `api_key`,
/// `key`, `token`, `Cookie`, `Bearer`.
fn credential_name(name: &str) -> bool {
    let low = name.trim().to_ascii_lowercase();
    !low.is_empty() && (crate::sheets::secret_column(&low).is_some() || SCHEMES.contains(&low.as_str()) || ((low.contains('-') || matches!(low.as_str(), "authorization" | "cookie")) && site::is_session_setting(&low)))
}

/// How many `%XX` escapes a word holds.
fn escapes(t: &str) -> usize {
    t.as_bytes().windows(3).filter(|w| w[0] == b'%' && w[1].is_ascii_hexdigit() && w[2].is_ascii_hexdigit()).count()
}

/// A text with each `%XX` read as the character it stands for.
fn percent_decoded(t: &str) -> String {
    let b = t.as_bytes();
    let (mut out, mut i) = (Vec::with_capacity(b.len()), 0);
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() && b[i + 1].is_ascii_hexdigit() && b[i + 2].is_ascii_hexdigit() {
            out.push(u8::from_str_radix(&t[i + 1..i + 3], 16).unwrap_or(b'%'));
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Why the words of a line look like they hold a secret, if they do: an address in it with a login or a token-like
/// part (as `url` is judged), a long run of letters and digits (as a part of an address's path is), a `name=value` whose
/// name says a key, and a header, a scheme or a key's name followed by its value (`Authorization: Basic …`,
/// `X-API-Key: …`, `Bearer …`, `client_secret …`, `token tok_…`).
fn words_secret(text: &str) -> Option<&'static str> {
    let raw: Vec<&str> = text.split_whitespace().collect();
    for (i, w) in raw.iter().enumerate() {
        let t = w.trim_matches(WRAP);
        if t.is_empty() {
            continue;
        }
        if is_address(t) {
            if url_hidden_why(t).is_some() || url_part_why(t).is_some() || site::note_secret(t).is_some() {
                return Some(HOLDS_ADDRESS);
            }
            continue;
        }
        if escapes(t) >= 3 {
            return Some(HOLDS_ENCODED);
        }
        if t.split(|c: char| !c.is_ascii_alphanumeric()).any(|run| run.len() >= 20 && run.chars().any(|c| c.is_ascii_digit())) {
            return Some(HOLDS_TOKEN);
        }
        if let Some((name, value)) = t.split_once(['=', ':']).filter(|(_, v)| !v.is_empty()) {
            if credential_name(name) && value_like(value) {
                return Some(HOLDS_HEADER);
            }
        }
        let name = t.trim_end_matches([':', '=']);
        if credential_name(name) {
            // the value comes after the small words and the scheme: `Authorization: Bearer abc…`
            let next = raw[i + 1..].iter().find(|n| {
                let n = n.trim_matches(WRAP).to_ascii_lowercase();
                !(n.is_empty() || LINKS.contains(&n.as_str()) || SCHEMES.contains(&n.as_str()))
            });
            if next.is_some_and(|n| value_like(n)) {
                return Some(HOLDS_HEADER);
            }
        }
    }
    None
}

/// Why a `connect` line looks like it holds a login, a key or a token, if it does: what a note is judged by
/// (`site::note_secret`), then each word as `words_secret` reads it; and the same again once percent-decoded.
pub(crate) fn line_secret(line: &str) -> Option<&'static str> {
    let decoded = percent_decoded(line);
    let mut texts = vec![line];
    if decoded != line {
        texts.push(decoded.as_str());
    }
    texts.into_iter().find_map(|t| site::note_secret(t).or_else(|| words_secret(t)))
}

/// Why a part of an address looks like a token or a key, if one does: a part of its path (shown as `***`), or a part of
/// its query or fragment that names a key or holds one (never shown: the address is cleaned first).
fn url_part_why(u: &str) -> Option<&'static str> {
    let u = u.trim();
    let (before, after) = match u.find(['?', '#']) {
        Some(i) => (&u[..i], &u[i + 1..]),
        None => (u, ""),
    };
    if site::split_head(before).1.split('/').any(site::token_like) {
        return Some("has a part that looks like a token or a key");
    }
    let secret = |p: &str| {
        let (name, value) = p.split_once('=').unwrap_or(("", p));
        crate::sheets::secret_column(name).is_some() || site::is_session_setting(name) || site::token_like(value)
    };
    after.split(['&', ';', '#', '?']).any(secret).then_some("has a query that names a key or holds one")
}

/// What is wrong with an address's shape, said after "the address": not one a person can connect.
fn url_shape(u: &str) -> Option<&'static str> {
    let u = u.trim();
    if u.chars().any(|c| c == '\\' || c.is_whitespace() || c.is_control()) {
        return Some("has a `\\`, a space or a control character in it");
    }
    if !site::is_full(u) {
        return Some("is not an https:// or http:// address, like `https://mcp.acme.example`");
    }
    let rest = &u[u.find("://").map_or(0, |i| i + 3)..];
    if rest.split(['/', '?', '#']).next().unwrap_or("").is_empty() {
        return Some("names no host, like `https://mcp.acme.example`");
    }
    None
}

/// A value of letters, `_` and `-` only, short, with no digit: a mode (`oauth`, `none`), never a secret.
fn plain_word(t: &str) -> bool {
    let t = t.trim();
    !t.is_empty() && t.chars().count() <= 24 && t.chars().all(|c| c.is_ascii_alphabetic() || c == '_' || c == '-')
}

/// A setting's value that is plainly a setting: a number with a unit or none (`30m`, `1800`, `15 min`, `PT30M`).
fn setting_value(t: &str) -> bool {
    let t = t.trim();
    let digits = t.trim_start_matches(|c: char| c.is_ascii_alphabetic()).trim_start();
    let unit = digits.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.').trim();
    !digits.is_empty() && digits.starts_with(|c: char| c.is_ascii_digit()) && unit.chars().count() <= 8 && unit.chars().all(|c| c.is_ascii_alphabetic())
}

/// A session-named setting whose name says a code itself (`pin`, `otp`, `passcode`, `cookie`, `csrf`, `sid`): its
/// value is that code, even when it is only digits.
fn names_a_code(key: &str) -> bool {
    let compact: String = key.chars().filter(char::is_ascii_alphanumeric).collect::<String>().to_ascii_lowercase();
    ["pin", "otp", "passcode", "code", "cookie", "csrf", "xsrf", "jwt", "sid", "sessid", "bearer", "magiclink"].iter().any(|w| compact.contains(w))
}

/// Whether a value under a session-named setting looks like the session itself (0.4.37 review: `session_timeout: 30m`
/// is a setting, not a session): a line that holds a secret, a word of letters and digits of 8 characters or more, or,
/// under a name that says a code (`pin`, `otp`), any value with a digit. Never for the name alone.
fn session_value(key: &str, v: &Yaml) -> bool {
    match v {
        Yaml::String(t) => {
            let t = t.trim();
            let code = names_a_code(key) && t.chars().any(|c| c.is_ascii_digit());
            let word = !t.contains(' ') && t.chars().count() >= 8 && t.chars().any(|c| c.is_ascii_digit()) && t.chars().any(|c| c.is_ascii_alphabetic());
            !t.is_empty() && !plain_word(t) && (code || (!setting_value(t) && (word || line_secret(t).is_some())))
        }
        Yaml::Number(_) => names_a_code(key),
        Yaml::Mapping(m) => m.iter().any(|(k, v)| session_value(&format!("{} {}", key, site::text(k).unwrap_or_default()), v)) || site::inner_secret(v).is_some(),
        Yaml::Sequence(items) => items.iter().any(|v| session_value(key, v)),
        Yaml::Tagged(t) => session_value(key, &t.value),
        _ => false,
    }
}

/// Why one of an MCP source's other settings looks like a key, a token or a session, if it does: its name or its value
/// (`sources::could_be_secret`), a session-named setting whose value looks like the session (`session_value`; a name
/// alone hides nothing here, unlike a website's), or anything inside it at any depth (`headers: { Authorization: … }`).
/// A value that names an environment variable is fine, as everywhere.
fn other_secret(key: &str, v: &Yaml) -> Option<String> {
    if crate::sources::env_name(key, v).is_some() {
        return None;
    }
    if let Some(why) = crate::sources::could_be_secret(key, v) {
        return Some(why.to_string());
    }
    if site::is_session_setting(key) && session_value(key, v) {
        return Some(site::SESSION_WHY.to_string());
    }
    match v {
        Yaml::String(t) => line_secret(t).map(String::from),
        Yaml::Mapping(_) | Yaml::Sequence(_) | Yaml::Tagged(_) => site::inner_secret(v),
        _ => None,
    }
}

/// Why a setting of an MCP source is never shown, if it isn't, by its own name: `url`, `connect` and `sign_in` by their
/// rules, anything else as `other_secret` says.
fn why_hidden(key: &str, v: &Yaml) -> Option<String> {
    let v = match v {
        Yaml::Tagged(t) => &t.value,
        v => v,
    };
    match (key, site::text(v)) {
        ("url", Some(u)) => url_hidden_why(&u).or_else(|| url_part_why(&u)).or_else(|| site::note_secret(&u).map(|_| "looks like it holds a secret")).map(String::from),
        ("connect", Some(t)) => line_secret(&t).map(String::from),
        ("sign_in", Some(t)) => site::note_secret(&t).map(String::from),
        ("url" | "connect" | "sign_in", None) => site::inner_secret(v).or_else(|| crate::sources::could_be_secret(key, v).map(String::from)),
        (k, _) => other_secret(k, v),
    }
}

/// Whether an MCP source's setting is never shown (for `sources::safe_config`): one that looks like a login, a key or a
/// token, or a `config:` map with one inside it. Always `false` on another kind of source.
pub fn hidden_setting(s: &SourceDef, key: &str) -> bool {
    let Some(v) = s.config.get(key).filter(|_| is_mcp(s)) else { return false };
    match (key, v) {
        ("config", Yaml::Mapping(m)) => m.iter().any(|(k, v)| why_hidden(&site::text(k).unwrap_or_default(), v).is_some()),
        _ => why_hidden(key, v).is_some(),
    }
}

/// How an MCP source is connected; `None` unless it is an MCP source.
pub fn read(s: &SourceDef) -> Option<Connect> {
    if !is_mcp(s) {
        return None;
    }
    let (mut url, mut url_hidden) = (None, false);
    if let Some((_, v)) = setting(s, "url") {
        match site::text(v) {
            Some(u) if url_hidden_why(&u).is_some() => url_hidden = true,
            Some(u) if url_shape(&u).is_none() => url = Some(site::shown(&site::clean_address(&u))),
            Some(_) => {}
            None => url_hidden = site::inner_secret(v).is_some(),
        }
    }
    let sign_in = setting(s, "sign_in").and_then(|(_, v)| site::text(v)).filter(|w| site::note_secret(w).is_none()).and_then(|w| word(&w)).unwrap_or("each_person");
    let (mut line, mut line_hidden) = (None, false);
    if let Some((_, v)) = setting(s, "connect") {
        match site::text(v) {
            Some(t) if line_secret(&t).is_some() => line_hidden = true,
            Some(t) => line = Some(t.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|l| !l.is_empty()),
            None => line_hidden = site::inner_secret(v).is_some(),
        }
    }
    let server = crate::sources::masked(&s.server).unwrap_or_default().trim().to_string();
    Some(Connect { connection: s.connection.clone(), server, url, url_hidden, sign_in, line, line_hidden })
}

/// What the AI tells the person when it doesn't have the server: where to connect it, how to sign in, and never with
/// another person's login.
fn words(c: &Connect) -> String {
    let name = if c.server.is_empty() { c.connection.as_str() } else { c.server.as_str() };
    let at = match &c.url {
        Some(u) => format!("connect it at {}", u),
        None => format!("connect the `{}` MCP", name),
    };
    let mut w = match c.sign_in {
        "shared" => format!("If you don't have `{}`, ask the person to {}. Everyone signs in to it with one shared account, so it can't tell who asked. Never ask for that account's login in the chat.", name, at),
        "none" => format!("If you don't have `{}`, ask the person to {}. It needs no sign-in.", name, at),
        _ => format!("If you don't have `{}`, ask the person to {} and sign in as themselves. Don't use another person's login.", name, at),
    };
    if c.url_hidden {
        w.push_str(" Its address isn't shown here, as it looks like it holds a login or a secret: ask the person where to connect it.");
    }
    if let Some(l) = &c.line {
        let end = if l.ends_with(['.', '!', '?']) { "" } else { "." };
        w.push_str(&format!(" To connect it: {}{}", l, end));
    }
    w
}

/// The `connect` block of one MCP source: `{server, url, sign_in, words}`, the address left out when it is missing or
/// hidden (then `url_hidden: true`), and `connect_hidden: true` when the line is not shown.
pub fn block(c: &Connect) -> Json {
    let mut j = json!({ "server": c.server });
    if let Some(u) = &c.url {
        j["url"] = json!(u);
    } else if c.url_hidden {
        j["url_hidden"] = json!(true);
    }
    j["sign_in"] = json!(c.sign_in);
    if c.line_hidden {
        j["connect_hidden"] = json!(true);
    }
    j["words"] = json!(words(c));
    j
}

/// The `connect` block every recipe on an MCP source carries (`where_is`, `describe`, `can_answer`, a known question's
/// steps): `None` when `connection` names no MCP source in this space. A key reads only its own spaces' sources, so a
/// source in a space it can't read never reaches it.
pub fn connect_block(ont: &Ontology, connection: &str) -> Option<Json> {
    ont.sources.get(connection.trim()).and_then(read).map(|c| block(&c))
}

// ---------------------------------------------------------------------------
// W198, W158 and W130
// ---------------------------------------------------------------------------

/// W198 and W158 for every MCP source, as (code, file, connection, sentence), never saying a value that could be a
/// secret: a shared sign-in (W198); a `sign_in` that is not one of the three words, a `url` that is not an address, or
/// a `connect` that is not text (W158).
pub fn problems(ont: &Ontology) -> Vec<(&'static str, String, String, String)> {
    let mut out = Vec::new();
    for s in ont.sources.values().filter(|s| is_mcp(s)) {
        let c = &s.connection;
        let mut say = |code: &'static str, msg: String| out.push((code, s.file.clone(), c.clone(), msg));
        if let Some((name, v)) = setting(s, "sign_in") {
            match site::text(v) {
                Some(w) if w.is_empty() || site::note_secret(&w).is_some() => {}
                Some(w) => match word(&w) {
                    Some("shared") => say("W198", format!("`{}` is shared: everyone reads as one account, so the server can't tell who asked, and its own access rules see one person. Use `sign_in: each_person` if each person can sign in.", c)),
                    Some(_) => {}
                    None => {
                        let shown = if site::sayable(&w) && w.chars().count() <= 40 { format!(" is `{}`, which", w) } else { String::new() };
                        say("W158", format!("source `{}`: `{}`{} is not one of each_person, shared, none; it is kept as written, and answers read it as each_person", c, name, shown));
                    }
                },
                None if site::inner_secret(v).is_some() => {}
                None => say("W158", format!("source `{}`: `{}` is one word, each_person, shared or none; answers read it as each_person", c, name)),
            }
        }
        if let Some((name, v)) = setting(s, "url") {
            match site::text(v) {
                Some(u) if url_hidden_why(&u).is_some() => {}
                Some(u) => {
                    if let Some(why) = url_shape(&u) {
                        say("W158", format!("source `{}`: `{}` {}; answers leave it out", c, name, why));
                    }
                }
                None if site::inner_secret(v).is_some() => {}
                None => say("W158", format!("source `{}`: `{}` is the address a person connects, written as text, like `url: https://mcp.acme.example`; answers leave it out", c, name)),
            }
        }
        if let Some((name, v)) = setting(s, "connect") {
            if site::text(v).is_none() && site::inner_secret(v).is_none() {
                say("W158", format!("source `{}`: `{}` is one line of plain words, written as text; answers leave it out", c, name));
            }
        }
    }
    out
}

/// W130 for every MCP source's settings, as (file, connection, sentence), never saying a value: an address with a login
/// or a part that looks like a token or a key, a `connect` line or a `sign_in` that looks like a secret, and any other
/// setting that looks like a key, a token or a session. `sources::warnings` leaves an MCP source's settings to this.
pub fn secret_problems(ont: &Ontology) -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    for s in ont.sources.values().filter(|s| is_mcp(s)) {
        let c = &s.connection;
        for (name, key, v) in entries(s) {
            let Some(why) = why_hidden(&key, v) else { continue };
            let sentence = match (key.as_str(), site::text(v)) {
                ("url", Some(u)) if url_hidden_why(&u).is_none() => format!("source `{}`: `{}` {}. Answers give the address without that part, but it is in the file: take it out; each person signs in in their own AI app", c, name, why),
                ("url", Some(_)) => format!("source `{}`: `{}` {}. Lorefile never shows the address, nor keeps a login: give the server's address alone; each person signs in in their own AI app", c, name, why),
                _ => format!("source `{}`: the setting `{}` {}. {}", c, name, why, TAKE_IT_OUT),
            };
            out.push((s.file.clone(), c.clone(), sentence));
        }
    }
    out
}

// ---------------------------------------------------------------------------
// The ops' refusals (`add_source`, `set_source_info`), before anything is queued.
// None of them says back the value it judges: it could be a secret.
// ---------------------------------------------------------------------------

/// The server's address: one a person can connect, with no login and nothing that looks like a key or a token.
pub fn url_refusal(url: &str) -> Option<String> {
    let u = url.trim();
    if url_hidden_why(u).is_some() || url_part_why(u).is_some() || site::note_secret(u).is_some() {
        return Some(format!("the server's address looks like it holds a login or a key. {}", NEVER_KEPT));
    }
    url_shape(u).map(|why| format!("the server's address {}", why))
}

/// `sign_in`: one of the three words.
pub fn sign_in_refusal(w: &str) -> Option<String> {
    if site::note_secret(w).is_some() {
        return Some(format!("`sign_in` looks like it holds a secret. {}", NEVER_KEPT));
    }
    word(w).is_none().then(|| "`sign_in` is one of each_person (each person signs in as themselves), shared (one account for everyone) or none (a public server)".to_string())
}

/// `connect`: one line of plain words, at most 300 characters, with nothing that looks like a secret.
pub fn connect_refusal(line: &str) -> Option<String> {
    let l = line.trim();
    if l.is_empty() {
        return Some("`connect` is one line saying how a person connects the server; this one is empty".to_string());
    }
    if l.chars().any(char::is_control) {
        return Some("`connect` is one line; say it in a sentence or two".to_string());
    }
    let n = l.chars().count();
    if n > 300 {
        return Some(format!("`connect` is at most 300 characters; this one has {}: say it shorter", n));
    }
    line_secret(l).map(|_| format!("`connect` looks like it holds a password, a key or a token. {}", NEVER_KEPT))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn src(yaml: &str) -> SourceDef {
        serde_yaml::from_str(yaml).unwrap()
    }

    #[test]
    fn the_three_settings_are_read_at_the_top_or_under_config() {
        let s = src("connection: acme-platform\nkind: mcp\nserver: acme-platform\nurl: https://mcp.acme.example/?ref=x#top\nsign_in: Each person\nconnect: Add a connector,\n  then sign in\n");
        let c = read(&s).unwrap();
        assert_eq!(c.url.as_deref(), Some("https://mcp.acme.example"));
        assert_eq!((c.sign_in, c.line.as_deref()), ("each_person", Some("Add a connector, then sign in")));
        let s = src("connection: p\nkind: mcp\nserver: p\nconfig:\n  url: https://mcp.acme.example\n  sign_in: none\n");
        let c = read(&s).unwrap();
        assert_eq!((c.url.as_deref(), c.sign_in), (Some("https://mcp.acme.example"), "none"));
        // nothing set: each person, no address
        let c = read(&src("connection: p\nkind: mcp\nserver: p\n")).unwrap();
        assert_eq!((c.url.as_deref(), c.sign_in, c.url_hidden), (None, "each_person", false));
        assert!(block(&c)["words"].as_str().unwrap().contains("connect the `p` MCP and sign in as themselves"));
        assert!(read(&src("connection: w\nkind: website\nurl: https://x.example\n")).is_none());
    }

    #[test]
    fn a_login_or_a_key_is_never_shown_and_a_token_in_the_path_is_masked() {
        let s = src("connection: p\nkind: mcp\nserver: p\nurl: https://sam:hunter2@mcp.acme.example\n");
        let c = read(&s).unwrap();
        assert!(c.url.is_none() && c.url_hidden && hidden_setting(&s, "url"));
        let s = src("connection: p\nkind: mcp\nserver: p\nurl: https://mcp.acme.example/k/AbCdEf0123456789GhIjKl\n");
        let c = read(&s).unwrap();
        assert_eq!(c.url.as_deref(), Some("https://mcp.acme.example/k/***"));
        assert!(hidden_setting(&s, "url"));
        assert!(url_part_why("https://mcp.acme.example/sse?api_key=abc").is_some());
        assert!(url_part_why("https://mcp.acme.example/sse?region=eu").is_none());
        // a mode is not a secret; a header is
        assert!(other_secret("auth", &Yaml::String("oauth".into())).is_none());
        assert!(other_secret("headers", &serde_yaml::from_str("{ Authorization: Bearer abc123 }").unwrap()).is_some());
        assert!(other_secret("transport", &Yaml::String("http".into())).is_none());
    }

    /// 0.4.37 review (S1, E1, and a note): every shape a credential is pasted in, and a login however the address
    /// before it starts.
    #[test]
    fn a_connect_line_is_read_word_by_word_and_a_login_wherever_the_host_starts() {
        for line in [
            "Send header Authorization: Basic c2FtOmh1bnRlcjJCQVNFNjQ=",
            "Authorization: Bearer abc123def456ghi",
            "Use Bearer Tk9x2LmQ7vR4",
            "X-API-Key: 9f8e7d6c5b4a",
            "Use the header X-Acme-Key:9f8e7d6c5b4a",
            "Set your token to tok_live_83hd8shd",
            "Use key=ab12cd34ef56gh78 in the URL",
            "client_secret 8d9f7a6b5c4d3e2f1a0b",
            "Add https://mcp.acme.example/k/AbCdEf0123456789GhIjKl as a connector",
            "Add mcp.acme.example/k/AbCdEf0123456789GhIjKl as a connector",
            "Use AbCdEf0123456789GhIjKl as the key",
            "Go to //sam:Hunter2Pass@mcp.acme.example",
            "Use %73%6B%5F%6C%69%76%65%5F%61%62%63 as the key",
            "Use%20key%3Dab12cd34ef56gh78",
        ] {
            assert!(line_secret(line).is_some(), "{}", line);
            assert!(connect_refusal(line).is_some_and(|e| e.contains("never keeps")), "{}", line);
        }
        for line in [
            "In your AI app add a connector with this address, then sign in with your own Acme account.",
            "Use your own API key from Settings › API keys.",
            "Set your token to expire in 30 days.",
            "Authorization is handled by Acme: sign in with Google (SSO, 2FA).",
            "Add Bearer Token auth with your own token, or ${ACME_TOKEN} in your app.",
            "Send key:value pairs only in your own app; email support@acme.example for access.",
        ] {
            assert!(line_secret(line).is_none(), "{}: {:?}", line, line_secret(line));
        }
        for u in ["//sam:pw1@mcp.acme.example/sse", "https:/\\sam:pw1@mcp.acme.example", "https:///sam:pw1@mcp.acme.example", "https://sam%3Apw1%40mcp.acme.example", "sam:pw1@mcp.acme.example"] {
            assert_eq!(url_hidden_why(u), Some("has a login before the host"), "{}", u);
        }
        for u in ["https://mcp.acme.example/@acme/sse", "https://mcp.acme.example:8443/sse", "mcp.acme.example:8443"] {
            assert_eq!(url_hidden_why(u), None, "{}", u);
        }
    }

    /// 0.4.37 review: a setting named like a session is judged by its value on an MCP source.
    #[test]
    fn a_session_setting_is_hidden_for_its_value_never_its_name_alone() {
        for (k, v) in [("session_timeout", "30m"), ("refresh", "15 min"), ("session_ttl", "PT30M"), ("auth", "oauth"), ("session_mode", "per-user")] {
            assert!(other_secret(k, &Yaml::String(v.into())).is_none(), "{}: {}", k, v);
        }
        assert!(other_secret("session_length", &serde_yaml::from_str("1800").unwrap()).is_none());
        for (k, v) in [("session_id", "8f7d6c5b4a39e2d1"), ("cookie", "sid=abc123"), ("authorization", "Bearer Zx81Qw72Er63"), ("otp_code", "4471")] {
            assert!(other_secret(k, &Yaml::String(v.into())).is_some(), "{}: {}", k, v);
        }
        assert!(other_secret("pin", &serde_yaml::from_str("4471").unwrap()).is_some());
        assert!(other_secret("session", &serde_yaml::from_str("{ timeout: 30m }").unwrap()).is_none());
        assert!(other_secret("auth", &serde_yaml::from_str("{ type: bearer, token: abc }").unwrap()).is_some());
    }

    #[test]
    fn the_ops_refuse_a_secret_and_a_wrong_word() {
        assert!(url_refusal("https://mcp.acme.example").is_none());
        assert!(url_refusal("https://sam@mcp.acme.example").unwrap().contains("Lorefile never keeps a key or a token"));
        assert!(url_refusal("mcp.acme.example").unwrap().contains("not an https://"));
        assert!(sign_in_refusal("shared").is_none() && sign_in_refusal("everyone").is_some());
        assert!(connect_refusal("Add a connector with this address, then sign in with your own Acme account.").is_none());
        assert!(connect_refusal("The password is hunter2").unwrap().contains("never keeps"));
    }
}
