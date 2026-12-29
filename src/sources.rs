//! A source as the page, `describe` and `list` show it (screen-gaps batch 3): what it holds (each
//! table and the entity it feeds, its key and its grade; for an MCP server, each tool and its
//! entity), how many of those bindings a person has reviewed, who owns it, how far its rows are the
//! truth, who may see them and how long they are kept, and its settings by name.
//!
//! Lorefile never holds a credential and never shows one: a setting is shown by its name and, when
//! its value names an environment variable, by that variable's name. `where_is` gives an agent the
//! values it needs to write its query (`database`, `schema`), never one that could be a secret
//! (`safe_config`), and `validate` warns about a value that looks like one (W130).

use crate::ontology::Ontology;
use crate::schema::{SourceDef, SOURCE_AUTHORITY, SOURCE_SENSITIVITY};
use crate::trust::Kind as TKind;
use serde_json::{json, Map, Value as Json};
use serde_yaml::Value as Yaml;

/// `System of record` → `system_of_record`: lower case, spaces and dashes as `_`.
fn fold(v: &str) -> String {
    v.trim().to_lowercase().chars().map(|c| if c == ' ' || c == '-' { '_' } else { c }).collect()
}

/// The known word an `authority:` stands for (`System of record`, the page's `A copy`, too), with
/// the page's words.
pub fn authority_of(v: &str) -> Option<(&'static str, &'static str)> {
    let f = fold(v);
    SOURCE_AUTHORITY.iter().find(|(k, w)| *k == f || fold(w) == f).copied()
}

/// The known word a `sensitivity:` stands for, with the page's words.
pub fn sensitivity_of(v: &str) -> Option<(&'static str, &'static str)> {
    let f = fold(v);
    SOURCE_SENSITIVITY.iter().find(|(k, w)| *k == f || fold(w) == f).copied()
}

