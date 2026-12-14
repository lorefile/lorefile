//! References (0.4.17): screenshots, emails, call notes and PDFs kept in the user's own storage,
//! never in Lorefile. Two parts, and neither is a format change:
//!
//! - **Where your files live.** A source whose own settings say `holds: references` is a place for
//!   files: a GitHub repo, a Google Drive folder, an Obsidian vault (`kind: markdown`), a bucket.
//!   It may give its address (`url`, https only), a saving rule (`save_to: clients/<client>/`) and
//!   `default: true`. A source keeps any setting in format 5, so no key is new.
//! - **A reference.** A `decided:` entry whose source is a link, usually `kind: file` with the
//!   file's path in that place (`ref`) and its https address (`link`): the file is evidence for the
//!   definition it sits on.
//!
//! Lorefile keeps the map, never the file: it never opens, fetches, previews, uploads or copies
//! one, holds no login for any of these places, and runs no connector. An agent saves a file with
//! its own connector, then links it with the ops it already has (`add_decision`).

use crate::ontology::Ontology;
use crate::schema::{DecisionSource, SourceDef};
use serde_json::{json, Value as Json};
use serde_yaml::Value as Yaml;

/// The word a place for files says in `holds:`.
pub const HOLDS: &str = "references";

/// The decision-source kind for a plain file kept in the user's own storage (a screenshot, a PDF,
/// a saved email): known by name from 0.4.17, which the stability list lets grow.
pub const FILE_KIND: &str = "file";

/// The line every list of references carries.
pub const KEPT: &str = "Kept in your storage, not in Lorefile: Lorefile has only the link and never opens it.";

/// A place for files, read from a source's own settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Store {
    pub connection: String,
    /// The kind of place as written: `github`, `google_drive`, `markdown`, `gcs`, `s3` …
    pub kind: String,
    pub description: String,
    /// Its https address with no trailing `/`, when it gives a good one (`link_problem`).
    pub url: Option<String>,
    /// Why `url` is not used, when one is written and it isn't a plain https address.
    pub url_problem: Option<String>,
    /// The saving rule, one line: `clients/<client>/`.
    pub save_to: Option<String>,
    /// Marked `default: true`.
    pub default: bool,
    pub file: String,
}

/// Is this source a place for files (`holds: references`, in any case)?
pub fn is_store(s: &SourceDef) -> bool {
    s.config.get("holds").and_then(Yaml::as_str).is_some_and(|h| h.trim().eq_ignore_ascii_case(HOLDS))
}

fn one_line(v: &Yaml) -> Option<String> {
    let t = match v {
        Yaml::String(s) => s.trim().to_string(),
        Yaml::Number(n) => n.to_string(),
        _ => return None,
    };
    (!t.is_empty() && !t.chars().any(char::is_control)).then_some(t)
}

/// The place for files a source describes; `None` unless it holds references.
pub fn read(s: &SourceDef) -> Option<Store> {
    if !is_store(s) {
        return None;
    }
    let (mut url, mut url_problem) = (None, None);
    if let Some(v) = s.config.get("url") {
        match v.as_str().map(str::trim).filter(|u| !u.is_empty()) {
            Some(u) => match link_problem(u) {
                // a query is never part of a place's address: it can carry a session
                None if u.contains(['?', '#']) => url_problem = Some("has a `?` or `#` part; give the place's address alone".to_string()),
                None => url = Some(u.trim_end_matches('/').to_string()),
                Some(why) => url_problem = Some(why),
            },
            None => url_problem = Some("is not an address".to_string()),
        }
    }
    let save_to = s.config.get("save_to").and_then(one_line);
    let default = matches!(s.config.get("default"), Some(Yaml::Bool(true)));
    Some(Store { connection: s.connection.clone(), kind: s.kind.trim().to_string(), description: s.description.trim().to_string(), url, url_problem, save_to, default, file: s.file.clone() })
}

/// Every place for files, the default first (the first marked `default: true`; when none is marked
/// and there is only one, that one), then the others in file order.
pub fn stores(ont: &Ontology) -> Vec<Store> {
    let mut all: Vec<Store> = ont.sources.values().filter_map(read).collect();
    if let Some(i) = all.iter().position(|s| s.default) {
        let d = all.remove(i);
        all.insert(0, d);
    }
    all
}

