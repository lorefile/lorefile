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
/// variable's name.
pub fn could_be_secret(key: &str, v: &Yaml) -> Option<&'static str> {
    if env_name(key, v).is_some() {
        return None;
    }
    let Some(t) = text_of(v) else {
        // a list or a mapping: any part of it that could be one
        let inner = serde_json::to_string(v).unwrap_or_default();
        return crate::sheets::secret_value(&inner).or_else(|| crate::sheets::secret_column(key));
    };
    if t.trim().is_empty() {
        return None;
    }
    crate::sheets::secret_value(&t).or_else(|| crate::sheets::secret_column(key))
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
    s.config.iter().map(|(k, v)| (k.clone(), if could_be_secret(k, v).is_some() { json!(HIDDEN) } else { serde_json::to_value(v).unwrap_or(Json::Null) })).collect()
}

/// Is this kind read here (local files through Lorefile or DuckDB)?
pub fn readable_kind(kind: &str) -> bool {
    let k = kind.to_ascii_lowercase();
    k == "csv" || (cfg!(feature = "duckdb") && matches!(k.as_str(), "parquet" | "duckdb"))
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
        j["server"] = json!(v);
    }
    if let Some(v) = &s.path {
        j["path"] = json!(v);
    }
    put_fields(s, &mut j);
    let keys = config_keys(s);
    if !keys.is_empty() {
        j["config_keys"] = json!(keys);
    }
    j["file"] = json!(s.file);
    j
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
    j["reach"] = json!(reach(s));
    let h = holds(ont, s);
    j["reviewed"] = reviewed(ont, &h);
    j["holds_words"] = json!(holds_words(&h));
    j["holds"] = json!(h);
    j
}

/// How an agent reads a source, from its first entity binding: the words `where_is` gives for
/// that entity (rows read here, or the query, tool or system an agent uses with its own access).
pub fn first_recipe(ont: &Ontology, s: &SourceDef) -> Option<Json> {
    // the first in the order `holds` lists them (by table), so the recipe names the first line shown
    let first = holds(ont, s).into_iter().find(|h| h["role"] == "rows")?;
    let t = first["entity"].as_str().and_then(|e| ont.types.get(e))?;
    let b = t.source.as_ref()?;
    let mut rc = if readable_kind(&s.kind) { crate::data::read_here_recipe(&t.name, false) } else { crate::data::agent_recipe(ont, t, b) };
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
pub fn warnings(ont: &Ontology) -> Vec<(&'static str, String, String, String)> {
    let mut out = Vec::new();
    for s in ont.sources.values() {
        let mut w = |code: &'static str, msg: String| out.push((code, s.file.clone(), s.connection.clone(), msg));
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
        for (k, v) in &s.config {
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
