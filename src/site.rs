//! Websites as a source kind (#10, specs/2026-12-02-format-4-agent-features.md, Step B). A source
//! with `kind: website` keeps four settings in its open `config` map (`url`, `account`, `pages`,
//! `notes`), so no key is new: a format-4 copy that doesn't know the kind keeps them with W138.
//! This module reads them into a site, matches an address against the pages' patterns (`*` is one
//! path segment, `**` any number), drops an address's query before anything else, and says what
//! is not shaped right (W158). Lorefile never opens, reads or signs in to a site.
#![allow(dead_code)]

use crate::ontology::Ontology;
use crate::schema::SourceDef;
use serde_json::{json, Value as Json};
use serde_yaml::Value as Yaml;

/// One page of a site: its name (what a binding's `table:` says) and its pattern as written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    pub name: String,
    pub pattern: String,
}

/// A website source's four settings, read from its `config` map.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Site {
    pub connection: String,
    /// As written, trimmed ("" when missing).
    pub url: String,
    /// The name the site shows when signed in; never a login.
    pub account: Option<String>,
    /// In file order; entries that aren't name → text are left out (and are W158).
    pub pages: Vec<Page>,
    /// One-line texts in order; others are left out (W158).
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
    let url = setting("url").and_then(text).unwrap_or_default();
    let account = setting("account").and_then(text).filter(|a| !a.is_empty());
    let pages = match setting("pages") {
        Some(Yaml::Mapping(m)) => m.iter().filter_map(|(k, v)| Some(Page { name: k.as_str()?.to_string(), pattern: v.as_str()?.trim().to_string() })).collect(),
        _ => Vec::new(),
    };
    let notes = match setting("notes") {
        Some(Yaml::Sequence(items)) => items.iter().filter_map(Yaml::as_str).filter(|n| one_line(n)).map(|n| n.trim().to_string()).collect(),
        _ => Vec::new(),
    };
    let notes_hidden = note_texts(s).iter().any(|(_, n)| note_secret(n).is_some());
    Some(Site { connection: s.connection.clone(), url, account, pages, notes, notes_hidden, file: s.file.clone() })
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

/// Why a note looks like it holds a secret, if it does: the setting check
/// (`sheets::secret_value`) over the whole note and over each word, so a token inside a sentence
/// is found too.
pub fn note_secret(note: &str) -> Option<&'static str> {
    crate::sheets::secret_value(note).or_else(|| note.split_whitespace().map(|w| w.trim_matches(|c: char| matches!(c, '.' | ',' | ';' | ':' | '(' | ')' | '"' | '\'' | '`'))).find_map(crate::sheets::secret_value))
}

impl Site {
    /// The page a binding's `table:` names, by its exact name.
    pub fn page(&self, name: &str) -> Option<&Page> {
        self.pages.iter().find(|p| p.name == name)
    }

    pub fn page_names(&self) -> Vec<String> {
        self.pages.iter().map(|p| p.name.clone()).collect()
    }

    /// The site's address as answers show it: no query, no login, no trailing `/`.
    pub fn base(&self) -> String {
        clean_address(&self.url)
    }