/// The place a new file goes: the one marked default, or the only one.
pub fn default_store(ont: &Ontology) -> Option<Store> {
    let all = stores(ont);
    match all.first() {
        Some(s) if s.default || all.len() == 1 => Some(s.clone()),
        _ => None,
    }
}

/// The kind of place in words: "a GitHub repo", "a Google Drive folder", "an Obsidian vault".
pub fn kind_words(kind: &str) -> String {
    match kind.trim().to_ascii_lowercase().as_str() {
        "github" => "a GitHub repo".into(),
        "google_drive" | "gdrive" | "drive" => "a Google Drive folder".into(),
        "markdown" | "obsidian" => "an Obsidian vault (Markdown notes)".into(),
        "gcs" => "a Google Cloud Storage bucket".into(),
        "s3" => "an S3 bucket".into(),
        "azure_blob" => "an Azure storage container".into(),
        "dropbox" => "a Dropbox folder".into(),
        "onedrive" => "a OneDrive folder".into(),
        "notion" => "a Notion workspace".into(),
        "" => "a place for files".into(),
        other => format!("a {} place for files", other),
    }
}

/// The connector an agent saves with: "your own GitHub connector".
pub fn connector_words(kind: &str) -> String {
    let name = match kind.trim().to_ascii_lowercase().as_str() {
        "github" => "GitHub",
        "google_drive" | "gdrive" | "drive" => "Google Drive",
        "markdown" | "obsidian" => "Obsidian (or file)",
        "gcs" => "Google Cloud Storage",
        "s3" => "S3",
        "azure_blob" => "Azure storage",
        "dropbox" => "Dropbox",
        "onedrive" => "OneDrive",
        "notion" => "Notion",
        _ => return "your own connector for it".into(),
    };
    format!("your own {} connector", name)
}

/// Why a link can't be kept as a reference, if it can't: Lorefile keeps only an https address, with
/// no login before the host and nothing in it that signs you in (a token, a key, a signature). The
/// link is never echoed back, as it may hold a secret.
pub fn link_problem(link: &str) -> Option<String> {
    let l = link.trim();
    if l.is_empty() {
        return Some("is empty".into());
    }
    if l.chars().any(|c| c.is_whitespace() || c.is_control() || c == '\\') {
        return Some("has a space, a `\\` or a control character in it".into());
    }
    if !l.get(..8).is_some_and(|p| p.eq_ignore_ascii_case("https://")) {
        return Some("is not an https:// address (Lorefile keeps only https links: never `http:`, `javascript:`, `data:` or `file:`)".into());
    }
    let rest = &l[8..];
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() {
        return Some("names no host".into());
    }
    if authority.contains('@') {
        return Some("has a login before the host; link the file's own address".into());
    }
    if let Some(why) = crate::sheets::secret_value(l) {
        return Some(format!("{}; link the file's own address, never one that signs you in", why));
    }
    let query = l.split_once('?').map(|(_, q)| q.split('#').next().unwrap_or("")).unwrap_or("");
    for pair in query.split('&').filter(|p| !p.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        let k = k.to_ascii_lowercase();
        let signs = k == "sig" || k == "key" || k == "code" || k == "auth" || k == "apikey" || ["signature", "token", "credential", "secret", "password", "authorization"].iter().any(|w| k.contains(w));
        if signs || crate::sheets::secret_value(v).is_some() {
            return Some("carries a signature, a token or a key in its `?` part, so it signs you in or expires; link the file's own address".into());
        }
    }
    None
}

/// The host of an https address, lower case: `github.com`.
fn host(u: &str) -> Option<String> {
    let rest = u.trim().get(8..)?;
    let h = rest.split(['/', '?', '#']).next()?.to_ascii_lowercase();
    (!h.is_empty()).then_some(h)
}

/// Whether a file's address on this host belongs to a place of this kind though it isn't under the
/// place's address: a Drive, Dropbox or OneDrive file's address names the file, not its folder.
fn flat_host(kind: &str, h: &str) -> bool {
    match kind.trim().to_ascii_lowercase().as_str() {
        "google_drive" | "gdrive" | "drive" => h == "drive.google.com" || h == "docs.google.com",
        "dropbox" => h == "dropbox.com" || h.ends_with(".dropbox.com"),
        "onedrive" => h == "onedrive.live.com" || h == "1drv.ms" || h.ends_with(".sharepoint.com"),
        _ => false,
    }
}

