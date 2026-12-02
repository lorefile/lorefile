//! Websites as a source kind (#10, specs/2026-12-02-format-4-agent-features.md, Step B). A source
//! with `kind: website` keeps four settings in its open `config` map (`url`, `account`, `pages`,
//! `notes`), so no key is new: a format-4 copy that doesn't know the kind keeps them with W138.
//! This module reads them into a site, matches an address against the pages' patterns (`*` is one
//! path segment, `**` any number), drops an address's query before anything else, and says what
//! is not shaped right (W158). Lorefile never opens, reads or signs in to a site.
//!
//! Nothing that looks like a login, a session or a secret is ever shown: an account or a page that
//! does is left out of the site and marked hidden, every address is cleaned (`clean_address`) and
//! masked (`shown`) before it is printed, and a website's other settings are checked at any depth
//! (`hidden_setting`).

use crate::ontology::Ontology;
use crate::schema::SourceDef;
use serde_json::{json, Map, Value as Json};
use serde_yaml::Value as Yaml;

/// One page of a site: its name (what a binding's `table:` says) and its pattern as written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    pub name: String,
    pub pattern: String,
}

/// A website source's four settings, read from its `config` map, with whatever looks like a
/// login or a secret left out and marked hidden.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Site {
    pub connection: String,
    /// The site's address, cleaned (`clean_address`: no login, query or fragment); "" when missing.
    pub url: String,
    /// The name the site shows when signed in; `None` when missing or hidden.
    pub account: Option<String>,
    /// The account is not shown: it has an `@`, a `?` or a `#`, or looks like a secret.
    pub account_hidden: bool,
    /// In file order; entries that aren't name → text are left out (W158), and so are hidden ones.
    pub pages: Vec<Page>,
    /// The pages not shown, by name: a pattern with a login, a `?`, `#` or `;`, or a part that
    /// looks like a secret. A name that can't be said back is given as `(page 3)`, its place.
    pub pages_hidden: Vec<String>,
    /// One-line texts in order; others are left out (W158). Empty when hidden.
    pub notes: Vec<String>,
    /// A note looks like it holds a secret: agents get no notes at all (W130).
    pub notes_hidden: bool,
    pub file: String,
}

/// Is this a website source? Its kind is `website`, in any case.
pub fn is_website(s: &SourceDef) -> bool {
    s.kind.trim().eq_ignore_ascii_case("website")
}

/// A setting's value as text, when it is a plain one (a string, a number or a yes/no).
fn text(v: &Yaml) -> Option<String> {
    match v {
        Yaml::String(s) => Some(s.trim().to_string()),
        Yaml::Number(n) => Some(n.to_string()),
        Yaml::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

/// A note that can be shown: not blank, and on one line.
fn one_line(n: &str) -> bool {
    !n.trim().is_empty() && !n.contains(['\n', '\r'])
}

/// The site a source describes; `None` unless it is a website source.
pub fn read(s: &SourceDef) -> Option<Site> {
    if !is_website(s) {
        return None;
    }
    let setting = |k: &str| s.config.get(k);
    let url = setting("url").and_then(text).map(|u| clean_address(&u)).unwrap_or_default();
    let (account, account_hidden) = match setting("account").and_then(text).filter(|a| !a.is_empty()) {
        Some(a) if account_secret(&a) => (None, true),
        other => (other, false),
    };
    let (mut pages, mut pages_hidden) = (Vec::new(), Vec::new());
    if let Some(Yaml::Mapping(m)) = setting("pages") {
        for (i, (k, v)) in m.iter().enumerate() {
            let (Some(name), Some(pattern)) = (k.as_str(), v.as_str()) else { continue };
            if !sayable(name) {
                pages_hidden.push(format!("(page {})", i + 1));
            } else if pattern_secret(pattern).is_some() {
                pages_hidden.push(name.to_string());
            } else {
                pages.push(Page { name: name.to_string(), pattern: pattern.trim().to_string() });
            }
        }
    }
    let notes_hidden = note_texts(s).iter().any(|(_, n)| note_secret(n).is_some());
    let notes = match setting("notes") {
        Some(Yaml::Sequence(items)) if !notes_hidden => items.iter().filter_map(Yaml::as_str).filter(|n| one_line(n)).map(|n| n.trim().to_string()).collect(),
        _ => Vec::new(),
    };
    Some(Site { connection: s.connection.clone(), url, account, account_hidden, pages, pages_hidden, notes, notes_hidden, file: s.file.clone() })
}

/// Every website source, in file order.
pub fn sites(ont: &Ontology) -> Vec<Site> {
    ont.sources.values().filter_map(read).collect()
}

/// Every text written under `notes`, with its place in the list (from 1), shown or not: a lone
/// text instead of a list counts too, so a secret in it is still found.
fn note_texts(s: &SourceDef) -> Vec<(usize, String)> {
    match s.config.get("notes") {
        Some(Yaml::Sequence(items)) => items.iter().enumerate().filter_map(|(i, n)| n.as_str().map(|t| (i + 1, t.to_string()))).collect(),
        Some(Yaml::String(one)) => vec![(1, one.clone())],
        _ => Vec::new(),
    }
}

impl Site {
    /// The page a binding's `table:` names, by its exact name (hidden pages are not here).
    pub fn page(&self, name: &str) -> Option<&Page> {
        self.pages.iter().find(|p| p.name == name)
    }

    /// The shown pages' names.
    pub fn page_names(&self) -> Vec<String> {
        self.pages.iter().map(|p| p.name.clone()).collect()
    }

    /// Whether the site has a page of this name, shown or hidden.
    fn has_page(&self, name: &str) -> bool {
        self.page(name).is_some() || self.pages_hidden.iter().any(|h| h == name)
    }

    /// The site's address as answers show it: cleaned and masked; "" when it has none.
    pub fn base(&self) -> String {
        shown(&self.url)
    }

    /// The full address of a page, wildcards and all, cleaned and masked: the site's address and
    /// the path, or the pattern itself when it is a full address on a host of the site. `None` for
    /// a path on a site with no `url`: there is no address to give.
    pub fn address(&self, page: &Page) -> Option<String> {
        let p = page.pattern.trim();
        let full = if is_full(p) {
            clean_address(p)
        } else if self.url.is_empty() {
            return None;
        } else if p.starts_with('/') {
            format!("{}{}", self.url, p)
        } else {
            format!("{}/{}", self.url, p)
        };
        Some(shown(&full))
    }

    /// Where an agent opens the page: the address up to its first wildcard
    /// (`https://social.example/acme/posts/` for `/acme/posts/*`), or the whole address when the
    /// pattern has none.
    pub fn open(&self, page: &Page) -> Option<String> {
        let a = self.address(page)?;
        let (head, path) = split_head(&a);
        let mut out = head.to_string();
        for seg in path.split('/').skip(1) {
            out.push('/');
            if is_wild(seg) {
                return Some(out);
            }
            out.push_str(seg);
        }
        Some(out)
    }

    /// The entities bound to this page, then its metrics (`metric reach`): an entity's own
    /// binding or a copy of its rows, a metric's source or one of its variants'.
    pub fn holds(&self, ont: &Ontology, page: &str) -> Vec<String> {
        let here = |c: &str, t: &str| c == self.connection && t.trim() == page;
        let mut out = Vec::new();
        for t in ont.types.values() {
            if t.source.as_ref().is_some_and(|b| here(&b.connection, &b.table)) || t.copies.iter().any(|c| here(&c.connection, &c.table)) {
                out.push(t.name.clone());
            }
        }
        for m in ont.metrics.values() {
            if m.source.as_ref().is_some_and(|b| here(&b.connection, &b.table)) || m.variants.iter().any(|v| here(&v.source.connection, &v.source.table)) {
                out.push(format!("metric {}", m.name));
            }
        }
        out
    }
}

// ---------------------------------------------------------------------------
// Addresses and patterns: plain segment walks, no regular expressions
// ---------------------------------------------------------------------------

/// The address with everything from `?` or `#` dropped (done before anything else: never
/// matched, echoed or logged), then read the way a browser does: `\` is `/`, a login before the
/// host is dropped, the default port (`:443`, `:80`) is no port, `.` and `..` are resolved, a
/// segment ends at `;` (`;jsessionid=…` is no part of the page), and a trailing `/` is dropped.
/// The scheme and the host are lower-cased; the path keeps its case.
pub fn clean_address(url: &str) -> String {
    // the query and the fragment go first: they can carry a session or a person's details
    let cut = url.find(['?', '#']).map_or(url, |i| &url[..i]).trim().replace('\\', "/");
    let (scheme, rest) = match cut.find("://") {
        Some(i) => (cut[..i].to_ascii_lowercase(), &cut[i + 3..]),
        None => (String::new(), cut.as_str()),
    };
    let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
    // `user:password@host`: the login is never kept, shown or matched
    let mut host = authority.rsplit_once('@').map_or(authority, |(_, h)| h).to_lowercase();
    let default = match scheme.as_str() {
        "https" => ":443",
        "http" => ":80",
        _ => "",
    };
    if let Some(h) = host.strip_suffix(default).filter(|_| !default.is_empty()) {
        host = h.to_string();
    }
    let head = if scheme.is_empty() { host } else { format!("{}://{}", scheme, host) };
    let segs = path_segs(path);
    if segs.is_empty() {
        head
    } else {
        format!("{}/{}", head, segs.join("/"))
    }
}

/// `https://` or `http://`, in any case: a full address rather than a path. Both are one rule,
/// in W158 and in the matcher alike: the scheme is never compared.
fn is_full(p: &str) -> bool {
    let low = p.trim_start().to_ascii_lowercase();
    low.starts_with("https://") || low.starts_with("http://")
}

/// A cleaned address split up: the host, and the path's segments.
struct Parts {
    host: String,
    segs: Vec<String>,
}

/// The scheme and host of an address, and the path after them (starting with `/`).
fn split_head(clean: &str) -> (&str, &str) {
    let start = clean.find("://").map_or(0, |i| i + 3);
    match clean[start..].find('/') {
        Some(i) => clean.split_at(start + i),
        None => (clean, ""),
    }
}

/// A path's segments as a browser reads them: from `?` or `#` on ignored, each segment cut at
/// `;`, empty and `.` segments dropped, `..` taking the one before it away.
fn path_segs(path: &str) -> Vec<String> {
    let path = path.find(['?', '#']).map_or(path, |i| &path[..i]);
    let mut out: Vec<String> = Vec::new();
    for raw in path.split('/') {
        let seg = raw.split(';').next().unwrap_or("");
        match seg.to_ascii_lowercase().as_str() {
            "" | "." | "%2e" => {}
            ".." | ".%2e" | "%2e." | "%2e%2e" => {
                out.pop();
            }
            _ => out.push(seg.to_string()),
        }
    }
    out
}

/// A `.` or `..` segment, written plainly or as `%2e`: in a pattern or a site's address, W158.
fn has_dot_segment(p: &str) -> bool {
    let (_, path) = if is_full(p) { split_head(p) } else { ("", p) };
    path.split('/').any(|s| matches!(s.to_ascii_lowercase().as_str(), "." | ".." | "%2e" | ".%2e" | "%2e." | "%2e%2e"))
}

/// A cleaned address as host and segments; the scheme is ignored.
fn parts(clean: &str) -> Parts {
    let (head, path) = split_head(clean);
    let host = head.find("://").map_or(head, |i| &head[i + 3..]).to_string();
    Parts { host, segs: path_segs(path) }
}

/// Whether a host is the site's own or a sub-domain of it (`studio.social.example` is on
/// `social.example`; `social.example.evil.example` is not).
fn on_site(site_host: &str, host: &str) -> bool {
    !site_host.is_empty() && (host == site_host || host.strip_suffix(site_host).is_some_and(|rest| rest.len() > 1 && rest.ends_with('.')))
}

/// A pattern as host and segments: a path joined to the site's address (and any path it has),
/// or a full address on the site's host or a sub-domain of it. `None` for anything else, which
/// covers nothing (and is W158): a pattern that is neither, one on another site, one with `.` or
/// `..`, a `\` or a login, or any pattern on a site with no address.
fn pattern_parts(site: &Site, pattern: &str) -> Option<Parts> {
    let p = pattern.trim();
    let mut base = parts(&site.url);
    if base.host.is_empty() || has_dot_segment(p) || p.contains('\\') {
        return None;
    }
    if is_full(p) {
        if split_head(p).0.contains('@') {
            return None;
        }
        let pp = parts(&clean_address(p));
        return on_site(&base.host, &pp.host).then_some(pp);
    }
    if !p.starts_with('/') {
        return None;
    }
    base.segs.extend(path_segs(p));
    Some(base)
}

fn is_wild(seg: &str) -> bool {
    seg == "*" || seg == "**"
}

/// Whether the pattern's segments cover the address's: `*` is exactly one segment, `**` any
/// number of them, zero included (so `/acme/inbox/**` covers `/acme/inbox` itself), anything else
/// that segment exactly, case kept. A walk over both lists, one pattern segment at a time, so many
/// `**` in a row cost no more than one.
fn segs_match(pat: &[String], addr: &[String]) -> bool {
    // ok[j]: the pattern so far covers the first j segments of the address
    let mut ok = vec![false; addr.len() + 1];
    ok[0] = true;
    for p in pat {
        let mut next = vec![false; addr.len() + 1];
        if p == "**" {
            let mut any = false;
            for (n, o) in next.iter_mut().zip(ok.iter()) {
                any |= *o;
                *n = any;
            }
        } else {
            for (j, a) in addr.iter().enumerate() {
                next[j + 1] = ok[j] && (p == "*" || p == a);
            }
        }
        ok = next;
    }
    ok[addr.len()]
}

/// Whether `pattern` (as written in `pages:`) covers `address` on `site`. The host is compared
/// without case, the path with it; the scheme, the query, the fragment and a trailing `/` are
/// ignored. (`url_answer` ranks every page at once; the tests read the glob rules through this.)
#[cfg(test)]
pub fn covers(site: &Site, pattern: &str, address: &str) -> bool {
    let a = parts(&clean_address(address));
    pattern_parts(site, pattern).is_some_and(|p| p.host == a.host && segs_match(&p.segs, &a.segs))
}

/// What a pattern wins by: the length of its fixed start (the host and each `/segment` before the
/// first wildcard), then whether it has no wildcard at all, so `/acme/inbox` beats
/// `/acme/inbox/**` on the address `/acme/inbox`.
fn rank(p: &Parts) -> (usize, bool) {
    let fixed = p.host.chars().count() + p.segs.iter().take_while(|s| !is_wild(s)).map(|s| s.chars().count() + 1).sum::<usize>();
    (fixed, !p.segs.iter().any(|s| is_wild(s)))
}

/// Every (site, page) covering the address with its rank, best first.
fn ranked<'a>(sites: &'a [Site], address: &str) -> Vec<((usize, bool), &'a Site, &'a Page)> {
    let a = parts(&clean_address(address));
    let mut out = Vec::new();
    for site in sites {
        for page in &site.pages {
            if let Some(p) = pattern_parts(site, &page.pattern).filter(|p| p.host == a.host && segs_match(&p.segs, &a.segs)) {
                out.push((rank(&p), site, page));
            }
        }
    }
    // a stable sort: equals keep file order, the source written first, then its page written first
    out.sort_by_key(|x| std::cmp::Reverse(x.0));
    out
}

/// Every (site, page) covering the address, best first: the longer fixed start wins, a tie goes
/// to the one written first (and, across sources, the source written first). The tests' view of
/// `ranked`, which `url_answer` uses.
#[cfg(test)]
pub fn lookup<'a>(sites: &'a [Site], address: &str) -> Vec<(&'a Site, &'a Page)> {
    ranked(sites, address).into_iter().map(|(_, s, p)| (s, p)).collect()
}

