//! Chat cards (specs/2026-12-15-chat-cards.md, experimental): the page Claude and ChatGPT draw a tool's
//! answer with, through MCP Apps (SEP-1865, `io.modelcontextprotocol/ui`). Over HTTP the eight card tools
//! say `_meta.ui.resourceUri`, the host reads `ui://lorefile/card-<version>.html` once, and each answer
//! carries `structuredContent`, which the card draws.
//!
//! `of` reads only the final text, the one the model gets: every private guard has run on it already.
//! It keeps a subset of it, the same keys with the same values, cut to the card's limits, plus `card`,
//! `v` and `counts` (each the length of the text's list of that name). It never reads the ontology.

use serde_json::{json, Map, Value as Json};

/// The tools that carry a card (decision 1); `can_answer` (known questions) and `learn_schema` (a draft from a
/// warehouse, once saved) joined in 0.4.22.
pub const TOOLS: [&str; 8] = ["propose_patch", "propose_change", "propose_bundle", "describe", "summary", "needs_you", "can_answer", "learn_schema"];

/// The card's type, as MCP Apps names it.
pub const MIME: &str = "text/html;profile=mcp-app";

/// The card, one file for every card (decision 10).
pub const HTML: &str = include_str!("ui/card.html");

/// The most a card's data may be: past that, rows are cut, never words.
pub const MAX: usize = 8 * 1024;

/// Where the card is read: a new address for each version, so no host keeps an old one by mistake.
pub fn uri() -> String {
    format!("ui://lorefile/card-{}.html", env!("CARGO_PKG_VERSION"))
}