/// A setting's value as text, when it is one.
fn text_of(v: &Yaml) -> Option<String> {
    match v {
        Yaml::String(s) => Some(s.clone()),
        Yaml::Number(n) => Some(n.to_string()),
        Yaml::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

/// Letters, digits and `_`, starting with a letter or `_`: how an environment variable is named.
fn is_env_name(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') && !s.starts_with(|c: char| c.is_ascii_digit())
}

/// The environment variable a setting names: `${SNOWFLAKE_ACCOUNT}`, `$PGHOST`, `env:PGHOST`, or
/// the value of a key ending in `_env` (`password_env: BRS_PASSWORD`).
pub fn env_name(key: &str, v: &Yaml) -> Option<String> {
    let t = text_of(v)?;
    let t = t.trim();
    let inner = t.strip_prefix("${").and_then(|x| x.strip_suffix('}')).or_else(|| t.strip_prefix("env:")).or_else(|| t.strip_prefix('$'));
    match inner {
        Some(n) if is_env_name(n.trim()) => Some(n.trim().to_string()),
        _ if key.to_ascii_lowercase().ends_with("_env") && is_env_name(t) => Some(t.to_string()),
        _ => None,
    }
}

/// Why a setting could be a secret, if it could: its value looks like a password, a token or a key,
/// or its name says it holds one (`password`, `token`, `dsn` …) and its value is not an environment
/// variable's name. A markdown source's `key_from` says where each note's key comes from (#70)
/// and never holds a key, so its name alone says nothing (its value is still looked at).
pub fn could_be_secret(key: &str, v: &Yaml) -> Option<&'static str> {
    if env_name(key, v).is_some() {
        return None;
    }
    let by_name = || if key.eq_ignore_ascii_case("key_from") { None } else { crate::sheets::secret_column(key) };
    let Some(t) = text_of(v) else {
        // a list or a mapping: any part of it that could be one
        let inner = serde_json::to_string(v).unwrap_or_default();
        return crate::sheets::secret_value(&inner).or_else(by_name);
    };
    if t.trim().is_empty() {
        return None;
    }
    crate::sheets::secret_value(&t).or_else(by_name)
}

/// The settings by name: `[{key, env}]`, `env` the environment variable a value names. Never a value.
pub fn config_keys(s: &SourceDef) -> Vec<Json> {
    s.config
        .iter()
        .map(|(k, v)| {
            let mut j = json!({ "key": k });
            if let Some(e) = env_name(k, v) {
                j["env"] = json!(e);
            }
            j
        })
        .collect()
}

/// The words `where_is` gives instead of a value that could be a secret.
pub const HIDDEN: &str = "(not shown: it could be a secret; name an environment variable instead)";

/// The settings with every value that could be a secret replaced by `HIDDEN`: what `where_is` and
/// the SQL `sources` table give an agent, so it can write its query (`database`, `schema`).
pub fn safe_config(s: &SourceDef) -> Map<String, Json> {
    // a website source's settings named like a session, at any depth, and a note, an account or a page
    // that holds a secret, are hidden too (0.3.6 review, M1 and S7): `site::secret_problems` says so (W130)
    // an MCP source's address with a login or a key in it, a connect line or any setting that looks like one (0.4.37):
    // `mcp_source::secret_problems` says so (W130)
    s.config.iter().map(|(k, v)| (k.clone(), if could_be_secret(k, v).is_some() || crate::site::hidden_setting(s, k) || crate::mcp_source::hidden_setting(s, k) { json!(HIDDEN) } else { serde_json::to_value(v).unwrap_or(Json::Null) })).collect()
}

/// A `server` or `path` as Lorefile shows it: a password in it (`postgres://app:s3cret@db/prod`,
/// `app:s3cret@db:5432`) becomes `***`, so the page, `describe`, `where_is`, the SQL `sources`
/// table, exports and review diffs never carry it. `validate` warns about it too (W130).
pub fn mask_userinfo(v: &str) -> String {
    let (scheme, rest) = match v.find("://") {
        Some(i) => (&v[..i + 3], &v[i + 3..]),
        None => ("", v),
    };
    // the part before the host: up to the last `@` before any `?` or `#` (a password may hold a
    // `/` or an `@` written as it is; masking too much is only ever a display's loss)
    let end = rest.find(['?', '#']).unwrap_or(rest.len());
    let Some(at) = rest[..end].rfind('@') else { return v.to_string() };
    let info = &rest[..at];
    if info.is_empty() || info.chars().any(char::is_whitespace) {
        return v.to_string();
    }
    match info.split_once(':') {
        Some((user, _)) => format!("{}{}:***@{}", scheme, user, &rest[at + 1..]),
        // a user alone is no password, except in an address where it stands for a token
        // (`https://ghp_…@github.com`): masked when the secret check says it could be one
        None if !scheme.is_empty() && crate::sheets::secret_value(info).is_some() => format!("{}***@{}", scheme, &rest[at + 1..]),
        None => v.to_string(),
    }
}

/// A file's text as a review shows it: each address's password masked (`scheme://user:***@host`),
/// the rest as written. Only for showing: what is accepted is the proposal's own text.
pub fn mask_text(text: &str) -> String {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = RE.get_or_init(|| regex::Regex::new(r#"(?i)\b([a-z][a-z0-9+.\-]*://)([^\s/@:'"]+):([^\s'"?#]*)@"#).unwrap());
    re.replace_all(text, "${1}${2}:***@").into_owned()
}

/// The values W130 flags in one file's text, each as written with what shows in its place: every
/// setting of a source defined there that could be a secret (what `safe_config` hides) as
/// `NOT_SHOWN`, and a `server` or `path` with a password in it as `mask_userinfo` shows it (or
/// `NOT_SHOWN`, when W130 flags it another way). Text that isn't a source file has none. `None`
/// when a flagged setting is a list or a map: its keys and its shape are its own words, which no
/// replacement of values can take out, so such a file is not shown at all.
pub fn secret_values(text: &str) -> Option<Vec<(String, String)>> {
    let Ok(v) = serde_yaml::from_str::<Yaml>(text) else { return Some(Vec::new()) };
    let sources: Vec<SourceDef> = if v.get("connection").is_some() {
        serde_yaml::from_value(v).ok().into_iter().collect()
    } else if let Some(list) = v.get("sources") {
        serde_yaml::from_value(list.clone()).unwrap_or_default()
    } else {
        Vec::new()
    };
    let mut out = Vec::new();
    for s in &sources {
        let safe = safe_config(s);
        for (k, v) in &s.config {
            if safe.get(k).and_then(|x| x.as_str()) != Some(HIDDEN) {
                continue;
            }
            let v = match v {
                Yaml::Tagged(t) => &t.value,
                v => v,
            };
            match text_of(v) {
                Some(t) => out.push((t, NOT_SHOWN.to_string())),
                None if v.is_null() => {}
                // a list or a map: `pages: { "LEAKPAGENAME31?x=1": /x }` says the secret in a key
                None => return None,
            }
        }
        // as `describe` shows them: the password in an address masked, and one W130 flags another way
        // not shown at all (an address already shown with `***` for its password is as it should be)
        for v in [&s.server, &s.path].into_iter().flatten() {
            let shown = mask_userinfo(v);
            let masked = v.contains(":***@") || v.contains("://***@");
            if shown != *v {
                out.push((v.clone(), shown));
            } else if !masked && crate::sheets::secret_value(v).is_some() {
                out.push((v.clone(), NOT_SHOWN.to_string()));
            }
        }
    }
    out.retain(|(s, shown)| !s.trim().is_empty() && s != shown);
    Some(out)
}

/// A file's text with every value of `secrets` (`secret_values` of the text before and after a
/// change) replaced by what shows in its place, and each address's password masked
/// (`mask_text`): how the library's `plan` shows a file. `None` when a flagged value is still
/// there afterwards (written in a way the replacement missed): such text is not shown at all.
pub fn mask_secrets(text: &str, secrets: &[(String, String)]) -> Option<String> {
    let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    let mut by_len: Vec<&(String, String)> = secrets.iter().collect();
    by_len.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then(a.0.cmp(&b.0)));
    by_len.dedup();
    let mut out = text.to_string();
    for (value, shown) in by_len {
        // only where the value stands whole: a short password never takes letters out of a word
        let mut next = String::with_capacity(out.len());
        let mut rest = out.as_str();
        while let Some(i) = rest.find(value.as_str()) {
            let before_ok = !word(value.chars().next()) || !word(rest[..i].chars().next_back());
            let after_ok = !word(value.chars().last()) || !word(rest[i + value.len()..].chars().next());
            next.push_str(&rest[..i]);
            next.push_str(if before_ok && after_ok { shown } else { value });
            rest = &rest[i + value.len()..];
        }
        next.push_str(rest);
        out = next;
    }
    let out = mask_text(&out);
    // read again, the file must still parse and say no flagged value as written
    let left = secret_values(&out);
    if left.is_none_or(|l| !l.is_empty()) || (serde_yaml::from_str::<Yaml>(text).is_ok() && serde_yaml::from_str::<Yaml>(&out).is_err()) {
        return None;
    }
    Some(out)
}

/// What `mask_secrets` writes in place of a setting that could be a secret: a plain YAML word, so
/// the file still reads as YAML, quoted or not.
pub const NOT_SHOWN: &str = "(not shown)";

/// `mask_userinfo` over an optional value.
pub fn masked(v: &Option<String>) -> Option<String> {
    v.as_deref().map(mask_userinfo)
}

/// A source written out whole (an export): its `server` and `path` with a password masked.
pub fn mask_location(s: &SourceDef, j: &mut Json) {
    for (k, v) in [("server", &s.server), ("path", &s.path)] {
        if let (Some(m), Some(o)) = (masked(v), j.as_object_mut()) {
            if o.contains_key(k) {
                o.insert(k.to_string(), json!(m));
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Where a file source may read: inside its space's folder, or a `--data-dir`
// ---------------------------------------------------------------------------

static DATA_DIRS: std::sync::OnceLock<Vec<std::path::PathBuf>> = std::sync::OnceLock::new();

/// The folders outside a space that its csv, parquet and duckdb sources may read (`--data-dir`),
/// as real paths. Set once, at start-up, by the person who runs Lorefile: never from a file in
/// the space, which an agent could propose. A folder that does not exist is refused.
pub fn set_data_dirs(dirs: &[std::path::PathBuf]) -> Result<(), String> {
    let mut out = Vec::new();
    for d in dirs {
        let real = std::fs::canonicalize(d).map_err(|e| format!("--data-dir {}: {}", d.display(), e))?;
        if !real.is_dir() {
            return Err(format!("--data-dir {}: not a folder", d.display()));
        }
        out.push(real);
    }
    let _ = DATA_DIRS.set(out);
    Ok(())
}

pub fn data_dirs() -> &'static [std::path::PathBuf] {
    DATA_DIRS.get().map(|v| v.as_slice()).unwrap_or(&[])
}

/// A file a source names, where it really is (`..` and links followed), when it may be read.
#[derive(Debug, Clone, PartialEq)]
pub struct Fenced {
    /// The real path; a glob keeps its pattern after the real folder.
    pub path: std::path::PathBuf,
    /// The folder it reads from: the only one DuckDB is let into for it.
    pub dir: std::path::PathBuf,
}

/// Why a file a source names is not read here.
#[derive(Debug, Clone, PartialEq)]
pub enum Unfenced {
    /// Outside the space's folder and every `--data-dir`, where it really is.
    Outside(std::path::PathBuf),
    /// Inside, but not there (nothing is let in for it).
    Missing,
}

/// Is a real path inside the space's real folder or a `--data-dir`?
fn within(real: &std::path::Path, root: &std::path::Path) -> bool {
    real.starts_with(root) || data_dirs().iter().any(|d| real.starts_with(d))
}

/// Where a file a csv, parquet, duckdb or markdown source names really is, when it is inside the
/// space's folder or a `--data-dir`: `..` and links are followed first, so neither leaves the
/// folder. A glob (`orders_*.csv`) is judged by its folder and may not climb out with `..`. A file
/// that is not there is judged by where it would be.
///
/// A name with `*`, `?` or `[` in it that is on disk as written (a file, a folder or a link called
/// `star*.md` or `out[1]`) is a name, not a pattern: it is judged by where it really is, as any
/// other name is, so a link can't pass the fence by its name (0.4.4 security review). Only the
/// part of a path past what is on disk is a pattern.
pub fn fence(root: &std::path::Path, p: &std::path::Path) -> Result<Fenced, Unfenced> {
    use std::path::{Component, PathBuf};
    let root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let wild = |c: &Component| matches!(c, Component::Normal(n) if n.to_string_lossy().contains(['*', '?', '[']));
    let parts: Vec<Component> = p.components().collect();
    // the longest beginning of the path that is on disk as written (none when the whole of it is,
    // which the plain branch below judges)
    let on_disk = if std::fs::canonicalize(p).is_ok() {
        parts.len()
    } else {
        (0..parts.len()).rev().find(|&k| k > 0 && std::fs::canonicalize(parts[..k].iter().collect::<PathBuf>()).is_ok()).unwrap_or(0)
    };
    if let Some(at) = parts.iter().skip(on_disk).position(wild).map(|i| i + on_disk) {
        // the folder before the first wildcard must be real; the pattern after it never climbs
        let dir: PathBuf = parts[..at].iter().collect();
        let pattern: PathBuf = parts[at..].iter().collect();
        if parts[at..].iter().any(|c| matches!(c, Component::ParentDir)) {
            return Err(Unfenced::Outside(p.to_path_buf()));
        }
        return match std::fs::canonicalize(&dir) {
            Ok(real) if within(&real, &root) => Ok(Fenced { path: real.join(pattern), dir: real }),
            Ok(real) => Err(Unfenced::Outside(real.join(pattern))),
            Err(_) => Err(if within(&lexical(&dir), &root) { Unfenced::Missing } else { Unfenced::Outside(lexical(&dir).join(pattern)) }),
        };
    }
    match std::fs::canonicalize(p) {
        Ok(real) if within(&real, &root) => {
            let dir = real.parent().map(|d| d.to_path_buf()).unwrap_or_else(|| real.clone());
            Ok(Fenced { path: real, dir })
        }
        Ok(real) => Err(Unfenced::Outside(real)),
        Err(_) => {
            let would = lexical(p);
            Err(if within(&would, &root) { Unfenced::Missing } else { Unfenced::Outside(would) })
        }
    }
}

/// Where a path that is not there would be: `..` taken off as written, then its nearest real
/// ancestor followed (so `/tmp` and `/private/tmp` agree). Only ever used to say why a file is not
/// read: a path that is there is judged by where it really is.
fn lexical(p: &std::path::Path) -> std::path::PathBuf {
    use std::path::{Component, PathBuf};
    let mut norm = PathBuf::new();
    for c in p.components() {
        match c {
            Component::ParentDir => {
                norm.pop();
            }
            Component::CurDir => {}
            other => norm.push(other),
        }
    }
    let mut base = norm.clone();
    let mut rest: Vec<std::ffi::OsString> = Vec::new();
    loop {
        if let Ok(real) = std::fs::canonicalize(&base) {
            let mut out = real;
            for n in rest.into_iter().rev() {
                out.push(n);
            }
            return out;
        }
        match (base.file_name().map(|n| n.to_os_string()), base.parent().map(|b| b.to_path_buf())) {
            (Some(n), Some(parent)) => {
                rest.push(n);
                base = parent;
            }
            _ => return norm,
        }
    }
}

/// The words for a file a source names outside the space: in a `query` warning, `where_is`, the
/// page and `validate` (W132).
pub fn outside_words(connection: &str, real: &std::path::Path) -> String {
    format!(
        "source `{}` names {}, outside the space's folder, so it is not read here. Keep the file inside the space, or start Lorefile with --data-dir <folder> to let it read data kept elsewhere",
        connection,
        mask_userinfo(&real.display().to_string())
    )
}

/// Is this kind read here (local files through Lorefile or DuckDB; a folder of Markdown notes, #70)?
pub fn readable_kind(kind: &str) -> bool {
    let k = kind.trim().to_ascii_lowercase();
    k == "csv" || k == "markdown" || (cfg!(feature = "duckdb") && matches!(k.as_str(), "parquet" | "duckdb"))
}

/// Where its rows are, in the page's words: readable here, files a person gives an agent, or the
/// system itself.
pub fn reach(s: &SourceDef) -> &'static str {
    if crate::learn::is_from_user(&s.kind) {
        "from_user"
    } else if readable_kind(&s.kind) {
        "readable"
    } else {
        "agent"
    }
}

/// "Owner: Baggage systems team · System of record · Restricted · keeps 90 days", when it says any.
pub fn facts_words(s: &SourceDef) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    if let Some(o) = s.owner.as_deref().map(str::trim).filter(|o| !o.is_empty()) {
        parts.push(format!("Owner: {}", o));
    }
    if let Some(a) = s.authority.as_deref().map(str::trim).filter(|a| !a.is_empty()) {
        parts.push(authority_of(a).map(|(_, w)| w.to_string()).unwrap_or_else(|| a.to_string()));
    }
    if let Some(x) = s.sensitivity.as_deref().map(str::trim).filter(|x| !x.is_empty()) {
        parts.push(sensitivity_of(x).map(|(_, w)| w.to_string()).unwrap_or_else(|| x.to_string()));
    }
    if let Some(r) = s.retention.as_deref().map(str::trim).filter(|r| !r.is_empty()) {
        parts.push(format!("keeps {}", r));
    }
    (!parts.is_empty()).then(|| parts.join(" · "))
}

/// The four optional fields, as `describe` and the page show them: each as written, the known
/// word it stands for and its words.
fn put_fields(s: &SourceDef, j: &mut Json) {
    if let Some(o) = s.owner.as_deref().filter(|o| !o.trim().is_empty()) {
        j["owner"] = json!(o.trim());
    }
    if let Some(a) = s.authority.as_deref().filter(|a| !a.trim().is_empty()) {
        j["authority"] = json!(authority_of(a).map(|(k, _)| k).unwrap_or(a.trim()));
        j["authority_words"] = json!(authority_of(a).map(|(_, w)| w.to_string()).unwrap_or_else(|| format!("{} (not one of system_of_record, copy, feed, model_output)", a.trim())));
    }
    if let Some(x) = s.sensitivity.as_deref().filter(|x| !x.trim().is_empty()) {
        j["sensitivity"] = json!(sensitivity_of(x).map(|(k, _)| k).unwrap_or(x.trim()));
        j["sensitivity_words"] = json!(sensitivity_of(x).map(|(_, w)| w.to_string()).unwrap_or_else(|| format!("{} (not one of public, internal, restricted, personal)", x.trim())));
    }
    if let Some(r) = s.retention.as_deref().filter(|r| !r.trim().is_empty()) {
        j["retention"] = json!(r.trim());
    }
    if let Some(f) = facts_words(s) {
        j["facts"] = json!(f);
    }
}

/// One source as the page lists it and as `describe` starts from: its name, kind, words, where it
/// is (`server`, `path`), the four optional fields and its settings by name, never a value.
pub fn safe_json(s: &SourceDef) -> Json {
    let mut j = json!({ "connection": s.connection, "kind": s.kind, "description": s.description });
    if let Some(v) = &s.server {
        j["server"] = json!(mask_userinfo(v));
    }
    if let Some(v) = &s.path {
        j["path"] = json!(mask_userinfo(v));
    }
    put_fields(s, &mut j);
    let keys = config_keys(s);
    if !keys.is_empty() {
        j["config_keys"] = json!(keys);
    }
    // a place for files (`holds: references`, 0.4.17): its address, saving rule and default, never a file
    if let Some(st) = crate::references::read(s) {
        j["file_store"] = crate::references::store_json(&st);
    }
    // what kind of place it is and what the AI does there (0.4.17)
    j["place"] = json!(place_of(s));
    j["marks"] = json!(marks(s));
    j["file"] = json!(s.file);
    j
}

/// The kinds of place the Sources page groups by (0.4.17), in chip order, each with its words: a
/// place for files (`holds: references`), a folder of Markdown notes, a website, an MCP server (an
/// AI tool), and the rest, where data lives.
pub const PLACES: [(&str, &str); 5] = [("data", "Data"), ("files", "Files"), ("notes", "Notes"), ("websites", "Websites"), ("ai_tools", "AI tools")];

/// Which kind of place a source is: `files`, `notes`, `websites`, `ai_tools` or `data`.
pub fn place_of(s: &SourceDef) -> &'static str {
    if crate::references::is_store(s) {
        return "files";
    }
    match s.kind.trim().to_ascii_lowercase().as_str() {
        "markdown" => "notes",
        "website" => "websites",
        "mcp" => "ai_tools",
        _ => "data",
    }
}

/// What the AI does at a place, and whether it exists yet, as the page, `summary` and `where_is`
/// all say it (0.4.17): "AI reads" everywhere (Lorefile never does: it keeps the address); "AI
/// saves here" on a place for files that is the default or has a saving rule; "not confirmed" for
/// a proposed source, "planned" for a planned one.
pub fn marks(s: &SourceDef) -> Vec<&'static str> {
    let mut out = vec!["AI reads"];
    if crate::references::read(s).is_some_and(|st| st.default || st.save_to.is_some()) {
        out.push("AI saves here");
    }
    match not_live(s).as_deref() {
        Some("proposed") => out.push("not confirmed"),
        Some("planned") => out.push("planned"),
        _ => {}
    }
    out
}

/// What a place holds, in a few words: "holds your files, 3 linked", "holds the rows of Client and
/// Order", "holds notes for Client", "holds nothing bound yet".
pub fn holds_line(ont: &Ontology, s: &SourceDef) -> String {
    if crate::references::is_store(s) {
        let n = crate::references::all(ont).iter().filter(|r| r["store"] == s.connection.as_str()).count();
        return match n {
            0 => "holds your files; none linked yet".to_string(),
            1 => "holds your files; 1 linked".to_string(),
            n => format!("holds your files; {} linked", n),
        };
    }
    let uses = ont.source_uses(s);
    // the entities whose rows are there; what else reads it (a metric, a link, a function) is on its detail
    let entities: Vec<&String> = uses.feeds.iter().filter(|n| ont.types.contains_key(n.as_str())).collect();
    let names: Vec<String> = entities.iter().take(3).map(|n| n.to_string()).collect();
    if names.is_empty() {
        return match (uses.feeds.first(), uses.samples.is_empty()) {
            (Some(f), _) => format!("used by {}{}", f, if uses.feeds.len() > 1 { format!(" and {} more", uses.feeds.len() - 1) } else { String::new() }),
            (None, true) => "holds nothing bound yet".to_string(),
            (None, false) => format!("holds sample rows for {}", crate::policy::and_list(&uses.samples.iter().take(3).cloned().collect::<Vec<_>>())),
        };
    }
    let more = entities.len().saturating_sub(3);
    let list = if more > 0 { format!("{} and {} more", names.join(", "), more) } else { crate::policy::and_list(&names) };
    match place_of(s) {
        "notes" => format!("holds notes for {}", list),
        "websites" => format!("holds pages for {}", list),
        "ai_tools" => format!("answers for {}", list),
        _ => format!("holds the rows of {}", list),
    }
}

/// What a source holds: each binding to it, one line each. `role` is `rows` (the entity's real
/// rows), `sample` (only its sample rows, format 3), `link` (a link's edge rows) or `function` (a
/// tool on this MCP server a function calls). A `rows` line carries its grade.
pub fn holds(ont: &Ontology, s: &SourceDef) -> Vec<Json> {
    let here = |c: &str| c == s.connection;
    let mut out: Vec<(u8, String, Json)> = Vec::new();
    for t in ont.types.values() {
        if let Some(b) = t.source.as_ref().filter(|b| here(&b.connection)) {
            let key = if b.key.is_empty() { t.key_property().unwrap_or_default() } else { b.key.clone() };
            let st = ont.grade_of(TKind::Binding, &t.name);
            let mut j = json!({ "entity": t.name, "role": "rows", "key": key, "grade": st.word() });
            // who graded it and when, for the stamp the page draws (never for "changed since": that is ungraded)
            if let Some(r) = st.record.as_ref().filter(|_| st.grade.is_some()) {
                j["by"] = json!(r.by);
                j["at"] = json!(r.at);
            }
            if !b.table.is_empty() {
                j["table"] = json!(b.table);
            }
            if !b.tool.is_empty() {
                j["tool"] = json!(b.tool);
                if !b.params.is_empty() {
                    j["params"] = json!(b.params);
                }
            }
            let renamed = b.columns.iter().filter(|(p, c)| !p.eq_ignore_ascii_case(c)).count();
            if renamed > 0 {
                j["columns_named_differently"] = json!(renamed);
            }
            if let Some(sm) = &t.sample {
                j["sample"] = json!(format!("{}.{}", sm.connection, if sm.table.is_empty() { sm.tool.as_str() } else { sm.table.as_str() }));
            }
            let at = if b.table.is_empty() { b.tool.clone() } else { b.table.clone() };
            out.push((0, at, j));
        }
        if let Some(b) = t.sample.as_ref().filter(|b| here(&b.connection)) {
            let key = if b.key.is_empty() { t.key_property().unwrap_or_default() } else { b.key.clone() };
            let mut j = json!({ "entity": t.name, "role": "sample", "table": b.table, "key": key });
            if let Some(real) = &t.source {
                j["real"] = json!(format!("{}.{}", real.connection, if real.table.is_empty() { real.tool.as_str() } else { real.table.as_str() }));
            }
            out.push((1, b.table.clone(), j));
        }
    }
    for r in ont.relationships.iter() {
        if let Some(b) = r.source.as_ref().filter(|b| here(&b.connection)) {
            out.push((2, b.table.clone(), json!({ "link": r.qualified(), "role": "link", "table": b.table, "key": format!("{} → {}", b.from_key, b.to_key) })));
        }
    }
    for f in ont.functions.values() {
        if let Some(r) = f.runs.as_ref().filter(|r| r.kind == "mcp" && (here(&r.server) || s.server.as_deref() == Some(r.server.as_str()))) {
            out.push((3, r.tool.clone(), json!({ "function": f.name, "role": "function", "tool": r.tool })));
        }
    }
    // by role, then by table (or tool), keeping file order among equals
    out.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.to_lowercase().cmp(&b.1.to_lowercase())));
    out.into_iter().map(|(_, _, j)| j).collect()
}