/// A part of an address that could be a token, a session or a code: a run of 20 or more letters
/// and digits with a digit in it (a reset link's code, hex included), what the setting check
/// flags, or a `name=value` (plainly or as `%3D`).
fn token_like(seg: &str) -> bool {
    let low = seg.to_ascii_lowercase();
    seg.split(|c: char| !c.is_ascii_alphanumeric()).any(|run| run.len() >= 20 && run.chars().any(|c| c.is_ascii_digit()))
        || crate::sheets::secret_value(seg).is_some()
        || seg.contains('=')
        || ["%3d", "%3f", "%23", "%26", "%3b"].iter().any(|e| low.contains(e))
}

/// An address as an answer shows it: each part of the path that could be a token is `***`.
fn shown(addr: &str) -> String {
    let (head, path) = split_head(addr);
    let segs: Vec<&str> = path.split('/').map(|s| if token_like(s) { "***" } else { s }).collect();
    format!("{}{}", head, segs.join("/"))
}

/// A pattern as an answer shows it: a full address cleaned and masked, a path masked.
fn pattern_shown(p: &str) -> String {
    if is_full(p) {
        shown(&clean_address(p))
    } else {
        shown(p)
    }
}

// ---------------------------------------------------------------------------
// What looks like a login, a session or a secret
// ---------------------------------------------------------------------------

/// Parts of a setting's name that name a session, a cookie or a one-time code wherever they are,
/// read with the separators and case taken out (`Set-Cookie`, `PHPSESSID`, `storage_state`).
const SESSION_PARTS: [&str; 15] = ["cookie", "session", "sessid", "passcode", "csrf", "xsrf", "bearer", "jwt", "authorization", "recoverycode", "backupcode", "storagestate", "magiclink", "onetimecode", "totp"];

/// Short words that name one only as a whole word of the name (`sid` and `pin`, not `side` or
/// `pinned`; `auth`, not `author`).
const SESSION_WORDS: [&str; 7] = ["sid", "otp", "mfa", "2fa", "pin", "auth", "refresh"];

/// What W130 says of a setting named like a session.
const SESSION_WHY: &str = "is named like a session (a cookie, a session, a sign-in header or a one-time code)";

/// A name's words: split at anything but a letter or a digit, and where a capital follows a small
/// letter (`sessionId` is `session`, `id`), all lower case.
fn name_words(name: &str) -> Vec<String> {
    let (mut words, mut cur, mut prev_small) = (Vec::new(), String::new(), false);
    for c in name.chars() {
        if !c.is_ascii_alphanumeric() {
            if !cur.is_empty() {
                words.push(std::mem::take(&mut cur));
            }
            prev_small = false;
            continue;
        }
        if c.is_ascii_uppercase() && prev_small {
            words.push(std::mem::take(&mut cur));
        }
        prev_small = c.is_ascii_lowercase() || c.is_ascii_digit();
        cur.push(c.to_ascii_lowercase());
    }
    if !cur.is_empty() {
        words.push(cur);
    }
    words
}

/// Whether a setting is named like a session, anywhere in its name, in any case or separator:
/// `cookie`, `Set-Cookie`, `sessionId`, `jsessionid`, `PHPSESSID`, `sid`, `otp_code`, `mfa`, `2fa`,
/// `passcode`, `csrf`, `xsrf`, `bearer`, `jwt`, `authorization`, `auth`, `refresh`, `pin`,
/// `recovery_codes`, `backup_codes`, `storage_state`, `magic_link` … (`session_timeout` too: on a
/// website source, hiding a harmless setting costs less than showing a session).
pub fn is_session_setting(key: &str) -> bool {
    let compact: String = key.chars().filter(char::is_ascii_alphanumeric).collect::<String>().to_ascii_lowercase();
    SESSION_PARTS.iter().any(|p| compact.contains(p)) || name_words(key).iter().any(|w| SESSION_WORDS.contains(&w.as_str()) || w.starts_with("otp"))
}

/// A text that names a session, a cookie or a sign-in header in one of its words
/// (`Authorization: Bearer …`, `cookie sid=…`): for a website's other settings, not for notes.
fn session_text(t: &str) -> bool {
    t.split_whitespace().any(|w| is_session_setting(w.trim_matches(|c: char| !c.is_alphanumeric())))
}

/// The words that say a password follows, whatever it is.
const PASSWORD_WORDS: [&str; 5] = ["password", "passwd", "pwd", "passcode", "passphrase"];
/// The words that say a code follows, when it has a digit in it.
const CODE_WORDS: [&str; 7] = ["code", "pin", "otp", "totp", "token", "secret", "sid"];
/// Words after "password is" that are not the password ("the password is in the vault").
const NOT_A_VALUE: [&str; 40] = [
    "in", "on", "at", "the", "a", "an", "not", "never", "kept", "stored", "saved", "managed", "required", "needed", "set", "changed", "reset", "wrong", "correct", "incorrect", "shown", "hidden",
    "asked", "sent", "your", "their", "our", "same", "different", "expired", "here", "there", "with", "by", "from", "under", "elsewhere", "private", "see", "ask",
];
const SAYS_SECRET: &str = "says a password or a code";
const WRAP: &[char] = &['"', '\'', '`', '(', ')', '[', ']', '{', '}', '<', '>', ',', ';', '.', '!'];

/// Why a note (or any text) looks like it holds a secret, if it does: the setting check
/// (`sheets::secret_value`) over the whole text and each word; a session or secret name with its
/// value (`sid=…`, `password: …`); a password word and what follows ("The password is hunter2",
/// "passcode 4471"); a code word and a value with a digit ("the code is 493817", "code 9911").
pub fn note_secret(note: &str) -> Option<&'static str> {
    if let Some(why) = crate::sheets::secret_value(note) {
        return Some(why);
    }
    let raw: Vec<&str> = note.split_whitespace().collect();
    for w in &raw {
        let t = w.trim_matches(WRAP);
        if let Some(why) = crate::sheets::secret_value(t) {
            return Some(why);
        }
        if let Some((name, value)) = t.split_once('=') {
            if !value.is_empty() && !name.eq_ignore_ascii_case("key") && (is_session_setting(name) || crate::sheets::secret_column(name).is_some()) {
                return Some(SAYS_SECRET);
            }
        }
    }
    let words: Vec<String> = raw.iter().map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase()).collect();
    for (i, w) in words.iter().enumerate() {
        let (password, code) = (PASSWORD_WORDS.contains(&w.as_str()), CODE_WORDS.contains(&w.as_str()));
        if !password && !code {
            continue;
        }
        // `password: x`, `password = x`, `password is x`
        let mut linked = raw[i].ends_with(':') || raw[i].ends_with('=');
        let mut j = i + 1;
        if words.get(j).is_some_and(|n| matches!(n.as_str(), "is" | "was" | "")) {
            linked = true;
            j += 1;
        }
        let Some(value) = words.get(j).filter(|v| !v.is_empty() && !NOT_A_VALUE.contains(&v.as_str())) else { continue };
        let digit = value.chars().any(|c| c.is_ascii_digit());
        if (password && (linked || digit)) || (code && digit && value.chars().count() >= 4) {
            return Some(SAYS_SECRET);
        }
    }
    None
}

/// Why something inside a setting looks like a session or a secret, at any depth: a key named
/// like one (a session's name, or `password`, `token`, `key` …), or a text that says one.
fn inner_secret(v: &Yaml) -> Option<String> {
    match v {
        Yaml::Mapping(m) => m.iter().find_map(|(k, v)| {
            let name = text(k).unwrap_or_default();
            let why = if is_session_setting(&name) { Some(SESSION_WHY.to_string()) } else { crate::sheets::secret_column(&name).map(String::from) }.or_else(|| inner_secret(v))?;
            Some(if sayable(&name) { format!("has `{}` inside it, which {}", name, why) } else { format!("has a part inside it that {}", why) })
        }),
        Yaml::Sequence(items) => items.iter().find_map(inner_secret),
        Yaml::String(t) => note_secret(t).map(|w| format!("holds text that {}", w)).or_else(|| session_text(t).then(|| "holds text that names a session, a cookie or a sign-in header".to_string())),
        Yaml::Tagged(t) => inner_secret(&t.value),
        _ => None,
    }
}

/// Why one of a website's other settings looks like a session or a secret: its name, or anything
/// inside it at any depth. A value that names an environment variable is fine, as everywhere.
fn setting_secret(key: &str, v: &Yaml) -> Option<String> {
    if is_session_setting(key) {
        return Some(SESSION_WHY.to_string());
    }
    if crate::sources::env_name(key, v).is_some() {
        return None;
    }
    crate::sheets::secret_column(key).map(String::from).or_else(|| inner_secret(v))
}

/// An account that is not the name a site shows: an `@` (a login or an email), a `?` or `#`, or
/// something the setting check flags, in the whole or in one word.
fn account_secret(a: &str) -> bool {
    a.contains(['@', '?', '#']) || crate::sources::could_be_secret("account", &Yaml::String(a.to_string())).is_some() || note_secret(a).is_some()
}

/// Why a page's pattern can't be shown, if it can't: a login before the host, a `?`, `#` or `;`
/// part, what the setting check flags, or a part that looks like a token.
fn pattern_secret(p: &str) -> Option<&'static str> {
    let p = p.trim();
    let (head, path) = if is_full(p) { split_head(p) } else { ("", p) };
    if head.contains('@') {
        Some("has a login before the host")
    } else if p.contains(['?', '#', ';']) {
        Some("has a `?`, `#` or `;` part")
    } else if let Some(why) = crate::sources::could_be_secret("pattern", &Yaml::String(p.to_string())) {
        Some(why)
    } else if path.split('/').any(token_like) {
        Some("has a part that looks like a token or a code")
    } else {
        None
    }
}

/// A site's address that can't be shown as written: a login, a `?`, `#` or `;` part, or a part
/// of its path that looks like a token.
fn address_secret(u: &str) -> bool {
    let (head, path) = split_head(u.trim());
    head.contains('@') || u.contains(['?', '#', ';']) || path.split('/').any(token_like)
}