/// The place a link or a path is in: the place whose address starts the link (the longest); else
/// the one Drive, Dropbox or OneDrive place on the link's host (a file's address there is not under its folder's); else, with
/// no link, the one place whose saving rule starts the path. `None` when none or several do.
pub fn store_for<'s>(stores: &'s [Store], link: Option<&str>, path: Option<&str>) -> Option<&'s Store> {
    if let Some(l) = link.map(str::trim).filter(|l| !l.is_empty()) {
        let low = l.to_ascii_lowercase();
        let under = stores
            .iter()
            .filter(|s| s.url.as_deref().is_some_and(|u| {
                let u = u.to_ascii_lowercase();
                low == u || low.starts_with(&format!("{}/", u)) || low.starts_with(&format!("{}?", u)) || low.starts_with(&format!("{}#", u))
            }))
            .max_by_key(|s| s.url.as_deref().map(str::len).unwrap_or(0));
        if under.is_some() {
            return under;
        }
        let h = host(l)?;
        let same: Vec<&Store> = stores.iter().filter(|s| flat_host(&s.kind, &h)).collect();
        return (same.len() == 1).then(|| same[0]);
    }
    let p = path.map(str::trim).filter(|p| !p.is_empty())?;
    let fixed = |rule: &str| rule.split('<').next().unwrap_or("").trim().to_string();
    let hits: Vec<&Store> = stores.iter().filter(|s| s.save_to.as_deref().map(fixed).is_some_and(|f| !f.is_empty() && p.starts_with(&f))).collect();
    (hits.len() == 1).then(|| hits[0])
}

/// A reference's short name: the last part of its path, else of its link's path.
fn short_name(src: &DecisionSource) -> String {
    let last = |s: &str| s.split(['?', '#']).next().unwrap_or("").trim_end_matches('/').rsplit('/').next().unwrap_or("").to_string();
    let from_ref = src.reference.as_deref().map(last).filter(|s| !s.is_empty());
    let from_link = src.link.as_deref().filter(|l| link_problem(l).is_none()).map(|l| {
        let rest = l.trim().get(8..).unwrap_or("");
        if rest.split(['?', '#']).next().unwrap_or("").trim_end_matches('/').contains('/') { last(rest) } else { rest.split(['/', '?', '#']).next().unwrap_or("").to_string() }
    });
    let n = from_ref.or(from_link).unwrap_or_else(|| src.kind.trim().to_string());
    if n.chars().count() > 80 {
        n.chars().take(79).collect::<String>() + "…"
    } else {
        n
    }
}

/// Whether a decision's source is a reference: a link, or a plain file.
pub fn is_reference(s: &DecisionSource) -> bool {
    s.link.as_deref().is_some_and(|l| !l.trim().is_empty()) || s.kind.trim().eq_ignore_ascii_case(FILE_KIND)
}

/// One reference as answers and the page give it: its name, its kind, its path and its link (only
/// an https one with nothing secret in it; `link_hidden` says one was left out), the place it is in
/// (`store`, with words), where it sits (`on`, `about`), who added it and when, and what it shows.
fn ref_json(row: &crate::decisions::Row, src: &DecisionSource, stores: &[Store]) -> Json {
    let link = src.link.as_deref().map(str::trim).filter(|l| !l.is_empty());
    let ok = link.filter(|l| link_problem(l).is_none());
    let mut j = json!({ "name": short_name(src), "kind": src.kind.trim(), "on": row.on, "about": row.name, "by": row.by, "at": row.at, "statement": row.statement });
    if let Some(r) = src.reference.as_deref().map(str::trim).filter(|r| !r.is_empty()) {
        j["ref"] = json!(r);
    }
    match (link, ok) {
        (_, Some(l)) => j["link"] = json!(l),
        (Some(_), None) => j["link_hidden"] = json!("not shown: it isn't a plain https address"),
        _ => {}
    }
    match store_for(stores, ok, src.reference.as_deref()) {
        Some(s) => {
            j["store"] = json!(s.connection);
            j["store_words"] = json!(format!("{} ({})", s.connection, kind_words(&s.kind)));
        }
        None => {
            let host = ok.and_then(|l| l.get(8..)).and_then(|r| r.split(['/', '?', '#']).next()).unwrap_or("");
            j["store_words"] = json!(if !host.is_empty() { host.to_string() } else { format!("{} (no link)", src.kind.trim()) });
        }
    }
    if let Some(f) = &row.facts {
        j["facts"] = json!(f);
    }
    j
}