/// What `holds` comes to, in words: "55 entities' rows · sample rows for 99 · 1 link's rows · 1 tool a function calls".
pub fn holds_words(holds: &[Json]) -> String {
    let n = |role: &str| holds.iter().filter(|h| h["role"] == role).count();
    let mut parts = Vec::new();
    match n("rows") {
        0 => {}
        1 => parts.push("1 entity's rows".to_string()),
        k => parts.push(format!("{} entities' rows", k)),
    }
    if n("sample") > 0 {
        parts.push(format!("sample rows for {}", n("sample")));
    }
    match n("link") {
        0 => {}
        1 => parts.push("1 link's rows".to_string()),
        k => parts.push(format!("{} links' rows", k)),
    }
    match n("function") {
        0 => {}
        1 => parts.push("1 tool a function calls".to_string()),
        k => parts.push(format!("{} tools functions call", k)),
    }
    parts.join(" · ")
}

/// How many of the entities whose real rows it holds a person has reviewed (accepted, or checked
/// against rows), and which are left: "9 of 13 bindings reviewed by a person".
pub fn reviewed(ont: &Ontology, holds: &[Json]) -> Json {
    let rows: Vec<&Json> = holds.iter().filter(|h| h["role"] == "rows").collect();
    let count = |g: &str| rows.iter().filter(|h| h["grade"] == g).count();
    let (checked, accepted, proposed, ungraded) = (count("checked"), count("accepted"), count("proposed"), count("ungraded"));
    let done = checked + accepted;
    let left: Vec<&str> = rows.iter().filter(|h| h["grade"] != "checked" && h["grade"] != "accepted").filter_map(|h| h["entity"].as_str()).collect();
    let n = rows.len();
    let how = match (checked, accepted) {
        (0, 0) => String::new(),
        (c, 0) => format!(" ({} checked against rows)", c),
        (0, a) => format!(" ({} accepted)", a),
        (c, a) => format!(" ({} checked against rows, {} accepted)", c, a),
    };
    let words = if n == 0 {
        "No entity's rows are bound to it.".to_string()
    } else if done == n {
        format!("{} reviewed by a person{}.", if n == 1 { "Its one binding was".to_string() } else { format!("All {} bindings were", n) }, how)
    } else if done == 0 && !ont.graded.has_file {
        format!("{} of {} reviewed: nobody has graded anything in this space yet.", 0, crate::people::plural(n, "binding"))
    } else {
        format!("{} of {} reviewed by a person{}.", done, crate::people::plural(n, "binding"), how)
    };
    json!({ "bindings": n, "reviewed": done, "checked": checked, "accepted": accepted, "proposed": proposed, "ungraded": ungraded, "unreviewed": left, "words": words })
}