/// Whether a website source's setting is never shown, at any depth: one named like a session or
/// a secret, or with one inside it; the address, the account, a page or a note that looks like a
/// login or a secret (the whole setting, for `sources::safe_config`); a page or a note that is not
/// text. Always `false` on another kind of source.
pub fn hidden_setting(s: &SourceDef, key: &str) -> bool {
    let Some(v) = s.config.get(key).filter(|_| is_website(s)) else { return false };
    if is_session_setting(key) || crate::sources::could_be_secret(key, v).is_some() {
        return true;
    }
    let site = read(s);
    match (key, v) {
        ("url", v) if text(v).is_some() => text(v).is_some_and(|u| address_secret(&u)),
        ("account", v) if text(v).is_some() => site.is_some_and(|x| x.account_hidden),
        ("pages", Yaml::Mapping(m)) => site.is_some_and(|x| !x.pages_hidden.is_empty()) || m.values().any(|p| !p.is_string()),
        ("notes", Yaml::Sequence(items)) => site.is_some_and(|x| x.notes_hidden) || items.iter().any(|n| !n.is_string()),
        ("notes", Yaml::String(_)) => site.is_some_and(|x| x.notes_hidden),
        ("url" | "account" | "pages" | "notes", v) => inner_secret(v).is_some(),
        (k, v) => setting_secret(k, v).is_some(),
    }
}

/// Whether `read` uses this setting: `url` and `account` as text, `pages` as a map, `notes` as a
/// list (or left empty). One of the four written another way is passed on as written.
fn read_setting(s: &SourceDef, key: &str) -> bool {
    match (key, s.config.get(key)) {
        (_, Some(Yaml::Null)) => matches!(key, "url" | "account" | "pages" | "notes"),
        ("url" | "account", Some(v)) => text(v).is_some(),
        ("pages", Some(v)) => v.is_mapping(),
        ("notes", Some(v)) => v.is_sequence(),
        _ => false,
    }
}

/// A website source's settings other than the four `read` uses, for `where_is`'s `config` block:
/// a space written before 0.3.6 (`base_url`, `region`, `notes` as one text) keeps them. Each
/// value goes through `sources::safe_config`, and one `hidden_setting` flags is `HIDDEN`.
#[allow(dead_code)] // wave 3 puts it in where_is as `config`; remove this then
pub fn other_settings(s: &SourceDef) -> Map<String, Json> {
    let mut m = crate::sources::safe_config(s);
    m.retain(|k, _| !read_setting(s, k));
    for (k, v) in m.iter_mut() {
        if hidden_setting(s, k) {
            *v = json!(crate::sources::HIDDEN);
        }
    }
    m
}

// ---------------------------------------------------------------------------
// The answers' pieces
// ---------------------------------------------------------------------------

/// The account and the notes, or marks that they are hidden.
fn put_account_and_notes(site: &Site, j: &mut Json) {
    if let Some(a) = &site.account {
        j["signed_in_as"] = json!(a);
    } else if site.account_hidden {
        j["account_hidden"] = json!(true);
    }
    if site.notes_hidden {
        j["notes_hidden"] = json!(true);
    } else if !site.notes.is_empty() {
        j["notes"] = json!(site.notes);
    }
}

/// "It holds Post and metric reach."
fn holds_words(holds: &[String]) -> String {
    match holds {
        [] => "No entity or metric is bound to it yet.".to_string(),
        [one] => format!("It holds {}.", one),
        many => format!("It holds {} and {}.", many[..many.len() - 1].join(", "), many[many.len() - 1]),
    }
}

/// What to do about the account: be signed in as it, or ask, as it is missing or hidden.
fn account_words(site: &Site) -> String {
    match &site.account {
        Some(a) => format!("You should be signed in as {}.", a),
        None if site.account_hidden => format!("Lorefile doesn't show `{}`'s account: it looks like a login or a secret, not the name the site shows. Ask the person which account to use before you act.", site.connection),
        None => format!("`{}` names no account: ask the person which one to use before you act.", site.connection),
    }
}

/// What `where_is("Post")` adds for a binding on a website source: `page`, `open` (where to
/// start: the address up to the pattern's first wildcard; left out when there is no address),
/// `matches` (the full pattern, when it has a wildcard), `signed_in_as` (or `account_hidden`),
/// `notes` (or `notes_hidden`), `readable_here: false` and a `browse` recipe. No `config` block
/// here: `other_settings` gives that. `filter_words` is the binding's filter as
/// `crate::data::filter_words` says it ("author is Acme Shop"), or `None`. A `table:` that names
/// no page adds `problem`; one that names a hidden page adds `page_hidden: true`.
pub fn where_is_fields(site: &Site, table: &str, filter_words: Option<&str>) -> Json {
    let table = table.trim();
    let page = site.page(table);
    let hidden = page.is_none() && site.has_page(table);
    let open = match page {
        Some(p) => site.open(p),
        None => Some(site.base()).filter(|b| !b.is_empty()),
    };
    let matches = page.filter(|p| p.pattern.split('/').any(is_wild)).and_then(|p| site.address(p));
    // a name that looks like an address is not said back: it could carry a query
    let mut j = if sayable(table) { json!({ "page": table }) } else { json!({}) };
    if let Some(o) = &open {
        j["open"] = json!(o);
    }
    if let Some(m) = &matches {
        j["matches"] = json!(m);
    }
    put_account_and_notes(site, &mut j);
    if hidden {
        j["page_hidden"] = json!(true);
    }
    j["readable_here"] = json!(false);
    let what = match (page, &matches, &open) {
        (Some(_), Some(m), _) => format!("Open a page that matches {} with your own browser tool", m),
        (Some(_), None, Some(o)) => format!("Open {} with your own browser tool", o),
        (None, _, Some(o)) => format!("Open {} with your own browser tool and find the page yourself", o),
        (_, _, None) => format!("`{}` has no `url`, so Lorefile has no address to give: find the page with your own browser tool", site.connection),
    };
    let mut words: Vec<String> = Vec::new();
    match &site.account {
        Some(a) => {
            words.push(format!("{}, signed in as {}.", what, a));
            words.push("Check that name on the page before you act.".to_string());
        }
        None => {
            words.push(format!("{}.", what));
            words.push(account_words(site));
        }
    }
    if hidden {
        words.push(format!("Lorefile doesn't show the page `{}`: its pattern looks like it holds a login or a secret.", table));
    } else if let Some(why) = page.is_none().then(|| table_refusal(site, table)).flatten() {
        words.push(format!("{}.", why));
        j["problem"] = json!(why);
    }
    if let Some(f) = filter_words.map(str::trim).filter(|f| !f.is_empty()) {
        words.push(if f.starts_with("Keep only") { f.to_string() } else { format!("Keep only the rows where {}.", f.trim_end_matches('.')) });
    }
    words.push("Lorefile never opens a site.".to_string());
    let mut recipe = json!({ "how": "browse", "connection": site.connection });
    if sayable(table) {
        recipe["page"] = json!(table);
    }
    if let Some(o) = &open {
        recipe["open"] = json!(o);
    }
    recipe["words"] = json!(words.join(" "));
    j["recipe"] = recipe;
    j
}

/// Why a definition on a page is not a fact yet, as `where_is(type)` says it: an agent proposed
/// it, a person imported it and nobody reviewed it, or it changed since it was graded.
fn unverified(st: &crate::trust::Status) -> Option<&'static str> {
    let r = st.record.as_ref()?;
    if st.changed {
        return Some("unverified: changed since it was graded");
    }
    match st.grade? {
        crate::schema::Grade::Proposed if crate::trust::imported_by_person(r) => Some("unverified: imported, and nobody has reviewed it"),
        crate::schema::Grade::Proposed => Some("unverified: an agent proposed it"),
        _ => None,
    }
}

/// What a page holds, for `url_answer`: the names, or, when the space has a trust file, each with
/// its grade (`{name, grade, say}`, the binding's for an entity, the metric's for a metric); and
/// the names as the hint says them ("Campaign (unverified: an agent proposed it)").
fn holds_graded(ont: &Ontology, names: &[String]) -> (Json, Vec<String>) {
    if !ont.graded.has_file {
        return (json!(names), names.to_vec());
    }
    let mut entries = Vec::new();
    let mut said = Vec::new();
    for n in names {
        let (kind, name) = match n.strip_prefix("metric ") {
            Some(m) => (crate::trust::Kind::Metric, m),
            None => (crate::trust::Kind::Binding, n.as_str()),
        };
        let st = ont.grade_of(kind, name);
        let mut e = json!({ "name": n, "grade": st.word() });
        if let Some(say) = st.say(kind) {
            e["say"] = json!(say);
        }
        entries.push(e);
        said.push(unverified(&st).map(|u| format!("{} ({})", n, u)).unwrap_or_else(|| n.clone()));
    }
    (json!(entries), said)
}

/// `where_is(url=…)`: which page of which website source the address is, what it holds (with its
/// grade when the space has a trust file) and who to be signed in as. The address is cleaned
/// before anything else, so its query and fragment are never matched or echoed, and any part that
/// could be a token is `***`. `also` lists other sources covering it with an equally good pattern
/// (two accounts on one site). Err with one sentence when nothing covers it, naming the sites
/// known and never the address.
pub fn url_answer(ont: &Ontology, url: &str) -> Result<Json, String> {
    let before = url.find(['?', '#']).map_or(url, |i| &url[..i]).trim();
    if before.is_empty() {
        return Err("where_is needs the address of the page you are on in `url`, like https://social.example/acme/posts/123 (or a `type` instead).".to_string());
    }
    if before.chars().any(|c| c == '\\' || c.is_whitespace() || c.is_control()) {
        return Err("That address has a `\\`, a space or a control character in it, which a browser reads differently: give it as the browser's address bar shows it.".to_string());
    }
    let clean = clean_address(url);
    let all = sites(ont);
    let found = ranked(&all, &clean);
    let Some(&(best, site, page)) = found.first() else { return Err(unknown_address(&all)) };
    let (holds, said) = holds_graded(ont, &site.holds(ont, &page.name));
    let mut j = json!({ "url": shown(&clean), "connection": site.connection, "page": page.name, "pattern": pattern_shown(&page.pattern), "holds": holds });
    put_account_and_notes(site, &mut j);
    let mut hint = format!("This is the page `{}` of `{}`. {} {}", page.name, site.connection, holds_words(&said), account_words(site));
    // another source covering it as well as the best one: one page each, the first that ties
    let mut also: Vec<Json> = Vec::new();
    let mut seen = vec![site.connection.as_str()];
    // `found` is best first, so the ties come straight after the first
    for &(_, s, p) in found.iter().skip(1).take_while(|(r, _, _)| *r == best) {
        if seen.contains(&s.connection.as_str()) {
            continue;
        }
        seen.push(&s.connection);
        let mut a = json!({ "connection": s.connection, "page": p.name, "holds": holds_graded(ont, &s.holds(ont, &p.name)).0 });
        if let Some(acc) = &s.account {
            a["signed_in_as"] = json!(acc);
        }
        hint.push_str(&format!(" `{}` covers it too{}: check the name the page shows to know which applies.", s.connection, s.account.as_ref().map(|acc| format!(" (signed in as {})", acc)).unwrap_or_default()));
        also.push(a);
    }
    j["hint"] = json!(hint);
    if !also.is_empty() {
        j["also"] = json!(also);
    }
    Ok(j)
}

/// The sentence for an address no website source covers: the sites known, never the address.
fn unknown_address(all: &[Site]) -> String {
    if all.is_empty() {
        return "No website source here covers that address: this space has no website source yet; add_source with `kind: website` adds one.".to_string();
    }
    let known: Vec<String> = all.iter().map(|s| format!("{} ({})", s.connection, if s.base().is_empty() { "no url".to_string() } else { s.base() })).collect();
    format!("No website source here covers that address. Sites known: {}.", known.join(", "))
}

/// `describe("social")`'s `site` block: the address, the account (or `account_hidden`), each shown
/// page with its full address, where to open it and what is bound to it, the hidden pages by name,
/// the notes (or `notes_hidden`) and the sentence the page shows.
pub fn describe_block(ont: &Ontology, site: &Site) -> Json {
    let pages: Vec<Json> = site
        .pages
        .iter()
        .map(|p| {
            let mut pj = json!({ "name": p.name, "pattern": pattern_shown(&p.pattern) });
            if let Some(a) = site.address(p) {
                pj["address"] = json!(a);
            }
            if let Some(o) = site.open(p) {
                pj["open"] = json!(o);
            }
            pj["holds"] = json!(site.holds(ont, &p.name));
            pj
        })
        .collect();
    let mut j = json!({ "url": site.base() });
    let mut words = "Lorefile never opens this site and holds no login for it.".to_string();
    put_account_and_notes(site, &mut j);
    if site.account_hidden {
        words.push_str(" Its account is not shown: it looks like a login or a secret, not the name the site shows.");
    }
    j["pages"] = json!(pages);
    if !site.pages_hidden.is_empty() {
        j["pages_hidden"] = json!(site.pages_hidden);
        words.push_str(&format!(" Not shown, as they look like they hold a login or a secret: {}.", site.pages_hidden.join(", ")));
    }
    if site.notes_hidden {
        words.push_str(" Its notes are not shown: one looks like it holds a secret.");
    } else if j.get("notes").is_none() {
        j["notes"] = json!([]);
    }
    j["words"] = json!(words);
    j
}

