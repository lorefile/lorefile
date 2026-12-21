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

/// Who made a customer key, as a key-making key is told it for a key it did not make: never another key-making key's
/// name, or the owner's (the 0.4.30 security review, N4).
pub const SOMEONE_ELSE: &str = "someone else";

/// Who asks about a key: the workspace's owner (the command line, the library, the page) is told which internal space a
/// space builds on; a key-making key, and a key itself, never: to them it is "a space marked internal", and they read
/// nothing else of it (the 0.4.29 security review, S4).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Asker {
    Owner,
    Maker,
}

/// The internal space a key for `id` would read, in words (`which` is "is marked internal" or "is internal"): the owner
/// is told which space, a key-making key and a key are not.
fn internal_words(id: &str, internal: &str, through: Option<&str>, who: Asker, which: &str) -> String {
    if id == internal {
        return format!("{} {}", id, which);
    }
    match who {
        Asker::Owner => format!("{} builds on {}{}, which {}", id, internal, through.map(|t| format!(" (through {})", t)).unwrap_or_default(), which),
        Asker::Maker => format!("{} builds on a space marked internal", id),
    }
}

/// Why no customer key may be made for the space `id` (Part 4.1): it is marked internal, or builds on a space that is,
/// directly or through another base; or the workspace's list of spaces can't be read. `None`: one may. Only the owner
/// is told which space, and why the list can't be read.
pub fn refusal(root: &Path, id: &str, who: Asker) -> Option<String> {
    match workspace::reads_internal(root, id) {
        Err(e) if who == Asker::Owner => Some(format!("no customer key is made while the workspace's list of spaces can't be read: {}", e)),
        Err(_) => Some("no customer key is made while the workspace's list of spaces can't be read: the workspace's owner is shown why".to_string()),
        Ok(None) => None,
        Ok(Some((i, through))) => Some(format!("{}: a customer key can't read it", internal_words(id, &i, through.as_deref(), who, "is internal"))),
    }
}

/// Why a customer key of the space `id` answers nothing now (Part 4.1): its space came to build on an internal one, or
/// was marked internal itself, or the list of spaces can't be read (fail closed). `None`: it answers. What the key
/// itself is told never names the internal space (`Asker::Maker`).
pub fn paused(root: &Path, id: &str, who: Asker) -> Option<String> {
    match workspace::reads_internal(root, id) {
        Err(_) => Some("This key is paused: the workspace's list of spaces can't be read, so nothing is answered until it is fixed.".to_string()),
        Ok(None) => None,
        Ok(Some((i, through))) => Some(format!("This key is paused: {}, and a customer key never reads an internal space. It answers again once that changes.", internal_words(id, &i, through.as_deref(), who, "is marked internal"))),
    }
}

/// The spaces of a key-making key's reach, or every one (`None`): whether it may make, list, show or revoke a key of
/// the space `id`. A space outside it is one that isn't there, to it.
pub fn maker_reaches(reach: Option<&[String]>, id: &str) -> bool {
    reach.is_none_or(|r| r.iter().any(|s| s == id))
}

/// The kinds a preview counts, in its order.
const KINDS: [&str; 9] = ["entities", "links", "metrics", "sources", "guardrails", "actions", "functions", "words", "known questions"];

/// What a customer key reads from one place: its own space's files, or one base's.
#[derive(Default)]
struct Layer {
    counts: Vec<(&'static str, usize)>,
    total: usize,
    areas: Vec<String>,
    private: usize,
}

impl Layer {
    fn add(&mut self, kind: &'static str) {
        match self.counts.iter_mut().find(|(k, _)| *k == kind) {
            Some((_, n)) => *n += 1,
            None => self.counts.push((kind, 1)),
        }
        self.total += 1;
    }