/// What `describe` says of a source beyond `safe_json`: the kind of system (`source_kind`, as
/// `kind` is "source"), where its rows are, what it holds and how much of that is reviewed.
pub fn describe(ont: &Ontology, s: &SourceDef) -> Json {
    let mut j = safe_json(s);
    j["source_kind"] = json!(s.kind);
    j["kind"] = json!("source");
    if let Some(w) = not_live_words(s) {
        j["status_words"] = json!(w);
    }
    j["reach"] = json!(reach(s));
    let h = holds(ont, s);
    j["reviewed"] = reviewed(ont, &h);
    j["holds_words"] = json!(holds_words(&h));
    j["holds"] = json!(h);
    // a website (0.3.6, #10): its address, the account, each page and what is bound to it, the notes
    if let Some(site) = crate::site::read(s) {
        j["site"] = crate::site::describe_block(ont, &site);
    }
    // an MCP server (0.4.37): where a person connects it and how they sign in
    if let Some(c) = crate::mcp_source::read(s) {
        j["connect"] = crate::mcp_source::block(&c);
    }
    j
}

/// How an agent reads a source, from its first entity binding: the words `where_is` gives for
/// that entity (rows read here, or the query, tool or system an agent uses with its own access).
pub fn first_recipe(ont: &Ontology, s: &SourceDef) -> Option<Json> {
    // the first in the order `holds` lists them (by table), so the recipe names the first line shown
    let first = holds(ont, s).into_iter().find(|h| h["role"] == "rows")?;
    let t = first["entity"].as_str().and_then(|e| ont.types.get(e))?;
    let b = t.source.as_ref()?;
    let mut rc = if crate::data::is_markdown(s) {
        crate::data::notes_recipe(&t.name)
    } else if readable_kind(&s.kind) {
        crate::data::read_here_recipe(&t.name, false)
    } else {
        crate::data::agent_recipe(ont, t, b)
    };
    rc["entity"] = json!(t.name);
    Some(rc)
}