/// The summary's tail for the source line: " · signed in as Acme Shop · 3 pages".
pub fn summary_tail(site: &Site) -> String {
    let mut out = String::new();
    if let Some(a) = &site.account {
        out.push_str(&format!(" · signed in as {}", a));
    } else if site.account_hidden {
        out.push_str(" · account not shown");
    }
    match site.pages.len() {
        0 => {}
        1 => out.push_str(" · 1 page"),
        n => out.push_str(&format!(" · {} pages", n)),
    }
    out
}

/// `instances("Post")`'s hint, instead of "0 rows".
pub fn instances_hint(entity: &str, site: &Site, page: &str) -> String {
    format!("{}'s rows are on a website (`{}`, page `{}`). Open it with your own browser tool.", entity, site.connection, page)
}

// ---------------------------------------------------------------------------
// The rules for a site's settings, shared by W158 and the ops' refusals.
// None of them echoes the value it judges: an address can carry a session.
// ---------------------------------------------------------------------------

/// What is wrong with a site's address, said after "the address": not http(s), no host, a login,
/// a `?`, `#` or `;` part, a `.` or `..`, or a character a browser reads differently.
fn url_problem(url: &str) -> Option<String> {
    let u = url.trim();
    if u.is_empty() {
        return Some("is empty: give the site's address, like `https://social.example`".to_string());
    }
    if u.chars().any(|c| c == '\\' || c.is_whitespace() || c.is_control()) {
        return Some("has a `\\`, a space or a control character in it, which a browser reads differently".to_string());
    }
    if !is_full(u) {
        return Some("is not an https:// or http:// address, like `https://social.example`".to_string());
    }
    let rest = &u[u.find("://").map_or(0, |i| i + 3)..];
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.contains('@') {
        return Some("has a login before the host; give the site's address alone".to_string());
    }
    if authority.is_empty() {
        return Some("names no host, like `https://social.example`".to_string());
    }
    if u.contains(['?', '#', ';']) {
        return Some("has a `?`, `#` or `;` part; give the site's address alone".to_string());
    }
    if has_dot_segment(u) {
        return Some("has a `.` or `..` part; give the address as the browser shows it".to_string());
    }
    None
}

/// The characters a pattern never uses: patterns are globs, not regular expressions.
const REGEX_CHARS: [char; 10] = ['(', ')', '[', ']', '{', '}', '^', '$', '|', '+'];

/// What is wrong with a page's pattern, said after "the pattern".
fn pattern_problem(pattern: &str) -> Option<String> {
    let p = pattern.trim();
    if p.is_empty() {
        return Some("is empty: write a path like `/acme/posts/*`".to_string());
    }
    if p.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Some("has a space or a line break in it".to_string());
    }
    let full = is_full(p);
    if !full && !p.starts_with('/') {
        return Some("is neither a path starting with `/` nor an https:// or http:// address".to_string());
    }
    if let Some(c) = p.chars().find(|c| REGEX_CHARS.contains(c)) {
        return Some(format!("has `{}`, which patterns don't use: `*` stands for one path segment, `**` for any number, and nothing else is special", c));
    }
    if p.contains('\\') {
        return Some("has a `\\`, which a browser reads as `/`".to_string());
    }
    if p.contains(['?', '#', ';']) {
        return Some("has a `?`, `#` or `;` part; leave it out, since it is ignored when matching".to_string());
    }
    let (head, path) = if full { split_head(p) } else { ("", p) };
    if head.contains('@') {
        return Some("has a login before the host; give the address alone".to_string());
    }
    if has_dot_segment(p) {
        return Some("has a `.` or `..` part; write the path the browser shows".to_string());
    }
    if head.contains('*') || path.split('/').any(|s| s.contains('*') && !is_wild(s)) {
        return Some("uses `*` inside a part of the address; `*` stands for a whole path segment, like `/acme/posts/*`".to_string());
    }
    None
}

/// A full-address pattern on another site, said after "the pattern"; `None` for a path, for a
/// host of the site, or when the site has no address to check against.
fn host_problem(site_host: &str, pattern: &str) -> Option<String> {
    let p = pattern.trim();
    if !is_full(p) || site_host.is_empty() {
        return None;
    }
    let host = parts(&clean_address(p)).host;
    (!on_site(site_host, &host)).then(|| format!("is on `{}`, not on `{}` or a sub-domain of it, so it is never matched", host, site_host))
}

/// `add_site_page` and `add_source`'s `pages`: a full-address pattern must be on the site's own
/// host or a sub-domain of it. `url` is the site's address (the source's, or the op's).
#[allow(dead_code)] // wave 3 calls it beside page_refusal and pages_refusal; remove this then
pub fn host_refusal(url: &str, name: &str, pattern: &str) -> Option<String> {
    if !is_full(pattern.trim()) {
        return None;
    }
    let site_host = parts(&clean_address(url)).host;
    if site_host.is_empty() {
        return Some("a page on a full address needs the site's `url` first, to check that its host belongs to the site".to_string());
    }
    let who = if plain_word(name.trim()) { format!("page `{}`", name.trim()) } else { "the page".to_string() };
    host_problem(&site_host, pattern).map(|why| format!("{}: the pattern {}; a page must be on the site's own address", who, why))
}

/// Whether a text looks like it holds a secret, as a whole or in one part of a path. Only the ops
/// refuse on it: in a file, W130 says it.
fn looks_secret(v: &str) -> bool {
    crate::sheets::secret_value(v).is_some() || v.split('/').any(|s| crate::sheets::secret_value(s).is_some() || token_like(s))
}

/// What is wrong with an account name: an `@` (a login or an email), a `?` or `#`, or more than
/// one line.
fn account_problem(account: &str) -> Option<&'static str> {
    if account.contains('@') {
        Some("has an `@`: an account is the name the site shows, not a login or an address")
    } else if account.contains(['?', '#']) {
        Some("has a `?` or `#`, as an address would: an account is the name the site shows")
    } else if account.chars().any(char::is_control) {
        Some("is more than one line: an account is the name the site shows")
    } else {
        None
    }
}

/// Whether a name (a page's, or what a binding's `table:` says) may be said back in a sentence:
/// never one that looks like an address or a login, since it could carry a query or a session.
fn sayable(name: &str) -> bool {
    !name.is_empty() && name.chars().count() <= 64 && !name.contains("://") && !name.chars().any(|c| c.is_control() || matches!(c, '?' | '#' | '@' | '=' | '&'))
}

/// A page's name: one plain word (letters, digits, `_`, `-`), at most 64 characters.
fn plain_word(name: &str) -> bool {
    !name.is_empty() && name.chars().count() <= 64 && name.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '-')
}

/// A note with an address in it: a link, `www.`, or an email (a word with an `@` inside it; a
/// handle like `@acme` is fine).
fn has_address(note: &str) -> bool {
    let low = note.to_ascii_lowercase();
    low.contains("http://")
        || low.contains("https://")
        || low.contains("www.")
        || note.split_whitespace().any(|w| {
            let w = w.trim_matches(|c: char| !c.is_alphanumeric());
            w.find('@').is_some_and(|i| i > 0 && i + 1 < w.len())
        })
}

// ---------------------------------------------------------------------------
// W158 and the W130 additions
// ---------------------------------------------------------------------------

/// W158: every problem with a website source, one sentence each, said once per problem, as
/// (file, connection, sentence): no url or one not shaped right; `account` with an `@`, `?` or
/// `#`; `pages` not a map of name → pattern, a pattern not shaped right, or one on another site;
/// a binding (entity, copy, metric or variant) whose `table:` names no page; `notes` not a list of
/// one-line texts. A binding's problem is filed under the binding's own file.
pub fn problems(ont: &Ontology) -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    for s in ont.sources.values().filter(|s| is_website(s)) {
        for sentence in setting_problems(s) {
            out.push((s.file.clone(), s.connection.clone(), sentence));
        }
        if let Some(site) = read(s) {
            out.extend(binding_problems(ont, &site));
        }
    }
    out
}

/// The source file's own problems: url, account, pages, notes.
fn setting_problems(s: &SourceDef) -> Vec<String> {
    let c = &s.connection;
    let mut out = Vec::new();
    let mut site_host = String::new();
    match s.config.get("url") {
        None | Some(Yaml::Null) => out.push(format!("source `{}` has no `url`: give the site's address, like `url: https://social.example`", c)),
        Some(v) => match text(v) {
            None => out.push(format!("source `{}`: `url` is not an address; write it as text, like `url: https://social.example`", c)),
            Some(u) => {
                site_host = parts(&clean_address(&u)).host;
                out.extend(url_problem(&u).map(|why| format!("source `{}`: `url` {}", c, why)));
            }
        },
    }
    match s.config.get("account") {
        None | Some(Yaml::Null) => {}
        Some(v) => match text(v) {
            None => out.push(format!("source `{}`: `account` is the name the site shows, written as text", c)),
            Some(a) => out.extend(account_problem(&a).map(|why| format!("source `{}`: `account` {}", c, why))),
        },
    }
    match s.config.get("pages") {
        None | Some(Yaml::Null) => {}
        Some(Yaml::Mapping(m)) => {
            for (k, v) in m {
                match (k.as_str().filter(|n| sayable(n)), v.as_str()) {
                    (Some(name), Some(p)) => out.extend(pattern_problem(p).or_else(|| host_problem(&site_host, p)).map(|why| format!("source `{}`: page `{}`: the pattern {}", c, name, why))),
                    (Some(name), None) => out.push(format!("source `{}`: page `{}` is not a pattern; write it as `{}: /path/*`", c, name, name)),
                    (None, _) => out.push(format!("source `{}`: `pages` has an entry whose name is not a word; `pages` maps a page name to its pattern", c)),
                }
            }
        }
        Some(_) => out.push(format!("source `{}`: `pages` is not a map of page name to pattern; write one page a line, like `posts: /acme/posts/*`", c)),
    }
    match s.config.get("notes") {
        None | Some(Yaml::Null) => {}
        Some(Yaml::Sequence(items)) => {
            for (i, n) in items.iter().enumerate() {
                match n.as_str() {
                    None => out.push(format!("source `{}`: note {} is not a text; `notes` is a list of one-line texts", c, i + 1)),
                    Some(t) if t.trim().is_empty() => out.push(format!("source `{}`: note {} is empty", c, i + 1)),
                    Some(t) if !one_line(t) => out.push(format!("source `{}`: note {} is more than one line; write each line as its own note", c, i + 1)),
                    Some(_) => {}
                }
            }
        }
        Some(_) => out.push(format!("source `{}`: `notes` is not a list of one-line texts; start each note on its own line with `- `", c)),
    }
    out
}

/// Each binding on the site whose `table:` names no page. An empty `table:` is E012's already.
fn binding_problems(ont: &Ontology, site: &Site) -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    let on = |c: &str, t: &str| c == site.connection && !t.trim().is_empty();
    let mut say = |file: &str, who: String, table: &str| {
        if let Some(why) = table_refusal(site, table) {
            out.push((file.to_string(), site.connection.clone(), format!("{} names no page: {}", who, why)));
        }
    };
    for t in ont.types.values() {
        if let Some(b) = t.source.as_ref().filter(|b| on(&b.connection, &b.table)) {
            say(&t.file, format!("{}'s `source:`", t.name), &b.table);
        }
        for cp in t.copies.iter().filter(|cp| on(&cp.connection, &cp.table)) {
            say(&t.file, format!("{}'s copy on `{}`", t.name, cp.connection), &cp.table);
        }
    }
    for m in ont.metrics.values() {
        if let Some(b) = m.source.as_ref().filter(|b| on(&b.connection, &b.table)) {
            say(&m.file, format!("metric {}'s `source:`", m.name), &b.table);
        }
        for v in m.variants.iter().filter(|v| on(&v.source.connection, &v.source.table)) {
            say(&m.file, format!("metric {}'s variant `{}`", m.name, v.name.as_deref().unwrap_or(&v.when)), &v.source.table);
        }
    }
    out
}