/// Every reference in the space, in file order, each as `ref_json` gives it, with `open`: the
/// definition `describe` takes for it.
pub fn all(ont: &Ontology) -> Vec<Json> {
    let stores = stores(ont);
    let mut out = Vec::new();
    for row in crate::decisions::all(ont) {
        for s in row.sources.iter().filter(|s| is_reference(s)) {
            let mut j = ref_json(&row, s, &stores);
            j["open"] = json!(row.open);
            out.push(j);
        }
    }
    out
}

/// The references on one definition (what `describe` of it lists): those whose `open` is its name.
pub fn on(ont: &Ontology, name: &str) -> Vec<Json> {
    all(ont).into_iter().filter(|r| r["open"] == name).collect()
}

/// A `describe` answer gains `references` (and `references_note`, `KEPT`) when the definition has any.
pub fn with_references(ont: &Ontology, j: &mut Json) {
    let name = match j["kind"].as_str() {
        Some("source") => j["connection"].as_str(),
        Some("constraint") | Some("guardrail") => j["id"].as_str(),
        Some("term") | Some("word") => j["term"].as_str(),
        _ => j["name"].as_str(),
    }
    .unwrap_or("")
    .to_string();
    if name.is_empty() {
        return;
    }
    let refs = on(ont, &name);
    if refs.is_empty() {
        return;
    }
    j["references"] = json!(refs);
    j["references_note"] = json!(KEPT);
}

/// The references `after` has that `before` hasn't, for the review: "adds 2 references".
pub fn added(before: &Ontology, after: &Ontology) -> Vec<Json> {
    let key = |r: &Json| (r["open"].clone(), r["about"].clone(), r["kind"].clone(), r["ref"].clone(), r["link"].clone(), r["link_hidden"].clone());
    let was: std::collections::HashSet<_> = all(before).iter().map(key).collect();
    all(after).into_iter().filter(|r| !was.contains(&key(r))).collect()
}

/// "adds 1 reference" / "adds 3 references", for the review's line.
pub fn added_words(n: usize) -> String {
    format!("adds {}", crate::people::plural(n, "reference"))
}

/// A place for files as answers and the page give it.
pub fn store_json(s: &Store) -> Json {
    let mut j = json!({ "connection": s.connection, "kind": s.kind, "kind_words": kind_words(&s.kind), "description": s.description, "default": s.default, "file": s.file, "save_with": connector_words(&s.kind) });
    if let Some(u) = &s.url {
        j["url"] = json!(u);
    }
    if let Some(r) = &s.save_to {
        j["save_to"] = json!(r);
    }
    if s.url_problem.is_some() {
        j["url_hidden"] = json!("not shown: it isn't a plain https address");
    }
    j
}

/// Every place for files, the default first, with `default` true on the one new files go to.
pub fn stores_json(ont: &Ontology) -> Vec<Json> {
    let d = default_store(ont).map(|s| s.connection);
    stores(ont).iter().map(|s| { let mut j = store_json(s); j["default"] = json!(d.as_deref() == Some(s.connection.as_str())); j }).collect()
}

/// How to save into one place, in a sentence an agent follows.
fn how_to_save(s: &Store) -> String {
    let at = s.url.as_deref().map(|u| format!(" at {}", u)).unwrap_or_default();
    let rule = s.save_to.as_deref().map(|r| format!(", under {}", r)).unwrap_or_default();
    format!("Save the file with {} into {} ({}{}){}. Lorefile never stores, uploads or reads it.", connector_words(&s.kind), s.connection, kind_words(&s.kind), at, rule)
}

/// The words for "then link it", for an agent that may suggest changes.
pub const LINK_IT: &str = "Then link it to what it shows with `propose_patch` op `add_decision` {kind, name, decided: {by: who gave you the file, at: the date, statement: what it shows in your own words, source: {kind: \"file\", ref: its path in that place, link: its https address as your connector gave it back}}}. Never invent a link or a path.";

