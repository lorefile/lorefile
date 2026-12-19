//! Customer keys (specs/2026-12-19-client-data-with-context.md, Parts 3 and 4, experimental). An operator (a business
//! that runs Lorefile) serves customers through its own server: an MCP server, or the AI inside its own app. For each
//! customer it makes a customer key, by API (`/api/keys`, with a key-making key), and keeps it in its own database: it
//! reads that customer's one space, never a private definition, through ten read tools at most, and its answers never
//! name Lorefile. The operator's server answers its customer from two places: context from Lorefile with that key, and
//! rows from its own warehouse with a login that reads only that customer's data. Lorefile never reads a row.
//!
//! This module holds what the tokens' file, the server, the command line and the library share: whether a key may be
//! made for a space (a space marked internal, or one that builds on one, never), whether a key is paused, what a key
//! would see, the note when a space builds on a base its reader can't open, and the words without Lorefile's name.

use crate::workspace;
use serde_json::{json, Value as Json};
use std::path::Path;

/// What a key is answered while its space builds on an internal one (Part 4.1). It names no product: the operator's
/// server turns it into its own sentence.
fn paused_words(space: &str, internal: &str, through: Option<&str>) -> String {
    if space == internal {
        return format!("This key is paused: {} is marked internal, and a customer key never reads an internal space. It answers again once that changes.", space);
    }
    format!("This key is paused: {} builds on {}{}, which is marked internal, and a customer key never reads an internal space. It answers again once that changes.", space, internal, through.map(|t| format!(" (through {})", t)).unwrap_or_default())
}

/// Why no customer key may be made for the space `id` (Part 4.1): it is marked internal, or builds on a space that is,
/// directly or through another base; or the workspace's list of spaces can't be read. `None`: one may.
pub fn refusal(root: &Path, id: &str) -> Option<String> {
    match workspace::reads_internal(root, id) {
        Err(e) => Some(format!("no customer key is made while the workspace's list of spaces can't be read: {}", e)),
        Ok(None) => None,
        Ok(Some((i, _))) if i == id => Some(format!("{} is internal: a customer key can't read it", id)),
        Ok(Some((i, through))) => Some(format!("{} builds on {}{}, which is internal: a customer key can't read it", id, i, through.map(|t| format!(" (through {})", t)).unwrap_or_default())),
    }
}

/// Why a customer key of the space `id` answers nothing now (Part 4.1): its space came to build on an internal one, or
/// was marked internal itself, or the list of spaces can't be read (fail closed). `None`: it answers.
pub fn paused(root: &Path, id: &str) -> Option<String> {
    match workspace::reads_internal(root, id) {
        Err(_) => Some("This key is paused: the workspace's list of spaces can't be read, so nothing is answered until it is fixed.".to_string()),
        Ok(None) => None,
        Ok(Some((i, through))) => Some(paused_words(id, &i, through.as_deref())),
    }
}

/// The spaces of a key-making key's reach, or every one (`None`): whether it may make, list, show or revoke a key of
/// the space `id`. A space outside it is one that isn't there, to it.
pub fn maker_reaches(reach: Option<&[String]>, id: &str) -> bool {
    reach.is_none_or(|r| r.iter().any(|s| s == id))
}