/// W130 for a website source, as (file, connection, sentence), never saying a value. What
/// `sources::warnings` says already is not said again (it leaves a website's `notes` and its
/// session-named settings to this): a setting named like a session; one of its other settings
/// with a session or a secret anywhere inside it; an account, a page or a note that looks like a
/// secret (the notes are then hidden from agents).
pub fn secret_problems(ont: &Ontology) -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    for s in ont.sources.values().filter(|s| is_website(s)) {
        let c = &s.connection;
        let mut say = |sentence: String| out.push((s.file.clone(), c.clone(), sentence));
        let never = "Lorefile never shows it and never holds a login; take it out, and let the person sign in with their own browser";
        for (k, v) in &s.config {
            let generic = k != "notes" && !is_session_setting(k) && crate::sources::could_be_secret(k, v).is_some();
            if generic {
                continue;
            }
            match (k.as_str(), v) {
                ("notes", _) => {
                    for (i, n) in note_texts(s) {
                        if let Some(why) = note_secret(&n) {
                            say(format!("source `{}`: note {} {}. Agents get none of this source's notes until it is taken out; a note says how the site works, never a login or a code", c, i, why));
                        }
                    }
                    if let Yaml::Sequence(items) = v {
                        for (i, n) in items.iter().enumerate().filter(|(_, n)| !n.is_string()) {
                            if let Some(why) = inner_secret(n) {
                                say(format!("source `{}`: note {} {}. {}", c, i + 1, why, never));
                            }
                        }
                    }
                }
                ("pages", Yaml::Mapping(m)) => {
                    for (name, p) in m.iter().filter_map(|(k, p)| Some((k.as_str().filter(|n| sayable(n))?, p))) {
                        let why = match p.as_str() {
                            Some(t) => pattern_secret(t).filter(|_| !t.contains(['?', '#', ';']) && !split_head(t).0.contains('@')).map(String::from),
                            None => inner_secret(p),
                        };
                        if let Some(why) = why {
                            say(format!("source `{}`: page `{}` {}. Lorefile never shows the page; a pattern names pages, never a session or a code", c, name, why));
                        }
                    }
                }
                ("account", v) if text(v).is_some() => {
                    if let Some(why) = text(v).filter(|a| account_problem(a).is_none()).and_then(|a| note_secret(&a)) {
                        say(format!("source `{}`: the setting `account` {}. {}", c, why, never));
                    }
                }
                ("url" | "account" | "pages", _) => {}
                (k, v) => {
                    if let Some(why) = setting_secret(k, v) {
                        say(format!("source `{}`: the setting `{}` {}. {}", c, k, why, never));
                    }
                }
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------
// The ops' refusals, before anything is queued
// ---------------------------------------------------------------------------

/// `add_source`'s `url` for a website: W158's rules, and nothing that looks like a secret.
pub fn url_refusal(url: &str) -> Option<String> {
    let why = url_problem(url).or_else(|| looks_secret(url).then(|| "looks like it holds a secret; give the site's address alone".to_string()));
    why.map(|why| format!("the site's address {}", why))
}

/// `add_source`'s `account`: the name the site shows, never a login or a secret.
pub fn account_refusal(account: &str) -> Option<String> {
    let why = account_problem(account).or_else(|| account_secret(account).then_some("looks like it holds a secret"));
    why.map(|why| format!("the account {}; write the name the site shows when signed in, like `Acme Shop`", why))
}

/// One page: its name is a plain word, its pattern follows W158's rules and holds nothing that
/// looks like a secret. (`host_refusal` checks its host against the site's.)
pub fn page_refusal(name: &str, pattern: &str) -> Option<String> {
    if !plain_word(name.trim()) {
        return Some("a page name is one plain word of letters, digits, `_` and `-` (at most 64), like `posts` or `inbox`".to_string());
    }
    let why = pattern_problem(pattern).or_else(|| looks_secret(pattern.trim()).then(|| "has a part that looks like a secret; a pattern names pages, never a session or a code".to_string()));
    why.map(|why| format!("page `{}`: the pattern {}", name.trim(), why))
}

/// One note: one line, at most 200 characters, no address and nothing that looks like a secret.
pub fn note_refusal(note: &str) -> Option<String> {
    let n = note.trim();
    if n.is_empty() {
        return Some("a note is one sentence about how the site works; this one is empty".to_string());
    }
    if n.chars().any(char::is_control) {
        return Some("a note is one line; send each line as its own note".to_string());
    }
    let len = n.chars().count();
    if len > 200 {
        return Some(format!("a note is at most 200 characters; this one has {}: say it shorter, or as two notes", len));
    }
    if let Some(why) = note_secret(n) {
        return Some(format!("a note never holds a secret, and this one {}: say how the site works, never a login or a code", why));
    }
    if has_address(n) {
        return Some("a note has no address in it (no link, `www.` or email): say where things are in words, and map pages with add_site_page".to_string());
    }
    None
}

/// `set_source` on a website: the `table:` must name one of the site's pages (shown or hidden).
pub fn table_refusal(site: &Site, table: &str) -> Option<String> {
    let t = table.trim();
    if site.has_page(t) {
        return None;
    }
    // a name that looks like an address is not said back: it could carry a query
    let what = if sayable(t) { format!("`{}` has no page `{}`", site.connection, t) } else { format!("`table:` names no page of `{}`", site.connection) };
    let mut names = site.page_names();
    names.extend(site.pages_hidden.iter().cloned());
    Some(if names.is_empty() { format!("{}; it has no pages yet (add one with add_site_page)", what) } else { format!("{}; its pages: {}", what, names.join(", ")) })
}

/// `add_source`'s `pages`: a map of name → pattern, each passing `page_refusal`. Absent is fine.
pub fn pages_refusal(pages: &Json) -> Option<String> {
    match pages {
        Json::Null => None,
        Json::Object(m) => m.iter().find_map(|(name, p)| match p.as_str() {
            Some(p) => page_refusal(name, p),
            None if plain_word(name.trim()) => Some(format!("page `{}`: the pattern is a text, like \"/acme/posts/*\"", name.trim())),
            None => page_refusal(name, ""),
        }),
        _ => Some("`pages` is a map of page name to pattern, like {\"posts\": \"/acme/posts/*\"}".to_string()),
    }
}

/// `add_source`'s `notes`: a list of texts, each passing `note_refusal`. Absent is fine.
pub fn notes_refusal(notes: &Json) -> Option<String> {
    match notes {
        Json::Null => None,
        Json::Array(items) => items.iter().enumerate().find_map(|(i, n)| match n.as_str() {
            Some(t) => note_refusal(t).map(|why| format!("note {}: {}", i + 1, why)),
            None => Some(format!("note {}: a note is a text", i + 1)),
        }),
        _ => Some("`notes` is a list of one-line texts, like [\"The account switcher is the avatar, top right.\"]".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    const ONT: &str = "name: shop\n";
    // the spec's two files, as written there
    const SOCIAL: &str = "connection: social
kind: website
description: The brand's page on a social network.
url: https://social.example
account: Acme Shop            # the name the site shows when signed in; never a login
pages:
  posts:      /acme/posts/*
  inbox:      /acme/inbox/*
  publishing: /acme/publishing_tools
notes:
  - The account switcher is the avatar, top right. Check the name before posting.
  - Scheduled posts live under Publishing tools, not the feed.
sensitivity: internal
";
    const POST: &str = "type: Post
properties:
  post_id: { type: string, key: true }
source: { connection: social, table: posts, key: post_id }
";
    const REPLY: &str = "type: Reply\ndescription: A reply in the inbox.\nproperties:\n  reply_id: { type: string, key: true }\nsource: { connection: social, table: inbox, key: reply_id }\n";

    // the security review's planted space (rev036/security/leak/sources/social.yaml): no LEAK
    // marker may come out of any answer piece
    const LEAK: &str = r##"connection: social
kind: website
description: The brand's page. LEAKDESC
url: https://LEAKUSER:LEAKPASS1@social.example/base?sid=LEAKQUERY2#LEAKFRAG3
account: LEAKACCT4-eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9
Cookie: LEAKCOOKIE5
OTP: "123456LEAKOTP6"
Session-Id: LEAKSESS7
auth_cookie: LEAKAUTHCOOKIE8
sessionid: LEAKSESSIONID9
SessionToken: LEAKSESSTOK10
csrf: LEAKCSRF11
bearer: LEAKBEARER12
jwt: LEAKJWT13
PASSWORD: LEAKPW14
Api-Key: LEAKAPIKEY15
apiKey: LEAKAPIKEY16
login:
  user: LEAKNESTUSER17
  cookie: LEAKNESTCOOKIE18
  Password: LEAKNESTPW19
headers:
  - "Authorization: Bearer LEAKHDR20"
  - { Cookie: LEAKHDRCOOKIE21 }
mfa: LEAKMFA22
pin: 4242LEAKPIN23
refresh: LEAKREFRESH24
storage_state: '{"cookies":[{"name":"sid","value":"LEAKSTATE25"}]}'
pages:
  posts: /acme/posts/*
  reset: https://LEAKPGUSER26:LEAKPGPW27@social.example/reset/LEAKPATH28?code=LEAKPGQ29
  magic: /magic/5f4dcc3b5aa765d61d8327deb882cf99LEAKHEX30
  "LEAKPAGENAME31?x=1": /x
  nested: { cookie: LEAKPAGENEST32 }
notes:
  - The switcher is top right.
  - "Use the code 9911 LEAKNOTE33 when asked"
  - "password is hunter2LEAKNOTE34"
  - { cookie: LEAKNOTEMAP35 }
sensitivity: internal
"##;
    const LEAK_POST: &str = "type: Post\ndescription: A post on the brand's page.\nproperties:\n  post_id: { type: string, key: true }\n  author: string\n  list_size: integer\nsource: { connection: social, table: posts, key: post_id }\n";

    // the ontology review's space written the way 0.3.5 allowed (rev036/ontology/old)
    const OLD: &str = "connection: portal\nkind: website\ndescription: The supplier portal, read by a browser agent.\nbase_url: https://portal.example\nlogin_page: /signin\naccount: buyer@acme.example\nregion: eu\nnotes: Export lives under Reports. Use the EU tenant.\npages: [orders, invoices]\n";
    const OLD_PO: &str = "type: PurchaseOrder\ndescription: One order to a supplier.\nproperties:\n  po_id: { type: string, key: true }\nsource: { connection: portal, table: /orders/export, key: po_id }\n";

    /// A small space written to a fresh folder and loaded; the folder is removed again.
    fn load(tag: &str, files: &[(&str, &str)]) -> (Ontology, crate::validate::Report) {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("lorefile-site-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        let _ = std::fs::remove_dir_all(&dir);
        for (rel, text) in files {
            let p = dir.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
        let out = crate::load_ontology(&dir).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        out
    }

    fn spec_space() -> Ontology {
        load("spec", &[("ontology.yaml", ONT), ("sources/social.yaml", SOCIAL), ("types/post.yaml", POST), ("types/reply.yaml", REPLY)]).0
    }

    fn site_with(url: &str, pages: &[(&str, &str)]) -> Site {
        Site {
            connection: "social".into(),
            url: clean_address(url),
            account: None,
            account_hidden: false,
            pages: pages.iter().map(|(n, p)| Page { name: n.to_string(), pattern: p.to_string() }).collect(),
            pages_hidden: vec![],
            notes: vec![],
            notes_hidden: false,
            file: "sources/social.yaml".into(),
        }
    }

    fn names(found: &[(&Site, &Page)]) -> Vec<String> {
        found.iter().map(|(s, p)| format!("{}.{}", s.connection, p.name)).collect()
    }

    fn src(yaml: &str) -> SourceDef {
        serde_yaml::from_str(yaml).unwrap()
    }

    #[test]
    fn the_spec_source_reads_and_has_no_problem() {
        let (ont, report) = load("clean", &[("ontology.yaml", ONT), ("sources/social.yaml", SOCIAL), ("types/post.yaml", POST)]);
        assert!(problems(&ont).is_empty(), "{:?}", problems(&ont));
        assert!(secret_problems(&ont).is_empty(), "{:?}", secret_problems(&ont));
        assert!(!report.diags.iter().any(|d| d.code == "W138" || d.code == "W130" || d.level == crate::validate::Level::Error), "{:?}", report.diags);
        let all = sites(&ont);
        assert_eq!(all.len(), 1);
        let s = &all[0];
        assert_eq!((s.connection.as_str(), s.url.as_str(), s.account.as_deref()), ("social", "https://social.example", Some("Acme Shop")));
        assert!(!s.account_hidden && s.pages_hidden.is_empty() && !s.notes_hidden);
        assert_eq!(s.page_names(), vec!["posts", "inbox", "publishing"]);
        assert_eq!(s.notes.len(), 2);
        assert_eq!(s.address(s.page("posts").unwrap()).as_deref(), Some("https://social.example/acme/posts/*"));
        assert_eq!(s.open(s.page("posts").unwrap()).as_deref(), Some("https://social.example/acme/posts/"));
        assert_eq!(s.open(s.page("publishing").unwrap()).as_deref(), Some("https://social.example/acme/publishing_tools"));
        assert_eq!(s.holds(&ont, "posts"), vec!["Post"]);
        assert!(s.holds(&ont, "publishing").is_empty());
        // the spec's source has no other setting, and nothing of it is hidden
        let sd = &ont.sources["social"];
        assert!(other_settings(sd).is_empty(), "{:?}", other_settings(sd));
        assert!(sd.config.keys().all(|k| !hidden_setting(sd, k)));
        // another kind is not a site; the kind is read in any case
        let mut other = src("connection: wh\nkind: postgres\nurl: https://x.example\ncookie: abc\n");
        assert!(read(&other).is_none() && !hidden_setting(&other, "cookie"));
        other.kind = "WebSite".into();
        assert!(is_website(&other) && read(&other).is_some() && hidden_setting(&other, "cookie"));
    }

    #[test]
    fn addresses_are_cleaned_the_way_a_browser_reads_them() {
        assert_eq!(clean_address("https://User:pw@Social.Example/Acme/posts/123/?token=abc#top"), "https://social.example/Acme/posts/123");
        assert_eq!(clean_address("HTTPS://social.example/"), "https://social.example");
        assert_eq!(clean_address("https://social.example#x/y"), "https://social.example");
        assert_eq!(clean_address("social.example/acme?x=1"), "social.example/acme");
        assert_eq!(clean_address(clean_address("https://a@B.example/x/?q").as_str()), "https://b.example/x", "cleaning twice changes nothing");
        // the default port is no port; another port is another site
        assert_eq!(clean_address("https://social.example:443/a"), "https://social.example/a");
        assert_eq!(clean_address("http://social.example:80/a"), "http://social.example/a");
        assert_eq!(clean_address("https://social.example:8443/a"), "https://social.example:8443/a");
        // `\` is `/`, as in a browser: the host is the one before it
        assert_eq!(clean_address("https://evil.example\\@social.example/acme/posts/1"), "https://evil.example/@social.example/acme/posts/1");
        // `..` and `.` are resolved; a segment ends at `;`
        assert_eq!(clean_address("https://social.example/acme/inbox/../../other/./x"), "https://social.example/other/x");
        assert_eq!(clean_address("https://social.example/acme/inbox/%2e%2e/x"), "https://social.example/acme/x");
        assert_eq!(clean_address("https://social.example/reset/abc;jsessionid=AB12CD34EF56/x"), "https://social.example/reset/abc/x");
    }

    #[test]
    fn one_star_is_one_segment_and_two_are_any_number() {
        let s = site_with("https://social.example", &[]);
        let c = |p: &str, a: &str| covers(&s, p, &format!("https://social.example{}", a));
        assert!(c("/acme/posts/*", "/acme/posts/123"));
        assert!(!c("/acme/posts/*", "/acme/posts/123/edit"));
        assert!(!c("/acme/posts/*", "/acme/posts"), "`*` is exactly one segment");
        assert!(c("/acme/inbox/**", "/acme/inbox/1"));
        assert!(c("/acme/inbox/**", "/acme/inbox/a/b/c"));
        assert!(c("/acme/inbox/**", "/acme/inbox"), "`**` covers zero segments too");
        assert!(!c("/acme/inbox/**", "/acme/other"));
        assert!(c("/a/**/edit", "/a/edit") && c("/a/**/edit", "/a/x/y/edit") && !c("/a/**/edit", "/a/x/y"));
        assert!(c("/acme/publishing_tools", "/acme/publishing_tools"));
        assert!(!c("/acme/publishing_tools", "/acme/publishing_tools/x"));
        // many `**` against a long address stays a plain walk
        let long: String = (0..60).map(|i| format!("/s{}", i)).collect();
        assert!(!c("/**/**/**/**/**/**/**/**/**/**/**/**/z", &long));
        assert!(c("/**/**/**/**/**/**/**/**/**/**/**/**/s59", &long));
        // `..` in an address is resolved before matching, so it can't climb out from under a page
        assert!(!c("/acme/inbox/**", "/acme/inbox/../../other"));
        assert!(c("/acme/inbox/**", "/acme/other/../inbox/7"));
        // a pattern with `.` or `..` covers nothing
        assert!(!c("/acme/../acme/posts/*", "/acme/posts/1"));
    }

    #[test]
    fn query_fragment_trailing_slash_port_host_case_and_scheme_are_ignored_but_path_case_is_kept() {
        let s = site_with("https://social.example", &[]);
        assert!(covers(&s, "/acme/posts/*", "https://social.example/acme/posts/123?ref=mail#top"));
        assert!(covers(&s, "/acme/posts/*", "https://social.example/acme/posts/123/"));
        assert!(covers(&s, "/acme/posts/*", "https://social.example/acme/posts/123;jsessionid=AB12"));
        assert!(covers(&s, "/acme/publishing_tools/", "https://social.example/acme/publishing_tools"));
        assert!(covers(&s, "/acme/posts/*", "https://SOCIAL.Example/acme/posts/1"));
        assert!(covers(&s, "/acme/posts/*", "https://social.example:443/acme/posts/1"));
        assert!(!covers(&s, "/acme/posts/*", "https://social.example:8443/acme/posts/1"));
        assert!(covers(&s, "/acme/posts/*", "http://social.example/acme/posts/1"));
        assert!(!covers(&s, "/acme/posts/*", "https://social.example/Acme/posts/1"), "the path keeps its case");
        assert!(!covers(&s, "/acme/posts/*", "https://other.example/acme/posts/1"));
        // a url with a path: patterns are joined to it
        let deep = site_with("https://social.example/acme/", &[]);
        assert!(covers(&deep, "/posts/*", "https://social.example/acme/posts/9"));
        assert!(!covers(&deep, "/posts/*", "https://social.example/posts/9"));
        // a full address on a sub-domain of the site, https or http alike
        assert!(covers(&s, "https://studio.social.example/acme/**", "https://Studio.social.example/acme/x"));
        assert!(covers(&s, "http://studio.social.example/acme/**", "https://studio.social.example/acme/x"));
        assert!(!covers(&s, "https://studio.social.example/acme/**", "https://social.example/acme/x"));
        // never a page on another site, however it is spelled
        for evil in ["https://social.example.evil.example/login", "https://evilsocial.example/login", "https://evil.example/login"] {
            assert!(!covers(&s, evil, evil), "{}", evil);
        }
        // a pattern that is neither a path nor an address covers nothing; nor any on a site with no url
        assert!(!covers(&s, "acme/posts/*", "https://social.example/acme/posts/1"));
        assert!(!covers(&site_with("", &[]), "/acme/posts/*", "/acme/posts/1"));
        assert!(!covers(&site_with("", &[]), "https://social.example/acme/**", "https://social.example/acme/1"));
    }

    #[test]
    fn the_longer_fixed_start_wins_and_a_tie_goes_to_the_first_written() {
        let s = site_with("https://social.example", &[("all", "/acme/**"), ("posts", "/acme/posts/*"), ("any_post", "/acme/posts/**")]);
        let sites = [s];
        assert_eq!(names(&lookup(&sites, "https://social.example/acme/posts/1")), vec!["social.posts", "social.any_post", "social.all"]);
        assert_eq!(names(&lookup(&sites, "https://social.example/acme/inbox/1")), vec!["social.all"]);
        assert!(lookup(&sites, "https://social.example/other").is_empty());
        let flipped = [site_with("https://social.example", &[("any_post", "/acme/posts/**"), ("posts", "/acme/posts/*")])];
        assert_eq!(names(&lookup(&flipped, "https://social.example/acme/posts/1"))[0], "social.any_post");
        let inbox = [site_with("https://social.example", &[("inbox_all", "/acme/inbox/**"), ("inbox", "/acme/inbox")])];
        assert_eq!(names(&lookup(&inbox, "https://social.example/acme/inbox")), vec!["social.inbox", "social.inbox_all"]);
    }

    #[test]
    fn an_address_finds_its_page_and_its_query_is_never_said() {
        let ont = spec_space();
        let j = url_answer(&ont, "https://social.example/acme/posts/123?token=abc").unwrap();
        assert_eq!(j["url"], "https://social.example/acme/posts/123");
        assert_eq!(j["connection"], "social");
        assert_eq!(j["page"], "posts");
        assert_eq!(j["pattern"], "/acme/posts/*");
        assert_eq!(j["holds"], json!(["Post"]), "no trust file: the names alone");
        assert_eq!(j["signed_in_as"], "Acme Shop");
        assert_eq!(j["notes"].as_array().unwrap().len(), 2);
        assert_eq!(j["hint"], "This is the page `posts` of `social`. It holds Post. You should be signed in as Acme Shop.");
        assert!(j.get("also").is_none());
        let text = j.to_string();
        assert!(!text.contains("token") && !text.contains("abc"), "{}", text);
        // an address nothing covers lists the sites known, and never says the address
        let e = url_answer(&ont, "https://other.example/x?token=abc#frag").unwrap_err();
        assert_eq!(e, "No website source here covers that address. Sites known: social (https://social.example).");
        let e = url_answer(&ont, "https://sam:hunter2@other.example/reset/a8f3k2j4h5g6d7s9;jsessionid=AB12CD34EF56").unwrap_err();
        assert!(!e.contains("hunter2") && !e.contains("reset") && !e.contains("AB12"), "{}", e);
        // a space with no website source says so
        let none = load("none", &[("ontology.yaml", ONT)]).0;
        assert!(url_answer(&none, "https://social.example/x").unwrap_err().contains("this space has no website source yet"));
        // an empty address says what is wrong
        for empty in ["", "   ", "?x=1", "#top"] {
            assert!(url_answer(&ont, empty).unwrap_err().starts_with("where_is needs the address of the page you are on"), "{:?}", empty);
        }
        // a `\`, a space or a control character: refused, as a browser reads it differently
        for odd in ["https://evil.example\\@social.example/acme/posts/1", "https://social.example/acme/posts/1 2", "https://social.example/acme/posts/\u{7}1"] {
            let e = url_answer(&ont, odd).unwrap_err();
            assert!(e.starts_with("That address has a `\\`, a space or a control character") && !e.contains("evil"), "{}", e);
        }
    }

    #[test]
    fn a_part_of_an_address_that_could_be_a_token_is_masked() {
        let ont = spec_space();
        let url = |a: &str| url_answer(&ont, a).unwrap()["url"].as_str().unwrap().to_string();
        assert_eq!(url("https://social.example/acme/posts/5f4dcc3b5aa765d61d8327deb882cf99"), "https://social.example/acme/posts/***", "lower-case hex");
        assert_eq!(url("https://social.example/acme/posts/a8f3k2j4h5g6d7s9b1c2"), "https://social.example/acme/posts/***", "20 letters and digits");
        assert_eq!(url("https://social.example/acme/posts/eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9"), "https://social.example/acme/posts/***");
        assert_eq!(url("https://social.example/acme/posts/1%3Ftoken%3Dabcdef"), "https://social.example/acme/posts/***");
        assert_eq!(url("https://social.example/acme/posts/1234567890123456789"), "https://social.example/acme/posts/1234567890123456789", "a 19-digit post id is an id");
        assert_eq!(url("https://social.example/acme/posts/my-very-long-post-title-about-spring"), "https://social.example/acme/posts/my-very-long-post-title-about-spring");
    }

    #[test]
    fn a_binding_on_no_page_is_w158_naming_the_pages() {
        let bad = "type: Post\nproperties:\n  post_id: { type: string, key: true }\nsource: { connection: social, table: post, key: post_id }\n";
        let metrics = "metrics:\n  - metric: reach\n    description: People who saw a post.\n    source: { connection: social, table: insights }\n";
        let ont = load("nopage", &[("ontology.yaml", ONT), ("sources/social.yaml", SOCIAL), ("types/post.yaml", bad), ("logic/metrics.yaml", metrics)]).0;
        let p = problems(&ont);
        assert_eq!(p.len(), 2, "{:?}", p);
        assert_eq!(p[0].0, "types/post.yaml");
        assert_eq!(p[0].1, "social");
        assert_eq!(p[0].2, "Post's `source:` names no page: `social` has no page `post`; its pages: posts, inbox, publishing");
        assert!(p[1].2.starts_with("metric reach's `source:` names no page: `social` has no page `insights`"), "{:?}", p[1]);
        let site = &sites(&ont)[0];
        assert_eq!(table_refusal(site, "post").unwrap(), "`social` has no page `post`; its pages: posts, inbox, publishing");
        assert_eq!(table_refusal(site, "posts"), None);
        assert!(table_refusal(&site_with("https://x.example", &[]), "posts").unwrap().contains("no pages yet"));
        assert_eq!(table_refusal(site, "https://social.example/acme?token=abc").unwrap(), "`table:` names no page of `social`; its pages: posts, inbox, publishing");
        // a binding to a hidden page names a page all the same
        let mut hidden = site.clone();
        hidden.pages_hidden.push("reset".into());
        assert_eq!(table_refusal(&hidden, "reset"), None);
        let good = metrics.replace("insights", "posts");
        let ont = load("metricpage", &[("ontology.yaml", ONT), ("sources/social.yaml", SOCIAL), ("types/post.yaml", POST), ("logic/metrics.yaml", &good)]).0;
        assert!(problems(&ont).is_empty(), "{:?}", problems(&ont));
        assert_eq!(sites(&ont)[0].holds(&ont, "posts"), vec!["Post", "metric reach"]);
    }

    #[test]
    fn nothing_planted_in_the_leak_space_comes_out_of_any_answer() {
        let ont = load("leak", &[("ontology.yaml", "name: acme-shop\nversion: 0.1.0\nformat: 4\ndescription: A shop's social page.\n"), ("sources/social.yaml", LEAK), ("types/post.yaml", LEAK_POST)]).0;
        let sd = &ont.sources["social"];
        let site = read(sd).unwrap();
        // the account and the pages that look like a login or a secret are left out and marked
        assert_eq!(site.url, "https://social.example/base");
        assert!(site.account.is_none() && site.account_hidden);
        assert_eq!(site.page_names(), vec!["posts"]);
        assert_eq!(site.pages_hidden, vec!["reset", "magic", "(page 4)"]);
        assert!(site.notes_hidden && site.notes.is_empty());
        let mut said: Vec<String> = vec![format!("{:?}", site)];
        for t in ["posts", "reset", "magic", "nested", "LEAKPAGENAME31?x=1", "none"] {
            said.push(where_is_fields(&site, t, Some("author is Acme Shop")).to_string());
        }
        said.push(describe_block(&ont, &site).to_string());
        said.push(summary_tail(&site));
        said.push(instances_hint("Post", &site, "posts"));
        said.push(serde_json::to_string(&other_settings(sd)).unwrap());
        for a in ["https://social.example/base/acme/posts/1", "https://social.example/reset/LEAKPATH28", "https://social.example/magic/5f4dcc3b5aa765d61d8327deb882cf99LEAKHEX30", "https://social.example/x"] {
            said.push(match url_answer(&ont, a) {
                Ok(j) => j.to_string(),
                Err(e) => e,
            });
        }
        said.extend(problems(&ont).into_iter().map(|p| p.2));
        said.extend(secret_problems(&ont).into_iter().map(|p| p.2));
        for s in &said {
            assert!(!s.contains("LEAK"), "{}", s);
        }
        assert_eq!(url_answer(&ont, "https://social.example/base/acme/posts/1").unwrap()["page"], "posts");
        // every setting that carries a planted value is hidden from `sources::safe_config` too
        for (k, v) in &sd.config {
            if serde_json::to_string(v).unwrap().contains("LEAK") {
                assert!(hidden_setting(sd, k), "{}", k);
            }
        }
        // what agents get instead of the account and the hidden pages
        let f = where_is_fields(&site, "reset", None);
        assert_eq!((f["account_hidden"].clone(), f["page_hidden"].clone()), (json!(true), json!(true)), "{}", f);
        assert!(f["recipe"]["words"].as_str().unwrap().contains("Lorefile doesn't show `social`'s account"));
        let d = describe_block(&ont, &site);
        assert_eq!(d["pages_hidden"], json!(["reset", "magic", "(page 4)"]));
        assert!(d["words"].as_str().unwrap().contains("Its account is not shown"));
        assert_eq!(summary_tail(&site), " · account not shown · 1 page");
    }

    #[test]
    fn a_space_written_for_0_3_5_keeps_its_settings_and_never_says_an_empty_address() {
        let ont = load("old", &[("ontology.yaml", "name: old-shop\nversion: 0.1.0\nformat: 4\ndescription: Written for 0.3.5.\n"), ("sources/portal.yaml", OLD), ("types/po.yaml", OLD_PO)]).0;
        let sd = &ont.sources["portal"];
        let other = other_settings(sd);
        assert_eq!(other["base_url"], "https://portal.example");
        assert_eq!(other["login_page"], "/signin");
        assert_eq!(other["region"], "eu");
        assert_eq!(other["notes"], "Export lives under Reports. Use the EU tenant.", "notes as one text are not read, so they are passed on");
        assert_eq!(other["pages"], json!(["orders", "invoices"]));
        assert!(other.get("account").is_none(), "the account is read (and hidden: it is a login)");
        let site = read(sd).unwrap();
        let f = where_is_fields(&site, "/orders/export", None);
        assert!(f.get("open").is_none() && f["recipe"].get("open").is_none(), "{}", f);
        let words = f["recipe"]["words"].as_str().unwrap();
        assert!(!words.contains("Open  ") && !words.contains("Open with") && words.starts_with("`portal` has no `url`, so Lorefile has no address to give"), "{}", words);
        assert!(f["account_hidden"] == true && f.get("signed_in_as").is_none());
        // a site with a url but a binding on no page opens the site's address, never an empty one
        let site = site_with("https://social.example", &[("posts", "/acme/posts/*")]);
        assert!(where_is_fields(&site, "post", None)["recipe"]["words"].as_str().unwrap().starts_with("Open https://social.example with your own browser tool and find the page yourself."));
        // a path page on a site with no url has no address either
        let bare = site_with("", &[("posts", "/acme/posts/*")]);
        let f = where_is_fields(&bare, "posts", None);
        assert!(f.get("open").is_none() && f.get("matches").is_none() && !f.to_string().contains("Open  "), "{}", f);
    }

    #[test]
    fn a_login_for_an_account_a_session_setting_and_a_secret_note_are_warned_about() {
        let src = SOCIAL.replace("account: Acme Shop", "account: sam@social.example").replace("sensitivity: internal", "sensitivity: internal\ncookie: abc123\nauth_cookie: x\nregion: eu")
            .replace("  - Scheduled posts live under Publishing tools, not the feed.", "  - Scheduled posts live under Publishing tools, password=hunter2");
        let ont = load("secrets", &[("ontology.yaml", ONT), ("sources/social.yaml", &src), ("types/post.yaml", POST)]).0;
        let p = problems(&ont);
        assert_eq!(p.len(), 1, "{:?}", p);
        assert_eq!(p[0].2, "source `social`: `account` has an `@`: an account is the name the site shows, not a login or an address");
        let w = secret_problems(&ont);
        let said: Vec<&str> = w.iter().map(|x| x.2.as_str()).collect();
        assert_eq!(w.len(), 3, "{:?}", said);
        // in the file's order: the notes come before the two settings
        assert!(said[0].starts_with("source `social`: note 2 carries a password, token or key"), "{:?}", said);
        assert!(said[1].contains("the setting `cookie` is named like a session") && said[2].contains("`auth_cookie`"), "{:?}", said);
        let all = format!("{:?}{:?}", p, w);
        assert!(!all.contains("hunter2") && !all.contains("abc123") && !all.contains("sam@"), "{}", all);
        let site = &sites(&ont)[0];
        assert!(site.notes_hidden && site.account_hidden);
        let f = where_is_fields(site, "posts", None);
        assert!(f.get("notes").is_none() && f["notes_hidden"] == true, "{}", f);
        assert!(!f.to_string().contains("hunter2") && !f.to_string().contains("avatar") && !f.to_string().contains("sam@"));
        let d = describe_block(&ont, site);
        assert!(d.get("notes").is_none() && !d.to_string().contains("hunter2"), "{}", d);
        // what other settings an agent gets: the region, never the cookies
        let o = other_settings(&ont.sources["social"]);
        assert_eq!(o["region"], "eu");
        assert_eq!((o["cookie"].clone(), o["auth_cookie"].clone()), (json!(crate::sources::HIDDEN), json!(crate::sources::HIDDEN)));
    }

    #[test]
    fn session_names_anywhere_and_at_any_depth_are_hidden_and_warned_about() {
        for k in [
            "cookie", "Cookies", "COOKIES", "Set-Cookie", "cookie_jar", "cookiejar", "cookie_value", "session_cookie_value", "session_id", "session id", "sessionid", "sessionId", "SESSIONID", "jsessionid",
            "PHPSESSID", "sid", "otp", "OTP", "otp_code", "otpCode", "one_time_code", "totp", "mfa", "mfa_code", "2fa", "passcode", "csrf", "xsrf", "bearer", "jwt", "authorization", "auth", "auth-cookie",
            "refresh", "recovery_code", "recovery_codes", "backup_codes", "storage_state", "magic_link", "pin", "login_session", "session_timeout",
        ] {
            assert!(is_session_setting(k), "{}", k);
        }
        for k in ["url", "account", "pinned", "shipping", "author", "side", "region", "base_url", "login_page", "description"] {
            assert!(!is_session_setting(k), "{}", k);
        }
        let s = src("connection: social\nkind: website\nurl: https://social.example\nregion: eu\nlogin:\n  user: sam\n  cookie: c1\nheaders:\n  - \"Authorization: Bearer xyz\"\nprofile:\n  - { name: Sam, settings: { theme: dark } }\npassword_env: SOCIAL_PASSWORD\n");
        assert!(hidden_setting(&s, "login") && hidden_setting(&s, "headers"));
        assert!(!hidden_setting(&s, "region") && !hidden_setting(&s, "profile") && !hidden_setting(&s, "url"));
        assert!(!hidden_setting(&s, "password_env"), "an environment variable's name is fine, as everywhere");
        let ont = load("deep", &[("ontology.yaml", ONT), ("sources/social.yaml", "connection: social\nkind: website\nurl: https://social.example\nlogin:\n  user: sam\n  cookie: c1\nheaders:\n  - \"Authorization: Bearer xyz\"\n")]).0;
        let w: Vec<String> = secret_problems(&ont).into_iter().map(|x| x.2).collect();
        assert_eq!(w.len(), 2, "{:#?}", w);
        assert!(w[0].contains("the setting `login` has `cookie` inside it, which is named like a session"), "{}", w[0]);
        assert!(w[1].contains("the setting `headers` holds text that names a session"), "{}", w[1]);
        assert!(!w.join(" ").contains("xyz") && !w.join(" ").contains("c1"));
    }

    #[test]
    fn a_note_that_says_a_password_or_a_code_is_a_secret() {
        for secret in [
            "The password is hunter2",
            "The password is ECHONOTE-hunter2",
            "password: hunter2",
            "Sign in with password=hunter2",
            "The passcode 4471 opens the admin screen",
            "Your code is 493817",
            "Use the code 9911 when asked",
            "Log in with user sam and pass x, the one-time code is 493817",
            "cookie sid=ECHONOTE2abcdef0123456789",
            "The code is sk_live_0123456789abcdefXYZ for now",
        ] {
            assert!(note_secret(secret).is_some(), "{}", secret);
            assert!(note_refusal(secret).unwrap().starts_with("a note never holds a secret"), "{}", secret);
        }
        for fine in [
            "The password manager fills the login.",
            "The password is in the vault, ask Sam.",
            "Check the code is correct before posting.",
            "Status code 404 means the post is gone.",
            "The account switcher is the avatar, top right.",
        ] {
            assert!(note_secret(fine).is_none(), "{}", fine);
        }
    }

    #[test]
    fn w158_says_what_is_not_shaped_right_without_echoing_a_value() {
        let src = "connection: social\nkind: website\nurl: social.example/x?session=s3cr3t\naccount: Acme Shop\npages:\n  posts: /acme/posts(\\d+)\n  inbox: acme/inbox\n  feed: /acme/feed*\n  home: 7\nnotes:\n  - fine\n  - |\n    two\n    lines\n  - 42\n";
        let ont = load("shape", &[("ontology.yaml", ONT), ("sources/social.yaml", src)]).0;
        let said: Vec<String> = problems(&ont).into_iter().map(|p| p.2).collect();
        assert_eq!(said.len(), 7, "{:#?}", said);
        assert_eq!(said[0], "source `social`: `url` is not an https:// or http:// address, like `https://social.example`");
        assert!(said[1].starts_with("source `social`: page `posts`: the pattern has `(`"), "{}", said[1]);
        assert_eq!(said[2], "source `social`: page `inbox`: the pattern is neither a path starting with `/` nor an https:// or http:// address");
        assert!(said[3].contains("page `feed`: the pattern uses `*` inside a part"), "{}", said[3]);
        assert!(said[4].contains("page `home` is not a pattern"), "{}", said[4]);
        assert_eq!(said[5], "source `social`: note 2 is more than one line; write each line as its own note");
        assert_eq!(said[6], "source `social`: note 3 is not a text; `notes` is a list of one-line texts");
        assert!(!said.join(" ").contains("s3cr3t"));
        let site = &sites(&ont)[0];
        assert_eq!(site.page_names(), vec!["posts", "inbox", "feed"]);
        assert_eq!(site.notes, vec!["fine"]);
        // no url, and pages and notes of the wrong shape
        let src = "connection: social\nkind: website\npages: [a, b]\nnotes: one note\n";
        let said: Vec<String> = problems(&load("shape2", &[("ontology.yaml", ONT), ("sources/social.yaml", src)]).0).into_iter().map(|p| p.2).collect();
        assert_eq!(said.len(), 3, "{:#?}", said);
        assert!(said[0].starts_with("source `social` has no `url`") && said[1].contains("`pages` is not a map") && said[2].contains("`notes` is not a list"), "{:#?}", said);
    }

    #[test]
    fn a_page_must_be_on_the_site_and_an_address_is_read_as_a_browser_reads_it() {
        let src = "connection: social\nkind: website\nurl: https://social.example\naccount: Acme Shop\npages:\n  login: https://social.example.evil.example/login\n  studio: https://studio.social.example/acme/*\n  plain: http://studio.social.example/plain\n  climb: /acme/../admin\n  back: /acme\\admin\n";
        let ont = load("hosts", &[("ontology.yaml", ONT), ("sources/social.yaml", src)]).0;
        let said: Vec<String> = problems(&ont).into_iter().map(|p| p.2).collect();
        assert_eq!(said.len(), 3, "{:#?}", said);
        assert_eq!(said[0], "source `social`: page `login`: the pattern is on `social.example.evil.example`, not on `social.example` or a sub-domain of it, so it is never matched");
        assert!(said[1].contains("page `climb`: the pattern has a `.` or `..` part"), "{}", said[1]);
        assert!(said[2].contains("page `back`: the pattern has a `\\`"), "{}", said[2]);
        assert!(url_answer(&ont, "https://social.example.evil.example/login").is_err(), "a look-alike host is never vouched for");
        assert_eq!(url_answer(&ont, "https://studio.social.example/acme/1").unwrap()["page"], "studio");
        assert_eq!(url_answer(&ont, "https://studio.social.example/plain").unwrap()["page"], "plain", "http:// is the same rule in W158 and the matcher");
        assert!(url_answer(&ont, "https://social.example/admin").is_err());
        // the ops say the same before anything is queued
        assert_eq!(host_refusal("https://social.example", "studio", "https://studio.social.example/acme/*"), None);
        assert_eq!(host_refusal("https://social.example", "posts", "/acme/posts/*"), None);
        assert_eq!(host_refusal("https://social.example", "login", "https://social.example.evil.example/login").unwrap(), "page `login`: the pattern is on `social.example.evil.example`, not on `social.example` or a sub-domain of it, so it is never matched; a page must be on the site's own address");
        assert!(host_refusal("", "studio", "https://studio.social.example/x").unwrap().contains("needs the site's `url` first"));
        assert!(page_refusal("climb", "/acme/../admin").unwrap().contains("`.` or `..`"));
        assert_eq!(page_refusal("plain", "http://studio.social.example/plain"), None);
        for bad in ["https://social.example\\@evil.example", "https://social.example/a b", "https://social.example/a/../b", "https://social.example/a;sid=1"] {
            assert!(url_refusal(bad).is_some(), "{}", bad);
        }
    }

    #[test]
    fn a_note_is_one_short_line_with_no_address_and_no_secret() {
        assert_eq!(note_refusal("The account switcher is the avatar, top right."), None);
        assert_eq!(note_refusal("Mention @acme in replies."), None, "a handle is no address");
        for bad in ["See https://social.example/help first.", "Old posts are on www.archive.example", "Write to sam@social.example for access."] {
            assert!(note_refusal(bad).unwrap().starts_with("a note has no address"), "{}", bad);
        }
        assert_eq!(note_refusal(&"x".repeat(200)), None);
        assert_eq!(note_refusal(&"x".repeat(201)).unwrap(), "a note is at most 200 characters; this one has 201: say it shorter, or as two notes");
        assert_eq!(note_refusal("one\ntwo").unwrap(), "a note is one line; send each line as its own note");
        let r = note_refusal("Sign in with password=hunter2").unwrap();
        assert!(r.starts_with("a note never holds a secret") && !r.contains("hunter2"), "{}", r);
        assert!(note_refusal("   ").unwrap().contains("empty"));
        assert_eq!(notes_refusal(&json!(["One.", "Two."])), None);
        assert_eq!(notes_refusal(&Json::Null), None);
        assert_eq!(notes_refusal(&json!(["One.", "a\nb"])).unwrap(), "note 2: a note is one line; send each line as its own note");
        assert_eq!(notes_refusal(&json!(["One.", 3])).unwrap(), "note 2: a note is a text");
        assert!(notes_refusal(&json!("One.")).unwrap().starts_with("`notes` is a list"));
    }

    #[test]
    fn the_ops_refuse_a_bad_address_account_or_page() {
        assert_eq!(url_refusal("https://social.example"), None);
        assert_eq!(url_refusal("http://intranet.example/app"), None);
        assert!(url_refusal("social.example").unwrap().contains("is not an https:// or http:// address"));
        assert!(url_refusal("https://").unwrap().contains("names no host"));
        let r = url_refusal("https://social.example/?session=s3cr3t").unwrap();
        assert!(r.contains("`?`, `#` or `;`") && !r.contains("s3cr3t"), "{}", r);
        assert!(!url_refusal("https://sam:hunter2@social.example").unwrap().contains("hunter2"));
        assert!(url_refusal("https://social.example/s/ghp_0123456789abcdefABCDEF0123").unwrap().contains("looks like it holds a secret"));
        assert_eq!(account_refusal("Acme Shop"), None);
        assert!(account_refusal("sam@social.example").unwrap().contains("not a login or an address"));
        assert!(account_refusal("Acme #2").unwrap().contains("`?` or `#`"));
        assert!(account_refusal("sk_live_0123456789abcdefXYZ").unwrap().contains("looks like it holds a secret"));
        assert_eq!(page_refusal("posts", "/acme/posts/*"), None);
        assert_eq!(page_refusal("studio", "https://studio.social.example/acme/**"), None);
        assert!(page_refusal("my posts", "/acme/posts/*").unwrap().starts_with("a page name is one plain word"));
        assert!(page_refusal("posts", "/acme/posts/[0-9]+").unwrap().contains("has `[`"));
        assert!(page_refusal("posts", "/acme/posts?id=*").unwrap().contains("`?`, `#` or `;`"));
        assert!(page_refusal("posts", "https://*.social.example/x").unwrap().contains("`*` inside"));
        let r = page_refusal("reset", "/reset/eyJhbGciOiJIUzI1NiJ9abcdef").unwrap();
        assert!(r.contains("looks like a secret") && !r.contains("eyJ"), "{}", r);
        assert!(page_refusal("magic", "/magic/5f4dcc3b5aa765d61d8327deb882cf99").unwrap().contains("looks like a secret"));
        assert_eq!(pages_refusal(&json!({ "posts": "/acme/posts/*", "inbox": "/acme/inbox/**" })), None);
        assert_eq!(pages_refusal(&Json::Null), None);
        assert!(pages_refusal(&json!({ "posts": 3 })).unwrap().contains("page `posts`: the pattern is a text"));
        assert!(pages_refusal(&json!(["/acme/posts/*"])).unwrap().starts_with("`pages` is a map"));
        assert!(pages_refusal(&json!({ "posts": "/acme/posts/*", "inbox": "inbox" })).unwrap().starts_with("page `inbox`: the pattern is neither"));
    }

    #[test]
    fn two_accounts_on_one_site_are_two_sources() {
        let brand = "connection: social_brand\nkind: website\nurl: https://social.example\naccount: Acme Shop\npages:\n  posts: /acme/posts/*\n";
        let owner = "connection: social_owner\nkind: website\nurl: https://social.example\naccount: Sam Rivera\npages:\n  profile_posts: /acme/posts/*\n";
        let post = POST.replace("connection: social,", "connection: social_brand,");
        let note = "type: OwnerPost\nproperties:\n  post_id: { type: string, key: true }\nsource: { connection: social_owner, table: profile_posts, key: post_id }\n";
        let ont = load("two", &[("ontology.yaml", ONT), ("sources/social_brand.yaml", brand), ("sources/social_owner.yaml", owner), ("types/post.yaml", &post), ("types/owner_post.yaml", note)]).0;
        assert!(problems(&ont).is_empty(), "{:?}", problems(&ont));
        let all = sites(&ont);
        assert_eq!(all.iter().map(|s| s.connection.as_str()).collect::<Vec<_>>(), vec!["social_brand", "social_owner"]);
        assert_eq!(where_is_fields(&all[0], "posts", None)["signed_in_as"], "Acme Shop");
        assert_eq!(where_is_fields(&all[1], "profile_posts", None)["signed_in_as"], "Sam Rivera");
        let j = url_answer(&ont, "https://social.example/acme/posts/5").unwrap();
        assert_eq!((j["connection"].as_str(), j["signed_in_as"].as_str(), j["holds"].clone()), (Some("social_brand"), Some("Acme Shop"), json!(["Post"])));
        assert_eq!(j["also"], json!([{ "connection": "social_owner", "page": "profile_posts", "holds": ["OwnerPost"], "signed_in_as": "Sam Rivera" }]));
        assert!(j["hint"].as_str().unwrap().ends_with("`social_owner` covers it too (signed in as Sam Rivera): check the name the page shows to know which applies."), "{}", j["hint"]);
    }

    #[test]
    fn an_address_says_when_what_it_holds_is_an_agents_unreviewed_guess() {
        let campaign = "type: Campaign\ndescription: A campaign.\nproperties:\n  campaign_id: { type: string, key: true }\nsource: { connection: social, table: publishing, key: campaign_id }\n";
        let files = [("ontology.yaml", ONT), ("sources/social.yaml", SOCIAL), ("types/post.yaml", POST), ("types/campaign.yaml", campaign)];
        let first = load("graded0", &files).0;
        let of = |n: &str| crate::trust::fingerprint(&crate::trust::things(&first, crate::trust::Kind::Binding)[n]);
        let trust = format!("trust:\n  bindings:\n    Campaign: {{ grade: proposed, by: \"agent via MCP\", at: 2026-12-01, of: {} }}\n    Post: {{ grade: accepted, by: \"Priya via page\", at: 2026-12-01, of: {} }}\n", of("Campaign"), of("Post"));
        let mut graded = files.to_vec();
        graded.push(("trust.yaml", &trust));
        let ont = load("graded", &graded).0;
        let j = url_answer(&ont, "https://social.example/acme/publishing_tools").unwrap();
        assert_eq!(j["holds"][0]["name"], "Campaign");
        assert_eq!(j["holds"][0]["grade"], "proposed");
        assert!(j["holds"][0]["say"].as_str().unwrap().starts_with("Unverified: an agent proposed"), "{}", j);
        assert_eq!(j["hint"], "This is the page `publishing` of `social`. It holds Campaign (unverified: an agent proposed it). You should be signed in as Acme Shop.");
        let j = url_answer(&ont, "https://social.example/acme/posts/1").unwrap();
        assert_eq!(j["holds"][0]["grade"], "accepted");
        assert_eq!(j["hint"], "This is the page `posts` of `social`. It holds Post. You should be signed in as Acme Shop.");
    }

    #[test]
    fn where_is_gives_where_to_start_the_account_the_notes_and_a_browse_recipe() {
        let ont = spec_space();
        let site = &sites(&ont)[0];
        let f = where_is_fields(site, "posts", None);
        assert_eq!(f["page"], "posts");
        assert_eq!(f["open"], "https://social.example/acme/posts/", "the fixed start, not an address ending in *");
        assert_eq!(f["matches"], "https://social.example/acme/posts/*");
        assert_eq!(f["signed_in_as"], "Acme Shop");
        assert_eq!(f["notes"][1], "Scheduled posts live under Publishing tools, not the feed.");
        assert_eq!(f["readable_here"], false);
        assert!(f.get("config").is_none() && f.get("problem").is_none());
        assert_eq!(f["recipe"]["how"], "browse");
        assert_eq!(f["recipe"]["connection"], "social");
        assert_eq!(f["recipe"]["page"], "posts");
        assert_eq!(f["recipe"]["open"], "https://social.example/acme/posts/");
        assert_eq!(f["recipe"]["words"], "Open a page that matches https://social.example/acme/posts/* with your own browser tool, signed in as Acme Shop. Check that name on the page before you act. Lorefile never opens a site.");
        let f = where_is_fields(site, "posts", Some("author is Acme Shop"));
        assert!(f["recipe"]["words"].as_str().unwrap().ends_with("Check that name on the page before you act. Keep only the rows where author is Acme Shop. Lorefile never opens a site."));
        // an exact page is opened as it is
        let f = where_is_fields(site, "publishing", None);
        assert_eq!(f["open"], "https://social.example/acme/publishing_tools");
        assert!(f.get("matches").is_none());
        assert!(f["recipe"]["words"].as_str().unwrap().starts_with("Open https://social.example/acme/publishing_tools with your own browser tool, signed in as Acme Shop."));
        // a table that names no page opens the site and says what is wrong
        let f = where_is_fields(site, "post", None);
        assert_eq!(f["open"], "https://social.example");
        assert_eq!(f["problem"], "`social` has no page `post`; its pages: posts, inbox, publishing");
        let bare = site_with("https://social.example", &[("posts", "/acme/posts/*")]);
        assert!(where_is_fields(&bare, "posts", None)["recipe"]["words"].as_str().unwrap().contains("names no account: ask the person"));
    }

    #[test]
    fn describe_summary_and_instances_give_the_spec_shapes() {
        let ont = spec_space();
        let site = &sites(&ont)[0];
        let d = describe_block(&ont, site);
        assert_eq!(d["url"], "https://social.example");
        assert_eq!(d["signed_in_as"], "Acme Shop");
        assert_eq!(d["pages"][0], json!({ "name": "posts", "pattern": "/acme/posts/*", "address": "https://social.example/acme/posts/*", "open": "https://social.example/acme/posts/", "holds": ["Post"] }));
        assert_eq!(d["pages"][1]["holds"], json!(["Reply"]));
        assert_eq!(d["pages"][2], json!({ "name": "publishing", "pattern": "/acme/publishing_tools", "address": "https://social.example/acme/publishing_tools", "open": "https://social.example/acme/publishing_tools", "holds": [] }));
        assert_eq!(d["notes"].as_array().unwrap().len(), 2);
        assert!(d.get("pages_hidden").is_none() && d.get("account_hidden").is_none());
        assert_eq!(d["words"], "Lorefile never opens this site and holds no login for it.");
        assert_eq!(summary_tail(site), " · signed in as Acme Shop · 3 pages");
        assert_eq!(summary_tail(&site_with("https://x.example", &[("a", "/a")])), " · 1 page");
        assert_eq!(summary_tail(&site_with("https://x.example", &[])), "");
        assert_eq!(instances_hint("Post", site, "posts"), "Post's rows are on a website (`social`, page `posts`). Open it with your own browser tool.");
        // a full-address pattern is shown cleaned
        let full = site_with("https://social.example", &[("studio", "HTTPS://Studio.Social.example:443/acme/*/")]);
        assert_eq!(describe_block(&ont, &full)["pages"][0]["pattern"], "https://studio.social.example/acme/*");
    }
}