/// What `describe` adds from the rows and the waiting proposals, on the page and over MCP alike: a
/// source's files loaded (when it is read here) and how an agent reads it; an entity's waiting
/// proposals that touch it.
pub fn describe_more(ont: &Ontology, data: &crate::data::DataLayer, proposals: &[crate::proposals::Proposal], j: &mut Json) {
    match j["kind"].as_str() {
        Some("source") => {
            let Some(s) = j["connection"].as_str().and_then(|c| ont.sources.get(c)) else { return };
            if let Some(l) = data.source_loaded(s) {
                j["loaded"] = l;
            }
            if let Some(r) = first_recipe(ont, s) {
                j["recipe"] = r;
            }
        }
        Some("type") => {
            let name = j["name"].as_str().unwrap_or("").to_string();
            let w = crate::review::waiting_on(proposals, &name);
            if !w.is_empty() {
                j["waiting"] = json!(w);
            }
        }
        _ => {}
    }
}

/// The four fields' and the settings' warnings: an `authority:` or `sensitivity:` that is not one of
/// the known words, an owner that is not a name (W129), and a setting that could be a secret (W130).
/// (code, file, connection, message).
/// The kinds of system Lorefile knows by name: those it reads here (csv, parquet, duckdb,
/// postgres, s3 …), those agents query with their own access, and the other places rows are
/// commonly kept. Another word is kept as written and warned about (W138): it is declared only.
pub const KNOWN_KINDS: [&str; 73] = [
    "csv", "parquet", "duckdb", "json", "jsonl", "postgres", "postgresql", "mysql", "mariadb", "sqlite", "s3", "gcs", "azure_blob", "iceberg", "delta",
    "snowflake", "bigquery", "redshift", "databricks", "sqlserver", "mssql", "oracle", "clickhouse", "trino", "presto", "athena", "synapse", "sql",
    "mongodb", "mongo", "firestore", "dynamodb", "elasticsearch", "bigtable", "kafka",
    "mcp", "api", "http", "rest", "graphql", "webhook", "from_user", "file", "excel", "sheets", "google_sheets", "airtable", "notion",
    "salesforce", "hubspot", "stripe", "shopify", "gmail", "email", "slack", "sftp", "manual", "crm",
    // a website a browser agent opens with its own tool (0.3.6, #10): `crate::site` reads its settings
    "website",
    // a folder of Markdown notes, one row a note, read here (0.4.4, #70)
    "markdown",
    // places people keep files (0.4.17): a source that says `holds: references` keeps only links to them
    "github", "google_drive", "dropbox", "onedrive",
    // systems people name when they are asked where their data is (0.4.38): an advice call names these too
    "sap", "sharepoint", "google_analytics", "google_ads", "meta_ads", "tiktok_ads", "klaviyo", "netsuite", "quickbooks",
];