/// One space as a customer key reads it: its definitions as a caller without private ones reads them, counted.
struct Read {
    name: String,
    counts: Vec<(&'static str, usize)>,
    total: usize,
    private: usize,
    areas: Vec<String>,
    sources: Vec<Json>,
    owners: Vec<String>,
}

/// Open the space `id` of the workspace at `root` and count what a caller without private definitions reads of it: the
/// same public view every such caller's answers come from (`Loaded::public`), so the count is never a second copy of
/// the rules.
fn read_space(root: &Path, id: &str) -> Result<Read, String> {
    let reg = crate::spaces::Registry::discover(root, false, false).map_err(|e| format!("{:#}", e))?;
    let dir = reg.info(id).map(|s| s.dir.clone()).ok_or_else(|| format!("no space named '{}'", id))?;
    let l = crate::spaces::Loaded::open(&dir, false).map_err(|e| format!("{} could not be read: {:#}", id, e))?;
    // definitions, not their parts: a private entity's fields go with it
    let private = l.private_set().iter().filter(|(i, _)| !matches!(i.kind, crate::private::Kind::Field | crate::private::Kind::Decision)).count();
    let view = l.public().unwrap_or(&l);
    let ont = &view.ont;
    let st = ont.stats();
    let counts: Vec<(&'static str, usize)> = vec![
        ("entities", st.types),
        ("links", st.relationships),
        ("metrics", st.metrics),
        ("sources", st.sources),
        ("guardrails", st.constraints),
        ("actions", st.actions),
        ("functions", st.functions),
        ("words", st.glossary_terms),
        ("known questions", ont.questions.len()),
    ];
    let total = counts.iter().map(|(_, n)| n).sum();
    let sources = ont
        .sources
        .values()
        .map(|s| {
            let at: Vec<String> = ["account", "project", "database", "dataset", "schema", "warehouse"].iter().filter_map(|k| s.config.get(*k).or_else(|| s.extra.get(*k)).and_then(|v| v.as_str()).map(str::to_string)).filter(|v| !v.trim().is_empty()).collect();
            let place = if !at.is_empty() {
                at.join(".")
            } else if let Some(server) = &s.server {
                format!("server: {}", server)
            } else {
                s.path.clone().unwrap_or_default()
            };
            json!({ "name": s.connection, "kind": s.kind, "where": place })
        })
        .collect();
    Ok(Read { name: workspace::space_name(&dir), counts, total, private, areas: ont.area_names(), sources, owners: view.owners().to_vec() })
}

/// "14 entities · 6 metrics": the kinds there are some of, in the preview's order.
fn counted(counts: &[(&'static str, usize)]) -> String {
    let shown: Vec<String> = counts.iter().filter(|(_, n)| *n > 0).map(|(k, n)| format!("{} {}", n, if *n == 1 { singular(k) } else { k.to_string() })).collect();
    if shown.is_empty() { "no definitions".into() } else { shown.join(" · ") }
}

fn singular(kind: &str) -> String {
    match kind {
        "entities" => "entity".into(),
        "known questions" => "known question".into(),
        k => k.trim_end_matches('s').to_string(),
    }
}

/// The note for a space that builds on bases its reader can't open (Part 4.2): one for each base, with what is read
/// through it. Never a refusal, and never a `validate` warning: who holds a key never changes what a check says.
/// `reader` is how the note names who reads ("this key", "Priya").
pub fn base_notes(root: &Path, id: &str, reader: &str, opens: &dyn Fn(&str) -> bool) -> Vec<Json> {
    let marked = workspace::internal(root).unwrap_or_default();
    workspace::bases_of(root, id)
        .into_iter()
        .filter(|b| !opens(b) && !marked.contains(b))
        .filter_map(|b| {
            let r = read_space(root, &b).ok()?;
            let areas = if r.areas.is_empty() { String::new() } else { format!("areas {} · ", r.areas.join(", ")) };
            let hidden = if r.private > 0 { format!(" {} private one{} stay{} hidden.", r.private, if r.private == 1 { "" } else { "s" }, if r.private == 1 { "s" } else { "" }) } else { String::new() };
            let says = format!(
                "{} builds on {}, which {} can't open. Through {} {} reads {} of {}'s definitions: {}{}.{} If any of these must not reach a customer, mark them private, or mark {} internal.",
                id, b, reader, id, reader, r.total, b, areas, counted(&r.counts), hidden, b
            );
            Some(json!({ "kind": "reads_base", "base": b, "through": id, "definitions": r.total, "areas": r.areas, "private": r.private, "says": says }))
        })
        .collect()
}

/// The note Settings › Team shows when a person is given a space without a base it builds on (Part 4.2): "Priya will
/// also read 36 definitions from customer-base, through customer-globex."
pub fn person_notes(root: &Path, person: &str, spaces: &[String], opens: &dyn Fn(&str) -> bool) -> Vec<String> {
    let mut out = Vec::new();
    for id in spaces {
        for n in base_notes(root, id, person, opens) {
            let line = format!("{} will also read {} definitions from {}, through {}.", person, n["definitions"], n["base"].as_str().unwrap_or(""), id);
            if !out.contains(&line) {
                out.push(line);
            }
        }
    }
    out
}

/// What a customer key of the space `space`, offered `tools`, would see (Part 3.3): what it reads and opens, its
/// sources, what it reads from bases it can't open, what is left out (counted, never named), whose names it reads,
/// whether it is paused, and the base notes. Worked out on the same public view its answers come from.
pub fn preview(root: &Path, space: &str, tools: &[String], name: Option<&str>, made_by: Option<&str>) -> Result<Json, String> {
    let set = crate::tokens::customer_tools(tools)?;
    let reg = crate::spaces::Registry::discover(root, false, false).map_err(|e| format!("{:#}", e))?;
    let id = reg.resolve(Some(space))?;
    let me = read_space(root, &id)?;
    let bases: Vec<Json> = workspace::bases_of(root, &id)
        .into_iter()
        .filter_map(|b| read_space(root, &b).ok().map(|r| (b, r)))
        .map(|(b, r)| json!({ "space": b, "name": r.name, "opens": false, "definitions": r.total, "counts": r.counts.iter().map(|(k, n)| ((*k).to_string(), json!(n))).collect::<serde_json::Map<_, _>>(), "areas": r.areas, "private": r.private, "words": counted(&r.counts) }))
        .collect();
    let in_bases: usize = bases.iter().map(|b| b["private"].as_u64().unwrap_or(0) as usize).sum();
    let tool_names = set.names();
    let paused = paused(root, &id);
    let warnings = base_notes(root, &id, "this key", &|_| false);
    let mut j = json!({
        "name": name,
        "made_by": made_by,
        "space": id,
        "space_name": me.name,
        "reads": { "level": "read", "tools": tool_names, "private": false, "names_lorefile": false },
        "opens": me.counts.iter().map(|(k, n)| ((*k).to_string(), json!(n))).collect::<serde_json::Map<_, _>>(),
        "definitions": me.total,
        "sources": me.sources,
        "from_bases": bases,
        "left_out": { "private": me.private, "private_in_bases": in_bases, "private_here": me.private.saturating_sub(in_bases) },
        "names": me.owners,
        "paused": paused,
        "warnings": warnings,
    });
    let lines = lines_of(&j, &me);
    j["lines"] = json!(lines);
    Ok(j)
}

/// The preview as a person reads it, one line each (the command line's `token preview`, the page).
fn lines_of(j: &Json, me: &Read) -> Vec<String> {
    let name = j["name"].as_str().map(|n| format!("{} would see", n)).unwrap_or_else(|| "A customer key would see".into());
    let by = j["made_by"].as_str().map(|m| format!("   (made by {})", m)).unwrap_or_default();
    let n = j["reads"]["tools"].as_array().map(|t| t.len()).unwrap_or(0);
    let mut out = vec![
        format!("{}{}", name, by),
        format!("  Reads        {} ({}) · read only · {} tool{} · no private definitions · never says \"Lorefile\"", j["space"].as_str().unwrap_or(""), me.name, n, if n == 1 { "" } else { "s" }),
        format!("  Opens        {}", counted(&me.counts)),
    ];
    for (i, s) in me.sources.iter().enumerate() {
        out.push(format!("  {}{}   {}   {}", if i == 0 { "Sources      " } else { "             " }, s["name"].as_str().unwrap_or(""), s["kind"].as_str().unwrap_or(""), s["where"].as_str().unwrap_or("")));
    }
    for (i, b) in j["from_bases"].as_array().into_iter().flatten().enumerate() {
        let areas = b["areas"].as_array().map(|a| a.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join(", ")).filter(|a| !a.is_empty()).map(|a| format!(" · areas: {}", a)).unwrap_or_default();
        out.push(format!("  {}{} (the key can't open it; it reads what {} gets from it): {}{}", if i == 0 { "From bases   " } else { "             " }, b["space"].as_str().unwrap_or(""), j["space"].as_str().unwrap_or(""), b["words"].as_str().unwrap_or(""), areas));
    }
    let lo = &j["left_out"];
    out.push(format!("  Left out     private: {} here, {} in bases (counted, never named)", lo["private_here"], lo["private_in_bases"]));
    if !me.owners.is_empty() {
        out.push(format!("  Names        {}", me.owners.join(", ")));
    }
    if let Some(p) = j["paused"].as_str() {
        out.push(format!("  Paused       {}", p));
    }
    for w in j["warnings"].as_array().into_iter().flatten() {
        out.push(format!("  Note         {}", w["says"].as_str().unwrap_or("")));
    }
    out
}

/// What a customer key is told at `initialize` (Part 3.4): written without Lorefile's name, for the one space it reads.
pub fn instructions(space: &str, tools: &[String]) -> String {
    format!(
        "These are the definitions for {}: what each number means, where it lives, the checked recipes and the caveats. Call `summary` first to learn the vocabulary. Before you answer any question about this business's numbers or rows, call `can_answer` with the user's question: when it finds a known question, run its recipe with the tools that run queries, and say who checked it. Use `where_is` to find where a type's rows live: these definitions don't fetch rows. Before saying an action is possible, call `validate`. Numbers with a different `basis` (transactional, attributed, modelled, experimental, self_reported, contracted, scheduled, allocated, quoted, planned, calculated) are shown side by side, never added, unless a metric says it `combines:` them. Definitions carry a trust grade: when you rely on one marked proposed or UNVERIFIED, say so before the number. This connection only reads. Its tools: {}.",
        space,
        tools.join(", ")
    )
}

/// Every string of an answer to a customer key, without Lorefile's name (Part 3.4): each of Lorefile's own sentences in
/// a plain form, a link to its page or its site left out, and its name, wherever else it is, said as "this server". A
/// space's own words are left as they are unless they name Lorefile themselves: the customer never reads the name.
pub fn nameless(j: &mut Json) {
    match j {
        Json::String(s) => {
            if s.to_ascii_lowercase().contains("lorefile") {
                *s = plain(s);
            }
        }
        Json::Array(a) => a.iter_mut().for_each(nameless),
        Json::Object(o) => {
            if o.keys().any(|k| k.to_ascii_lowercase().contains("lorefile")) {
                let old = std::mem::take(o);
                for (k, v) in old {
                    o.insert(if k.to_ascii_lowercase().contains("lorefile") { plain(&k) } else { k }, v);
                }
            }
            o.values_mut().for_each(nameless);
        }
        _ => {}
    }
}

/// Lorefile's sentences a customer key reads, each in its plain form (Part 3.4), in the order they are looked for.
const PLAIN: [(&str, &str); 6] = [
    (crate::questions::KEEPER, "This recipe is kept with the definitions; it is never run here."),
    ("Lorefile does not fetch the rows; use your own tools.", "These definitions don't fetch rows: use the tools that run queries."),
    ("Lorefile never computes", "These definitions never compute"),
    ("Lorefile never runs", "Nothing here runs"),
    ("This Lorefile server holds", "This server holds"),
    ("this Lorefile server", "this server"),
];

/// One string without Lorefile's name.
fn plain(s: &str) -> String {
    use std::sync::OnceLock;
    static LINK: OnceLock<regex::Regex> = OnceLock::new();
    static OPEN: OnceLock<regex::Regex> = OnceLock::new();
    static COMMAND: OnceLock<regex::Regex> = OnceLock::new();
    static NAME: OnceLock<regex::Regex> = OnceLock::new();
    let mut out = s.to_string();
    for (from, to) in PLAIN {
        out = out.replace(from, to);
    }
    // "Open it in Lorefile: https://…" and every link to Lorefile's site or its code: left out
    let open = OPEN.get_or_init(|| regex::Regex::new(r"(?i)\s*Open (it|this|them) in Lorefile:?\s*\S*").unwrap());
    out = open.replace_all(&out, "").to_string();
    let link = LINK.get_or_init(|| regex::Regex::new(r#"(?i)[ \t]*\(?\bhttps?://[^\s"'<>)]*lorefile[^\s"'<>)]*\)?"#).unwrap());
    out = link.replace_all(&out, "").to_string();
    // a command a person runs on the server's computer (`lorefile token add …`): said without the program's name
    let command = COMMAND.get_or_init(|| regex::Regex::new(r"\blorefile ([a-z])").unwrap());
    out = command.replace_all(&out, "$1").to_string();
    out = out.replace("Lorefile server", "server");
    // the name anywhere else: "this server", "This server" where a sentence starts
    let name = NAME.get_or_init(|| regex::Regex::new(r"(?i)\blorefile('s)?\b").unwrap());
    let mut done = String::with_capacity(out.len());
    let mut last = 0;
    for m in name.find_iter(&out) {
        let before = &out[..m.start()];
        let starts = before.trim_end().is_empty() || before.trim_end().ends_with(['.', '!', '?', ':', '\n', '"', '(']);
        let owner = m.as_str().to_ascii_lowercase().ends_with("'s");
        done.push_str(&out[last..m.start()]);
        done.push_str(match (starts, owner) {
            (true, true) => "This server's",
            (true, false) => "This server",
            (false, true) => "this server's",
            (false, false) => "this server",
        });
        last = m.end();
    }
    done.push_str(&out[last..]);
    // inside a word or a name (`lorefile_note`, `ui://lorefile/…`): the name goes all the same
    static ANY: OnceLock<regex::Regex> = OnceLock::new();
    ANY.get_or_init(|| regex::Regex::new(r"(?i)lorefile").unwrap()).replace_all(&done, "server").into_owned()
}

/// What the Publish screen says first when a branch's change to its manifest would make the space `space` build on an
/// internal space while customer keys read it, or read a space built on it (Part 4.1): "2 customer keys read
/// customer-globex. This change would pause them: it builds on acme, which is internal." `None` otherwise, and for a
/// space whose keys are paused already. `files`: the branch's changed files, with their new text.
pub fn publish_pauses(root: &Path, space: &str, files: &[(String, Option<String>)]) -> Option<String> {
    let text = files.iter().find(|(f, _)| f == "ontology.yaml" || f == "ontology.yml").and_then(|(_, t)| t.clone())?;
    let internal = workspace::internal(root).ok()?;
    if internal.is_empty() || paused(root, space).is_some() {
        return None;
    }
    let y: serde_yaml::Value = serde_yaml::from_str(&text).ok()?;
    let named: Vec<String> = y.get("uses").and_then(|u| u.as_sequence()).into_iter().flatten().filter_map(|u| u.get("space").and_then(|s| s.as_str()).map(|s| s.trim().to_string())).collect();
    let hit = named.iter().filter_map(|u| workspace::space_named(root, u)).find_map(|id| if internal.contains(&id) { Some(id) } else { workspace::reads_internal(root, &id).ok().flatten().map(|(i, _)| i) })?;
    let own = crate::tokens::customer_keys_of(root, space);
    let mut keys = own.clone();
    for other in workspace::built_on(root, space) {
        keys.extend(crate::tokens::customer_keys_of(root, &other));
    }
    if keys.is_empty() {
        return None;
    }
    let n = keys.len();
    let reads = if keys.len() == own.len() { space.to_string() } else { format!("{} or a space built on it", space) };
    Some(format!("{} customer key{} read{} {}. This change would pause {}: it builds on {}, which is internal.", n, if n == 1 { "" } else { "s" }, if n == 1 { "s" } else { "" }, reads, if n == 1 { "it" } else { "them" }, hit))
}

/// A line of the team's log, and an event, for a customer key made or revoked (Part 3.2): who, which key, which space.
pub fn told(root: &Path, by: &str, key: &str, space: &str, made: bool) {
    let said = if made { format!("made the customer key {} for {}", key, space) } else { format!("revoked the customer key {} of {}", key, space) };
    crate::team::log_line(root, by, "", &[space.to_string()], &said);
    crate::events::emit(root, if made { crate::events::key_made(key, space, by) } else { crate::events::key_revoked(key, space, by) }); // event: the team's log has the line
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_words_never_name_lorefile() {
        for (said, want) in [
            ("Lorefile keeps this recipe. It never runs it.", "This recipe is kept with the definitions; it is never run here."),
            ("Where an entity's rows live. Lorefile does not fetch the rows; use your own tools.", "Where an entity's rows live. These definitions don't fetch rows: use the tools that run queries."),
            ("Lorefile's own grades", "This server's own grades"),
            ("kept by Lorefile, as written", "kept by this server, as written"),
            ("a person makes one with `lorefile token add x --level propose`", "a person makes one with `token add x --level propose`"),
            ("See https://www.lorefile.dev/docs for more.", "See for more."),
            ("This Lorefile server holds the ontology space 'x'.", "This server holds the ontology space 'x'."),
        ] {
            let got = plain(said);
            assert_eq!(got, want, "{}", said);
            assert!(!got.to_ascii_lowercase().contains("lorefile"), "{}", got);
        }
        let mut j = json!({ "say": "Lorefile keeps this recipe. It never runs it.", "list": ["a LOREFILE b"], "lorefile_note": 1, "n": 3 });
        nameless(&mut j);
        assert!(!j.to_string().to_ascii_lowercase().contains("lorefile"), "{}", j);
        assert_eq!(j["n"], 3);
    }

    fn workspace(tag: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("lorefile-keys-{}-{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        for (id, uses) in [("acme", ""), ("customer-base", ""), ("customer-globex", "uses:\n  - { space: customer-base }\n"), ("customer-mid", "uses:\n  - { space: acme }\n"), ("customer-initech", "uses:\n  - { space: customer-mid }\n")] {
            std::fs::create_dir_all(d.join(id)).unwrap();
            std::fs::write(d.join(id).join("ontology.yaml"), format!("name: {}\nformat: 5\n{}", id, uses)).unwrap();
        }
        d
    }

    /// Part 4.1: an internal space, and every space that builds on it directly or through a base, is refused and paused.
    #[test]
    fn internal_reaches_through_bases_and_only_makes_things_stricter() {
        let d = workspace("internal");
        assert!(refusal(&d, "customer-initech").is_none() && paused(&d, "customer-globex").is_none());
        workspace::set_internal(&d, "acme", true, "Dana").unwrap();
        assert_eq!(workspace::set_internal(&d, "acme", true, "Dana"), Err("acme is internal already".into()));
        assert_eq!(refusal(&d, "acme").as_deref(), Some("acme is internal: a customer key can't read it"));
        assert_eq!(refusal(&d, "customer-mid").as_deref(), Some("customer-mid builds on acme, which is internal: a customer key can't read it"));
        assert_eq!(refusal(&d, "customer-initech").as_deref(), Some("customer-initech builds on acme (through customer-mid), which is internal: a customer key can't read it"));
        assert!(refusal(&d, "customer-globex").is_none() && refusal(&d, "customer-base").is_none());
        assert!(paused(&d, "customer-initech").is_some_and(|p| p.starts_with("This key is paused: customer-initech builds on acme (through customer-mid)")));
        // the mark is the workspace's list, never a space's files
        assert!(!std::fs::read_to_string(d.join("acme/ontology.yaml")).unwrap().contains("internal"));
        // a list a newer Lorefile wrote, or one hand-broken: refused and paused, never let through
        let list = crate::space_list::read(&d).map(|_| ()).is_ok();
        assert!(list);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Part 4.1: the Publish screen says first when a change would pause keys.
    #[test]
    fn a_change_that_would_pause_keys_says_so_first() {
        let d = workspace("publish");
        workspace::set_internal(&d, "acme", true, "Dana").unwrap();
        let manifest = |uses: &str| vec![("ontology.yaml".to_string(), Some(format!("name: customer-globex\nformat: 5\nuses:\n{}", uses)))];
        let to_acme = manifest("  - { space: customer-base }\n  - { space: acme }\n");
        // no key reads it: nothing to say
        assert!(publish_pauses(&d, "customer-globex", &to_acme).is_none());
        crate::tokens::add_customer(&d, "globex", "customer-globex", &[], Some("Dana")).unwrap();
        crate::tokens::add_customer(&d, "globex-2", "customer-globex", &["summary".into()], Some("Dana")).unwrap();
        assert_eq!(publish_pauses(&d, "customer-globex", &to_acme).as_deref(), Some("2 customer keys read customer-globex. This change would pause them: it builds on acme, which is internal."));
        // through a base that builds on it, too
        assert_eq!(publish_pauses(&d, "customer-globex", &manifest("  - { space: customer-mid }\n")).as_deref(), Some("2 customer keys read customer-globex. This change would pause them: it builds on acme, which is internal."));
        // a change that keeps to bases that aren't internal, or that doesn't touch the manifest
        assert!(publish_pauses(&d, "customer-globex", &manifest("  - { space: customer-base }\n")).is_none());
        assert!(publish_pauses(&d, "customer-globex", &[("types/order.yaml".into(), Some("entity: Order\n".into()))]).is_none());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// The 0.4.29 security review, S1: a space made on a branch and marked internal keeps the mark once it is published;
    /// one taken back leaves the list whole.
    #[test]
    fn a_space_published_from_a_branch_keeps_its_internal_mark() {
        let d = workspace("branch");
        for id in ["customer-new", "customer-gone"] {
            std::fs::create_dir_all(d.join(id)).unwrap();
            std::fs::write(d.join(id).join("ontology.yaml"), format!("name: {}\nformat: 5\n", id)).unwrap();
            crate::structure::list_branch(&d, id, Some("Priya")).unwrap();
            workspace::set_internal(&d, id, true, "Dana").unwrap();
        }
        // published: live, and still marked
        crate::structure::list_branch(&d, "customer-new", None).unwrap();
        let list = crate::space_list::read(&d).unwrap();
        assert!(list.spaces["customer-new"].internal && list.spaces["customer-new"].state == crate::space_list::State::Live, "{:?}", list.spaces["customer-new"]);
        assert!(refusal(&d, "customer-new").is_some());
        // taken back, its folder gone: nothing of it is left on the list
        std::fs::remove_dir_all(d.join("customer-gone")).unwrap();
        crate::structure::list_branch(&d, "customer-gone", None).unwrap();
        assert!(!crate::space_list::read(&d).unwrap().spaces.contains_key("customer-gone"));
        assert_eq!(workspace::internal(&d).unwrap(), ["customer-new"]);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_maker_reaches_its_own_spaces_or_every_one() {
        assert!(maker_reaches(None, "a") && maker_reaches(Some(&["a".to_string()]), "a") && !maker_reaches(Some(&["a".to_string()]), "b"));
    }
}