    /// The full address of a page: the site's address and the path, or the pattern itself when
    /// it is a full address on another host of the site.
    pub fn address(&self, page: &Page) -> String {
        let p = page.pattern.trim();
        if is_full(p) {
            p.to_string()
        } else if p.starts_with('/') {
            format!("{}{}", self.base(), p)
        } else {
            format!("{}/{}", self.base(), p)
        }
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
/// matched, echoed or logged), a login before the host dropped, and a trailing `/` dropped. The
/// scheme and the host are lower-cased; the path keeps its case.
pub fn clean_address(url: &str) -> String {
    // the query and the fragment go first: they can carry a session or a person's details
    let cut = url.find(['?', '#']).map_or(url, |i| &url[..i]).trim();
    let (scheme, rest) = match cut.find("://") {
        Some(i) => (format!("{}://", cut[..i].to_ascii_lowercase()), &cut[i + 3..]),
        None => (String::new(), cut),
    };
    let (authority, path) = match rest.find('/') {
        Some(i) => rest.split_at(i),
        None => (rest, ""),
    };
    // `user:password@host`: the login is never kept, shown or matched
    let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h).to_lowercase();
    format!("{}{}{}", scheme, host, path.trim_end_matches('/'))
}

/// `https://` or `http://`, in any case: a full address rather than a path.
fn is_full(p: &str) -> bool {
    let low = p.trim_start().to_ascii_lowercase();
    low.starts_with("https://") || low.starts_with("http://")
}

/// A cleaned address split up: the host, and the path's segments (empty ones dropped).
struct Parts {
    host: String,
    segs: Vec<String>,
}

/// The scheme and host of a cleaned address, and the path after them (starting with `/`).
fn split_head(clean: &str) -> (&str, &str) {
    let start = clean.find("://").map_or(0, |i| i + 3);
    match clean[start..].find('/') {
        Some(i) => clean.split_at(start + i),
        None => (clean, ""),
    }
}

/// A path's segments, from `?` or `#` on ignored.
fn path_segs(path: &str) -> Vec<String> {
    let path = path.find(['?', '#']).map_or(path, |i| &path[..i]);
    path.split('/').filter(|s| !s.is_empty()).map(String::from).collect()
}

/// A cleaned address as host and segments; the scheme is ignored.
fn parts(clean: &str) -> Parts {
    let (head, path) = split_head(clean);
    let host = head.find("://").map_or(head, |i| &head[i + 3..]).to_string();
    Parts { host, segs: path_segs(path) }
}

/// A pattern as host and segments: a path joined to the site's address (and any path it has),
/// or a full address. `None` for a pattern that is neither, or a path on a site with no address:
/// such a pattern covers nothing (and is W158).
fn pattern_parts(site: &Site, pattern: &str) -> Option<Parts> {
    let p = pattern.trim();
    if is_full(p) {
        return Some(parts(&clean_address(p)));
    }
    if !p.starts_with('/') {
        return None;
    }
    let mut base = parts(&site.base());
    if base.host.is_empty() {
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
/// ignored.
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
/// to the one written first (and, across sources, the source written first).
pub fn lookup<'a>(sites: &'a [Site], address: &str) -> Vec<(&'a Site, &'a Page)> {
    ranked(sites, address).into_iter().map(|(_, s, p)| (s, p)).collect()
}

/// A cleaned address as an answer shows it: a part of the path that looks like a token (a reset
/// link's code, a session id) is shown as `***`.
fn shown(clean: &str) -> String {
    let (head, path) = split_head(clean);
    let segs: Vec<&str> = path.split('/').map(|s| if crate::sheets::secret_value(s).is_some() { "***" } else { s }).collect();
    format!("{}{}", head, segs.join("/"))
}

// ---------------------------------------------------------------------------
// The answers' pieces
// ---------------------------------------------------------------------------

/// The notes, or a mark that they are hidden; nothing when there are none.
fn put_notes(site: &Site, j: &mut Json) {
    if site.notes_hidden {
        j["notes_hidden"] = json!(true);
    } else if !site.notes.is_empty() {
        j["notes"] = json!(site.notes);
    }
}

/// "posts, inbox and publishing"-style lists, joined with commas.
fn listed(names: &[String]) -> String {
    names.join(", ")
}

/// "It holds Post and metric reach."
fn holds_words(holds: &[String]) -> String {
    match holds {
        [] => "No entity or metric is bound to it yet.".to_string(),
        [one] => format!("It holds {}.", one),
        many => format!("It holds {} and {}.", many[..many.len() - 1].join(", "), many[many.len() - 1]),
    }
}

/// Which account to be signed in as, or that the source names none.
fn account_words(site: &Site) -> String {
    match &site.account {
        Some(a) => format!("You should be signed in as {}.", a),
        None => format!("`{}` names no account: ask the person which one to use before you act.", site.connection),
    }
}

/// What `where_is("Post")` adds for a binding on a website source: `page`, `open`,
/// `signed_in_as`, `notes` (or `notes_hidden: true`), `readable_here: false` and a `browse`
/// recipe. No `config` block. `filter_words` is the binding's filter as
/// `crate::data::filter_words` says it ("author is Acme Shop"), or `None`; it is said before the
/// recipe's last sentence. A `table:` that names no page adds `problem` and opens the site.
pub fn where_is_fields(site: &Site, table: &str, filter_words: Option<&str>) -> Json {
    let table = table.trim();
    let page = site.page(table);
    let open = page.map(|p| site.address(p)).unwrap_or_else(|| site.base());
    let mut j = json!({ "page": table, "open": open });
    if let Some(a) = &site.account {
        j["signed_in_as"] = json!(a);
    }
    put_notes(site, &mut j);
    j["readable_here"] = json!(false);
    let mut words: Vec<String> = Vec::new();
    let find = if page.is_some() { String::new() } else { " and find the page yourself".to_string() };
    match &site.account {
        Some(a) => {
            words.push(format!("Open {} with your own browser tool{}, signed in as {}.", open, find, a));
            words.push("Check that name on the page before you act.".to_string());
        }
        None => {
            words.push(format!("Open {} with your own browser tool{}.", open, find));
            words.push(format!("`{}` names no account: ask the person which one to use before you act.", site.connection));
        }
    }
    if page.is_none() {
        let why = table_refusal(site, table).unwrap_or_default();
        words.push(format!("{}.", why));
        j["problem"] = json!(why);
    }
    if let Some(f) = filter_words.map(str::trim).filter(|f| !f.is_empty()) {
        words.push(if f.starts_with("Keep only") { f.to_string() } else { format!("Keep only the rows where {}.", f.trim_end_matches('.')) });
    }
    words.push("Lorefile never opens a site.".to_string());
    j["recipe"] = json!({ "how": "browse", "connection": site.connection, "page": table, "open": open, "words": words.join(" ") });
    j
}

/// `where_is(url=…)`: which page of which website source the address is, what it holds and who to
/// be signed in as. The address is cleaned before anything else, so its query and fragment are
/// never matched or echoed. `also` lists other sources covering it with an equally good pattern
/// (two accounts on one site). Err with one sentence, listing the sites known, when nothing
/// covers it.
pub fn url_answer(ont: &Ontology, url: &str) -> Result<Json, String> {
    let clean = clean_address(url);
    if clean.is_empty() {
        return Err("Give the address of the page you are on, like https://social.example/acme/posts/123.".to_string());
    }
    let all = sites(ont);
    let found = ranked(&all, &clean);
    let Some(&(best, site, page)) = found.first() else { return Err(unknown_address(&all, &clean)) };
    let holds = site.holds(ont, &page.name);
    let mut j = json!({ "url": shown(&clean), "connection": site.connection, "page": page.name, "pattern": page.pattern, "holds": holds });
    if let Some(a) = &site.account {
        j["signed_in_as"] = json!(a);
    }
    put_notes(site, &mut j);
    let mut hint = format!("This is the page `{}` of `{}`. {} {}", page.name, site.connection, holds_words(&holds), account_words(site));
    // another source covering it as well as the best one: one page each, the first that ties
    let mut also: Vec<Json> = Vec::new();
    let mut seen = vec![site.connection.as_str()];
    // `found` is best first, so the ties come straight after the first
    for &(_, s, p) in found.iter().skip(1).take_while(|(r, _, _)| *r == best) {
        if seen.contains(&s.connection.as_str()) {
            continue;
        }
        seen.push(&s.connection);
        let mut a = json!({ "connection": s.connection, "page": p.name, "holds": s.holds(ont, &p.name) });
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

/// The sentence for an address no website source covers, naming the sites known.
fn unknown_address(all: &[Site], clean: &str) -> String {
    if all.is_empty() {
        return format!("No website source here covers {}. This space has no website source yet; add_source with `kind: website` adds one.", shown(clean));
    }
    let known: Vec<String> = all.iter().map(|s| format!("{} ({})", s.connection, if s.base().is_empty() { "no url".to_string() } else { s.base() })).collect();
    format!("No website source here covers {}. Sites known: {}.", shown(clean), known.join(", "))
}

/// `describe("social")`'s `site` block: the address, the account, each page with its full address
/// and what is bound to it, the notes (or `notes_hidden: true`) and the sentence the page shows.
pub fn describe_block(ont: &Ontology, site: &Site) -> Json {
    let pages: Vec<Json> = site.pages.iter().map(|p| json!({ "name": p.name, "pattern": p.pattern, "open": site.address(p), "holds": site.holds(ont, &p.name) })).collect();
    let mut j = json!({ "url": site.base() });
    if let Some(a) = &site.account {
        j["signed_in_as"] = json!(a);
    }
    j["pages"] = json!(pages);
    let mut words = "Lorefile never opens this site and holds no login for it.".to_string();
    if site.notes_hidden {
        j["notes_hidden"] = json!(true);
        words.push_str(" Its notes are not shown: one looks like it holds a secret.");
    } else {
        j["notes"] = json!(site.notes);
    }
    j["words"] = json!(words);
    j
}

/// The summary's tail for the source line: " · signed in as Acme Shop · 3 pages".
pub fn summary_tail(site: &Site) -> String {
    let mut out = String::new();
    if let Some(a) = &site.account {
        out.push_str(&format!(" · signed in as {}", a));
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
/// a query.
fn url_problem(url: &str) -> Option<String> {
    let u = url.trim();
    if u.is_empty() {
        return Some("is empty: give the site's address, like `https://social.example`".to_string());
    }
    if u.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Some("has a space or a line break in it".to_string());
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
    if u.contains(['?', '#']) {
        return Some("has a `?` or `#` part; give the site's address alone".to_string());
    }
    None
}

/// The characters a pattern never uses: patterns are globs, not regular expressions.
const REGEX_CHARS: [char; 11] = ['(', ')', '[', ']', '{', '}', '^', '$', '|', '\\', '+'];

/// What is wrong with a page's pattern, said after "the pattern".
fn pattern_problem(pattern: &str) -> Option<String> {
    let p = pattern.trim();
    if p.is_empty() {
        return Some("is empty: write a path like `/acme/posts/*`".to_string());
    }
    if p.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Some("has a space or a line break in it".to_string());
    }
    let full = p.to_ascii_lowercase().starts_with("https://");
    if !full && !p.starts_with('/') {
        return Some("is neither a path starting with `/` nor an https:// address".to_string());
    }
    if let Some(c) = p.chars().find(|c| REGEX_CHARS.contains(c)) {
        return Some(format!("has `{}`, which patterns don't use: `*` stands for one path segment, `**` for any number, and nothing else is special", c));
    }
    if p.contains(['?', '#']) {
        return Some("has a `?` or `#` part; leave it out, since it is ignored when matching".to_string());
    }
    let (head, path) = if full { split_head(p) } else { ("", p) };
    if head.contains('@') {
        return Some("has a login before the host; give the address alone".to_string());
    }
    if head.contains('*') || path.split('/').any(|s| s.contains('*') && !is_wild(s)) {
        return Some("uses `*` inside a part of the address; `*` stands for a whole path segment, like `/acme/posts/*`".to_string());
    }
    None
}

/// Whether a text looks like it holds a secret, as a whole or in one part of a path. Only the ops
/// refuse on it: in a file, the setting check (W130, `sources::warnings`) says it already.
fn looks_secret(v: &str) -> bool {
    crate::sheets::secret_value(v).is_some() || v.split('/').any(|s| crate::sheets::secret_value(s).is_some())
}

/// What is wrong with an account name: an `@` (a login or an email), or more than one line.
fn account_problem(account: &str) -> Option<&'static str> {
    if account.contains('@') {
        Some("has an `@`: an account is the name the site shows, not a login or an address")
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
/// (file, connection, sentence): no url or not http(s); `pages` not a map of name → pattern, or a
/// pattern not shaped right; a binding (entity, copy, metric or variant) whose `table:` names no
/// page; `notes` not a list of one-line texts; `account` with an `@`. A binding's problem is
/// filed under the binding's own file.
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
    match s.config.get("url") {
        None | Some(Yaml::Null) => out.push(format!("source `{}` has no `url`: give the site's address, like `url: https://social.example`", c)),
        Some(v) => match text(v) {
            None => out.push(format!("source `{}`: `url` is not an address; write it as text, like `url: https://social.example`", c)),
            Some(u) => out.extend(url_problem(&u).map(|why| format!("source `{}`: `url` {}", c, why))),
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
                    (Some(name), Some(p)) => out.extend(pattern_problem(p).map(|why| format!("source `{}`: page `{}`: the pattern {}", c, name, why))),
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

/// Settings named like a session: never a site's setting, by their name alone (W130).
pub const SESSION_SETTINGS: [&str; 8] = ["cookie", "cookies", "session", "session_id", "otp", "totp", "recovery_code", "pin"];

/// Whether a setting is named like a session: one of `SESSION_SETTINGS`, or a name ending in one
/// (`auth_cookie`, `login_session`), in any case, with `-` or a space read as `_`.
pub fn is_session_setting(key: &str) -> bool {
    let k: String = key.trim().to_lowercase().chars().map(|c| if c == '-' || c == ' ' { '_' } else { c }).collect();
    SESSION_SETTINGS.iter().any(|s| k == *s || k.ends_with(&format!("_{}", s)))
}

/// W130 additions for a website source, as (file, connection, sentence): a setting named like a
/// session, by its name alone; a note that looks like it holds a secret (the notes are then hidden
/// from agents). The value is never said.
pub fn secret_problems(ont: &Ontology) -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    for s in ont.sources.values().filter(|s| is_website(s)) {
        let mut say = |sentence: String| out.push((s.file.clone(), s.connection.clone(), sentence));
        for k in s.config.keys().filter(|k| is_session_setting(k)) {
            say(format!("source `{}`: the setting `{}` is named like a session (a cookie, a session or a one-time code). Lorefile never shows it and never holds a login; take it out, and let the person sign in with their own browser", s.connection, k));
        }
        for (i, n) in note_texts(s) {
            if let Some(why) = note_secret(&n) {
                say(format!("source `{}`: note {} {}. Agents get none of this source's notes until it is taken out; a note says how the site works, never a login or a code", s.connection, i, why));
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
    let why = account_problem(account).or_else(|| crate::sheets::secret_value(account).map(|_| "looks like it holds a secret"));
    why.map(|why| format!("the account {}; write the name the site shows when signed in, like `Acme Shop`", why))
}

/// One page: its name is a plain word, its pattern follows W158's rules and holds nothing that
/// looks like a secret.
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

/// `set_source` on a website: the `table:` must name one of the site's pages.
pub fn table_refusal(site: &Site, table: &str) -> Option<String> {
    let t = table.trim();
    if site.page(t).is_some() {
        return None;
    }
    // a name that looks like an address is not said back: it could carry a query
    let what = if sayable(t) { format!("`{}` has no page `{}`", site.connection, t) } else { format!("`table:` names no page of `{}`", site.connection) };
    Some(if site.pages.is_empty() { format!("{}; it has no pages yet (add one with add_site_page)", what) } else { format!("{}; its pages: {}", what, listed(&site.page_names())) })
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

/// A setting a website source is never given: one named like a session.
pub fn setting_refusal(key: &str) -> Option<String> {
    is_session_setting(key).then(|| format!("`{}` is named like a session (a cookie, a session or a one-time code); Lorefile never holds a login: leave it out, and let the person sign in with their own browser", key.trim()))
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
        Site { connection: "social".into(), url: url.into(), account: None, pages: pages.iter().map(|(n, p)| Page { name: n.to_string(), pattern: p.to_string() }).collect(), notes: vec![], notes_hidden: false, file: "sources/social.yaml".into() }
    }

    fn names(found: &[(&Site, &Page)]) -> Vec<String> {
        found.iter().map(|(s, p)| format!("{}.{}", s.connection, p.name)).collect()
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
        assert_eq!(s.page_names(), vec!["posts", "inbox", "publishing"]);
        assert_eq!(s.notes.len(), 2);
        assert!(!s.notes_hidden);
        assert_eq!(s.address(s.page("posts").unwrap()), "https://social.example/acme/posts/*");
        assert_eq!(s.holds(&ont, "posts"), vec!["Post"]);
        assert!(s.holds(&ont, "publishing").is_empty());
        // another kind is not a site; the kind is read in any case
        let mut other: SourceDef = serde_yaml::from_str("connection: wh\nkind: postgres\nurl: https://x.example\n").unwrap();
        assert!(read(&other).is_none());
        other.kind = "WebSite".into();
        assert!(is_website(&other) && read(&other).is_some());
    }

    #[test]
    fn addresses_are_cleaned_before_anything_else() {
        assert_eq!(clean_address("https://User:pw@Social.Example/Acme/posts/123/?token=abc#top"), "https://social.example/Acme/posts/123");
        assert_eq!(clean_address("HTTPS://social.example/"), "https://social.example");
        assert_eq!(clean_address("https://social.example#x/y"), "https://social.example");
        assert_eq!(clean_address("social.example/acme?x=1"), "social.example/acme");
        assert_eq!(clean_address(clean_address("https://a@B.example/x/?q").as_str()), "https://b.example/x", "cleaning twice changes nothing");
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
    }

    #[test]
    fn query_fragment_trailing_slash_host_case_and_scheme_are_ignored_but_path_case_is_kept() {
        let s = site_with("https://social.example", &[]);
        assert!(covers(&s, "/acme/posts/*", "https://social.example/acme/posts/123?ref=mail#top"));
        assert!(covers(&s, "/acme/posts/*", "https://social.example/acme/posts/123/"));
        assert!(covers(&s, "/acme/publishing_tools/", "https://social.example/acme/publishing_tools"));
        assert!(covers(&s, "/acme/posts/*", "https://SOCIAL.Example/acme/posts/1"));
        assert!(covers(&s, "/acme/posts/*", "http://social.example/acme/posts/1"));
        assert!(!covers(&s, "/acme/posts/*", "https://social.example/Acme/posts/1"), "the path keeps its case");
        assert!(!covers(&s, "/acme/posts/*", "https://other.example/acme/posts/1"));
        // a url with a path: patterns are joined to it
        let deep = site_with("https://social.example/acme/", &[]);
        assert!(covers(&deep, "/posts/*", "https://social.example/acme/posts/9"));
        assert!(!covers(&deep, "/posts/*", "https://social.example/posts/9"));
        // a full address on another host of the site
        assert!(covers(&s, "https://studio.social.example/acme/**", "https://Studio.social.example/acme/x"));
        assert!(!covers(&s, "https://studio.social.example/acme/**", "https://social.example/acme/x"));
        // a pattern that is neither a path nor an address covers nothing; nor a path on a site with no url
        assert!(!covers(&s, "acme/posts/*", "https://social.example/acme/posts/1"));
        assert!(!covers(&site_with("", &[]), "/acme/posts/*", "/acme/posts/1"));
    }

    #[test]
    fn the_longer_fixed_start_wins_and_a_tie_goes_to_the_first_written() {
        let s = site_with("https://social.example", &[("all", "/acme/**"), ("posts", "/acme/posts/*"), ("any_post", "/acme/posts/**")]);
        let sites = [s];
        assert_eq!(names(&lookup(&sites, "https://social.example/acme/posts/1")), vec!["social.posts", "social.any_post", "social.all"]);
        assert_eq!(names(&lookup(&sites, "https://social.example/acme/inbox/1")), vec!["social.all"]);
        assert!(lookup(&sites, "https://social.example/other").is_empty());
        // the same two patterns the other way round: the first written still wins the tie
        let flipped = [site_with("https://social.example", &[("any_post", "/acme/posts/**"), ("posts", "/acme/posts/*")])];
        assert_eq!(names(&lookup(&flipped, "https://social.example/acme/posts/1"))[0], "social.any_post");
        // an exact page beats a wildcard with the same fixed start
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
        assert_eq!(j["holds"], json!(["Post"]));
        assert_eq!(j["signed_in_as"], "Acme Shop");
        assert_eq!(j["notes"].as_array().unwrap().len(), 2);
        assert_eq!(j["hint"], "This is the page `posts` of `social`. It holds Post. You should be signed in as Acme Shop.");
        assert!(j.get("also").is_none());
        let text = j.to_string();
        assert!(!text.contains("token") && !text.contains("abc"), "{}", text);
        // an address nothing covers lists the sites known, and never says the query either
        let e = url_answer(&ont, "https://other.example/x?token=abc#frag").unwrap_err();
        assert_eq!(e, "No website source here covers https://other.example/x. Sites known: social (https://social.example).");
        // a login in the address and a token in the path are not said back
        let e = url_answer(&ont, "https://sam:hunter2@other.example/reset/eyJhbGciOiJIUzI1NiJ9abcdef").unwrap_err();
        assert!(!e.contains("hunter2") && !e.contains("eyJ") && e.contains("https://other.example/reset/***"), "{}", e);
        // a space with no website source says so
        let none = load("none", &[("ontology.yaml", ONT)]).0;
        assert!(url_answer(&none, "https://social.example/x").unwrap_err().contains("This space has no website source yet"));
        assert!(url_answer(&ont, "  ?x=1").is_err());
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
        // a metric bound to a page it names holds it
        let good = metrics.replace("insights", "posts");
        let ont = load("metricpage", &[("ontology.yaml", ONT), ("sources/social.yaml", SOCIAL), ("types/post.yaml", POST), ("logic/metrics.yaml", &good)]).0;
        assert!(problems(&ont).is_empty(), "{:?}", problems(&ont));
        assert_eq!(sites(&ont)[0].holds(&ont, "posts"), vec!["Post", "metric reach"]);
    }

    #[test]
    fn a_login_for_an_account_a_cookie_and_a_secret_note_are_warned_about() {
        let src = SOCIAL.replace("account: Acme Shop", "account: sam@social.example").replace("sensitivity: internal", "sensitivity: internal\ncookie: abc123\nauth_cookie: x\nsession_timeout: 30m")
            .replace("  - Scheduled posts live under Publishing tools, not the feed.", "  - Scheduled posts live under Publishing tools, password=hunter2");
        let ont = load("secrets", &[("ontology.yaml", ONT), ("sources/social.yaml", &src), ("types/post.yaml", POST)]).0;
        let p = problems(&ont);
        assert_eq!(p.len(), 1, "{:?}", p);
        assert_eq!(p[0].2, "source `social`: `account` has an `@`: an account is the name the site shows, not a login or an address");
        let w = secret_problems(&ont);
        let said: Vec<&str> = w.iter().map(|x| x.2.as_str()).collect();
        assert_eq!(w.len(), 3, "{:?}", said);
        assert!(said[0].contains("the setting `cookie` is named like a session") && said[1].contains("`auth_cookie`"), "{:?}", said);
        assert!(said[2].starts_with("source `social`: note 2 carries a password, token or key"), "{:?}", said);
        let all = format!("{:?}{:?}", p, w);
        assert!(!all.contains("hunter2") && !all.contains("abc123") && !all.contains("sam@"), "{}", all);
        // the notes are hidden from agents, all of them
        let site = &sites(&ont)[0];
        assert!(site.notes_hidden);
        let f = where_is_fields(site, "posts", None);
        assert!(f.get("notes").is_none() && f["notes_hidden"] == true, "{}", f);
        assert!(!f.to_string().contains("hunter2") && !f.to_string().contains("avatar"));
        let d = describe_block(&ont, site);
        assert!(d.get("notes").is_none() && !d.to_string().contains("hunter2"), "{}", d);
        // a token inside a sentence is found too
        assert!(note_secret("The code is sk_live_0123456789abcdefXYZ for now").is_some());
        assert!(note_secret("The password manager fills the login.").is_none());
    }

    #[test]
    fn w158_says_what_is_not_shaped_right_without_echoing_a_value() {
        let src = "connection: social\nkind: website\nurl: social.example/x?session=s3cr3t\naccount: Acme Shop\npages:\n  posts: /acme/posts(\\d+)\n  inbox: acme/inbox\n  feed: /acme/feed*\n  home: 7\nnotes:\n  - fine\n  - |\n    two\n    lines\n  - 42\n";
        let ont = load("shape", &[("ontology.yaml", ONT), ("sources/social.yaml", src)]).0;
        let said: Vec<String> = problems(&ont).into_iter().map(|p| p.2).collect();
        assert_eq!(said.len(), 7, "{:#?}", said);
        assert_eq!(said[0], "source `social`: `url` is not an https:// or http:// address, like `https://social.example`");
        assert!(said[1].starts_with("source `social`: page `posts`: the pattern has `(`"), "{}", said[1]);
        assert_eq!(said[2], "source `social`: page `inbox`: the pattern is neither a path starting with `/` nor an https:// address");
        assert!(said[3].contains("page `feed`: the pattern uses `*` inside a part"), "{}", said[3]);
        assert!(said[4].contains("page `home` is not a pattern"), "{}", said[4]);
        assert_eq!(said[5], "source `social`: note 2 is more than one line; write each line as its own note");
        assert_eq!(said[6], "source `social`: note 3 is not a text; `notes` is a list of one-line texts");
        assert!(!said.join(" ").contains("s3cr3t"));
        // what is left out of the site: the entries W158 names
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
        // the list form, as add_source takes it
        assert_eq!(notes_refusal(&json!(["One.", "Two."])), None);
        assert_eq!(notes_refusal(&Json::Null), None);
        assert_eq!(notes_refusal(&json!(["One.", "a\nb"])).unwrap(), "note 2: a note is one line; send each line as its own note");
        assert_eq!(notes_refusal(&json!(["One.", 3])).unwrap(), "note 2: a note is a text");
        assert!(notes_refusal(&json!("One.")).unwrap().starts_with("`notes` is a list"));
    }

    #[test]
    fn the_ops_refuse_a_bad_address_account_page_or_setting() {
        assert_eq!(url_refusal("https://social.example"), None);
        assert_eq!(url_refusal("http://intranet.example/app"), None);
        assert!(url_refusal("social.example").unwrap().contains("is not an https:// or http:// address"));
        assert!(url_refusal("https://").unwrap().contains("names no host"));
        let r = url_refusal("https://social.example/?session=s3cr3t").unwrap();
        assert!(r.contains("`?` or `#`") && !r.contains("s3cr3t"), "{}", r);
        assert!(!url_refusal("https://sam:hunter2@social.example").unwrap().contains("hunter2"));
        assert_eq!(account_refusal("Acme Shop"), None);
        assert!(account_refusal("sam@social.example").unwrap().contains("not a login or an address"));
        assert_eq!(page_refusal("posts", "/acme/posts/*"), None);
        assert_eq!(page_refusal("studio", "https://studio.social.example/acme/**"), None);
        assert!(page_refusal("my posts", "/acme/posts/*").unwrap().starts_with("a page name is one plain word"));
        assert!(page_refusal("posts", "/acme/posts/[0-9]+").unwrap().contains("has `[`"));
        assert!(page_refusal("posts", "http://social.example/acme").unwrap().contains("neither a path"));
        assert!(page_refusal("posts", "/acme/posts?id=*").unwrap().contains("`?` or `#`"));
        assert!(page_refusal("posts", "https://*.social.example/x").unwrap().contains("`*` inside"));
        let r = page_refusal("reset", "/reset/eyJhbGciOiJIUzI1NiJ9abcdef").unwrap();
        assert!(r.contains("looks like a secret") && !r.contains("eyJ"), "{}", r);
        assert!(account_refusal("sk_live_0123456789abcdefXYZ").unwrap().contains("looks like it holds a secret"));
        assert!(url_refusal("https://social.example/s/ghp_0123456789abcdefABCDEF0123").unwrap().contains("looks like it holds a secret"));
        // a table that looks like an address is not said back
        let site = site_with("https://social.example", &[("posts", "/acme/posts/*")]);
        let r = table_refusal(&site, "https://social.example/acme?token=abc").unwrap();
        assert_eq!(r, "`table:` names no page of `social`; its pages: posts");
        assert_eq!(pages_refusal(&json!({ "posts": "/acme/posts/*", "inbox": "/acme/inbox/**" })), None);
        assert_eq!(pages_refusal(&Json::Null), None);
        assert!(pages_refusal(&json!({ "posts": 3 })).unwrap().contains("page `posts`: the pattern is a text"));
        assert!(pages_refusal(&json!(["/acme/posts/*"])).unwrap().starts_with("`pages` is a map"));
        assert!(pages_refusal(&json!({ "posts": "/acme/posts/*", "inbox": "inbox" })).unwrap().starts_with("page `inbox`: the pattern is neither"));
        for k in ["cookie", "Cookies", "session_id", "OTP", "totp", "recovery_code", "pin", "auth-cookie", "login_session"] {
            assert!(setting_refusal(k).is_some(), "{}", k);
        }
        for k in ["url", "account", "session_timeout", "pinned", "shipping"] {
            assert_eq!(setting_refusal(k), None, "{}", k);
        }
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
    fn where_is_gives_the_page_the_account_the_notes_and_a_browse_recipe() {
        let ont = spec_space();
        let site = &sites(&ont)[0];
        let f = where_is_fields(site, "posts", None);
        assert_eq!(f["page"], "posts");
        assert_eq!(f["open"], "https://social.example/acme/posts/*");
        assert_eq!(f["signed_in_as"], "Acme Shop");
        assert_eq!(f["notes"][1], "Scheduled posts live under Publishing tools, not the feed.");
        assert_eq!(f["readable_here"], false);
        assert!(f.get("config").is_none() && f.get("problem").is_none());
        assert_eq!(f["recipe"]["how"], "browse");
        assert_eq!(f["recipe"]["connection"], "social");
        assert_eq!(f["recipe"]["page"], "posts");
        assert_eq!(f["recipe"]["words"], "Open https://social.example/acme/posts/* with your own browser tool, signed in as Acme Shop. Check that name on the page before you act. Lorefile never opens a site.");
        let f = where_is_fields(site, "posts", Some("author is Acme Shop"));
        assert_eq!(f["recipe"]["words"], "Open https://social.example/acme/posts/* with your own browser tool, signed in as Acme Shop. Check that name on the page before you act. Keep only the rows where author is Acme Shop. Lorefile never opens a site.");
        // a table that names no page opens the site and says what is wrong
        let f = where_is_fields(site, "post", None);
        assert_eq!(f["open"], "https://social.example");
        assert_eq!(f["problem"], "`social` has no page `post`; its pages: posts, inbox, publishing");
        // no account: the agent is told to ask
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
        assert_eq!(d["pages"][0], json!({ "name": "posts", "pattern": "/acme/posts/*", "open": "https://social.example/acme/posts/*", "holds": ["Post"] }));
        assert_eq!(d["pages"][1]["holds"], json!(["Reply"]));
        assert_eq!(d["pages"][2], json!({ "name": "publishing", "pattern": "/acme/publishing_tools", "open": "https://social.example/acme/publishing_tools", "holds": [] }));
        assert_eq!(d["notes"].as_array().unwrap().len(), 2);
        assert_eq!(d["words"], "Lorefile never opens this site and holds no login for it.");
        assert_eq!(summary_tail(site), " · signed in as Acme Shop · 3 pages");
        assert_eq!(summary_tail(&site_with("https://x.example", &[("a", "/a")])), " · 1 page");
        assert_eq!(summary_tail(&site_with("https://x.example", &[])), "");
        assert_eq!(instances_hint("Post", site, "posts"), "Post's rows are on a website (`social`, page `posts`). Open it with your own browser tool.");
    }
}