    /// Its counts in the preview's order, every kind there.
    fn ordered(&self) -> Vec<(&'static str, usize)> {
        KINDS.iter().map(|k| (*k, self.counts.iter().find(|(c, _)| c == k).map(|(_, n)| *n).unwrap_or(0))).collect()
    }
}

/// One space as a customer key reads it: its definitions as a caller without private ones reads them, counted, and,
/// by the file each comes from, what of them comes from each base (`space customer-base`), so a base read through
/// another is counted once, under the base it is in, and a base `uses:` reads as private gives nothing.
struct Read {
    name: String,
    counts: Vec<(&'static str, usize)>,
    total: usize,
    /// Decisions it reads, how many point at where they were decided, and the kinds of place (slack, gmail).
    decisions: usize,
    decision_links: usize,
    decision_kinds: Vec<String>,
    sources: Vec<Json>,
    owners: Vec<String>,
    /// What is read from each base, by its label; this space's own files under "".
    layers: std::collections::HashMap<String, Layer>,
}

impl Read {
    fn layer(&self, base: &str) -> Option<&Layer> {
        self.layers.get(&format!("space {}", base))
    }
}

/// Open the space `id` of the workspace at `root` and count what a caller without private definitions reads of it: the
/// same public view every such caller's answers come from (`Loaded::public`), so the count is never a second copy of
/// the rules.
fn read_space(root: &Path, id: &str) -> Result<Read, String> {
    let reg = crate::spaces::Registry::discover(root, false, false).map_err(|e| format!("{:#}", e))?;
    let dir = reg.info(id).map(|s| s.dir.clone()).ok_or_else(|| format!("no space named '{}'", id))?;
    let l = crate::spaces::Loaded::open(&dir, false).map_err(|e| format!("{} could not be read: {:#}", id, e))?;
    let view = l.public().unwrap_or(&l);
    let ont = &view.ont;
    let st = ont.stats();
    let counts: Vec<(&'static str, usize)> = KINDS.iter().copied().zip([st.types, st.relationships, st.metrics, st.sources, st.constraints, st.actions, st.functions, st.glossary_terms, ont.questions.len()]).collect();
    let total = counts.iter().map(|(_, n)| n).sum();
    // what comes from where, by each definition's file
    let mut layers: std::collections::HashMap<String, Layer> = std::collections::HashMap::new();
    let mut put = |file: &str, kind: &'static str| layers.entry(ont.layer_of(file).unwrap_or_default()).or_default().add(kind);
    ont.types.values().for_each(|t| put(&t.file, "entities"));
    ont.relationships.iter().for_each(|r| put(&r.file, "links"));
    ont.metrics.values().for_each(|m| put(&m.file, "metrics"));
    ont.sources.values().for_each(|s| put(&s.file, "sources"));
    ont.constraints.values().for_each(|c| put(&c.file, "guardrails"));
    ont.actions.values().for_each(|a| put(&a.file, "actions"));
    ont.functions.values().for_each(|f| put(&f.file, "functions"));
    ont.glossary.iter().for_each(|g| put(g.file_or_default(), "words"));
    ont.questions.values().for_each(|q| put(&q.file, "known questions"));
    let named = ont.area_names();
    for t in ont.types.values() {
        let a = ont.area_word(&t.name);
        let layer = layers.entry(ont.layer_of(&t.file).unwrap_or_default()).or_default();
        if named.contains(&a) && !layer.areas.contains(&a) {
            layer.areas.push(a);
        }
    }
    // definitions of the kinds counted, not their parts: a private entity's fields go with it, and an area is no definition
    for (_, e) in l.private_set().iter().filter(|(i, _)| !matches!(i.kind, crate::private::Kind::Field | crate::private::Kind::Decision | crate::private::Kind::Area)) {
        layers.entry(l.ont.layer_of(&e.file).unwrap_or_default()).or_default().private += 1;
    }
    let decided: Vec<crate::decisions::Row> = crate::decisions::all(ont).into_iter().filter(|r| !r.private).collect();
    let linked: Vec<&crate::decisions::Row> = decided.iter().filter(|r| !r.sources.is_empty()).collect();
    let mut decision_kinds: Vec<String> = linked.iter().flat_map(|r| r.sources.iter().map(|s| s.kind.trim().to_string())).filter(|k| !k.is_empty()).collect();
    decision_kinds.sort();
    decision_kinds.dedup();
    let sources = ont
        .sources
        .values()
        .map(|s| {
            let at: Vec<String> = ["account", "project", "catalog", "database", "dataset", "schema", "warehouse"].iter().filter_map(|k| s.config.get(*k).or_else(|| s.extra.get(*k)).and_then(|v| v.as_str()).map(str::to_string)).filter(|v| !v.trim().is_empty()).collect();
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
    Ok(Read { name: workspace::space_name(&dir), counts, total, decisions: decided.len(), decision_links: linked.len(), decision_kinds, sources, owners: view.owners().to_vec(), layers })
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

/// The bases of `id` a reader who can't open them reads something of through it, with what (Part 4.2): each base the
/// space's own files bring, internal ones left out (nothing is read of them: a key is refused or paused).
fn bases_read<'a>(root: &Path, id: &str, me: &'a Read) -> Vec<(String, &'a Layer)> {
    let marked = workspace::internal(root).unwrap_or_default();
    workspace::bases_of(root, id).into_iter().filter(|b| !marked.contains(b)).filter_map(|b| me.layer(&b).filter(|l| l.total > 0 || l.private > 0).map(|l| (b, l))).collect()
}

/// The note for a space that builds on bases its reader can't open (Part 4.2): one for each base, with what is read
/// through it. Never a refusal, and never a `validate` warning: who holds a key never changes what a check says.
/// `reader` is how the note names who reads ("this key", "Priya").
pub fn base_notes(root: &Path, id: &str, reader: &str, opens: &dyn Fn(&str) -> bool) -> Vec<Json> {
    let Ok(me) = read_space(root, id) else { return Vec::new() };
    notes_of(root, id, reader, opens, &me)
}

fn notes_of(root: &Path, id: &str, reader: &str, opens: &dyn Fn(&str) -> bool, me: &Read) -> Vec<Json> {
    bases_read(root, id, me)
        .into_iter()
        .filter(|(b, _)| !opens(b))
        .map(|(b, r)| {
            let areas = if r.areas.is_empty() { String::new() } else { format!("areas {} · ", r.areas.join(", ")) };
            let hidden = if r.private > 0 { format!(" {} private one{} stay{} hidden.", r.private, if r.private == 1 { "" } else { "s" }, if r.private == 1 { "s" } else { "" }) } else { String::new() };
            let says = if r.total == 0 {
                format!("{} builds on {}, which {} can't open. Through {} {} reads none of {}'s definitions.{}", id, b, reader, id, reader, b, hidden)
            } else {
                format!(
                    "{} builds on {}, which {} can't open. Through {} {} reads {} of {}'s definitions: {}{}.{} If any of these must not reach a customer, mark them private, or mark {} internal.",
                    id, b, reader, id, reader, r.total, b, areas, counted(&r.ordered()), hidden, b
                )
            };
            json!({ "kind": "reads_base", "base": b, "through": id, "definitions": r.total, "areas": r.areas, "private": r.private, "says": says })
        })
        .collect()
}

/// What a customer key for `id` would read beside its customer's own definitions (0.4.31), said and never refused:
/// a space W195 says holds definitions named after a customer beside the rest, and a workspace's only space, which
/// holds the business's own side too. A key reads all of a space, so a space for each customer is what keeps them apart.
fn mixes(reg: &mut crate::spaces::Registry, id: &str) -> Vec<Json> {
    let mut out = Vec::new();
    if reg.user_spaces().len() == 1 {
        out.push(json!({ "kind": "only_space", "says": format!("{} is this workspace's only space: a customer key for it reads everything in it, the business's own side too. Keep the business's own side in a space marked internal, and each customer's definitions in a space of its own.", id) }));
    }
    if let Ok(l) = reg.get(id) {
        let mut named: Vec<String> = Vec::new();
        // both of W195's forms: "N entities start with `Globex`", and "`Acme` and `Globex` look like two customers"
        let ticked = |s: &str| -> Vec<String> { s.split('`').skip(1).step_by(2).map(str::to_string).collect() };
        for d in crate::validate::validate(&l.ont).diags.iter().filter(|d| d.code == "W195") {
            let words: Vec<String> = match d.message.split("start with `").nth(1).and_then(|r| r.split('`').next()) {
                Some(w) => vec![w.to_string()],
                None => d.message.rsplit_once(" look like ").map(|(head, _)| ticked(head.rsplit(": ").next().unwrap_or(""))).unwrap_or_default(),
            };
            for w in words {
                if !named.contains(&w) {
                    named.push(w);
                }
            }
        }
        if !named.is_empty() {
            let who = match named.as_slice() {
                [one] => one.clone(),
                [rest @ .., last] => format!("{} and {}", rest.join(", "), last),
                [] => String::new(),
            };
            out.push(json!({ "kind": "mixes_customers", "says": format!("{} holds definitions named after {} beside the rest of the space (W195): a customer key here reads all of them. A space for each customer, built on a shared base, keeps them apart.", id, who) }));
        }
    }
    out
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
/// sources, its decisions, what it reads from bases it can't open, what is left out (counted, never named), whose names
/// it reads, whether it is paused, and the base notes. Worked out on the same public view its answers come from. Asked
/// by a key-making key (`Asker::Maker`), a paused key is shown paused, and nothing of what it would read is counted.
pub fn preview(root: &Path, space: &str, tools: &[String], name: Option<&str>, made_by: Option<&str>, who: Asker) -> Result<Json, String> {
    let set = crate::tokens::customer_tools(tools)?;
    let mut reg = crate::spaces::Registry::discover(root, false, false).map_err(|e| format!("{:#}", e))?;
    let id = reg.resolve(Some(space))?;
    let tool_names = set.names();
    let paused = paused(root, &id, who);
    // a key-making key asking of a paused key reads that it is paused, and nothing it would read: its counts, sources and
    // names would be the internal space's too (the 0.4.29 security review, S4)
    if paused.is_some() && who == Asker::Maker {
        let mut j = json!({ "name": name, "made_by": made_by, "space": id, "reads": { "level": "read", "tools": tool_names, "private": false, "names_lorefile": false }, "paused": paused });
        let head = name.map(|n| format!("{} would see", n)).unwrap_or_else(|| "A customer key would see".into());
        j["lines"] = json!([head, format!("  Paused       {}", paused.as_deref().unwrap_or(""))]);
        return Ok(j);
    }
    let me = read_space(root, &id)?;
    let shown = bases_read(root, &id, &me);
    let bases: Vec<Json> = shown
        .iter()
        .map(|(b, r)| json!({ "space": b, "name": workspace::space_name(&root.join(b)), "opens": false, "definitions": r.total, "counts": r.ordered().iter().map(|(k, n)| ((*k).to_string(), json!(n))).collect::<serde_json::Map<_, _>>(), "areas": r.areas, "private": r.private, "words": counted(&r.ordered()) }))
        .collect();
    // what is left out: private ones here (this space's files and the packs it uses) and in the bases shown, each once;
    // nothing of an internal base
    let in_bases: usize = shown.iter().map(|(_, r)| r.private).sum();
    let marked = workspace::internal(root).unwrap_or_default();
    let elsewhere: Vec<String> = marked.iter().chain(shown.iter().map(|(b, _)| b)).map(|b| format!("space {}", b)).collect();
    let here: usize = me.layers.iter().filter(|(label, _)| !elsewhere.contains(label)).map(|(_, l)| l.private).sum();
    let mut warnings = notes_of(root, &id, "this key", &|_| false, &me);
    warnings.extend(mixes(&mut reg, &id));
    let mut j = json!({
        "name": name,
        "made_by": made_by,
        "space": id,
        "space_name": me.name,
        "reads": { "level": "read", "tools": tool_names, "private": false, "names_lorefile": false },
        "opens": me.counts.iter().map(|(k, n)| ((*k).to_string(), json!(n))).collect::<serde_json::Map<_, _>>(),
        "definitions": me.total,
        "decisions": { "count": me.decisions, "with_link": me.decision_links, "kinds": me.decision_kinds },
        "sources": me.sources,
        "from_bases": bases,
        "left_out": { "private": here + in_bases, "private_in_bases": in_bases, "private_here": here },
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
    if me.decisions > 0 {
        let kinds = if me.decision_kinds.is_empty() { String::new() } else { format!(" ({})", me.decision_kinds.join(", ")) };
        out.push(format!("               {} decision{}, {} of them with a link to where {} decided{}", me.decisions, if me.decisions == 1 { "" } else { "s" }, me.decision_links, if me.decision_links == 1 { "it was" } else { "they were" }, kinds));
    }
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

/// The space's own words that name Lorefile, from its files and its bases' (`rules::saved_names`, kept): an answer to a
/// customer key leaves them as they are, so an entity called `LorefileSync`, a table `lorefile.orders` or a sentence
/// of the space's own still reads as written (the 0.4.29 security review, S5). Longest first.
pub fn own_words(dir: &Path) -> Vec<String> {
    let mut out: Vec<String> = crate::rules::saved_names(dir).named_lorefile.clone();
    for b in crate::compose::base_dirs(dir) {
        out.extend(crate::rules::saved_names(&b).named_lorefile.iter().cloned());
    }
    out.sort_by(|a, b| b.len().cmp(&a.len()).then(a.cmp(b)));
    out.dedup();
    out
}

/// Every string of an answer to a customer key, without Lorefile's name (Part 3.4): each of Lorefile's own sentences in
/// a plain form, a link to its page or its site left out, and its name, wherever else it is, said as "this server". A
/// space's own words (`own`, from `own_words`) are left as they are, wherever they are in a string. A string that holds
/// JSON (a tool's answer) is read as JSON, so nothing taken out ever breaks its quoting.
pub fn nameless(j: &mut Json, own: &[String]) {
    match j {
        Json::String(s) => {
            // a value that is one of the space's own texts, whole, is the space's: left as written
            if s.to_ascii_lowercase().contains("lorefile") && !own.iter().any(|w| w == s) {
                *s = plain_text(s, own);
            }
        }
        Json::Array(a) => a.iter_mut().for_each(|x| nameless(x, own)),
        Json::Object(o) => {
            if o.keys().any(|k| k.to_ascii_lowercase().contains("lorefile")) {
                let old = std::mem::take(o);
                for (k, v) in old {
                    o.insert(if k.to_ascii_lowercase().contains("lorefile") { plain_text(&k, own) } else { k }, v);
                }
            }
            o.values_mut().for_each(|x| nameless(x, own));
        }
        _ => {}
    }
}

/// One string without Lorefile's name: as JSON when it holds JSON, the space's own words kept.
fn plain_text(s: &str, own: &[String]) -> String {
    let t = s.trim_start();
    if t.starts_with('{') || t.starts_with('[') {
        if let Ok(mut inner) = serde_json::from_str::<Json>(s) {
            nameless(&mut inner, own);
            return serde_json::to_string_pretty(&inner).unwrap_or_default();
        }
    }
    // each of the space's own words held aside, as a mark no rule below reads, then put back. Never the bare name
    // (a glossary term `Lorefile`, a dataset `lorefile`): held inside a longer text, it would keep Lorefile's own
    // sentences around it as they are (the 0.4.29 security re-check). Such a value, whole, stays as it is (`nameless`)
    let mut held: Vec<&str> = Vec::new();
    let mut out = s.to_string();
    let bare = |w: &str| w.trim_matches(|c: char| !c.is_alphanumeric()).eq_ignore_ascii_case("lorefile");
    for w in own.iter().filter(|w| !w.is_empty() && !bare(w) && s.contains(w.as_str())) {
        out = out.replace(w.as_str(), &format!("\u{E000}{}\u{E001}", held.len()));
        held.push(w);
    }
    let mut out = plain(&out);
    for (i, w) in held.iter().enumerate().rev() {
        out = out.replace(&format!("\u{E000}{}\u{E001}", i), w);
    }
    out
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
    let link = LINK.get_or_init(|| regex::Regex::new(r#"(?i)[ \t]*\(?\bhttps?://[^\s"'<>)\\]*lorefile[^\s"'<>)\\]*\)?"#).unwrap());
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
    if internal.is_empty() || paused(root, space, Asker::Owner).is_some() {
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

/// The spaces a key-making key makes customer keys for, in words: its own list, every space that isn't internal (no
/// list), or no space (a list its spaces were all taken from, `tokens::drop_space`).
pub fn maker_reach_words(spaces: Option<&[String]>) -> String {
    match spaces {
        Some([]) => "no space: its spaces were taken off its list".to_string(),
        Some(l) => l.join(", "),
        None => "every space that isn't internal".to_string(),
    }
}

/// A line of the team's log, and an event, for a key-making key made or revoked (Part 3.2): who, which key, and the
/// spaces it makes keys for. The line is in each of those spaces' logs; one for every space is the workspace's.
pub fn told_maker(root: &Path, by: &str, key: &str, spaces: Option<&[String]>, made: bool) {
    let reach = maker_reach_words(spaces);
    let said = if made { format!("made the key-making key {}, for {}", key, reach) } else { format!("revoked the key-making key {}, for {}", key, reach) };
    let ids = spaces.map(<[String]>::to_vec).unwrap_or_default();
    crate::team::log_line(root, by, "", &ids, &said);
    crate::events::emit(root, if made { crate::events::key_maker_made(key, spaces, by) } else { crate::events::key_maker_revoked(key, spaces, by) }); // event: the team's log has the line
}

/// The line and the event for whatever a revoke took out (`tokens::revoke_said`): a customer key or a key-making key.
/// Any other token, nothing.
pub fn told_gone(root: &Path, by: &str, key: &str, gone: &crate::tokens::Gone) {
    match gone {
        crate::tokens::Gone::Customer(space) => told(root, by, key, space, false),
        crate::tokens::Gone::Maker(spaces) => told_maker(root, by, key, spaces.as_deref(), false),
        crate::tokens::Gone::Token => {}
    }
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
        nameless(&mut j, &[]);
        assert!(!j.to_string().to_ascii_lowercase().contains("lorefile"), "{}", j);
        assert_eq!(j["n"], 3);
    }

    /// The 0.4.29 reviews (security S5, ontology 7): a tool's answer is JSON inside a string, and taking a link out never
    /// breaks its quoting; the space's own words that name Lorefile (an entity, a table, a recipe, a sentence of its own)
    /// are left as written, while Lorefile's own sentences around them still lose the name.
    #[test]
    fn the_space_s_own_words_stay_and_its_json_stays_whole() {
        let answer = json!({ "description": "Read \"https://www.lorefile.dev/guide\" first", "next": "Lorefile does not fetch the rows; use your own tools." });
        let mut j = json!({ "content": [{ "type": "text", "text": serde_json::to_string_pretty(&answer).unwrap() }] });
        nameless(&mut j, &[]);
        let text = j["content"][0]["text"].as_str().unwrap();
        let back: Json = serde_json::from_str(text).unwrap_or_else(|e| panic!("{}: {}", e, text));
        assert_eq!(back["description"], "Read \"\" first");
        assert!(!text.to_ascii_lowercase().contains("lorefile"), "{}", text);
        let own = vec!["select total from lorefile.orders".to_string(), "We moved off Lorefile in May.".to_string(), "LorefileSync".to_string()];
        let answer = json!({ "name": "LorefileSync", "sql": "select total from lorefile.orders", "description": "We moved off Lorefile in May.", "note": "LorefileSync: Lorefile keeps this recipe. It never runs it." });
        let mut j = json!({ "content": [{ "type": "text", "text": serde_json::to_string_pretty(&answer).unwrap() }] });
        nameless(&mut j, &own);
        let back: Json = serde_json::from_str(j["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!((back["name"].as_str(), back["sql"].as_str(), back["description"].as_str()), (Some("LorefileSync"), Some("select total from lorefile.orders"), Some("We moved off Lorefile in May.")));
        assert_eq!(back["note"], "LorefileSync: This recipe is kept with the definitions; it is never run here.");
        // the bare name among the space's own words (a glossary term `Lorefile`): the term stays as written, and
        // Lorefile's own sentences still lose the name (the 0.4.29 security re-check)
        let own = vec!["Lorefile".to_string(), "lorefile".to_string()];
        let answer = json!({ "term": "Lorefile", "schema": "lorefile", "note": "Lorefile keeps this recipe. It never runs it.", "how": "Lorefile does not fetch the rows; use your own tools." });
        let mut j = json!({ "content": [{ "type": "text", "text": serde_json::to_string_pretty(&answer).unwrap() }] });
        nameless(&mut j, &own);
        let back: Json = serde_json::from_str(j["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!((back["term"].as_str(), back["schema"].as_str()), (Some("Lorefile"), Some("lorefile")));
        for k in ["note", "how"] {
            assert!(!back[k].as_str().unwrap().to_ascii_lowercase().contains("lorefile"), "{}: {}", k, back[k]);
        }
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
        assert!(refusal(&d, "customer-initech", Asker::Owner).is_none() && paused(&d, "customer-globex", Asker::Maker).is_none());
        workspace::set_internal(&d, "acme", true, "Dana").unwrap();
        assert_eq!(workspace::set_internal(&d, "acme", true, "Dana"), Err("acme is internal already".into()));
        assert_eq!(refusal(&d, "acme", Asker::Owner).as_deref(), Some("acme is internal: a customer key can't read it"));
        assert_eq!(refusal(&d, "customer-mid", Asker::Owner).as_deref(), Some("customer-mid builds on acme, which is internal: a customer key can't read it"));
        assert_eq!(refusal(&d, "customer-initech", Asker::Owner).as_deref(), Some("customer-initech builds on acme (through customer-mid), which is internal: a customer key can't read it"));
        assert!(refusal(&d, "customer-globex", Asker::Owner).is_none() && refusal(&d, "customer-base", Asker::Owner).is_none());
        assert!(paused(&d, "customer-initech", Asker::Owner).is_some_and(|p| p.starts_with("This key is paused: customer-initech builds on acme (through customer-mid)")));
        // a key-making key, and the key itself, are never told which space (the 0.4.29 security review, S4)
        assert_eq!(refusal(&d, "customer-initech", Asker::Maker).as_deref(), Some("customer-initech builds on a space marked internal: a customer key can't read it"));
        assert_eq!(refusal(&d, "acme", Asker::Maker).as_deref(), Some("acme is internal: a customer key can't read it"));
        let to_key = paused(&d, "customer-initech", Asker::Maker).unwrap();
        assert!(to_key.starts_with("This key is paused: customer-initech builds on a space marked internal") && !to_key.contains("acme") && !to_key.contains("customer-mid"), "{}", to_key);
        // the mark is the workspace's list, never a space's files
        assert!(!std::fs::read_to_string(d.join("acme/ontology.yaml")).unwrap().contains("internal"));
        // a list a newer Lorefile wrote, or one hand-broken: refused and paused, never let through; only the owner is told
        // why (the file's place on the server is never said to a key-making key)
        std::fs::write(d.join(".lorefile/spaces.json"), "{ not a list").unwrap();
        for id in ["customer-globex", "customer-base"] {
            assert!(refusal(&d, id, Asker::Owner).is_some_and(|r| r.starts_with("no customer key is made while the workspace's list of spaces can't be read: ")), "{:?}", refusal(&d, id, Asker::Owner));
            assert_eq!(refusal(&d, id, Asker::Maker).as_deref(), Some("no customer key is made while the workspace's list of spaces can't be read: the workspace's owner is shown why"));
            assert!(paused(&d, id, Asker::Maker).is_some_and(|p| p.starts_with("This key is paused: the workspace's list of spaces can't be read")));
        }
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
        assert!(refusal(&d, "customer-new", Asker::Owner).is_some());
        // taken back, its folder gone: nothing of it is left on the list
        std::fs::remove_dir_all(d.join("customer-gone")).unwrap();
        crate::structure::list_branch(&d, "customer-gone", None).unwrap();
        assert!(!crate::space_list::read(&d).unwrap().spaces.contains_key("customer-gone"));
        assert_eq!(workspace::internal(&d).unwrap(), ["customer-new"]);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// The 0.4.29 ontology review, 5 and 6: the preview counts what a key reads from each base by the file each definition
    /// comes from, so a base read as private gives nothing, a base read through another is counted once, under the base
    /// it is in, and the decisions it reads are counted with their links.
    #[test]
    fn the_preview_counts_each_base_once_and_a_private_base_as_nothing() {
        let d = std::env::temp_dir().join(format!("lorefile-keys-layers-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let put = |rel: &str, text: &str| {
            let p = d.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        };
        let entity = |name: &str, extra: &str| format!("entity: {}\ndescription: One {}.\n{}properties:\n  {}_id: {{ type: string, key: true, description: Its id. }}\n", name, name, extra, name.to_lowercase());
        put("base/ontology.yaml", "name: base\nformat: 5\nareas:\n  - name: Sales\n    description: Campaigns.\n    entities: [Campaign]\n");
        put("base/types/campaign.yaml", &entity("Campaign", "area: Sales\n"));
        put("base/types/budget.yaml", &entity("Budget", ""));
        put("base/private/types/hoard.yaml", &entity("Hoard", ""));
        put("mid/ontology.yaml", "name: mid\nformat: 5\nuses:\n  - { space: base }\n");
        put("mid/types/brief.yaml", &entity("Brief", ""));
        put("cust-kept/ontology.yaml", "name: cust-kept\nformat: 5\nuses:\n  - { space: base, private: true }\n");
        put("cust-kept/types/order.yaml", &entity("Order", "decided: [{ by: Lee, at: 2026-12-01, statement: An order is one checkout., source: { kind: slack, ref: C042 } }, { by: Lee, at: 2026-12-02, statement: Its total is in pounds. }]\n"));
        put("cust-nested/ontology.yaml", "name: cust-nested\nformat: 5\nuses:\n  - { space: mid }\n");
        put("cust-nested/types/order.yaml", &entity("Order", ""));
        // `uses: private: true`: the key reads none of base, and is told so
        let kept = preview(&d, "cust-kept", &[], Some("kept"), None, Asker::Owner).unwrap();
        assert_eq!(kept["opens"]["entities"], 1, "{}", kept);
        let base = &kept["from_bases"][0];
        assert_eq!((base["space"].as_str(), base["definitions"].as_u64(), base["private"].as_u64()), (Some("base"), Some(0), Some(3)), "{}", kept);
        assert_eq!((kept["left_out"]["private_in_bases"].as_u64(), kept["left_out"]["private_here"].as_u64()), (Some(3), Some(0)), "{}", kept);
        assert_eq!(kept["warnings"][0]["says"], "cust-kept builds on base, which this key can't open. Through cust-kept this key reads none of base's definitions. 3 private ones stay hidden.", "{}", kept);
        // the decisions it reads, and how many say where they were decided
        assert_eq!(kept["decisions"], json!({ "count": 2, "with_link": 1, "kinds": ["slack"] }), "{}", kept);
        assert!(kept["lines"].as_array().unwrap().iter().any(|l| l.as_str().unwrap().trim() == "2 decisions, 1 of them with a link to where it was decided (slack)"), "{}", kept["lines"]);
        // a base on a base: each base's own, once; the base's private one once
        let nested = preview(&d, "cust-nested", &[], Some("nested"), None, Asker::Owner).unwrap();
        assert_eq!(nested["opens"]["entities"], 4, "{}", nested);
        let from: Vec<(String, u64, u64)> = nested["from_bases"].as_array().unwrap().iter().map(|b| (b["space"].as_str().unwrap().to_string(), b["definitions"].as_u64().unwrap(), b["private"].as_u64().unwrap())).collect();
        assert_eq!(from, [("mid".to_string(), 1, 0), ("base".to_string(), 2, 1)], "{}", nested);
        assert_eq!(nested["left_out"]["private"], 1, "{}", nested);
        assert_eq!(nested["from_bases"][1]["areas"], json!(["Sales"]), "{}", nested);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// The 0.4.29 security review, B1: a base is found only by its exact folder name, never by a spelling the disk folds
    /// to it, a slash, a path or a hidden folder.
    #[test]
    fn a_base_is_found_by_its_exact_folder_name_only() {
        let d = workspace("beside");
        let globex = d.join("customer-globex");
        assert_eq!(crate::compose::beside(&globex, "acme"), Some(d.join("acme")));
        assert_eq!(crate::compose::beside(&globex, " acme "), Some(d.join("acme")));
        for spelt in ["ACME", "Acme", "acme/", "./acme", "acme/.", ".acme", "", "/acme", "acm\u{e9}", "\u{212a}pi"] {
            assert_eq!(crate::compose::beside(&globex, spelt), None, "{:?}", spelt);
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_maker_reaches_its_own_spaces_or_every_one() {
        assert!(maker_reaches(None, "a") && maker_reaches(Some(&["a".to_string()]), "a") && !maker_reaches(Some(&["a".to_string()]), "b"));
    }
}