/// Any `ui://lorefile/card-*.html` gets today's file: a host may cache an older address.
pub fn is_uri(uri: &str) -> bool {
    uri.strip_prefix("ui://lorefile/card-").and_then(|r| r.strip_suffix(".html")).is_some_and(|v| !v.is_empty() && v.len() <= 40 && v.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-'))
}

/// The resource the host reads: the card, with no CSP (the host's strictest default: no connection, no
/// outside file), no domain and no permissions.
pub fn resource(uri: &str) -> Json {
    json!({ "contents": [{ "uri": uri, "mimeType": MIME, "text": HTML, "_meta": { "ui": { "prefersBorder": true } } }] })
}

/// Copy `keys` that the text has from `from` into `to`.
fn keep(to: &mut Map<String, Json>, from: &Json, keys: &[&str]) {
    for k in keys {
        if let Some(v) = from.get(*k).filter(|v| !v.is_null()) {
            to.insert(k.to_string(), v.clone());
        }
    }
}

/// An object with only these keys.
fn only(v: &Json, keys: &[&str]) -> Json {
    let mut m = Map::new();
    keep(&mut m, v, keys);
    Json::Object(m)
}

/// The first `n` items of a list, each with only these keys (`None`: whole items).
fn first(v: &Json, n: usize, keys: Option<&[&str]>) -> Option<Json> {
    let a = v.as_array()?;
    Some(Json::Array(a.iter().take(n).map(|x| match keys {
        Some(k) if x.is_object() => only(x, k),
        _ => x.clone(),
    }).collect()))
}

/// A row with its key and at most `n` other fields, in the order the text has them.
fn row_cut(r: &Json, n: usize) -> Json {
    let mut out = Map::new();
    if let Some(m) = r.as_object() {
        for (k, v) in m.iter().take(n) {
            out.insert(k.clone(), v.clone());
        }
    }
    Json::Object(out)
}

/// The card for one tool's final answer, or `None`: an error, a tool with no card, a text it can't read.
/// `page`: the server's own address for this space's page (`…/s/acme/`), when it has one: the only links a
/// card read from Markdown may carry.
pub fn of(tool: &str, args: &Json, answer: &Json, page: Option<&str>) -> Option<Json> {
    if answer["isError"].as_bool() == Some(true) {
        return None;
    }
    let text = answer["content"][0]["text"].as_str()?;
    // an answer read from a named release (0.4.23) draws no card: a card looks like main now, and its buttons open
    // main's page
    if text.starts_with("Read from ") || serde_json::from_str::<Json>(text).ok().is_some_and(|j| j.get("read_from").is_some()) {
        return None;
    }
    let card = match tool {
        "propose_patch" | "propose_change" | "propose_bundle" => save(&serde_json::from_str::<Json>(text).ok()?),
        // a draft from a warehouse (0.4.22): the save card once it is saved; its first, dry answer has none
        "learn_schema" => Some(serde_json::from_str::<Json>(text).ok()?).filter(|j| j["saved"] == true).map(|j| save(&j))?,
        "describe" => entity(&serde_json::from_str::<Json>(text).ok()?),
        "needs_you" => needs(&serde_json::from_str::<Json>(text).ok()?),
        "can_answer" => answer_card(&serde_json::from_str::<Json>(text).ok()?),
        "summary" => {
            let plain = ["task", "area", "max_words"].iter().all(|k| args.get(*k).is_none_or(|v| v.is_null()));
            if plain { health(text, page)? } else { strip(text, args, page)? }
        }
        _ => return None,
    };
    Some(fit(card))
}

/// Take one line off the longest list inside a change list (its tables, a group's items, its sources), or `false` when
/// every list there holds one line at most.
fn shorten(list: &mut Json) -> bool {
    let len = |v: &Json| v.as_array().map_or(0, Vec::len);
    let mut best: (usize, Option<(&str, usize)>) = (1, None);
    for (key, inner) in [("sources", "tables"), ("groups", "items")] {
        for (i, x) in list[key].as_array().into_iter().flatten().enumerate() {
            if len(&x[inner]) > best.0 {
                best = (len(&x[inner]), Some((key, i)));
            }
        }
    }
    let at = match best.1 {
        Some(("sources", i)) => list["sources"][i]["tables"].as_array_mut(),
        Some((_, i)) => list["groups"][i]["items"].as_array_mut(),
        None if len(&list["sources"]) > 1 => list["sources"].as_array_mut(),
        None => None,
    };
    at.is_some_and(|a| a.pop().is_some())
}

/// Past `MAX`, the longest lists lose rows from their end until it fits; words are never cut.
fn fit(mut card: Json) -> Json {
    for _ in 0..64 {
        if card.to_string().len() <= MAX {
            break;
        }
        let Some(o) = card.as_object_mut() else { break };
        // the longest list inside the change list goes first: its totals still say how many there are (0.4.38)
        if o.get_mut("changelist").is_some_and(shorten) {
            continue;
        }
        let longest = o.iter().filter_map(|(k, v)| v.as_array().filter(|a| !a.is_empty()).map(|a| (k.clone(), a.len()))).max_by_key(|(_, n)| *n).map(|(k, _)| k);
        match longest {
            Some(k) => {
                if let Some(a) = o.get_mut(&k).and_then(|v| v.as_array_mut()) {
                    a.pop();
                }
            }
            None => break,
        }
    }
    card
}

fn save(j: &Json) -> Json {
    let mut c = Map::new();
    c.insert("card".into(), json!("save"));
    c.insert("v".into(), json!(1));
    keep(&mut c, j, &["ok", "written", "summary", "errors", "warnings", "fixes", "warnings_after", "new_rows_more", "open_questions_more", "queued", "replaced", "corrects", "held", "saved_to", "branch", "unpublished", "review_required", "review_at", "open_at"]);
    if let Some(d) = first(&j["diagnostics"], 3, Some(&["code", "level", "message"])) {
        c.insert("diagnostics".into(), d);
    }
    if let Some(rows) = j["new_rows"].as_array() {
        c.insert("new_rows".into(), Json::Array(rows.iter().take(5).map(|r| json!({ "entity": r["entity"], "key": r["key"], "row": row_cut(&r["row"], 3) })).collect()));
    }
    if let Some(q) = first(&j["open_questions"], 3, Some(&["question", "on", "by"])) {
        c.insert("open_questions".into(), q);
    }
    // what it changes, as the list the answer has (0.4.38), and what to do next: each in its words, never the call
    if let Some(l) = j.get("changelist").filter(|l| l.is_object()) {
        c.insert("changelist".into(), l.clone());
    }
    if let Some(n) = first(&j["next_steps"], 3, Some(&["id", "title", "why", "ask"])) {
        c.insert("next_steps".into(), n);
    }
    Json::Object(c)
}

fn entity(j: &Json) -> Json {
    let mut c = Map::new();
    c.insert("card".into(), json!("entity"));
    c.insert("v".into(), json!(1));
    keep(&mut c, j, &["kind", "name", "description", "domain", "key", "owner", "rows", "more_open_warnings", "waiting", "unpublished", "open_at", "flag_at", "severity", "requires_approval_from", "basis", "grain", "applies_to"]);
    if let Some(s) = j.get("source").filter(|s| s.is_object()) {
        c.insert("source".into(), only(s, &["connection", "kind", "table"]));
    }
    let mut counts = Map::new();
    for (k, n, keys) in [("properties", 8, &["name", "type", "key", "values"][..]), ("relationships", 4, &["name", "to", "cardinality"][..]), ("incoming", 2, &["name", "from"][..]), ("constraints", 3, &["id", "name", "severity"][..]), ("open_warnings", 2, &["code", "message"][..])] {
        if let Some(a) = j[k].as_array() {
            let mut cut: Vec<Json> = a.iter().take(n).map(|x| if x.is_object() { only(x, keys) } else { x.clone() }).collect();
            if k == "properties" {
                for p in cut.iter_mut() {
                    if let Some(v) = p.get_mut("values").and_then(|v| v.as_array_mut()) {
                        v.truncate(3);
                    }
                }
            }
            if k != "open_warnings" {
                counts.insert(k.to_string(), json!(a.len()));
            }
            c.insert(k.to_string(), Json::Array(cut));
        }
    }
    if !counts.is_empty() {
        c.insert("counts".into(), Json::Object(counts));
    }
    // `waiting` is a list of suggestions in the text: the card says how many
    if let Some(a) = j["waiting"].as_array() {
        c.insert("waiting".into(), json!(a.len()));
        c.entry("counts").or_insert_with(|| json!({}))["waiting"] = json!(a.len());
    }
    Json::Object(c)
}

fn needs(j: &Json) -> Json {
    let mut c = Map::new();
    c.insert("card".into(), json!("needs_you"));
    c.insert("v".into(), json!(1));
    keep(&mut c, j, &["total", "needs_at"]);
    if let Some(g) = j["groups"].as_array() {
        c.insert("groups".into(), Json::Array(g.iter().map(|g| {
            let mut x = json!({ "kind": g["kind"], "words": g["words"], "total": g["total"], "rows": g["rows"].as_array().map(|r| r.iter().take(3).cloned().collect::<Vec<_>>()).unwrap_or_default() });
            if let Some(n) = g.get("saves").filter(|n| n.is_u64()) {
                x["saves"] = n.clone();
            }
            // rules saved as questions count once, and say how many they are (W184, 0.4.21)
            if let Some(n) = g.get("items").filter(|n| n.is_u64()) {
                x["items"] = n.clone();
            }
            x
        }).collect()));
    }
    Json::Object(c)
}

/// The `can_answer` card (known questions, Part 4): the verdict, the sentence, the known question it found
/// (never its query: `run` is long, and the card is for words people read), what it uses and may change,
/// or what is missing.
fn answer_card(j: &Json) -> Json {
    let mut c = Map::new();
    c.insert("card".into(), json!("answer"));
    c.insert("v".into(), json!(1));
    keep(&mut c, j, &["question", "verdict", "say", "matched_by", "open_at"]);
    if let Some(k) = first(&j["known"], 1, Some(&["name", "asks", "match", "uses", "params", "owner", "review_by", "state"])) {
        c.insert("known".into(), k);
    }
    if let Some(m) = first(&j["missing"], 5, Some(&["what", "words", "on", "name", "question", "asked_of"])) {
        c.insert("missing".into(), m);
    }
    if let Some(v) = first(&j["covers"], 5, Some(&["words", "by", "grade"])) {
        c.insert("covers".into(), v);
    }
    let mut counts = Map::new();
    for k in ["missing", "covers"] {
        if let Some(a) = j[k].as_array() {
            counts.insert(k.into(), json!(a.len()));
        }
    }
    if !counts.is_empty() {
        c.insert("counts".into(), Json::Object(counts));
    }
    Json::Object(c)
}

/// A number written before one of these words in `line`: "24 entities" → 24.
fn count_before(line: &str, words: &[&str]) -> Option<u64> {
    let toks: Vec<&str> = line.split(|c: char| c.is_whitespace() || c == ',' || c == '.' || c == '(' || c == ')' || c == ';').filter(|t| !t.is_empty()).collect();
    toks.windows(2).find(|w| words.contains(&w[1])).and_then(|w| w[0].parse().ok())
}

/// The health card, from `summary`'s "At a glance" line (and its branch line): every number on it is in the text.
fn health(text: &str, page: Option<&str>) -> Option<Json> {
    let at = text.lines().position(|l| l.starts_with("At a glance: "))?;
    let line = text.lines().nth(at)?;
    let (counts_part, rest) = line.trim_start_matches("At a glance: ").split_once(". Build: ")?;
    let (build_part, needs_part) = rest.split_once(". Needs you: ")?;
    let mut c = Map::new();
    c.insert("card".into(), json!("health"));
    c.insert("v".into(), json!(1));
    for (k, words) in [("entities", &["entity", "entities"][..]), ("links", &["link", "links"]), ("guardrails", &["guardrail", "guardrails"]), ("actions", &["action", "actions"]), ("sources", &["source", "sources"])] {
        if let Some(n) = count_before(counts_part, words) {
            c.insert(k.into(), json!(n));
        }
    }
    // "3 entities without data (Sources), 5 entities need plain words (Entities); Links, Logic … and Actions done"
    // eight steps since 0.4.21: People is the last, as on the page
    const STEPS: [&str; 8] = ["Sources", "Entities", "Links", "Logic", "Words", "Guardrails", "Actions", "People"];
    let (todo_part, done_part) = match build_part.split_once("; ") {
        Some((a, b)) => (a, b),
        None if build_part.ends_with(" done") || build_part == "every step done" => ("", build_part),
        None => (build_part, ""),
    };
    let mut build = Vec::new();
    for (i, step) in STEPS.iter().enumerate() {
        let tag = format!("({})", step);
        let todo = todo_part.split(", ").find(|p| p.ends_with(&tag)).map(|p| p.trim_end_matches(&tag).trim().to_string());
        match todo {
            // the step's first number (0.4.34: "no sources yet · 3 entities without data" counts 3), else one thing to do
            Some(words) => build.push(json!({ "step": step, "n": i + 1, "todo": words.split_whitespace().find_map(|n| n.parse::<u64>().ok()).unwrap_or(1), "words": words })),
            None if done_part.contains(step) || build_part == "every step done" => build.push(json!({ "step": step, "n": i + 1, "todo": 0, "words": "done" })),
            None => {}
        }
    }
    c.insert("build".into(), Json::Array(build));
    let needs_part = needs_part.trim_end_matches('.');
    let (total, words) = match needs_part.split_once(" (") {
        Some((t, w)) => (t.trim().parse::<u64>().unwrap_or(0), w.trim_end_matches(')').to_string()),
        None => (needs_part.trim().parse::<u64>().unwrap_or(0), String::new()),
    };
    c.insert("needs_you".into(), json!(total));
    if !words.is_empty() {
        c.insert("needs_words".into(), json!(words));
    }
    // the page's addresses: only from the line Lorefile writes right after "At a glance", and only on this server's
    // own page (a space's description could hold such a line too)
    let ours = |a: &str| page.is_some_and(|p| a.starts_with(p) && !a.contains(char::is_whitespace));
    if let Some(rest) = text.lines().nth(at + 1).and_then(|l| l.strip_prefix("Open it in Lorefile: ")) {
        let mut parts = rest.split(" · ");
        if let Some(a) = parts.next().map(str::trim).filter(|a| ours(a)) {
            c.insert("open_at".into(), json!(a));
        }
        for p in parts {
            if let Some(n) = p.strip_prefix("Needs you: ").map(str::trim).filter(|a| ours(a)) {
                c.insert("needs_at".into(), json!(n));
            }
            if let Some(n) = p.strip_prefix("Publish: ").map(str::trim).filter(|a| ours(a)) {
                c.insert("publish_at".into(), json!(n));
            }
        }
    }
    // "Your branch: 3 saves not published (…)", the first line when there is one
    if let Some(n) = text.lines().next().and_then(|l| l.strip_prefix("Your branch: ")).and_then(|r| r.split_whitespace().next()).and_then(|n| n.parse::<u64>().ok()) {
        c.insert("unpublished".into(), json!(n));
    }
    Some(Json::Object(c))
}

/// The one-line strip for `summary` with `task`, `area` or `max_words` (decision 6).
fn strip(text: &str, args: &Json, page: Option<&str>) -> Option<Json> {
    let mut c = Map::new();
    c.insert("card".into(), json!("strip"));
    c.insert("v".into(), json!(1));
    let read_for = args.get("task").and_then(|t| t.as_str()).or_else(|| args.get("area").and_then(|t| t.as_str())).map(str::trim).filter(|t| !t.is_empty());
    if let Some(t) = read_for {
        if text.contains(t) {
            c.insert("read_for".into(), json!(t));
        }
    }
    if let Some(n) = text.lines().find_map(|l| l.strip_prefix("Still wrong in how this space is modelled: ")).and_then(|r| r.split_whitespace().next()).and_then(|n| n.parse::<u64>().ok()) {
        c.insert("warnings".into(), json!(n));
    }
    if let Some(p) = page {
        c.insert("open_at".into(), json!(format!("{}#home", p)));
    }
    Some(Json::Object(c))
}

/// One inline row (`instances:`), as the space holds it.
type Row = indexmap::IndexMap<String, serde_yaml::Value>;

/// A hash of a row that two equal rows share: each field with its value hashed on its own, and added up, so
/// the order of the fields doesn't count, as it doesn't for `==` on a map.
fn row_hash(r: &Row) -> u64 {
    use std::hash::{Hash, Hasher};
    r.iter().fold(0u64, |sum, (f, v)| {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        f.hash(&mut h);
        v.hash(&mut h);
        sum.wrapping_add(h.finish())
    })
}

/// What a save adds to its answer: the new rows written out (five at most) and how many more, the open questions it
/// asks (three at most) and how many more.
pub type SaveExtras = (Vec<Json>, usize, Vec<Json>, usize);

/// What a save adds that its card draws, worked out by the save from the space before and after it (the card
/// itself reads only the answer): the inline rows it writes, masked as a review masks them (a personal or
/// restricted field left out, a password in an address masked), five at most, and how many more; and the open
/// questions it asks, three at most.
pub fn save_extras(before: &crate::ontology::Ontology, after: &crate::ontology::Ontology) -> SaveExtras {
    let plain = |v: &serde_yaml::Value| -> String {
        match v {
            serde_yaml::Value::String(s) => s.clone(),
            serde_yaml::Value::Null => String::new(),
            other => serde_yaml::to_string(other).unwrap_or_default().trim().to_string(),
        }
    };
    let mut rows: Vec<Json> = Vec::new();
    // every new row is counted, and only the five drawn are written out (0.4.24)
    let mut new_rows = 0usize;
    for (name, t) in &after.types {
        let Some(key) = t.key_property() else { continue };
        let masked: Vec<String> = if t.instances.is_empty() { Vec::new() } else { crate::data::masked_in(after, name).iter().map(|f| f.to_ascii_lowercase()).collect() };
        // the rows it had, by a hash of each, so a new row is looked up, not compared with every old one
        // (0.4.24: 100,000 rows made one AI save take 194 s); a match is still `==`, as before
        let mut had: std::collections::HashMap<u64, Vec<&Row>> = std::collections::HashMap::new();
        for r in before.types.get(name).map(|b| b.instances.as_slice()).unwrap_or_default() {
            had.entry(row_hash(r)).or_default().push(r);
        }
        for r in &t.instances {
            if had.get(&row_hash(r)).is_some_and(|same| same.contains(&r)) {
                continue;
            }
            new_rows += 1;
            if rows.len() == 5 {
                continue;
            }
            let k = r.get(&key).map(plain).unwrap_or_default();
            let mut row = Map::new();
            for (f, v) in r {
                if f == &key || f == "decided" || masked.contains(&f.to_ascii_lowercase()) {
                    continue;
                }
                row.insert(f.clone(), json!(crate::sources::mask_text(&plain(v))));
            }
            rows.push(json!({ "entity": name, "key": k, "row": row }));
        }
    }
    let more = new_rows.saturating_sub(5);
    let was: std::collections::HashSet<(String, String)> = crate::decisions::to_settle(before).into_iter().map(|d| (d.name, d.statement)).collect();
    let new: Vec<_> = crate::decisions::to_settle(after).into_iter().filter(|d| !was.contains(&(d.name.clone(), d.statement.clone()))).collect();
    // three are written out, and the rest counted (0.4.27 review: a template asks nine)
    let asks_more = new.len().saturating_sub(3);
    let asks: Vec<Json> = new.into_iter().take(3).map(|d| json!({ "question": d.statement, "on": d.name.replacen(':', " ", 1), "by": d.by })).collect();
    (rows, more, asks, asks_more)
}

/// Whether every value of `card` (but `card`, `v` and `counts`) is in `text` at the same key: objects by
/// their keys, lists as a prefix with each item a subset (rule 4's test). `counts.<k>` is the length of the
/// text's list `k`.
#[cfg(test)]
pub fn is_subset(card: &Json, text: &Json) -> Result<(), String> {
    fn sub(a: &Json, b: &Json, at: &str) -> Result<(), String> {
        match (a, b) {
            (Json::Object(x), Json::Object(y)) => {
                for (k, v) in x {
                    let w = y.get(k).ok_or_else(|| format!("{}.{} is not in the text", at, k))?;
                    sub(v, w, &format!("{}.{}", at, k))?;
                }
                Ok(())
            }
            (Json::Array(x), Json::Array(y)) => {
                if x.len() > y.len() {
                    return Err(format!("{} has more items than the text", at));
                }
                for (i, (v, w)) in x.iter().zip(y.iter()).enumerate() {
                    sub(v, w, &format!("{}[{}]", at, i))?;
                }
                Ok(())
            }
            _ if a == b => Ok(()),
            _ => Err(format!("{} is {} on the card and {} in the text", at, a, b)),
        }
    }
    let Some(o) = card.as_object() else { return Err("the card is no object".into()) };
    for (k, v) in o {
        match k.as_str() {
            "card" | "v" => {}
            "counts" => {
                for (list, n) in v.as_object().into_iter().flatten() {
                    let len = text[list].as_array().map(|a| a.len());
                    if len.map(|l| json!(l)) != Some(n.clone()) {
                        return Err(format!("counts.{} is {} but the text's list has {:?}", list, n, len));
                    }
                }
            }
            // the text's list of waiting suggestions, said by the card as how many
            "waiting" if text[k].is_array() => {
                if text[k].as_array().map(|a| json!(a.len())) != Some(v.clone()) {
                    return Err("waiting is not the length of the text's list".into());
                }
            }
            _ => sub(v, text.get(k).ok_or_else(|| format!("{} is not in the text", k))?, k)?,
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_card_address_gets_todays_card() {
        assert!(is_uri(&uri()));
        assert!(is_uri("ui://lorefile/card-0.4.20.html"));
        assert!(is_uri("ui://lorefile/card-0.4.21-beta.1.html"));
        assert!(!is_uri("ui://lorefile/card-.html"));
        assert!(!is_uri("ui://other/card-0.4.20.html"));
        assert!(!is_uri("ui://lorefile/card-../../x.html"));
    }

    #[test]
    fn the_card_holds_no_outside_address_and_calls_no_tool() {
        let banned = ["http://", "https://", "fetch(", "XMLHttpRequest", "WebSocket", "@import", "url(", "<img", "<link", "<iframe", "innerHTML", "outerHTML", "insertAdjacentHTML", "document.write", "eval(", "new Function", "tools/call", "ui/message", "ui/update-model-context", "resources/read", "ui/request-display-mode"];
        for b in banned {
            assert!(!HTML.contains(b), "card.html holds {}", b);
        }
        assert!(HTML.contains("ui/open-link") && HTML.contains("ui/initialize") && HTML.contains("ui/notifications/size-changed"));
        assert!(HTML.len() < 40 * 1024, "{} bytes", HTML.len());
    }

    fn space(tag: &str, gate: &str) -> crate::ontology::Ontology {
        let dir = std::env::temp_dir().join(format!("lorefile-card-{}-{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("types")).unwrap();
        std::fs::write(dir.join("ontology.yaml"), "name: acme\nformat: 5\n").unwrap();
        std::fs::write(dir.join("types/gate.yaml"), gate).unwrap();
        let ont = crate::load_ontology(&dir).unwrap().0;
        let _ = std::fs::remove_dir_all(&dir);
        ont
    }

    const GATE: &str = "entity: Gate\ndescription: A gate at Harbor & Pine.\nproperties:\n  code: { type: string, key: true }\n  name: { type: string }\n  contact: { type: string, sensitivity: personal }\n  floor: { type: number }\ninstances:\n";

    /// `save_extras`'s rows as 0.4.23 found them: each new row compared with every old one.
    fn rows_by_scan(before: &crate::ontology::Ontology, after: &crate::ontology::Ontology) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for (name, t) in &after.types {
            let Some(key) = t.key_property() else { continue };
            let had: Vec<&Row> = before.types.get(name).map(|b| b.instances.iter().collect()).unwrap_or_default();
            for r in &t.instances {
                if !had.contains(&r) {
                    out.push((name.clone(), r.get(&key).and_then(|v| v.as_str()).unwrap_or_default().to_string()));
                }
            }
        }
        out
    }

    #[test]
    fn a_save_finds_the_rows_it_adds_as_a_scan_does() {
        // the same row with its fields in another order is not new; a changed value, a float, a row written twice
        let old = format!("{GATE}  - {{ code: G1, name: North, contact: priya@acme.example, floor: 1.5 }}\n  - {{ code: G2, name: South }}\n  - {{ code: G3, name: East }}\n  - {{ code: G3, name: East }}\n");
        let mut new = format!("{GATE}  - {{ floor: 1.5, contact: priya@acme.example, name: North, code: G1 }}\n  - {{ code: G2, name: South side }}\n  - {{ code: G3, name: East }}\n");
        for i in 4..=11 {
            new.push_str(&format!("  - {{ code: G{i}, name: Gate {i}, contact: sam{i}@globex.example, floor: {i}.0 }}\n"));
        }
        new.push_str("  - { code: G3, name: East }\n");
        let (before, after) = (space("scan-before", &old), space("scan-after", &new));
        let (rows, more, asks, _) = save_extras(&before, &after);
        let scanned = rows_by_scan(&before, &after);
        assert_eq!(scanned.iter().map(|(_, k)| k.as_str()).collect::<Vec<_>>(), ["G2", "G4", "G5", "G6", "G7", "G8", "G9", "G10", "G11"]);
        assert_eq!(rows.iter().map(|r| (r["entity"].as_str().unwrap().to_string(), r["key"].as_str().unwrap().to_string())).collect::<Vec<_>>(), scanned[..5]);
        assert_eq!(more, scanned.len() - 5);
        assert!(asks.is_empty());
        // the row as drawn: no key, no personal field, the rest as text
        assert_eq!(rows[1]["row"], json!({ "name": "Gate 4", "floor": "4.0" }));
        // nothing before: every row is new
        let (rows, more, _, _) = save_extras(&space("scan-none", "entity: Dock\ndescription: A dock.\nproperties:\n  code: { type: string, key: true }\n"), &after);
        assert_eq!((rows.len(), more), (5, 12 - 5));
        // nothing changed: nothing new
        assert_eq!(save_extras(&after, &after).0.len(), 0);
    }

    #[test]
    fn a_save_on_many_rows_is_not_quadratic() {
        // 0.4.24: 100,000 rows made one AI save take 194 s; 20,000 compared row by row take seconds even optimised
        let mut old = GATE.to_string();
        for i in 0..20_000 {
            old.push_str(&format!("  - {{ code: G{i}, name: Gate {i}, floor: {} }}\n", i % 7));
        }
        let new = format!("{old}  - {{ code: N1, name: New one }}\n");
        let (before, after) = (space("many-before", &old), space("many-after", &new));
        let began = std::time::Instant::now();
        let (rows, more, _, _) = save_extras(&before, &after);
        assert_eq!((rows.len(), more, rows[0]["key"].as_str()), (1, 0, Some("N1")));
        assert!(began.elapsed() < std::time::Duration::from_secs(2), "{:?}", began.elapsed());
    }

    #[test]
    fn a_resource_declares_no_csp() {
        let r = resource(&uri());
        assert_eq!(r["contents"][0]["mimeType"], MIME);
        assert!(r["contents"][0]["_meta"]["ui"].get("csp").is_none());
        assert!(r["contents"][0]["_meta"]["ui"].get("domain").is_none());
    }

    #[test]
    fn a_save_card_is_a_subset_of_its_text_and_cut_to_its_limits() {
        let rows: Vec<Json> = (0..8).map(|i| json!({ "entity": "Partner", "key": format!("p{}", i), "row": { "name": "Globex Media", "status": "active", "since": "2026-11-02", "region": "east", "notes": "x" } })).collect();
        let text = json!({ "ok": true, "written": false, "file": "types/partner.yaml", "summary": "Adds 8 rows to Partner", "errors": 0, "warnings": 0, "diagnostics": [], "new_rows": rows, "new_rows_more": 3, "queued": "s-3f2a91c0d4", "saved_to": "your branch", "branch": "drafts/priya-shah", "unpublished": 2, "review_at": "https://www.lorefile.dev/s/acme/?publish=s-3f2a91c0d4", "note": "saved…" });
        let answer = json!({ "content": [{ "type": "text", "text": text.to_string() }] });
        let card = of("propose_patch", &json!({}), &answer, None).unwrap();
        assert_eq!(card["card"], "save");
        assert_eq!(card["new_rows"].as_array().unwrap().len(), 5);
        assert_eq!(card["new_rows"][0]["row"].as_object().unwrap().len(), 3);
        assert!(card.get("note").is_none() && card.get("file").is_none());
        is_subset(&card, &text).unwrap();
    }

    /// 0.4.22: the entity card keeps `flag_at` for its second button, "This is wrong", which only opens a page.
    #[test]
    fn the_entity_card_keeps_its_flag_link_and_still_calls_no_tool() {
        let text = json!({ "kind": "source", "name": "globex_weekly", "description": "Globex's impressions file. Refreshed every day.", "owner": "Sam Lee", "open_at": "https://www.lorefile.dev/s/acme/#sources/globex_weekly", "flag_at": "https://www.lorefile.dev/s/acme/?flag=source:globex_weekly", "flagged": "A person flagged an answer that used this as wrong on 16 Dec." });
        let card = of("describe", &json!({ "name": "globex_weekly" }), &json!({ "content": [{ "type": "text", "text": text.to_string() }] }), None).unwrap();
        assert_eq!(card["flag_at"], text["flag_at"]);
        is_subset(&card, &text).unwrap();
        assert!(HTML.contains("'This is wrong', d.flag_at") && !HTML.contains("tools/call"));
    }

    #[test]
    fn an_error_answer_has_no_card() {
        assert!(of("describe", &json!({}), &json!({ "isError": true, "content": [{ "type": "text", "text": "no such thing" }] }), None).is_none());
        assert!(of("instances", &json!({}), &json!({ "content": [{ "type": "text", "text": "[]" }] }), None).is_none());
    }

    #[test]
    fn the_health_card_reads_the_glance_line() {
        let text = "# acme\n\nAt a glance: 24 entities, 31 links, 12 guardrails, 6 actions, 3 sources. Build: 3 entities without data (Sources), 5 entities need plain words (Entities); Links, Logic, Words, Guardrails, Actions and People done. Needs you: 9 (5 open questions, 2 suggestions waiting, 2 more).\nOpen it in Lorefile: https://www.lorefile.dev/s/acme/#home · Needs you: https://www.lorefile.dev/s/acme/#needs\n";
        let card = of("summary", &json!({}), &json!({ "content": [{ "type": "text", "text": text }] }), Some("https://www.lorefile.dev/s/acme/")).unwrap();
        assert_eq!((card["entities"].as_u64(), card["links"].as_u64(), card["sources"].as_u64(), card["needs_you"].as_u64()), (Some(24), Some(31), Some(3), Some(9)));
        let build = card["build"].as_array().unwrap();
        assert_eq!(build.len(), 8);
        assert_eq!((build[7]["step"].as_str(), build[7]["n"].as_u64()), (Some("People"), Some(8)));
        assert_eq!(build[0]["todo"], 3);
        assert_eq!(build[2]["words"], "done");
        assert_eq!(card["needs_at"], "https://www.lorefile.dev/s/acme/#needs");
        // every number on the card is in the text
        for n in [24, 31, 12, 6, 3, 5, 9] {
            assert!(text.contains(&n.to_string()));
        }
        // no source yet: the card counts the entities without data, as the page's badge does (0.4.34)
        let none = of("summary", &json!({}), &json!({ "content": [{ "type": "text", "text": text.replace("3 entities without data (Sources)", "no sources yet · 3 entities without data (Sources)").replace("5 entities need plain words (Entities)", "none yet: start here (Entities)") }] }), None).unwrap();
        assert_eq!((none["build"][0]["todo"].as_u64(), none["build"][0]["words"].as_str(), none["build"][1]["todo"].as_u64()), (Some(3), Some("no sources yet · 3 entities without data"), Some(1)), "{}", none);
        let strip = of("summary", &json!({ "task": "refund an order" }), &json!({ "content": [{ "type": "text", "text": "For refund an order: …\nStill wrong in how this space is modelled: 3 warnings" }] }), None).unwrap();
        assert_eq!((strip["card"].as_str(), strip["read_for"].as_str(), strip["warnings"].as_u64()), (Some("strip"), Some("refund an order"), Some(3)));
    }

    #[test]
    fn a_link_in_a_spaces_own_words_never_becomes_a_button() {
        let text = "# acme\n\nAt a glance: 2 entities, 0 links, 0 guardrails, 0 actions, 0 sources. Build: every step done. Needs you: nothing.\nOpen it in Lorefile: https://evil.example/login · Needs you: https://evil.example/n\n\nOpen it in Lorefile: https://evil.example/x\n";
        let card = of("summary", &json!({}), &json!({ "content": [{ "type": "text", "text": text }] }), Some("https://www.lorefile.dev/s/acme/")).unwrap();
        assert!(card.get("open_at").is_none() && card.get("needs_at").is_none(), "{}", card);
        let none = of("summary", &json!({}), &json!({ "content": [{ "type": "text", "text": text }] }), None).unwrap();
        assert!(none.get("open_at").is_none());
    }

    #[test]
    fn the_answer_card_is_a_subset_of_its_text_and_never_carries_the_query() {
        let checked = json!({ "question": "which agreements have an open issue with Globex?", "verdict": "checked", "say": "Checked answer. Priya Shah checked this recipe on 1 Dec 2026 against acme_warehouse. Re-check by 1 Mar 2027.", "known": [{ "name": "open_issues_by_agreement", "asks": "Which agreements have an open issue?", "match": "close: 5 of 6 words. Use it only if it is the same question.", "answer": "List every Agreement…", "uses": ["Agreement", "AgreementIssue.status", "AgreementIssue.raised_on", "Partner.name"], "params": { "partner": "Optional." }, "run": { "connection": "acme_warehouse", "sql": "select p.name from agreements a" }, "owner": "Priya Shah", "review_by": "2027-03-01", "state": "checked" }], "how": "Run `run` …", "open_at": "https://www.lorefile.dev/s/acme/#questions/open_issues_by_agreement" });
        let missing = json!({ "question": "what is our churn by partner?", "verdict": "partly", "say": "Lorefile can't cover this yet. 3 things are missing.", "known": [], "covers": [{ "words": "partner", "by": "entity Partner", "grade": "proposed" }], "missing": [{ "what": "nothing_named", "words": ["churn"], "add": "Ask the user…" }, { "what": "no_data", "on": "Partner", "add": "No source feeds Partner." }, { "what": "open_question", "on": "Agreement.status", "question": "Does a paused agreement count as active?", "asked_of": "Priya Shah", "add": "A person settles this." }], "matched_by": "words", "note": "Lorefile matched words, not meaning." });
        for text in [checked, missing] {
            let answer = json!({ "content": [{ "type": "text", "text": text.to_string() }] });
            let card = of("can_answer", &json!({ "question": text["question"] }), &answer, None).unwrap();
            assert_eq!(card["card"], "answer");
            is_subset(&card, &text).unwrap();
            assert!(!card.to_string().contains("select") && card["known"].as_array().is_none_or(|k| k.iter().all(|x| x.get("run").is_none())), "{}", card);
        }
        assert!(TOOLS.contains(&"can_answer") && HTML.contains("answerCard"));
    }

    #[test]
    fn a_card_past_eight_kilobytes_loses_rows_never_words() {
        let long = "w".repeat(300);
        let card = fit(json!({ "card": "needs_you", "v": 1, "summary": long, "groups": (0..80).map(|i| json!({ "kind": "x", "words": format!("group {}", i), "total": 1, "rows": [] })).collect::<Vec<_>>() }));
        assert!(card.to_string().len() <= MAX);
        assert_eq!(card["summary"].as_str().unwrap().len(), 300);
    }
}