/// A placeholder written where a real name is not known yet: `TODO`, `TBD`, `FIXME`, `XXX` or
/// `placeholder`, alone or as a part of a name (`TODO_update_deal_stage`).
pub fn is_placeholder(s: &str) -> bool {
    let l = s.trim().to_ascii_lowercase();
    l.split(|c: char| !c.is_ascii_alphanumeric()).any(|w| matches!(w, "todo" | "tbd" | "fixme" | "xxx" | "placeholder" | "changeme"))
}

/// W138, B3f and item 12: what is only declared, said once per thing. A source of a kind Lorefile
/// doesn't know, a source, binding or function naming a placeholder (`kind: todo`,
/// `tool: TODO_update_deal_stage`): nothing reads or calls it, and an agent should not try.
pub fn placeholders(ont: &Ontology) -> Vec<(String, (&'static str, String), String)> {
    let mut out = Vec::new();
    for s in ont.sources.values() {
        let k = s.kind.trim();
        if is_placeholder(k) {
            out.push((s.file.clone(), ("source", s.connection.clone()), format!("source `{}` says `kind: {}`, a placeholder: it is declared only, and nothing here or in an agent can read it yet", s.connection, k)));
        } else if !KNOWN_KINDS.iter().any(|x| x.eq_ignore_ascii_case(k)) {
            out.push((s.file.clone(), ("source", s.connection.clone()), format!("source `{}` says `kind: {}`, which Lorefile doesn't know: it is declared only (agents read it as words)", s.connection, k)));
        }
    }
    for t in ont.types.values() {
        for (what, b) in [("source", t.source.as_ref()), ("sample", t.sample.as_ref())] {
            let Some(b) = b else { continue };
            for (field, v) in [("table", &b.table), ("tool", &b.tool)] {
                if is_placeholder(v) {
                    out.push((t.file.clone(), ("entity", t.name.clone()), format!("{}'s `{}:` names `{}: {}`, a placeholder: say where its rows are once that is known", t.name, what, field, v)));
                }
            }
        }
    }
    for f in ont.functions.values() {
        if let Some(r) = &f.runs {
            for (field, v) in [("tool", &r.tool), ("server", &r.server), ("url", &r.url)] {
                if is_placeholder(v) {
                    out.push((f.file.clone(), ("function", f.name.clone()), format!("function `{}` runs `{}: {}`, a placeholder: an agent can't call it yet", f.name, field, v)));
                }
            }
        }
    }
    out
}

/// A source's `status:` words (0.3.4 item 12): live (absent is live), planned, proposed.
pub const SOURCE_STATUS: [&str; 3] = ["live", "planned", "proposed"];

/// "planned" or "proposed" when the source doesn't exist yet; `None` when it is live.
pub fn not_live(s: &SourceDef) -> Option<String> {
    let st = s.status.as_deref().map(|x| x.trim().to_ascii_lowercase()).filter(|x| !x.is_empty())?;
    (st != "live").then_some(st)
}

/// The sentence every binding on a source that doesn't exist yet carries.
pub fn not_live_words(s: &SourceDef) -> Option<String> {
    not_live(s).map(|st| format!("This system doesn't exist yet (`{}` is {}): the binding says where the rows will be, and nothing can be read from it", s.connection, st))
}

pub fn warnings(ont: &Ontology) -> Vec<(&'static str, String, String, String)> {
    let mut out = Vec::new();
    for s in ont.sources.values() {
        let mut w = |code: &'static str, msg: String| out.push((code, s.file.clone(), s.connection.clone(), msg));
        if let Some(st) = s.status.as_deref().map(str::trim).filter(|x| !x.is_empty()) {
            if !SOURCE_STATUS.contains(&st.to_ascii_lowercase().as_str()) {
                w("W129", format!("source `{}`: status `{}` is not one of live, planned, proposed; it is kept as written", s.connection, st));
            }
        }
        if let Some(a) = s.authority.as_deref().map(str::trim).filter(|a| !a.is_empty()) {
            match authority_of(a) {
                Some((k, _)) if k != a => w("W129", format!("source `{}`: write authority `{}` as `{}`", s.connection, a, k)),
                Some(_) => {}
                None => w("W129", format!("source `{}`: authority `{}` is not one of system_of_record, copy, feed, model_output; it is kept as written, and agents read it as words", s.connection, a)),
            }
        }
        if let Some(x) = s.sensitivity.as_deref().map(str::trim).filter(|x| !x.is_empty()) {
            match sensitivity_of(x) {
                Some((k, _)) if k != x => w("W129", format!("source `{}`: write sensitivity `{}` as `{}`", s.connection, x, k)),
                Some(_) => {}
                None => w("W129", format!("source `{}`: sensitivity `{}` is not one of public, internal, restricted, personal; it is kept as written, and agents read it as words", s.connection, x)),
            }
        }
        if let Some(o) = s.owner.as_deref().map(str::trim).filter(|o| !o.is_empty()) {
            if let Err(why) = crate::people::owner_ok(o) {
                w("W129", format!("source `{}`: owner `{}`: {}", s.connection, o, why));
            }
        }
        // `server` and `path` are shown with a password masked (`mask_userinfo`), but it is still
        // in the file and its history: said, like any setting that could be a secret
        for (k, v) in [("server", &s.server), ("path", &s.path)] {
            if let Some(why) = v.as_deref().and_then(crate::sheets::secret_value) {
                w("W130", format!("source `{}`: `{}` {}. Lorefile shows it with the password masked, but it is in the file; keep the credential in an environment variable your agents' own tools read, and name only the host here", s.connection, k, why));
            }
        }
        for (k, v) in &s.config {
            // a website source's session-named settings and notes are said once, by `site::secret_problems`
            if crate::site::is_website(s) && (k == "notes" || crate::site::is_session_setting(k)) {
                continue;
            }
            // an MCP source's settings are said once, by `mcp_source::secret_problems` (0.4.37): nobody needs a secret there
            if crate::mcp_source::is_mcp(s) {
                continue;
            }
            if let Some(why) = could_be_secret(k, v) {
                w("W130", format!("source `{}`: the setting `{}` {}. Lorefile never shows it; name an environment variable (`${{{}}}`) and keep the secret with your agents' own tools", s.connection, k, why, format!("{}_{}", s.connection, k).to_ascii_uppercase()));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn src(yaml: &str) -> SourceDef {
        serde_yaml::from_str(yaml).unwrap()
    }

    #[test]
    fn settings_are_shown_by_name_and_environment_variable_never_by_value() {
        let s = src("connection: wh\nkind: snowflake\naccount: ${SNOWFLAKE_ACCOUNT}\ndatabase: REVOPS\npassword: hunter2-but-longer\npassword_env: WH_PASSWORD\nhost: $PGHOST\nauth: env\n");
        let keys = config_keys(&s);
        let text = serde_json::to_string(&keys).unwrap();
        assert!(!text.contains("REVOPS") && !text.contains("hunter2"), "{}", text);
        assert_eq!(keys[0], json!({ "key": "account", "env": "SNOWFLAKE_ACCOUNT" }));
        assert_eq!(keys[3], json!({ "key": "password_env", "env": "WH_PASSWORD" }));
        assert_eq!(keys[4], json!({ "key": "host", "env": "PGHOST" }));
        // where_is keeps what the query needs, never what could be a secret
        let safe = safe_config(&s);
        assert_eq!(safe["database"], "REVOPS");
        assert_eq!(safe["password"], HIDDEN);
        assert_eq!(safe["password_env"], "WH_PASSWORD");
        assert_eq!(safe["account"], "${SNOWFLAKE_ACCOUNT}");
        let j = safe_json(&s);
        assert!(!j.to_string().contains("hunter2") && !j.to_string().contains("REVOPS"), "{}", j);
    }

    #[test]
    fn a_file_shown_by_plan_never_carries_a_value_w130_flags() {
        // a setting named like a secret, a token-shaped value, an address with a password, quoted or not
        let text = "connection: wh\nkind: postgres\ndescription: The pass word is not a secret.\nserver: app:s3cret-pw@db:5432\npassword: 'pw'\napi_token: \"x\"\nurl: postgres://u:MADEUP-1@db/x\nschema: pw_reports\naccount: ${WH_ACCOUNT}\n";
        let secrets = secret_values(text).unwrap();
        let shown = mask_secrets(text, &secrets).unwrap();
        assert!(!shown.contains("s3cret") && !shown.contains("MADEUP") && !shown.contains("'pw'") && !shown.contains("\"x\""), "{}", shown);
        assert!(shown.contains("server: app:***@db:5432") && shown.contains("password: '(not shown)'") && shown.contains("api_token: \"(not shown)\""), "{}", shown);
        // a short password takes no letters out of other words, and what isn't a secret stays
        assert!(shown.contains("schema: pw_reports") && shown.contains("The pass word is not a secret.") && shown.contains("account: ${WH_ACCOUNT}"), "{}", shown);
        assert!(serde_yaml::from_str::<Yaml>(&shown).is_ok(), "{}", shown);
        assert_eq!(secret_values(&shown), Some(Vec::new()), "{}", shown);
        // a list of sources, and a file that is no source, which has none
        assert_eq!(secret_values("sources:\n  - connection: a\n    kind: snowflake\n    password: hunter2-but-longer\n").unwrap().len(), 1);
        assert_eq!(secret_values("entity: Thing\nproperties:\n  password: { type: string }\n"), Some(Vec::new()));
        // a value written so the replacement misses it (folded over two lines) is never shown
        let folded = "connection: wh\nkind: postgres\npassword: >\n  MADEUP\n  TWO\n";
        assert_eq!(mask_secrets(folded, &secret_values(folded).unwrap()), None);
    }

    #[test]
    fn an_address_with_a_scheme_shows_its_host_and_never_its_password() {
        // re-check of PR #30, 2: the usual way to write one, `scheme://user:password@host`
        for (text, want) in [
            ("connection: wh\nkind: postgres\nserver: postgres://app:MADEUP-ZZ9@db.example.invalid:5432/prod\n", "server: postgres://app:***@db.example.invalid:5432/prod"),
            ("connection: lake\nkind: s3\npath: s3://key:MADEUP-ZZ9@bucket/x\n", "path: s3://key:***@bucket/x"),
            ("connection: gh\nkind: http\nserver: https://ghp_0123456789abcdefABCDEF0123@github.com/x\n", "server: https://***@github.com/x"),
        ] {
            let shown = mask_secrets(text, &secret_values(text).unwrap()).unwrap_or_else(|| panic!("held back: {}", text));
            assert!(shown.contains(want) && !shown.contains("MADEUP") && !shown.contains("ghp_"), "{}", shown);
        }
    }

    #[test]
    fn a_flagged_setting_that_is_a_list_or_a_map_is_never_shown_in_part() {
        // re-check of PR #30, 1: a map's keys are its own words (`pages: { "LEAKPAGENAME31?x=1": /x }`)
        let map = "connection: wh\nkind: postgres\npassword:\n  MADEUP-ZZ9: 1\n";
        assert_eq!(secret_values(map), None, "a flagged map can't be masked by its values");
        let list = "connection: wh\nkind: postgres\ntoken:\n  - MADEUP-ZZ9\n";
        assert_eq!(secret_values(list), None);
        let leak = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/website-leak/sources/social.yaml")).unwrap();
        assert_eq!(secret_values(&leak), None, "the leak fixture's `pages`, `login`, `headers` and `notes`");
        // an empty flagged setting has nothing to hide
        assert_eq!(secret_values("connection: wh\nkind: postgres\npassword:\n"), Some(Vec::new()));
    }

    #[test]
    fn a_password_in_a_server_or_path_is_masked() {
        assert_eq!(mask_userinfo("postgres://app:s3cret@db.example.com:5432/prod"), "postgres://app:***@db.example.com:5432/prod");
        assert_eq!(mask_userinfo("app:s3cret@db.example.com:5432"), "app:***@db.example.com:5432");
        assert_eq!(mask_userinfo("https://ghp_0123456789abcdefABCDEF0123@github.com/x"), "https://***@github.com/x");
        assert_eq!(mask_userinfo("mongodb://u:p%40ss@h1,h2/db?x=1"), "mongodb://u:***@h1,h2/db?x=1");
        assert_eq!(mask_userinfo("postgres://app:pa/ss@w0rd@db/prod"), "postgres://app:***@db/prod", "a password with / and @ in it");
        assert_eq!(mask_text("  server: postgres://app:pa/ss@w0rd@db/prod # x\n"), "  server: postgres://app:***@db/prod # x\n");
        // nothing to mask: a name, a folder, a user with no password, an `@` after the host
        for v in ["crm-mcp", "data", "/Users/me/@archive/data", "ssh://git@github.com/x", "https://example.com/u/@me", ""] {
            assert_eq!(mask_userinfo(v), v);
        }
        let s = src("connection: pg\nkind: postgres\nserver: postgres://app:s3cret@db/prod\npath: s3://k:v@bucket/x\n");
        let j = safe_json(&s);
        assert!(!j.to_string().contains("s3cret") && !j.to_string().contains(":v@"), "{}", j);
        assert_eq!(mask_text("server: postgres://app:s3cret@db/prod\npath: data\n"), "server: postgres://app:***@db/prod\npath: data\n");
    }

    #[test]
    fn a_file_is_inside_the_space_where_it_really_is() {
        let base = std::env::temp_dir().join(format!("lorefile-fence-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (space, out) = (base.join("space"), base.join("out"));
        std::fs::create_dir_all(space.join("data")).unwrap();
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(space.join("data/a.csv"), "x\n").unwrap();
        std::fs::write(out.join("b.csv"), "x\n").unwrap();
        let real = |p: &std::path::Path| std::fs::canonicalize(p).unwrap();
        // inside, there: its real path and folder
        let f = fence(&space, &space.join("data/a.csv")).unwrap();
        assert_eq!((f.path.clone(), f.dir.clone()), (real(&space.join("data/a.csv")), real(&space.join("data"))));
        // a glob inside: judged by its folder
        assert_eq!(fence(&space, &space.join("data/*.csv")).unwrap().dir, real(&space.join("data")));
        // inside, not there: nothing let in
        assert_eq!(fence(&space, &space.join("data/none.csv")), Err(Unfenced::Missing));
        // outside: absolute, `..`, a glob climbing out, and a file not there outside
        assert!(matches!(fence(&space, &out.join("b.csv")), Err(Unfenced::Outside(_))));
        assert!(matches!(fence(&space, &space.join("data/../../out/b.csv")), Err(Unfenced::Outside(_))));
        assert!(matches!(fence(&space, &space.join("data/../../*")), Err(Unfenced::Outside(_))));
        assert!(matches!(fence(&space, &space.join("data/*/../../../out/b.csv")), Err(Unfenced::Outside(_))));
        assert!(matches!(fence(&space, std::path::Path::new("/etc/nothing_here.csv")), Err(Unfenced::Outside(_))));
        assert!(matches!(fence(&space, &space.join("nope/../../out/none.csv")), Err(Unfenced::Outside(_))));
        // a link inside the space that points out is outside
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&out, space.join("data/link")).unwrap();
            assert!(matches!(fence(&space, &space.join("data/link/b.csv")), Err(Unfenced::Outside(_))));
            assert!(matches!(fence(&space, &space.join("data/link/*.csv")), Err(Unfenced::Outside(_))));
            // a link whose name has a wildcard in it is a name, not a pattern: followed and judged
            // by where it really is (0.4.4 security review), a file or a folder
            std::os::unix::fs::symlink(out.join("b.csv"), space.join("data/star*.csv")).unwrap();
            std::os::unix::fs::symlink(&out, space.join("da?a")).unwrap();
            std::os::unix::fs::symlink(&out, space.join("data/out[1]")).unwrap();
            assert!(matches!(fence(&space, &space.join("data/star*.csv")), Err(Unfenced::Outside(_))));
            assert!(matches!(fence(&space, &space.join("da?a/b.csv")), Err(Unfenced::Outside(_))));
            assert!(matches!(fence(&space, &space.join("da?a")), Err(Unfenced::Outside(_))));
            assert!(matches!(fence(&space, &space.join("data/out[1]/*.csv")), Err(Unfenced::Outside(_))));
            // a pattern past what is on disk is still a pattern, judged by its folder
            assert_eq!(fence(&space, &space.join("data/a*.csv")).unwrap().dir, real(&space.join("data")));
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn the_known_words_and_their_spellings() {
        assert_eq!(authority_of("System of record"), Some(("system_of_record", "System of record")));
        assert_eq!(authority_of("model-output").map(|x| x.0), Some("model_output"));
        assert_eq!(authority_of("master"), None);
        assert_eq!(sensitivity_of("Personal").map(|x| x.0), Some("personal"));
        let s = src("connection: brs\nkind: postgres\nowner: Baggage systems team\nauthority: system_of_record\nsensitivity: restricted\nretention: 90 days\n");
        assert_eq!(facts_words(&s).as_deref(), Some("Owner: Baggage systems team · System of record · Restricted · keeps 90 days"));
        assert!(s.config.is_empty(), "the four fields are fields, not settings: {:?}", s.config);
    }
}