/// `where_is(file)` in a space with no place for files, to an agent that may suggest one.
pub const NO_PLACE: &str = "This space names no place for files yet, so don't save or link this one. Ask the user where they keep files like it (a GitHub repo, a Google Drive folder, an Obsidian vault, a bucket). With their answer, suggest that place as a source: `propose_patch` op `add_source` {connection, kind (github, google_drive, markdown, gcs, s3), url (its https address), holds: \"references\", save_to (the saving rule, like clients/<client>/), default: true}. Lorefile only keeps the map: the files stay there.";
/// The same, to a connection that may only read.
pub const NO_PLACE_READ: &str = "This space names no place for files yet, so don't save or link this one: ask the user where they keep files like it, and tell them a person can add that place on the Sources page.";
/// "Then link it", to a connection that may only read.
pub const READ_THEN: &str = "This connection may only read, so it can't link the file: tell the user it can be linked from a connection allowed to suggest changes.";

/// A `where_is(file)` answer reworded for a connection that may only read.
pub fn for_reader(j: &mut Json) {
    if j.get("then").is_some() {
        j["then"] = json!(READ_THEN);
    }
    if j["stores"].as_array().is_some_and(|a| a.is_empty()) {
        j["words"] = json!(NO_PLACE_READ);
    }
}

/// What to do when the agent can't save the file.
pub const CANT_SAVE: &str = "If you can't save it (no connector for that place, or yours can only read), tell the user so and link nothing: Lorefile keeps a link only to a file that is really there.";

/// `where_is` with `file`: where this space keeps files like this one, the default first, its
/// saving rule and how to save and link one; and the references already kept whose name, path,
/// link or words have the asked words (up to 10). Lorefile never stores the file.
pub fn where_to_save(ont: &Ontology, words: &str, can_propose: bool) -> Json {
    let words = words.trim();
    let all_stores = stores(ont);
    let mut j = json!({ "file": words, "kept_in_lorefile": false });
    if all_stores.is_empty() {
        j["stores"] = json!([]);
        j["words"] = json!(if can_propose { NO_PLACE } else { NO_PLACE_READ });
    } else {
        let d = default_store(ont);
        j["stores"] = json!(stores_json(ont));
        match &d {
            Some(s) => {
                j["default"] = json!(s.connection);
                j["save"] = json!(how_to_save(s));
            }
            None => {
                j["save"] = json!(format!("This space names {} places for files and none is the default: ask the user which one, then save the file there with your own connector. {}", all_stores.len(), all_stores.iter().map(how_to_save).collect::<Vec<_>>().join(" ")));
            }
        }
        j["then"] = json!(if can_propose { LINK_IT } else { READ_THEN });
        j["if_you_cant"] = json!(CANT_SAVE);
    }
    if !words.is_empty() {
        let low = words.to_lowercase();
        // the asked words of four letters or more; a file matches with the words whole or half of these
        let parts: Vec<&str> = low.split(|c: char| !c.is_alphanumeric()).filter(|w| w.chars().count() > 3).collect();
        let need = parts.len().div_ceil(2).max(1);
        let found: Vec<Json> = all(ont)
            .into_iter()
            .filter(|r| {
                let hay = format!("{} {} {} {} {}", r["name"].as_str().unwrap_or(""), r["ref"].as_str().unwrap_or(""), r["link"].as_str().unwrap_or(""), r["statement"].as_str().unwrap_or(""), r["about"].as_str().unwrap_or("")).to_lowercase();
                hay.contains(&low) || (!parts.is_empty() && parts.iter().filter(|p| hay.contains(*p)).count() >= need)
            })
            .take(10)
            .collect();
        if !found.is_empty() {
            j["found"] = json!(found);
            j["found_note"] = json!("Files already linked whose name or words match: open one with your own connector; Lorefile never fetches it.");
        }
    }
    j
}

/// The summary's section, when the space has a place for files: one line each, default first.
pub fn summary_section(ont: &Ontology) -> String {
    let all = stores(ont);
    if all.is_empty() {
        return String::new();
    }
    let d = default_store(ont).map(|s| s.connection);
    let mut md = String::from("## Where your files live\n\nScreenshots, emails, call notes and PDFs stay in the user's own storage; Lorefile keeps only links to them, on the definition each one is about. Save a new one with your own connector, then link it: `where_is(file=\"…\")` says how.\n\n");
    for s in all.iter().take(20) {
        let tag = if d.as_deref() == Some(s.connection.as_str()) { ", default" } else { "" };
        let at = s.url.as_deref().map(|u| format!(": {}", u)).unwrap_or_default();
        let rule = s.save_to.as_deref().map(|r| format!(" · save to {}", r)).unwrap_or_default();
        md.push_str(&format!("- **{}** ({}{}){}{}\n", s.connection, kind_words(&s.kind), tag, at, rule));
    }
    if all.len() > 20 {
        md.push_str(&format!("- … {} more places for files\n", all.len() - 20));
    }
    md.push('\n');
    md
}

/// W174: a place for files that is not shaped right, a `holds:` that says something else, two
/// defaults, and an entity bound to a place for files. (file, (kind, name), message).
pub fn problems(ont: &Ontology) -> Vec<(String, (&'static str, String), String)> {
    let mut out = Vec::new();
    let mut defaults: Vec<String> = Vec::new();
    for s in ont.sources.values() {
        let mut say = |m: String| out.push((s.file.clone(), ("source", s.connection.clone()), m));
        if let Some(h) = s.config.get("holds") {
            if !is_store(s) {
                say(format!("source `{}` says `holds: {}`; the one word Lorefile reads there is `references` (a place for files), so it is kept as written", s.connection, crate::ontology::yaml_words(h).trim()));
                continue;
            }
        } else {
            for k in ["save_to", "default"] {
                if s.config.contains_key(k) && !crate::site::is_website(s) {
                    say(format!("source `{}` has `{}` but no `holds: references`, so nothing reads it: add `holds: references` if it is a place for files", s.connection, k));
                }
            }
            continue;
        }
        let Some(st) = read(s) else { continue };
        if let Some(why) = &st.url_problem {
            say(format!("source `{}` (a place for files): its `url` {}; it isn't shown or matched", s.connection, why));
        }
        if let Some(v) = s.config.get("save_to") {
            if st.save_to.is_none() {
                say(format!("source `{}` (a place for files): `save_to` is the saving rule on one line, like `clients/<client>/`; this one isn't ({})", s.connection, if matches!(v, Yaml::String(_)) { "more than one line, or empty" } else { "not text" }));
            } else if st.save_to.as_deref().is_some_and(|r| r.chars().count() > 200 || crate::sheets::secret_value(r).is_some() || r.contains("://")) {
                say(format!("source `{}` (a place for files): `save_to` is a short rule for the path (at most 200 characters, no address and nothing secret), like `clients/<client>/`", s.connection));
            }
        }
        if let Some(v) = s.config.get("default").filter(|v| !matches!(v, Yaml::Bool(_))) {
            say(format!("source `{}` (a place for files): `default` is true or false, not `{}`", s.connection, crate::ontology::yaml_words(v).trim()));
        }
        if st.default {
            defaults.push(s.connection.clone());
        }
    }
    if defaults.len() > 1 {
        let first = ont.sources.get(&defaults[0]).map(|s| s.file.clone()).unwrap_or_default();
        out.push((first, ("source", defaults[0].clone()), format!("{} places for files say `default: true` ({}); new files go to the first, `{}`: keep `default: true` on one", defaults.len(), defaults.join(", "), defaults[0])));
    }
    // an entity's rows bound to a place for files: Lorefile never reads one
    for t in ont.types.values() {
        for b in [t.source.as_ref(), t.sample.as_ref()].into_iter().flatten() {
            if ont.sources.get(&b.connection).is_some_and(is_store) {
                out.push((t.file.clone(), ("entity", t.name.clone()), format!("{} is bound to `{}`, a place for files (`holds: references`): Lorefile never reads the files there, so no rows come from it; bind it to where its rows live, or take `holds: references` off", t.name, b.connection)));
            }
        }
    }
    out
}

/// Why an op's place-for-files settings can't be written, if they can't: `holds` other than
/// `references`, a `url` that isn't a plain https address, a `save_to` that isn't a short rule, a
/// `default` that isn't true or false.
pub fn op_refusal(body: &Json) -> Option<String> {
    let holds = body.get("holds").filter(|v| !v.is_null());
    let given = |k: &str| body.get(k).is_some_and(|v| !v.is_null());
    if holds.is_none() {
        return ["save_to", "default"].iter().find(|k| given(k)).map(|k| format!("`{}` is for a place for files: send `holds: \"references\"` with it", k));
    }
    if !holds.and_then(Json::as_str).is_some_and(|h| h.trim().eq_ignore_ascii_case(HOLDS)) {
        return Some("`holds` takes one word, `references`: a place for files (screenshots, emails, call notes), never their rows".into());
    }
    if let Some(u) = body.get("url").and_then(Json::as_str).map(str::trim).filter(|u| !u.is_empty()) {
        if let Some(why) = link_problem(u) {
            return Some(format!("the place's `url` {}", why));
        }
        if u.contains(['?', '#']) {
            return Some("the place's `url` has a `?` or `#` part; give its address alone".into());
        }
    }
    if let Some(v) = body.get("save_to").filter(|v| !v.is_null()) {
        let r = v.as_str().map(str::trim).unwrap_or("");
        if r.is_empty() || r.chars().any(char::is_control) || r.chars().count() > 200 || r.contains("://") || crate::sheets::secret_value(r).is_some() {
            return Some("`save_to` is the saving rule for the path, one short line with no address and nothing secret, like `clients/<client>/`".into());
        }
    }
    if body.get("default").is_some_and(|v| !v.is_null() && !v.is_boolean()) {
        return Some("`default` is true or false".into());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn src(yaml: &str) -> SourceDef {
        serde_yaml::from_str(yaml).unwrap()
    }

    #[test]
    fn a_place_for_files_is_read_from_its_own_settings() {
        let s = src("connection: client_files\nkind: github\nholds: references\nurl: https://github.com/northwind-demo/client-files/\nsave_to: clients/<client>/\ndefault: true\n");
        let st = read(&s).unwrap();
        assert_eq!(st.url.as_deref(), Some("https://github.com/northwind-demo/client-files"));
        assert_eq!(st.save_to.as_deref(), Some("clients/<client>/"));
        assert!(st.default);
        assert!(read(&src("connection: shop\nkind: postgres\n")).is_none());
        // a login, a query or a non-https address is never used as the place's address
        for bad in ["http://github.com/x", "https://me:pw@github.com/x", "https://drive.example/f?usp=sharing", "javascript:alert(1)"] {
            let st = read(&src(&format!("connection: f\nkind: github\nholds: references\nurl: \"{}\"\n", bad))).unwrap();
            assert!(st.url.is_none() && st.url_problem.is_some(), "{}", bad);
        }
    }

    #[test]
    fn only_a_plain_https_link_is_kept() {
        assert!(link_problem("https://github.com/northwind-demo/client-files/blob/main/clients/acme/2026-12-10-kickoff.png").is_none());
        assert!(link_problem("https://drive.google.com/file/d/1AbCdEfGhIjKlMnOpQrStUvWxYz0123456/view?usp=sharing").is_none());
        for bad in ["javascript:alert(1)", "data:image/png;base64,AAAA", "http://example.com/a.png", "file:///etc/passwd", "https://user:pw@host/a.png", "https://raw.githubusercontent.com/o/r/main/a.png?token=GHSAT0AAAAAAB", "https://bucket.example/a.png?X-Goog-Signature=abc", "https:// spaced.example/a", "https://"] {
            assert!(link_problem(bad).is_some(), "{}", bad);
        }
    }

    #[test]
    fn a_link_finds_its_place_by_address_and_a_path_by_the_rule() {
        let a = read(&src("connection: client_files\nkind: github\nholds: references\nurl: https://github.com/northwind-demo/client-files\nsave_to: clients/<client>/\n")).unwrap();
        let b = read(&src("connection: call_notes\nkind: google_drive\nholds: references\nurl: https://drive.google.com/drive/folders/abc\nsave_to: calls/<yyyy-mm-dd>/\n")).unwrap();
        let both = vec![a, b];
        assert_eq!(store_for(&both, Some("https://github.com/northwind-demo/client-files/blob/main/clients/acme/x.png"), None).map(|s| s.connection.as_str()), Some("client_files"));
        // another repo on the same host is not this place
        assert!(store_for(&both, Some("https://github.com/northwind-demo/client-files-old/x.png"), None).is_none());
        // a Drive file's address is not under its folder's: the one Drive place
        assert_eq!(store_for(&both, Some("https://drive.google.com/file/d/1AbC/view"), None).map(|s| s.connection.as_str()), Some("call_notes"));
        assert!(store_for(&both, Some("https://docs.example.com/x.pdf"), None).is_none());
        assert_eq!(store_for(&both, None, Some("calls/2026-12-10/notes.md")).map(|s| s.connection.as_str()), Some("call_notes"));
        assert!(store_for(&both, None, Some("elsewhere/x.md")).is_none());
    }
}
