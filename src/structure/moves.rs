//! A move (Part 3): one change that keeps its identity. The definitions named leave one space and arrive in
//! another, each side one commit on the person's branch there, both naming the move; a retired stub stays where
//! something still names it; rules elsewhere that name it by reference are pointed at its new home. Checked in
//! both spaces like any save: an error refuses the whole move and nothing is written.

use super::{count, errors, kind_words, new_errors, Move, Pointed, View, Ws, TRAILER};
use crate::ontology::{snake, Ontology};
use serde_yaml::{Mapping, Value as Yaml};
use std::collections::HashMap;

/// Files a commit writes in one space: each with its new text, or `None` to remove it.
type Files = Vec<(String, Option<String>)>;

/// Who moves, for whom, and what they may do.
pub struct Who<'a> {
    /// The id of `drafts/<id>`.
    pub draft: &'a str,
    /// The person, by name ("Priya").
    pub person: &'a str,
    /// Who the commits say made them ("Priya via page").
    pub by: &'a str,
    /// Their role in a space, by id: `None` where it isn't there, to them (access per space, Part 4).
    pub role: &'a dyn Fn(&str) -> Option<crate::api::Role>,
    /// They may see private definitions (a person on the page does; an AI only with `include_private`).
    pub private: bool,
}

impl Who<'_> {
    /// Whether they may suggest in a space: Suggester or better.
    pub fn may(&self, id: &str) -> bool {
        (self.role)(id).is_some_and(|r| r >= crate::api::Role::Suggester)
    }

    /// Why they may not change `id` (`what`: "moved out of it"), in the sentence a space they can't open gets
    /// (the one an unknown space gets) or the one a Reader gets; `None` when they may.
    pub fn refusal(&self, id: &str, what: &str) -> Option<String> {
        match (self.role)(id) {
            None => Some(format!("no space named '{}'", id)),
            Some(r) if r < crate::api::Role::Suggester => Some(format!("{} can't suggest in {}, so nothing can be {}. (nothing was written)", self.person, id, what)),
            Some(_) => None,
        }
    }
}

/// How a move is asked for beyond what and where.
#[derive(Debug, Clone, Default)]
pub struct How {
    /// Part of a merge: nothing is taken out of `from` (it is archived whole at Publish).
    pub merge: bool,
    /// (kind, name) → the name it gets at the new home (a merge's "keep both").
    pub renames: HashMap<(String, String), String>,
    /// (kind, name) it replaces at the new home (a merge's "take theirs").
    pub replaces: Vec<(String, String)>,
    /// A shared base split out (0.4.32): the new home becomes a base that the old one builds on (`uses:`, first), so
    /// what moves is read there through it, and no stub is left behind.
    pub as_base: bool,
}

/// What a move did.
#[derive(Debug, Clone)]
pub struct Done {
    pub id: String,
    pub moved: Vec<Move>,
    pub pointed: Vec<Pointed>,
    pub said: String,
}

/// The kinds a move takes, as promote's (#75): (word, list, id key, folder of a new file).
pub fn kind_of(kind: &str) -> Result<&'static (&'static str, &'static str, &'static str, &'static str), String> {
    match kind.trim().to_ascii_lowercase().as_str() {
        "link" | "relationship" => Ok(&LINK),
        _ => crate::promote::kind_word(kind).ok_or_else(|| format!("a move takes an entity, a word (term), a metric, an action, a guardrail, a function or a link in a file of its own; not `{}`", kind.trim())),
    }
}

/// A link in a file of its own (`relationships/*.yaml`): it moves with its `from` entity (B1 of the release review).
static LINK: (&str, &str, &str, &str) = ("link", "relationships", "relationship", "relationships");

/// A source: copied into the new home when a moved definition reads it and the new home has none of that name.
static SOURCE: (&str, &str, &str, &str) = ("source", "sources", "connection", "sources");

/// Whether a link is kept in a file of its own, not inside its `from` entity's file.
fn standalone(ont: &Ontology, r: &crate::ontology::Relationship) -> bool {
    ont.types.get(&r.from).is_none_or(|t| t.file != r.file)
}

/// The kind with its article: "an entity", "a word".
pub fn a_kind(kind: &str) -> String {
    let w = kind_words(kind);
    format!("{} {}", if matches!(w, "entity" | "action") { "an" } else { "a" }, w)
}

/// The definition `kind`/`name` in `ont`: its name as written and its file.
pub fn find(ont: &Ontology, kind: &str, name: &str) -> Option<(String, String)> {
    let n = name.trim();
    match kind {
        "entity" => ont.types.get(n).or_else(|| ont.types.values().find(|t| t.name.eq_ignore_ascii_case(n))).map(|t| (t.name.clone(), t.file.clone())),
        "term" => ont.glossary.iter().find(|g| g.term.eq_ignore_ascii_case(n)).map(|g| (g.term.clone(), g.file.clone())),
        "metric" => ont.metrics.get(n).map(|m| (m.name.clone(), m.file.clone())),
        "action" => ont.action(n).map(|a| (a.name.clone(), a.file.clone())),
        "guardrail" => ont.constraint(n).map(|c| (c.id.clone(), c.file.clone())),
        "function" => ont.functions.get(n).map(|f| (f.name.clone(), f.file.clone())),
        "link" => ont.relationships.iter().find(|r| r.name.eq_ignore_ascii_case(n) && standalone(ont, r)).map(|r| (r.name.clone(), r.file.clone())),
        _ => None,
    }
}

/// Every definition of a space's own, of the kinds a move takes: (kind, name, file).
pub fn own(ont: &Ontology) -> Vec<(String, String, String)> {
    let mine = |f: &String| ont.layer_of(f).is_none();
    let mut out: Vec<(String, String, String)> = Vec::new();
    out.extend(ont.types.values().filter(|t| mine(&t.file)).map(|t| ("entity".to_string(), t.name.clone(), t.file.clone())));
    out.extend(ont.glossary.iter().filter(|g| mine(&g.file)).map(|g| ("term".to_string(), g.term.clone(), g.file.clone())));
    out.extend(ont.metrics.values().filter(|m| mine(&m.file)).map(|m| ("metric".to_string(), m.name.clone(), m.file.clone())));
    out.extend(ont.actions.values().filter(|a| mine(&a.file)).map(|a| ("action".to_string(), a.name.clone(), a.file.clone())));
    out.extend(ont.constraints.values().filter(|c| mine(&c.file)).map(|c| ("guardrail".to_string(), c.id.clone(), c.file.clone())));
    out.extend(ont.functions.values().filter(|f| mine(&f.file)).map(|f| ("function".to_string(), f.name.clone(), f.file.clone())));
    out.extend(ont.relationships.iter().filter(|r| mine(&r.file) && standalone(ont, r)).map(|r| ("link".to_string(), r.name.clone(), r.file.clone())));
    out
}

/// What belongs to these definitions and goes with them (B1, B2 of the release review): a link in a file of its own
/// whose `from` moves; a guardrail whose `applies_to` is one of them (an entity, a link, an action); a word whose
/// `means` names one of them. Each with what it came with. Looked for again until nothing more comes along.
pub fn along(ont: &Ontology, found: &[(String, String, String)], may_private: bool) -> Vec<(String, String, String, String)> {
    let mine = |f: &String| ont.layer_of(f).is_none() && !crate::private::under_private(f);
    let private = crate::private::PrivateSet::of(ont);
    let mut all: Vec<(String, String, String)> = found.to_vec();
    let mut out: Vec<(String, String, String, String)> = Vec::new();
    loop {
        let has = |k: &str, n: &str, all: &Vec<(String, String, String)>| all.iter().any(|(fk, fname, _)| fk == k && fname.eq_ignore_ascii_case(n));
        let ents: Vec<String> = all.iter().filter(|(k, ..)| k == "entity").map(|(_, n, _)| n.clone()).collect();
        // the links that move: in a file of their own, and those inside a moved entity's file
        let links: Vec<String> = ont.relationships.iter().filter(|r| ents.contains(&r.from) && (!standalone(ont, r) || has("link", &r.name, &all))).map(|r| r.name.clone()).collect();
        let acts: Vec<String> = all.iter().filter(|(k, ..)| k == "action").map(|(_, n, _)| n.clone()).collect();
        let mut more: Vec<(String, String, String, String)> = Vec::new();
        for r in ont.relationships.iter().filter(|r| standalone(ont, r) && mine(&r.file) && ents.contains(&r.from) && !has("link", &r.name, &all)) {
            more.push(("link".into(), r.name.clone(), r.file.clone(), r.from.clone()));
        }
        for c in ont.constraints.values().filter(|c| mine(&c.file) && !has("guardrail", &c.id, &all) && (may_private || !private.is_private(crate::private::Kind::Guardrail, &c.id))) {
            let on = c.applies_to.trim();
            if ents.iter().chain(links.iter()).chain(acts.iter()).any(|x| x == on) {
                more.push(("guardrail".into(), c.id.clone(), c.file.clone(), on.to_string()));
            }
        }
        for g in ont.glossary.iter().filter(|g| mine(&g.file) && !has("term", &g.term, &all) && (may_private || !private.is_private(crate::private::Kind::Word, &g.term))) {
            let e = g.means.split('.').next().unwrap_or("").trim();
            if ents.iter().any(|x| x == e) {
                more.push(("term".into(), g.term.clone(), g.file.clone(), e.to_string()));
            }
        }
        if more.is_empty() {
            return out;
        }
        for m in more {
            if !has(&m.0, &m.1, &all) {
                all.push((m.0.clone(), m.1.clone(), m.2.clone()));
                out.push(m);
            }
        }
    }
}

/// A source's item in a view of a space: its file, by connection name.
fn source_in(v: &View, conn: &str) -> Option<(String, Mapping)> {
    for f in v.ont.files.iter().filter(|f| f.ends_with(".yaml") || f.ends_with(".yml")) {
        let Some(text) = v.text(f) else { continue };
        if !text.contains(conn) {
            continue;
        }
        let Ok(mut doc) = serde_yaml::from_str::<Yaml>(&text) else { continue };
        if let Some(m) = crate::patch::find_item(&mut doc, SOURCE.1, SOURCE.2, conn) {
            return Some((f.clone(), m.clone()));
        }
    }
    None
}

/// The source `conn` of `vf`, copied into `vt` with these files laid over it: appended to a sources file of its own
/// there (one these files write first), else a new `sources/<conn>.yaml`. False when `vf` has no such source.
fn copy_source(vf: &View, vt: &View, to_files: &mut Files, conn: &str) -> Result<bool, String> {
    let Some((_, item)) = source_in(vf, conn) else { return Ok(false) };
    let mut pending: HashMap<String, String> = vt.draft.as_ref().map(|d| d.pending()).unwrap_or_default();
    for (f, t) in to_files.iter() {
        match t {
            Some(t) => {
                pending.insert(f.clone(), t.clone());
            }
            None => {
                pending.remove(f);
            }
        }
    }
    let ws_t = crate::patch::Workspace { ont: &vt.ont, pending: &pending };
    let into = to_files
        .iter()
        .find(|(f, t)| f.starts_with("sources/") && t.as_deref().is_some_and(|t| t.contains("sources:")))
        .map(|(f, _)| f.clone())
        .or_else(|| vt.ont.files.iter().find(|f| f.starts_with("sources/") && vt.ont.layer_of(f).is_none() && !crate::private::under_private(f)).cloned())
        .unwrap_or_else(|| ws_t.made(&format!("sources/{}.yaml", conn.replace('_', "-"))));
    let (f, t) = crate::patch::append_list_item(&ws_t, &into, SOURCE.1, Yaml::Mapping(item))?;
    to_files.retain(|(g, _)| *g != f);
    to_files.push((f, Some(t)));
    Ok(true)
}

/// A `use:` that names `wanted` pointed at `now` (`client-globex:entity:DailySpend`), in a file's text, its other text
/// as written. `None` when the text holds no such `use:`.
fn retarget_use(text: &str, wanted: &str, now: &str) -> Option<String> {
    let pattern = String::from(r#"(?m)(\buse:[ \t]*)["']?"#) + &regex::escape(wanted) + r#"["']?([ \t]*(?:,|\}|#|\r?$))"#;
    let re = regex::Regex::new(&pattern).ok()?;
    let out = re.replace_all(text, |c: &regex::Captures| format!("{}\"{}\"{}", &c[1], now, &c[2]));
    (out != text).then(|| out.into_owned())
}

/// What a shared base split out says of the old space (0.4.32; since 0.4.33 a branch reads the person's own branch of
/// each base, so the old space reads what moved on their branch at once).
pub fn publish_to_finish(from: &str, base: &str) -> String {
    format!("{} builds on {} now on your branch, and reads them through it. Publish takes both live together.", from, base)
}

/// What a shared base split out builds on itself, said: " acme-base builds on shared-pack, which what moves needs."
fn base_builds_words(base: &str, needs: &[Yaml], done: bool) -> String {
    if needs.is_empty() {
        return String::new();
    }
    format!(" {} builds on {} too, since what {} needs it.", base, needs.iter().map(use_label).collect::<Vec<_>>().join(" and "), if done { "moved" } else { "moves" })
}

/// The params a manifest declares or sets: their names.
fn params_of(manifest: &str) -> Vec<String> {
    serde_yaml::from_str::<Yaml>(manifest).ok().and_then(|d| d.get("params").and_then(|p| p.as_mapping()).map(|m| m.keys().filter_map(|k| k.as_str().map(str::to_string)).collect())).unwrap_or_default()
}

/// One `uses:` entry as a space's compiled ontology labels it: `space shared-pack`, `pack fivetran`.
fn use_key(u: &Yaml) -> String {
    match (u.get("space").and_then(|s| s.as_str()), u.get("pack").and_then(|s| s.as_str())) {
        (Some(s), _) => format!("space {}", s.trim()),
        (None, Some(p)) => format!("pack {}", p.trim()),
        _ => String::new(),
    }
}

/// One `uses:` entry, as people read it: `shared-pack`, `pack fivetran`.
fn use_label(u: &Yaml) -> String {
    match (u.get("space").and_then(|s| s.as_str()), u.get("pack").and_then(|s| s.as_str())) {
        (Some(s), _) => s.trim().to_string(),
        (None, Some(p)) => format!("the pack {}", p.trim()),
        _ => "a base".into(),
    }
}

/// The manifest of what one `uses:` entry names, beside the space at `dir` or shipped: its text.
fn used_manifest(dir: &std::path::Path, u: &Yaml) -> String {
    if let Some(s) = u.get("space").and_then(|s| s.as_str()) {
        let Some(d) = crate::compose::beside(dir, s) else { return String::new() };
        return std::fs::read_to_string(d.join("ontology.yaml")).or_else(|_| std::fs::read_to_string(d.join("ontology.yml"))).unwrap_or_default();
    }
    let Some(p) = u.get("pack").and_then(|s| s.as_str()) else { return String::new() };
    crate::spaces::pack_files(p.trim()).into_iter().find(|(r, _)| r == "ontology.yaml" || r == "ontology.yml").map(|(_, t)| t).unwrap_or_default()
}

/// A manifest's `uses:` list, as written; `None` when it doesn't parse.
fn uses_of(manifest: &str) -> Option<Vec<Yaml>> {
    let doc: Yaml = serde_yaml::from_str(manifest).ok()?;
    Some(doc.get("uses").and_then(|u| u.as_sequence()).cloned().unwrap_or_default())
}

/// A file's text with the source `conn` taken out: `None` when nothing is left in the file.
fn take_source_out(text: &str, file: &str, conn: &str) -> Result<Option<String>, String> {
    let mut doc: Yaml = serde_yaml::from_str(text).map_err(|e| format!("{} does not parse: {}", file, e))?;
    if doc.get(SOURCE.2).and_then(|v| v.as_str()) == Some(conn) {
        return Ok(None);
    }
    let Some(items) = doc.get_mut(SOURCE.1).and_then(|l| l.as_sequence_mut()) else { return Ok(Some(text.to_string())) };
    items.retain(|i| i.get(SOURCE.2).and_then(|v| v.as_str()) != Some(conn));
    let empty = doc.as_mapping().is_some_and(|m| m.iter().all(|(_, v)| v.as_sequence().is_some_and(|s| s.is_empty())));
    if empty {
        return Ok(None);
    }
    serde_yaml::to_string(&doc).map(Some).map_err(|e| format!("{} could not be written: {}", file, e))
}

/// A file's text with the source `conn`'s open questions taken off (`drop_open`): `None` when it has none.
fn without_open(text: &str, conn: &str) -> Option<String> {
    let mut doc: Yaml = serde_yaml::from_str(text).ok()?;
    let m = crate::patch::find_item(&mut doc, SOURCE.1, SOURCE.2, conn)?;
    let before = m.clone();
    drop_open(m);
    if *m == before {
        return None;
    }
    serde_yaml::to_string(&doc).ok()
}

/// The connection an E008 names: "type `X` uses unknown connection `shop_db`".
fn unknown_connection(message: &str) -> Option<String> {
    let rest = message.split("unknown connection `").nth(1)?;
    rest.split('`').next().map(str::to_string).filter(|c| !c.is_empty())
}

/// A definition's own text as a YAML mapping, read from a file's text.
pub fn item_in(text: &str, kind: &str, name: &str) -> Option<Mapping> {
    let &(_, list, id_key, _) = kind_of(kind).ok()?;
    let mut doc: Yaml = serde_yaml::from_str(text).ok()?;
    crate::patch::find_item(&mut doc, list, id_key, name).cloned()
}

/// Whether a file holds this one definition and nothing else (`entity: Order` at the top).
fn alone_in(text: &str, kind: &str, name: &str) -> bool {
    let Ok(&(_, list, id_key, _)) = kind_of(kind) else { return false };
    let Ok(doc) = serde_yaml::from_str::<Yaml>(text) else { return false };
    if doc.get(id_key).and_then(|v| v.as_str()) == Some(name) {
        return true;
    }
    doc.get(list).and_then(|l| l.as_sequence()).is_some_and(|s| s.len() == 1) && doc.as_mapping().is_some_and(|m| m.len() == 1)
}

/// The kinds `retired:` may stand on (format 5, D6): never a guardrail.
fn stubbable(kind: &str) -> bool {
    kind != "guardrail" && kind != "link"
}

/// The kind a grade is kept under in `trust.yaml`.
fn trust_kind(kind: &str) -> crate::trust::Kind {
    use crate::trust::Kind;
    match kind {
        "entity" => Kind::Entity,
        "term" => Kind::Term,
        "metric" => Kind::Metric,
        "action" => Kind::Action,
        "guardrail" => Kind::Guardrail,
        "link" => Kind::Link,
        _ => Kind::Function,
    }
}

/// The reference a rule or a stub's `use:` names a definition by: `globex-eu:entity:Order`.
pub fn reference(space: &str, kind: &str, name: &str) -> String {
    let k = if kind == "term" { "word" } else { kind };
    format!("{}:{}:{}", space, k, name)
}

/// A file's text with these definitions taken out, or each made a retired stub pointing at `to` (`stub`):
/// `None` when nothing is left in the file.
pub fn take_out_of(text: &str, file: &str, items: &[(String, String)], to: &str, stub: &dyn Fn(&str, &str) -> bool) -> Result<Option<String>, String> {
    take_out_naming(text, file, items, Some(to), stub)
}

/// [`take_out_of`], where a stub names its new home (`to`) only when it may: `None` writes "Moved to another space."
/// and no `use:` (security review, S6: a client's space is not named to people who can't open it).
pub fn take_out_naming(text: &str, file: &str, items: &[(String, String)], to: Option<&str>, stub: &dyn Fn(&str, &str) -> bool) -> Result<Option<String>, String> {
    let mut doc: Yaml = serde_yaml::from_str(text).map_err(|e| format!("{} does not parse: {}", file, e))?;
    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
    let retire = |m: &mut Mapping, kind: &str, name: &str| {
        // its open questions moved with it: the stub asks nothing (B4 of the release review)
        drop_open(m);
        let mut r = Mapping::new();
        r.insert("since".into(), Yaml::String(today.clone()));
        match to {
            Some(to) => {
                r.insert("use".into(), Yaml::String(reference(to, kind, name)));
                r.insert("reason".into(), Yaml::String(format!("Moved to {}.", to)));
            }
            None => {
                r.insert("reason".into(), Yaml::String("Moved to another space.".into()));
            }
        }
        m.insert("retired".into(), Yaml::Mapping(r));
    };
    for (kind, name) in items {
        let &(_, list, id_key, _) = kind_of(kind)?;
        if doc.get(id_key).and_then(|v| v.as_str()) == Some(name.as_str()) {
            if stub(kind, name) {
                if let Some(m) = doc.as_mapping_mut() {
                    retire(m, kind, name);
                }
                continue;
            }
            return Ok(None);
        }
        let items = doc.get_mut(list).and_then(|l| l.as_sequence_mut()).ok_or_else(|| format!("could not find `{}` inside {}", name, file))?;
        let at = items.iter().position(|i| i.get(id_key).and_then(|v| v.as_str()) == Some(name.as_str())).ok_or_else(|| format!("could not find `{}` inside {}", name, file))?;
        if stub(kind, name) {
            if let Some(m) = items[at].as_mapping_mut() {
                retire(m, kind, name);
            }
        } else {
            items.remove(at);
        }
    }
    let empty = doc.as_mapping().is_some_and(|m| m.iter().all(|(_, v)| v.as_sequence().is_some_and(|s| s.is_empty())));
    if empty {
        return Ok(None);
    }
    Ok(Some(crate::patch::write_yaml(text, &doc)?))
}

/// Whether everybody on the team who opens `a` opens `b` too: then what stays in `a` may name `b`. A space made on
/// the person's branch is opened, once live, by everybody set to every space, its maker and those it opens for. A team
/// that can't be read says no.
fn opens_both(ws: &Ws, who: &Who, a: &str, b: &str) -> bool {
    let Ok(rows) = crate::team::list(ws.root) else { return false };
    let made = super::load(ws.records, who.draft).ok().flatten().and_then(|(r, _)| r.spaces.into_iter().find(|s| s.id == b && !s.live));
    rows.iter().filter(|r| r.access.role_in(a).is_some()).all(|r| match &made {
        Some(n) => r.access.every_role().is_some() || crate::team::same_person(&r.name, who.person) || n.open.iter().any(|o| crate::team::same_person(&o.name, &r.name)),
        None => r.access.role_in(b).is_some(),
    })
}

/// A definition's open questions (`decided:` entries with `status: open` or `conflict`) taken off, on it and on its
/// fields and links: what a retired stub keeps no more.
fn drop_open(m: &mut Mapping) {
    let open = |d: &Yaml| d.get("status").and_then(|s| s.as_str()).is_some_and(|s| s == "open" || s == "conflict");
    if let Some(list) = m.get_mut("decided").and_then(|d| d.as_sequence_mut()) {
        list.retain(|d| !open(d));
        if list.is_empty() {
            m.remove("decided");
        }
    }
    for part in ["properties", "relationships"] {
        if let Some(parts) = m.get_mut(part).and_then(|p| p.as_mapping_mut()) {
            for (_, v) in parts.iter_mut() {
                if let Some(pm) = v.as_mapping_mut() {
                    if let Some(list) = pm.get_mut("decided").and_then(|d| d.as_sequence_mut()) {
                        list.retain(|d| !open(d));
                        if list.is_empty() {
                            pm.remove("decided");
                        }
                    }
                }
            }
        }
    }
}

/// `name` → `new` as a whole word in a definition's text (a merge's "keep both").
pub fn renamed(text: &str, name: &str, new: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let mut rest = text;
    while let Some(i) = rest.find(name) {
        let before = rest[..i].chars().last();
        let after = rest[i + name.len()..].chars().next();
        out.push_str(&rest[..i]);
        if before.is_some_and(word) || after.is_some_and(word) {
            out.push_str(name);
        } else {
            out.push_str(new);
        }
        rest = &rest[i + name.len()..];
    }
    out.push_str(rest);
    out
}

/// One definition's text in a file with `name` → `new` as a whole word, the rest of the file as it was: what a merge
/// moved keeps pointing at the one of both kept under a new name (B5 of the release review). `None` when nothing
/// changed.
fn renamed_in(text: &str, kind: &str, def: &str, name: &str, new: &str) -> Option<String> {
    if alone_in(text, kind, def) {
        let t = renamed(text, name, new);
        return (t != text).then_some(t);
    }
    let &(_, list, id_key, _) = kind_of(kind).ok()?;
    let mut doc: Yaml = serde_yaml::from_str(text).ok()?;
    let item = crate::patch::find_item(&mut doc, list, id_key, def)?;
    let was = serde_yaml::to_string(&*item).ok()?;
    let now = renamed(&was, name, new);
    if now == was {
        return None;
    }
    *item = serde_yaml::from_str::<Mapping>(&now).ok()?;
    crate::patch::write_yaml(text, &doc).ok()
}

/// A free file name in a space as its branch has it: `types/order.yaml`, else `types/order-2.yaml` …
fn free(v: &View, taken: &[String], want: &str) -> String {
    let (stem, ext) = want.rsplit_once('.').map(|(s, e)| (s.to_string(), format!(".{}", e))).unwrap_or((want.to_string(), String::new()));
    std::iter::once(want.to_string()).chain((2..200).map(|n| format!("{}-{}{}", stem, n, ext))).find(|f| !taken.contains(f) && v.text(f).is_none()).unwrap_or_else(|| want.to_string())
}

/// Plan the files of a move: (the files at the new home, the files at the old home, each move's own file).
/// `items` are (kind, name as written, file in `from`).
#[allow(clippy::type_complexity)]
fn plan(vf: &View, vt: &View, items: &[(String, String, String)], how: &How, joined: &[String]) -> Result<(Vec<(String, Option<String>)>, Vec<(String, Vec<(String, String)>)>, HashMap<(String, String), String>), String> {
    let mut to_files: Vec<(String, Option<String>)> = Vec::new();
    let mut at: HashMap<(String, String), String> = HashMap::new();
    let pending = |files: &Vec<(String, Option<String>)>| -> HashMap<String, String> {
        let mut p: HashMap<String, String> = vt.draft.as_ref().map(|d| d.pending()).unwrap_or_default();
        for (f, t) in files {
            if let Some(t) = t {
                p.insert(f.clone(), t.clone());
            }
        }
        p
    };
    // by the file they are in, in the order asked
    let mut by_file: Vec<(String, Vec<(String, String)>)> = Vec::new();
    for (kind, name, file) in items {
        match by_file.iter_mut().find(|(f, _)| f == file) {
            Some((_, l)) => l.push((kind.clone(), name.clone())),
            None => by_file.push((file.clone(), vec![(kind.clone(), name.clone())])),
        }
    }
    for (file, list) in &by_file {
        let text = vf.text(file).ok_or_else(|| format!("{} could not be read in {}", file, vf.id))?;
        let whole = list.len() == 1 && alone_in(&text, &list[0].0, &list[0].1);
        for (kind, name) in list {
            let &(_, list_key, id_key, folder) = kind_of(kind)?;
            let new_name = how.renames.get(&(kind.clone(), name.clone())).cloned();
            let item = item_in(&text, kind, name).ok_or_else(|| format!("could not find `{}` inside {}", name, file))?;
            let mut item_yaml = Yaml::Mapping(item);
            if let Some(n) = &new_name {
                let t = renamed(&serde_yaml::to_string(&item_yaml).map_err(|e| e.to_string())?, name, n);
                item_yaml = serde_yaml::from_str(&t).map_err(|e| e.to_string())?;
            }
            let shown = new_name.clone().unwrap_or_else(|| name.clone());
            // the same entity is there: its rows are added to that one's, and the rest of it stays as it is there
            if kind == "entity" && joined.contains(name) {
                let (n, f) = find(&vt.ont, kind, name).ok_or_else(|| format!("{} has no entity {}", vt.id, name))?;
                let before = to_files.iter().find(|(g, _)| *g == f).and_then(|(_, t)| t.clone()).or_else(|| vt.text(&f)).ok_or_else(|| format!("{} could not be read in {}", f, vt.id))?;
                let rows: Vec<Yaml> = item_yaml.get("instances").and_then(|r| r.as_sequence()).cloned().unwrap_or_default();
                let after = crate::patch::edit_item(&before, &f, list_key, id_key, &n, |m| {
                    let mut all: Vec<Yaml> = m.get("instances").and_then(|v| v.as_sequence()).cloned().unwrap_or_default();
                    all.extend(rows);
                    m.insert(Yaml::String("instances".into()), Yaml::Sequence(all));
                    Ok(())
                })?;
                to_files.retain(|(g, _)| *g != f);
                to_files.push((f.clone(), Some(after)));
                at.insert((kind.clone(), name.clone()), f);
                continue;
            }
            // "take theirs": the new home's own definition of the name, replaced where its file has it
            if how.replaces.contains(&(kind.clone(), name.clone())) {
                if let Some((n, f)) = find(&vt.ont, kind, name).filter(|(_, f)| vt.ont.layer_of(f).is_none()) {
                    let before = to_files.iter().find(|(g, _)| *g == f).and_then(|(_, t)| t.clone()).or_else(|| vt.text(&f)).ok_or_else(|| format!("{} could not be read in {}", f, vt.id))?;
                    let item_map = item_yaml.as_mapping().cloned().unwrap_or_default();
                    let after = crate::patch::edit_item(&before, &f, list_key, id_key, &n, |m| {
                        *m = item_map;
                        Ok(())
                    })?;
                    to_files.retain(|(g, _)| *g != f);
                    to_files.push((f.clone(), Some(after)));
                    at.insert((kind.clone(), name.clone()), f);
                    continue;
                }
            }
            // the whole file, comments and all, where it was, when that name is free at the new home; else it joins
            // the file of its kind there (a word the glossary, a guardrail the rules) or gets a file of its own
            if whole && new_name.is_none() && vt.text(file).is_none() && !to_files.iter().any(|(f, _)| f == file) {
                to_files.push((file.clone(), Some(text.clone())));
                at.insert((kind.clone(), name.clone()), file.clone());
                continue;
            }
            if folder.is_empty() {
                // a word or a guardrail joins a file of them the new home has
                let own = |f: &String| vt.ont.layer_of(f).is_none() && !crate::private::under_private(f);
                let existing = to_files.iter().find(|(f, t)| t.as_deref().is_some_and(|t| t.contains(&format!("{}:", list_key))) && own(f)).map(|(f, _)| f.clone()).or_else(|| if kind == "term" { vt.ont.glossary.iter().map(|g| g.file.clone()).find(own) } else { vt.ont.constraints.values().map(|c| c.file.clone()).find(own) });
                let p = pending(&to_files);
                let ws = crate::patch::Workspace { ont: &vt.ont, pending: &p };
                let f = existing.unwrap_or_else(|| ws.made(if kind == "term" { "glossary.yaml" } else { "constraints/rules.yaml" }));
                let (f, t) = crate::patch::append_list_item(&ws, &f, list_key, item_yaml)?;
                to_files.retain(|(g, _)| *g != f);
                to_files.push((f.clone(), Some(t)));
                at.insert((kind.clone(), name.clone()), f);
            } else {
                let slug = snake(&shown).replace('_', "-");
                let taken: Vec<String> = to_files.iter().map(|(f, _)| f.clone()).collect();
                let f = free(vt, &taken, &format!("{}/{}.yaml", folder, slug));
                let t = crate::patch::write_yaml("", &item_yaml)?;
                to_files.push((f.clone(), Some(t)));
                at.insert((kind.clone(), name.clone()), f);
            }
        }
    }
    Ok((to_files, by_file, at))
}

/// The rules in the workspace's other spaces that name one of these definitions of `from` by reference
/// (`defined("from:entity:Order")`): (space, file, rule id, the reference as written, its kind, its name).
#[allow(clippy::type_complexity)]
fn naming(ws: &Ws, draft: &str, from: &str, to: &str, items: &[(String, String, String)]) -> Vec<(String, String, String, String, String, String)> {
    let mut out = Vec::new();
    for (id, _) in ws.own() {
        // the two spaces of the move have their own commits of it: a rule there that names it by reference is left as
        // written (a stub keeps it true)
        if id == from || id == to {
            continue;
        }
        let Ok(v) = View::of(ws, &id, draft) else { continue };
        for c in v.ont.constraints.values() {
            if v.ont.layer_of(&c.file).is_some() {
                continue;
            }
            let Ok(p) = crate::rules::compile(&c.rule) else { continue };
            for (_, arg) in crate::rules::literal_calls(&p, &["defined", "accepted"]) {
                let Some((space, kind, name)) = crate::rules::parse_ref(&arg) else { continue };
                if !space.eq_ignore_ascii_case(from) {
                    continue;
                }
                let hit = items.iter().find(|(k, n, _)| n.eq_ignore_ascii_case(&name) && kind.as_deref().is_none_or(|kk| kk == k.as_str() || (kk == "word" && k == "term")));
                if let Some((k, n, _)) = hit {
                    out.push((id.clone(), c.file.clone(), c.id.clone(), arg.clone(), k.clone(), n.clone()));
                }
            }
        }
    }
    out
}

/// Move `items` (kind, name) from `from` to `to` on `who`'s branch (Part 3). Checked in both spaces; nothing is
/// written when anything is refused. Planned first; then a record of the move in progress, one save for each space,
/// and the person's record, each step safe to run again (`finish`).
pub fn move_defs(ws: &Ws, who: &Who, items: &[(String, String)], from: &str, to: &str, how: &How) -> Result<Done, String> {
    finish(ws, who.draft)?;
    let p = plan_move(ws, who, items, from, to, how)?;
    apply(ws, p)
}

/// What a move would do, without doing it (the page's preview sheet): what moves, what stays as a stub, which rules
/// are pointed, and what it needs moved too when it can't go alone.
pub fn preview(ws: &Ws, who: &Who, items: &[(String, String)], from: &str, to: &str) -> serde_json::Value {
    use serde_json::json;
    match plan_move(ws, who, items, from, to, &How::default()) {
        Ok(p) => json!({
            "ok": true,
            "moves": p.moved.iter().map(moves_json).collect::<Vec<_>>(),
            "kept": p.moved.iter().filter(|m| !m.kept.is_empty()).map(|m| m.kept.clone()).collect::<Vec<_>>(),
            "copied": p.moved.iter().flat_map(|m| m.copied.clone()).collect::<Vec<_>>(),
            "areas": p.moved.iter().filter_map(|m| m.area.as_ref().map(|a| format!("{} in {}", m.renamed.as_deref().unwrap_or(&m.name), a))).collect::<Vec<_>>(),
            "checked": p.moved.iter().filter(|m| m.checked).map(|m| m.name.clone()).collect::<Vec<_>>(),
            "stays": p.held,
            "stubs": p.moved.iter().filter(|m| m.stub).map(|m| m.name.clone()).collect::<Vec<_>>(),
            "pointed": p.pointed.iter().map(|x| format!("{} › {}: {} → {}", x.space, x.rule, x.was, x.now)).chain(p.retargeted.iter().cloned()).collect::<Vec<_>>(),
            "moved_sources": p.moved_sources,
            "words": p.said,
        }),
        Err(e) => {
            // what it links to that stays behind: offered to move with it (`needs_of`)
            if who.refusal(to, "moved into it").is_some() {
                return json!({ "ok": false, "problem": e, "needs": [] });
            }
            needs_of(ws, who, items, from, &e)
        }
    }
}

/// One definition of a plan, as the preview and Look first list it.
fn moves_json(m: &Move) -> serde_json::Value {
    serde_json::json!({ "kind": m.kind, "name": m.name, "stub": m.stub, "with": m.with, "joined": m.joined, "kept": m.kept })
}

/// Plan a move: every file of every space it touches, and its entries, checked; nothing written.
pub fn plan_move(ws: &Ws, who: &Who, items: &[(String, String)], from: &str, to: &str, how: &How) -> Result<Planned, String> {
    let (from, to) = (from.trim(), to.trim());
    if items.is_empty() {
        return Err("say which definitions to move (names: [{kind, name}])".into());
    }
    if from == to {
        return Err(format!("{} is where they are: a move goes to another space", from));
    }
    for id in [from, to] {
        if let Some(no) = who.refusal(id, if id == from { "moved out of it" } else { "moved into it" }) {
            return Err(no);
        }
        ws.dir_of(id)?;
    }
    if super::publish::archived(ws.root, to) {
        return Err(format!("{} is archived: restore it first, or move them somewhere else (nothing was written)", to));
    }
    if let Some((r, _)) = super::load(ws.records, who.draft)? {
        if let Some(m) = r.merges.iter().find(|m| m.from == to) {
            return Err(format!("{} is merged into {} on your branch: move them to {} instead (nothing was written)", to, m.into, m.into));
        }
    }
    let vf = View::of(ws, from, who.draft)?;
    let vt = View::of(ws, to, who.draft)?;
    plan_between(ws, who, items, from, to, &vf, &vt, how)
}

/// A split, checked when an AI sends it (0.4.31), as a move is: its definitions planned into a blank space that is
/// never made, the way `shape::split` moves them into the one it makes. A split that can't go says why at once,
/// never only when a person accepts it. Nothing is written in the workspace: the blank space is a scratch folder
/// outside it, taken away after.
pub fn check_split(ws: &Ws, who: &Who, items: &[(String, String)], from: &str, new_space: &str, as_base: bool) -> Result<(), String> {
    let from = from.trim();
    if items.is_empty() {
        return Err("say which definitions go to the new space (names: [{kind, name}])".into());
    }
    if let Some(no) = who.refusal(from, "split") {
        return Err(no);
    }
    ws.dir_of(from)?;
    let id = crate::spaces::slug(new_space);
    if no_name(ws, who, &id) {
        return Err(format!("`{}` can't be the new space's name: pick another (nothing was written)", id));
    }
    let vf = View::of(ws, from, who.draft)?;
    into_blank(&vf, &id, as_base, |vt| plan_between(ws, who, items, from, &id, &vf, vt, &How { as_base, ..Default::default() }).map(|_| ()))
}

/// Whether a new space can't be called `id`, as far as this person can know (0.4.38): nothing of a name is left, or a
/// space they can open has it. One they can't open sounds like a free name, as in `make_space`: whoever accepts the
/// split hears that it is taken (`shape::split`).
fn no_name(ws: &Ws, who: &Who, id: &str) -> bool {
    if id.is_empty() {
        return true;
    }
    let taken = ws.reg.lock().unwrap_or_else(|e| e.into_inner()).info(id).is_some() || ws.root.join(id).exists();
    taken && (who.role)(id).is_some()
}

/// `then` with a blank space called `id` that is never made: a scratch folder outside the workspace, taken away after.
/// A plan never reads the new home's repository, so the old home's (`vf`'s) stands in for one the blank space hasn't.
fn into_blank<T>(vf: &View, id: &str, as_base: bool, then: impl FnOnce(&View) -> Result<T, String>) -> Result<T, String> {
    let scratch = std::env::temp_dir().join(format!("lorefile-split-check-{}-{}", std::process::id(), super::new_id("s")));
    // removed however the check ends, a panic too; readable by this user alone, as copies of bases may be in it
    struct Gone(std::path::PathBuf);
    impl Drop for Gone {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let _gone = Gone(scratch.clone());
    let dir = scratch.join(id);
    let made = std::fs::create_dir_all(&scratch).and_then(|_| {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&scratch, std::fs::Permissions::from_mode(0o700))?;
        }
        std::fs::create_dir_all(&dir)
    }).and_then(|_| std::fs::write(dir.join("ontology.yaml"), format!("name: {}\nformat: 5\n", id)));
    // a shared base split out builds on what `vf` builds on (0.4.32): those spaces are copied beside the blank one,
    // their definitions' files only, so the check reads them there as it will beside the space when it is made
    let made = made.and_then(|_| {
        if as_base {
            for d in spaces_under(vf) {
                copy_definitions(&d, &scratch.join(d.file_name().unwrap_or_default()))?;
            }
        }
        Ok(())
    });
    let out = made.map_err(|e| e.to_string()).and_then(|_| {
        let ont = crate::edit::compile_many(&dir, &Default::default()).map_err(|e| format!("{:#}", e))?;
        then(&View { id: id.to_string(), dir: dir.clone(), repo: vf.repo.clone(), draft: None, ont })
    });
    let _ = std::fs::remove_dir_all(&scratch);
    out
}

/// The spaces beside `v` it builds on, straight or through another: as its `uses:` names them on its branch.
fn spaces_under(v: &View) -> Vec<std::path::PathBuf> {
    let mut out: Vec<std::path::PathBuf> = Vec::new();
    // as compose reads them: none from a space that reads nothing beside it, none it may not read (reviews of 0.4.32)
    if crate::rules::is_alone(&v.dir) {
        return out;
    }
    for u in uses_of(&v.text(manifest_rel(v)).unwrap_or_default()).unwrap_or_default() {
        let Some(d) = u.get("space").and_then(|s| s.as_str()).and_then(|s| crate::compose::beside(&v.dir, s)).filter(|d| crate::rules::may_read_beside(&v.dir, d)) else { continue };
        for d in std::iter::once(d.clone()).chain(crate::compose::base_dirs(&d)) {
            if d != v.dir && !out.contains(&d) {
                out.push(d);
            }
        }
    }
    out
}

/// The name of a space's manifest on its branch: `ontology.yaml`, or `ontology.yml` when that is the one it has.
fn manifest_rel(v: &View) -> &'static str {
    if v.text("ontology.yaml").is_none() && v.text("ontology.yml").is_some() { "ontology.yml" } else { "ontology.yaml" }
}

/// A space's definitions' files (YAML, outside `data/`, `target/` and folders starting with a dot, and never its
/// `trust.yaml` or `people.yaml`, as compose reads a base), copied to `to`.
fn copy_definitions(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
    for e in walkdir::WalkDir::new(from).into_iter().filter_entry(|e| {
        let n = e.file_name().to_string_lossy();
        e.depth() == 0 || !(n == "data" || n.starts_with('.') || n == "target")
    }) {
        let Ok(e) = e else { continue };
        let ext = e.path().extension().and_then(|x| x.to_str()).unwrap_or("");
        if !e.file_type().is_file() || !(ext == "yaml" || ext == "yml") {
            continue;
        }
        let rel = e.path().strip_prefix(from).unwrap_or(e.path());
        if matches!(rel.to_str(), Some("trust.yaml" | "people.yaml")) {
            continue;
        }
        let at = to.join(rel);
        if let Some(p) = at.parent() {
            std::fs::create_dir_all(p)?;
        }
        std::fs::copy(e.path(), at)?;
    }
    Ok(())
}

/// The most entities `look` lists for one space's picture: the ones that move first.
const LOOK_ENTITIES: usize = 300;

/// What an AI's suggested change of spaces (`move`, `split_space`, `merge_space`) would do, nothing written (0.4.31,
/// "Look first"): the move preview's words (what moves, copied sources, retired stubs, rules pointed), and for each
/// space it touches, before and after: its entities, each marked as coming in, leaving or staying as a retired stub,
/// with the links among them for the picture, and its open questions. A split is planned into a blank space that is
/// never made, as `check_split` does; a merge as its Accept moves what `into` hasn't, the rest waiting for a choice.
/// One that can't go says why and what it needs moved with it, as the preview does.
#[allow(clippy::too_many_arguments)]
pub fn look(ws: &Ws, who: &Who, op: &str, from: &str, to: &str, new_space: &str, items: &[(String, String)], opens: &str, as_base: bool) -> serde_json::Value {
    use serde_json::json;
    let from = from.trim();
    let failed = |e: String, items: &[(String, String)]| -> serde_json::Value {
        let mut j = needs_of(ws, who, items, from, &e);
        j["op"] = json!(op);
        j
    };
    let vf = match View::of(ws, from, who.draft) {
        Ok(v) => v,
        Err(e) => return failed(e, items),
    };
    let done = match op {
        "split_space" => {
            let id = crate::spaces::slug(new_space);
            if no_name(ws, who, &id) {
                return failed(format!("`{}` can't be the new space's name: pick another (nothing was written)", id), items);
            }
            into_blank(&vf, &id, as_base, |vt| {
                let p = plan_between(ws, who, items, from, &id, &vf, vt, &How { as_base, ..Default::default() })?;
                let mut j = looked(&p, &[(&vf, false, false), (vt, true, false)], &[], opens);
                // a shared base split out (0.4.32): said plainly
                if as_base {
                    // what the base builds on itself, from what its save writes
                    let needs = p.steps.iter().filter(|s| s.space == id).flat_map(|s| s.files.iter()).find(|(f, _)| f == "ontology.yaml").and_then(|(_, t)| t.as_deref()).and_then(uses_of).unwrap_or_default();
                    j["builds"] = json!(format!("{} will build on {} and read these through it. Every space built on {} reads what it holds, and so does each of their customer keys.{}", from, id, id, base_builds_words(&id, &needs, false)));
                }
                Ok(j)
            })
        }
        "merge_space" => (|| {
            if who.refusal(from, "merged").is_some() || who.refusal(to, "merged").is_some() {
                return Err(format!("{} can't be merged into {} by you", from, to));
            }
            let vt = View::of(ws, to.trim(), who.draft)?;
            let (mut same, mut go): (Vec<String>, Vec<(String, String)>) = (Vec::new(), Vec::new());
            for (k, n, _) in own(&vf.ont) {
                if find(&vt.ont, &k, &n).is_some() {
                    same.push(format!("{} {}", kind_words(&k), n));
                } else {
                    go.push((k, n));
                }
            }
            let p = if go.is_empty() { Planned::default() } else { plan_move(ws, who, &go, from, to, &How { merge: true, ..Default::default() })? };
            Ok(looked(&p, &[(&vf, false, true), (&vt, false, false)], &same, opens))
        })(),
        _ => plan_move(ws, who, items, from, to, &How::default()).and_then(|p| {
            let vt = View::of(ws, to.trim(), who.draft)?;
            Ok(looked(&p, &[(&vf, false, false), (&vt, false, false)], &[], opens))
        }),
    };
    match done {
        Ok(mut j) => {
            j["op"] = json!(op);
            j
        }
        Err(e) => failed(e, items),
    }
}

/// A move that can't go: why, and what it links to that stays behind, offered to move with it. Nothing of a space the
/// caller can't change is loaded (security review, nit).
fn needs_of(ws: &Ws, who: &Who, items: &[(String, String)], from: &str, e: &str) -> serde_json::Value {
    use serde_json::json;
    if who.refusal(from, "moved out of it").is_some() {
        return json!({ "ok": false, "problem": e, "needs": [] });
    }
    let needs: Vec<serde_json::Value> = View::of(ws, from, who.draft)
        .map(|v| own(&v.ont).into_iter().filter(|(k, n, _)| !items.iter().any(|(ik, inn)| crate::promote::kind_word(ik).map(|x| x.0) == Some(k.as_str()) && inn.eq_ignore_ascii_case(n)) && e.contains(&format!(" {} ", n))).map(|(k, n, _)| json!({ "kind": k, "name": n })).collect())
        .unwrap_or_default();
    json!({ "ok": false, "problem": e, "needs": needs })
}

/// `look`'s answer for a plan: each space `(view, new, archived at Publish)` before and after its steps.
fn looked(p: &Planned, spaces: &[(&View, bool, bool)], same: &[String], opens: &str) -> serde_json::Value {
    use serde_json::json;
    let mut out_spaces = Vec::new();
    for &(v, new, archived) in spaces {
        let files: Vec<(String, Option<String>)> = p.steps.iter().filter(|s| s.space == v.id).flat_map(|s| s.files.clone()).collect();
        let after = if files.is_empty() { None } else { crate::edit::compile_many(&v.dir, &v.with(&files)).ok() };
        let after = after.as_ref().unwrap_or(&v.ont);
        let coming: Vec<String> = p.moved.iter().filter(|m| m.kind == "entity" && m.to == v.id && !m.joined).map(|m| m.renamed.clone().unwrap_or_else(|| m.name.clone())).collect();
        let leaving: Vec<&Move> = p.moved.iter().filter(|m| m.kind == "entity" && m.from == v.id).collect();
        let stub = |n: &str| leaving.iter().any(|m| m.stub && m.name == n);
        let mine = |o: &Ontology, f: &String| o.layer_of(f).is_none();
        let questions = |o: &Ontology| crate::decisions::to_settle(o).len();
        // the entities after: those that come in first, then those that stay; those that leave are drawn going
        let mut ents: Vec<serde_json::Value> = Vec::new();
        let mut add = |name: &str, area: Option<String>, mark: &str, of: Option<String>| {
            if ents.len() < LOOK_ENTITIES {
                ents.push(json!({ "name": name, "area": area, "mark": mark, "kind_of": of }));
            }
        };
        for t in after.types.values().filter(|t| mine(after, &t.file) && coming.contains(&t.name)) {
            add(&t.name, after.domain_of(&t.name), "in", t.parent.clone());
        }
        for m in leaving.iter().filter(|m| !m.stub) {
            let t = v.ont.types.get(&m.name);
            add(&m.name, v.ont.domain_of(&m.name), "out", t.and_then(|t| t.parent.clone()));
        }
        for t in after.types.values().filter(|t| mine(after, &t.file) && !coming.contains(&t.name) && !leaving.iter().any(|m| !m.stub && m.name == t.name)) {
            add(&t.name, after.domain_of(&t.name), if stub(&t.name) { "stub" } else { "" }, t.parent.clone());
        }
        let drawn: std::collections::HashSet<String> = ents.iter().filter_map(|e| e["name"].as_str().map(str::to_string)).collect();
        let links: Vec<serde_json::Value> = after.relationships.iter().filter(|r| drawn.contains(&r.from) && drawn.contains(&r.to)).take(LOOK_ENTITIES).map(|r| json!({ "from": r.from, "to": r.to, "name": r.name })).collect();
        let count = |o: &Ontology| o.types.values().filter(|t| mine(o, &t.file)).count();
        out_spaces.push(json!({
            "id": v.id,
            "new": new,
            "archived": archived,
            "before": { "entities": if new { 0 } else { count(&v.ont) }, "questions": if new { 0 } else { questions(&v.ont) } },
            "after": if archived { json!({ "entities": 0, "questions": 0 }) } else { json!({ "entities": count(after), "questions": questions(after) }) },
            "entities": ents,
            "links": links,
        }));
    }
    json!({
        "ok": true,
        "spaces": out_spaces,
        "moves": p.moved.iter().map(moves_json).collect::<Vec<_>>(),
        "kept": p.moved.iter().filter(|m| !m.kept.is_empty()).map(|m| m.kept.clone()).collect::<Vec<_>>(),
        "copied": p.moved.iter().flat_map(|m| m.copied.clone()).collect::<Vec<_>>(),
        "stubs": p.moved.iter().filter(|m| m.stub).map(|m| m.name.clone()).collect::<Vec<_>>(),
        "stays": p.held,
        "pointed": p.pointed.iter().map(|x| format!("{} › {}: {} → {}", x.space, x.rule, x.was, x.now)).chain(p.retargeted.iter().cloned()).collect::<Vec<_>>(),
        "moved_sources": p.moved_sources,
        "same": same,
        "opens": opens,
        "words": p.said,
    })
}

/// `plan_move` once both spaces are read: the old home `vf`, the new one `vt`.
#[allow(clippy::too_many_arguments)]
fn plan_between(ws: &Ws, who: &Who, items: &[(String, String)], from: &str, to: &str, vf: &View, vt: &View, how: &How) -> Result<Planned, String> {
    // each check of a space reads its bases as the person does: with their branch of each (0.4.33)
    crate::compose::on_branch(who.draft, || plan_between_in(ws, who, items, from, to, vf, vt, how))
}

#[allow(clippy::too_many_arguments)]
fn plan_between_in(ws: &Ws, who: &Who, items: &[(String, String)], from: &str, to: &str, vf: &View, vt: &View, how: &How) -> Result<Planned, String> {
    if let Some(s) = vt.ont.newer_refusal().or_else(|| vf.ont.newer_refusal()) {
        return Err(s);
    }
    // a move up into a space this one builds on is promote's (spec, "Not in this spec"): every space built on the base
    // gets it, and it waits there for a person
    let canon = |d: &std::path::Path| d.canonicalize().unwrap_or_else(|_| d.to_path_buf());
    if crate::compose::base_dirs(&vf.dir).iter().any(|b| canon(b) == canon(&vt.dir)) {
        return Err(format!("{} builds on {}: a definition goes up into a base by promote (Promote to {} on its page, or propose_patch op promote), which every space built on {} then reads. (nothing was written)", from, to, to, to));
    }
    // each definition: found, this space's own, not kept in private/, private only for a caller who may see it
    let private = crate::private::PrivateSet::of(&vf.ont);
    let mut found: Vec<(String, String, String)> = Vec::new();
    // entities whose rows go into the one of their name at the new home (0.4.38)
    let mut joined: Vec<String> = Vec::new();
    // what the change moves by name: a metric that goes with its entity isn't left behind
    let going: Vec<(String, String)> = items.iter().filter_map(|(k, n)| Some((kind_of(k).ok()?.0.to_string(), n.trim().to_string()))).collect();
    for (k, n) in items {
        let &(kind, ..) = kind_of(k)?;
        let (name, file) = find(&vf.ont, kind, n).ok_or_else(|| format!("{} has no {} `{}` (nothing was written)", from, kind_words(kind), n.trim()))?;
        if found.iter().any(|(fk, fname, _)| fk == kind && *fname == name) {
            continue;
        }
        if let Some(base) = vf.ont.layer_of(&file) {
            return Err(format!("the {} {} comes from {}, not from {}: a move takes a space's own definitions (nothing was written)", kind_words(kind), name, base, from));
        }
        if crate::private::under_private(&file) {
            return Err(format!("the {} {} is kept in {}'s private/ folder, which never leaves that computer: move it by hand (nothing was written)", kind_words(kind), name, from));
        }
        if !who.private && private.is_private(private_kind(kind), &name) {
            return Err(format!("the {} {} is private in {}: a person moves it on the page (nothing was written)", kind_words(kind), name, from));
        }
        let at_home = how.renames.get(&(kind.to_string(), name.clone())).cloned().unwrap_or_else(|| name.clone());
        if !how.replaces.contains(&(kind.to_string(), name.clone())) {
            if let Some((there, f)) = find(&vt.ont, kind, &at_home) {
                let whose = vt.ont.layer_of(&f).map(|b| format!(" (from {})", b)).unwrap_or_default();
                // the same entity is kept there: its rows go into it, and nothing is described twice (0.4.38). Only when
                // nothing of this one is lost or changes its meaning on the way (`join_rows`)
                let may = kind == "entity" && !how.merge && !how.as_base;
                match crate::join_rows::stops(&vf.ont, &vt.ont, &name, who.private).filter(|_| may) {
                    None if may => {
                        let list = crate::join_rows::differ(&vf.ont, &vt.ont, &name, who.private, &going);
                        if !list.is_empty() {
                            return Err(format!("{} Settle these first, or give one of them another name. (nothing was written)", crate::join_rows::refusal(from, to, &name, &list)));
                        }
                        joined.push(name.clone());
                    }
                    why => return Err(format!("{} has {} {} already{}{}: rename one first, or merge the spaces and choose (nothing was written)", to, a_kind(kind), there, whose, why.map(|w| format!(", and its rows can't go into that one ({})", w)).unwrap_or_default())),
                }
            }
        }
        found.push((kind.to_string(), name, file));
    }
    // what belongs to them goes with them (B1, B2): links in files of their own, guardrails, words
    let mut with: HashMap<(String, String), String> = HashMap::new();
    if !how.merge {
        for (k, n, f, came) in along(&vf.ont, &found, who.private) {
            if let Some((there, _)) = find(&vt.ont, &k, &n) {
                return Err(format!("{} has {} {} already, which goes with {}: rename one first, or merge the spaces and choose (nothing was written)", to, a_kind(&k), there, came));
            }
            with.insert((k.clone(), n.clone()), came);
            found.push((k, n, f));
        }
    }
    // what would come along stays where something that stays still names it (an action's `checks` naming a
    // guardrail): then it is said, never an error
    let mut held: Vec<String> = Vec::new();
    if !with.is_empty() {
        let before_f = errors(&vf.dir, &vf.with(&[]))?;
        for _ in 0..8 {
            let mut files: Vec<(String, Vec<(String, String)>)> = Vec::new();
            for (k, n, f) in &found {
                match files.iter_mut().find(|(g, _)| g == f) {
                    Some((_, list)) => list.push((k.clone(), n.clone())),
                    None => files.push((f.clone(), vec![(k.clone(), n.clone())])),
                }
            }
            let mut out: Files = Vec::new();
            for (file, list) in &files {
                out.push((file.clone(), take_out_of(&vf.text(file).unwrap_or_default(), file, list, to, &|_: &str, _: &str| false)?));
            }
            let broken = new_errors(&before_f, &errors(&vf.dir, &vf.with(&out))?);
            let named = |n: &str| broken.iter().any(|e| renamed(&e.1, n, "\u{0}") != e.1);
            let stay: Vec<(String, String)> = found.iter().filter(|(k, n, _)| with.contains_key(&(k.clone(), n.clone())) && named(n)).map(|(k, n, _)| (k.clone(), n.clone())).collect();
            if stay.is_empty() {
                break;
            }
            for (k, n) in stay {
                found.retain(|(fk, fname, _)| !(*fk == k && *fname == n));
                with.remove(&(k, n.clone()));
                held.push(n);
            }
        }
    }
    let id = super::new_id("m");
    let head = vf.repo.head()?;
    // what a change on main is measured from: main as this branch has the definition, which is where the branch began
    // when it changed that file since and main moved on (what main added there isn't in what moves)
    let base_of = |file: &str| vf.draft.as_ref().filter(|d| d.files.iter().any(|(f, _)| f == file)).map(|d| d.base.clone()).unwrap_or_else(|| head.clone());
    let (mut to_files, by_file, at) = plan(vf, vt, &found, how, &joined)?;
    // keep both, renamed: what this merge moved before follows the new name, in the same save (so taking the choice
    // back takes this back too)
    if how.merge && !how.renames.is_empty() {
        if let Some((r, _)) = super::load(ws.records, who.draft)? {
            for m in r.moves.iter().filter(|m| m.merge && m.from == from && m.to == to && !m.to_file.is_empty()) {
                if found.iter().any(|(k, n, _)| *k == m.kind && *n == m.name) {
                    continue;
                }
                let Some(mut text) = to_files.iter().find(|(f, _)| *f == m.to_file).and_then(|(_, t)| t.clone()).or_else(|| vt.text(&m.to_file)) else { continue };
                let mut changed = false;
                for ((_, old), new) in &how.renames {
                    if let Some(t) = renamed_in(&text, &m.kind, m.new_name(), old, new) {
                        text = t;
                        changed = true;
                    }
                }
                if changed {
                    to_files.retain(|(f, _)| *f != m.to_file);
                    to_files.push((m.to_file.clone(), Some(text)));
                }
            }
        }
    }
    // a source a moved definition reads, which the new home hasn't: copied there (B6); it stays where it was too
    let mut copied: Vec<String> = Vec::new();
    let before_t = errors(&vt.dir, &vt.with(&[]))?;
    // a merge brings every source of the space's own that the other hasn't; a move, those its definitions read
    if how.merge {
        let private = crate::private::PrivateSet::of(&vf.ont);
        for s in vf.ont.sources.values().filter(|s| vf.ont.layer_of(&s.file).is_none() && !crate::private::under_private(&s.file) && (who.private || !private.is_private(crate::private::Kind::Source, &s.connection))) {
            if !vt.ont.sources.contains_key(&s.connection) && copy_source(vf, vt, &mut to_files, &s.connection)? {
                copied.push(s.connection.clone());
            }
        }
    }
    for _ in 0..8 {
        let after = errors(&vt.dir, &vt.with(&to_files))?;
        let wanted: Vec<String> = new_errors(&before_t, &after).iter().filter(|e| e.0 == "E008").filter_map(|e| unknown_connection(&e.1)).filter(|c| !copied.contains(c)).collect();
        let Some(conn) = wanted.first().cloned() else { break };
        if !copy_source(vf, vt, &mut to_files, &conn)? {
            break;
        }
        copied.push(conn);
    }
    // an entity keeps its area (S17): the new home gets an area of that name (its description copied), with the entity
    // listed where the old home listed it, or in its sub-area, which its own file names and which moves with it
    let mut area_of: HashMap<String, String> = HashMap::new();
    let sep = crate::schema::AREA_SEP;
    let mut by_area: Vec<(String, Vec<String>, Vec<String>)> = Vec::new();
    for (k, n, _) in found.iter().filter(|(k, n, _)| k == "entity" && !joined.contains(n)) {
        let Some(path) = vf.ont.domain_of(n).filter(|a| !a.trim().is_empty()) else { continue };
        let (top, sub) = match path.split_once(sep) {
            Some((t, s)) => (t.to_string(), Some(s.to_string())),
            None => (path.clone(), None),
        };
        if !vf.ont.manifest.domains.iter().any(|d| d.name == top) {
            continue;
        }
        let at_home = how.renames.get(&(k.clone(), n.clone())).cloned().unwrap_or_else(|| n.clone());
        let at = match by_area.iter().position(|(a, ..)| *a == top) {
            Some(i) => i,
            None => {
                by_area.push((top.clone(), Vec::new(), Vec::new()));
                by_area.len() - 1
            }
        };
        if vf.ont.manifest.domains.iter().any(|d| d.types.contains(n)) {
            by_area[at].1.push(at_home);
        }
        if let Some(s) = sub {
            if !by_area[at].2.contains(&s) {
                by_area[at].2.push(s);
            }
        }
        area_of.insert(n.clone(), path);
    }
    for (top, listed, subs) in &by_area {
        let Some(area) = vf.ont.manifest.domains.iter().find(|d| d.name == *top) else { continue };
        let man = to_files.iter().find(|(f, _)| f == "ontology.yaml").and_then(|(_, t)| t.clone()).or_else(|| vt.text("ontology.yaml")).unwrap_or_default();
        let now = crate::edit::compile_many(&vt.dir, &vt.with(&to_files)).map_err(|e| format!("{} does not load with them: {:#}", to, e))?;
        if let Some(t) = crate::patch::with_area(&now, &man, area, listed, subs) {
            to_files.retain(|(f, _)| f != "ontology.yaml");
            to_files.push(("ontology.yaml".into(), Some(t)));
        }
    }
    // a shared base split out (0.4.32, reviews) builds on those of the old space's bases that what moves needs, and no
    // other: a base the old space builds on for its own definitions (a customer's own, an internal one) never reaches
    // every space built on the new one. Each `{{param}}` what moves names that the old space declares is declared in
    // the base, with a default that names nobody, so the base validates alone; the old space's value still fills it.
    let mut base_needs: Vec<Yaml> = Vec::new();
    if how.as_base {
        let old_text = vf.text(manifest_rel(vf)).unwrap_or_default();
        let all = uses_of(&old_text).unwrap_or_default();
        let declared = params_of(&old_text);
        // `{{p}}`, `{{ p }}` too (0.4.33)
        let names_param = |t: &str, p: &str| t.match_indices("{{").any(|(i, _)| t[i + 2..].split("}}").next().is_some_and(|inner| inner.trim() == p));
        let named: Vec<String> = declared.iter().filter(|p| to_files.iter().any(|(f, t)| f != "ontology.yaml" && t.as_deref().is_some_and(|t| names_param(t, p)))).cloned().collect();
        let laid = |files: &Files, uses: &[Yaml]| -> Files {
            let mut files = files.clone();
            let man = files.iter().find(|(f, _)| f == "ontology.yaml").and_then(|(_, t)| t.clone()).or_else(|| vt.text("ontology.yaml")).unwrap_or_default();
            let mut t = crate::patch::with_top_key(&man, "uses", (!uses.is_empty()).then(|| Yaml::Sequence(uses.to_vec())).as_ref());
            if !named.is_empty() {
                let mut ps = Mapping::new();
                for p in &named {
                    let mut one = Mapping::new();
                    one.insert(Yaml::String("description".into()), Yaml::String("Set by each space built on this one.".into()));
                    one.insert(Yaml::String("default".into()), Yaml::String(format!("<{}>", p)));
                    ps.insert(Yaml::String(p.clone()), Yaml::Mapping(one));
                }
                t = crate::patch::with_top_key(&t, "params", Some(&Yaml::Mapping(ps)));
            }
            files.retain(|(f, _)| f != "ontology.yaml");
            files.push(("ontology.yaml".into(), Some(t)));
            files
        };
        if !all.is_empty() {
            // what each base brings that what moves needs: the base checked without it has errors it hasn't with all
            let full = errors(&vt.dir, &vt.with(&laid(&to_files, &all)))?;
            for (i, u) in all.iter().enumerate() {
                let rest: Vec<Yaml> = all.iter().enumerate().filter(|(j, _)| *j != i).map(|(_, u)| u.clone()).collect();
                if !new_errors(&full, &errors(&vt.dir, &vt.with(&laid(&to_files, &rest)))?).is_empty() {
                    base_needs.push(u.clone());
                }
            }
            // two bases that each bring what is needed: neither alone is needed. They are added in their listed order,
            // each only if it resolves something, so a base that brings nothing needed (a customer's own) never comes
            // along (reviews of 0.4.32)
            let mut left = new_errors(&full, &errors(&vt.dir, &vt.with(&laid(&to_files, &base_needs)))?).len();
            for u in &all {
                if left == 0 {
                    break;
                }
                if base_needs.contains(u) {
                    continue;
                }
                let mut trial = base_needs.clone();
                trial.push(u.clone());
                trial.sort_by_key(|x| all.iter().position(|y| y == x));
                let now = new_errors(&full, &errors(&vt.dir, &vt.with(&laid(&to_files, &trial)))?).len();
                if now < left {
                    base_needs = trial;
                    left = now;
                }
            }
        }
        let internal = crate::workspace::internal(ws.root).unwrap_or_default();
        for u in &base_needs {
            let label = use_label(u);
            // internal itself, or through a space it builds on (0.4.33)
            let reads_internal = |s: &str| internal.iter().any(|i| i == s) || crate::workspace::reads_internal(ws.root, s).ok().flatten().is_some();
            if u.get("space").and_then(|s| s.as_str()).is_some_and(|s| reads_internal(s.trim())) {
                return Err(format!("In {}, after the move: it would build on {}, which is internal, since what moves needs it, and no customer key reads a space built on an internal one. Leave what needs {} in {}, or split without it. (nothing was written)", to, label, label, from));
            }
            // a base's own bases are filled with its own params: one the old space gives a value would be read with
            // its default instead, here and in the old space through the base
            let theirs = params_of(&used_manifest(&vf.dir, u));
            let given: Vec<&String> = theirs.iter().filter(|p| declared.contains(p)).collect();
            if !given.is_empty() {
                return Err(format!("In {}, after the move: it would build on {}, which what moves needs, and read it with {}'s own default for {}, not {}'s value. Leave what needs {} in {}, or split without it. (nothing was written)", to, label, label, given.iter().map(|p| format!("`{}`", p)).collect::<Vec<_>>().join(", "), from, label, from));
            }
        }
        // a definition two bases bring, which a base the old space keeps wins today, would be read from the one that
        // moves under the new base instead, since that base comes first: said, never done quietly (0.4.33)
        for o in vf.ont.overrides.iter().filter(|o| o.between_bases) {
            let winner = vf.ont.layer_of(&o.file).map(|l| vf.ont.listed_base(&l)).unwrap_or_default();
            let shadowed = vf.ont.listed_base(&o.from);
            let moves_under = base_needs.iter().any(|u| use_key(u) == shadowed);
            let stays = all.iter().any(|u| use_key(u) == winner) && !base_needs.iter().any(|u| use_key(u) == winner);
            if moves_under && stays {
                let name = o.name.split('=').next().unwrap_or(&o.name);
                return Err(format!("In {}, after the move: {} reads the {} {} from {} today, and would read {}'s instead, since {} would come first, through {}. Write the {} {} in {} itself, or split without what needs {}. (nothing was written)", to, from, o.kind, name, winner, shadowed, shadowed, to, o.kind, name, from, shadowed));
            }
        }
        to_files = laid(&to_files, &base_needs);
    }
    // the new home checks with them
    let after_t = errors(&vt.dir, &vt.with(&to_files))?;
    let bad = new_errors(&before_t, &after_t);
    if let Some(e) = bad.first() {
        let hint = own(&vf.ont)
            .into_iter()
            .filter(|(k, n, _)| !found.iter().any(|(fk, fname, _)| fk == k && fname == n))
            .find(|(_, n, _)| e.1.contains(n.as_str()))
            .map(|(k, n, _)| format!(" {} stays in {}: move the {} {} too{}.", n, from, kind_words(&k), n, if how.as_base { " (a base can't read a space built on it)" } else { "" }))
            .unwrap_or_default();
        return Err(format!("In {}, after the move: {} {}.{} (nothing was written)", to, e.0, e.1.trim_end_matches('.'), hint));
    }
    // whether the old home's people may read the new home's name in what stays there (its stub, its History), and the
    // new home's people the old one's (security review, S6)
    let (to_named, from_named) = (opens_both(ws, who, from, to), opens_both(ws, who, to, from));
    // the rules elsewhere that name them, and the spaces built on `from`: what a stub keeps working
    let names = naming(ws, who.draft, from, to, &found);
    let built_on = !crate::compose::built_on(&vf.dir).is_empty();
    let unseen: Vec<(String, String)> = names.iter().filter(|(s, ..)| !who.may(s)).map(|(_, _, _, _, k, n)| (k.clone(), n.clone())).collect();
    // the old home without them, or with stubs where something there still names them
    let mut from_files: Vec<(String, Option<String>)> = Vec::new();
    let mut stubs: Vec<(String, String)> = Vec::new();
    // retired definitions here pointed at the new home, and sources moved instead of copied (0.4.31)
    let mut retargeted: Vec<String> = Vec::new();
    let mut moved_sources: Vec<String> = Vec::new();
    if !how.merge {
        let none = |_: &str, _: &str| false;
        let outs = |stub: &dyn Fn(&str, &str) -> bool| -> Result<Vec<(String, Option<String>)>, String> {
            let mut out = Vec::new();
            for (file, list) in &by_file {
                let text = vf.text(file).unwrap_or_default();
                out.push((file.clone(), take_out_naming(&text, file, list, to_named.then_some(to), stub)?));
            }
            // an entity that leaves is taken off this space's area lists; one that stays as a stub keeps its place (S17)
            let gone: Vec<String> = found.iter().filter(|(k, n, _)| k == "entity" && !stub(k, n)).map(|(_, n, _)| n.clone()).collect();
            if !gone.is_empty() {
                // the space's manifest by its own name, `ontology.yml` too (0.4.33)
                let rel = manifest_rel(vf);
                let man = out.iter().find(|(f, _)| f == rel).and_then(|(_, t)| t.clone()).or_else(|| vf.text(rel)).unwrap_or_default();
                if let Some(t) = crate::patch::unlisted(&vf.ont, &man, &gone) {
                    out.retain(|(f, _)| f != rel);
                    out.push((rel.into(), Some(t)));
                }
            }
            Ok(out)
        };
        let before_f = errors(&vf.dir, &vf.with(&[]))?;
        // a shared base split out (0.4.32): the old space builds on the new one, first, and reads what moved through
        // it. It is checked with the base as it will be when the base is a space beside it (accepting it); a plan into
        // a blank space that is never made (when an AI sends it, Look first) can't, and the base's own check stands
        // in, as the old space then reads the same definitions it did
        let with_base = |files: &[(String, Option<String>)], to_files: &[(String, Option<String>)]| -> Result<Vec<(String, String, String)>, String> {
            if !how.as_base {
                return errors(&vf.dir, &vf.with(files));
            }
            if crate::compose::beside(&vf.dir, to).is_none() {
                return Ok(before_f.clone());
            }
            crate::compose::as_if(&vt.dir, &vt.with(to_files), || errors(&vf.dir, &vf.with(files)))
        };
        let builds_on = |mut files: Vec<(String, Option<String>)>| -> Vec<(String, Option<String>)> {
            if how.as_base {
                let rel = manifest_rel(vf);
                let man = files.iter().find(|(f, _)| f == rel).and_then(|(_, t)| t.clone()).or_else(|| vf.text(rel)).unwrap_or_default();
                let mut uses = vec![Yaml::Mapping(Mapping::from_iter([(Yaml::String("space".into()), Yaml::String(to.to_string()))]))];
                // what the base now brings is read through it, once (two copies would shadow each other, W147)
                uses.extend(uses_of(&man).unwrap_or_default().into_iter().filter(|u| !base_needs.contains(u)));
                files.retain(|(f, _)| f != rel);
                files.push((rel.into(), Some(crate::patch::with_top_key(&man, "uses", Some(&Yaml::Sequence(uses))))));
            }
            files
        };
        let plain = builds_on(outs(&none)?);
        let after_f = with_base(&plain, &to_files)?;
        let broken = new_errors(&before_f, &after_f);
        // a stub for what is still named in `from` (an error without it), for everything when a space builds on
        // `from`, and for what a rule the person can't change names; never for what goes to a base it builds on
        let keep = |k: &str, n: &str| !how.as_base && stubbable(k) && (built_on || unseen.iter().any(|(uk, un)| uk == k && un == n) || broken.iter().any(|e| e.1.contains(n)));
        from_files = if how.as_base || (broken.is_empty() && !built_on && unseen.is_empty()) { plain } else { builds_on(outs(&keep)?) };
        let after_s = with_base(&from_files, &to_files)?;
        if let Some(e) = new_errors(&before_f, &after_s).first() {
            if e.0 == "E000" {
                return Err(format!("{} would have no entity left, and a space needs one: merge {} into {} instead, or keep an entity in {}. (nothing was written)", from, from, to, from));
            }
            return Err(format!("In {}, without them: {} {}. Move what needs them too. (nothing was written)", from, e.0, e.1.trim_end_matches('.')));
        }
        for (k, n, _) in &found {
            if stubbable(k) && keep(k, n) {
                stubs.push((k.clone(), n.clone()));
            }
        }
        // a retired definition that stays and names one that leaves (`retired: use:`) is pointed at its new home, the
        // way a stub names it (0.4.31): left as it was it would name nothing here (W163, a warning the check above
        // doesn't count)
        for r in crate::retired::all(&vf.ont) {
            use crate::retired::What;
            let Some(wanted) = r.retired.successor.as_deref().map(str::trim).filter(|w| !w.is_empty() && !w.contains(':')) else { continue };
            let kind = match r.what {
                What::Entity => "entity",
                What::Metric => "metric",
                What::Word => "term",
                What::Action => "action",
                What::Function => "function",
                _ => continue,
            };
            // never a file kept in private/ (it never leaves this computer) or a base's, and the new home named only to
            // whoever opens it too (`to_named`, as a stub names it): otherwise it is left as written (0.4.31 reviews)
            // nor when what it names is read here through a shared base split out (0.4.32): it still names it
            if how.as_base || !to_named || crate::private::under_private(&r.file) || vf.ont.layer_of(&r.file).is_some() {
                continue;
            }
            if found.iter().any(|(k, n, _)| k == kind && n.eq_ignore_ascii_case(&r.name)) || from_files.iter().any(|(f, t)| *f == r.file && t.is_none()) {
                continue;
            }
            let Some((_, gone, _)) = found.iter().find(|(k, n, _)| k == kind && n.eq_ignore_ascii_case(wanted)) else { continue };
            if stubs.iter().any(|(k, n)| k == kind && n == gone) {
                continue;
            }
            let at_home = how.renames.get(&(kind.to_string(), gone.clone())).cloned().unwrap_or_else(|| gone.clone());
            let now = reference(to, kind, &at_home);
            let text = from_files.iter().find(|(f, _)| *f == r.file).and_then(|(_, t)| t.clone()).or_else(|| vf.text(&r.file));
            if let Some(t) = text.and_then(|t| retarget_use(&t, wanted, &now)) {
                from_files.retain(|(f, _)| *f != r.file);
                from_files.push((r.file.clone(), Some(t)));
                retargeted.push(format!("the retired {} {}: use {} → {}", kind_words(kind), r.name, wanted, now));
            }
        }
        // a source copied there for what moved (B6): moved instead when nothing left here reads it, its open questions
        // with it; copied without them when both still read it, so each is asked once, here (0.4.31)
        for conn in copied.clone() {
            let Some((file, _)) = source_in(vf, &conn) else { continue };
            // a source kept in private/ or a base's stays where it is, copied as before (0.4.31 reviews)
            if crate::private::under_private(&file) || vf.ont.layer_of(&file).is_some() {
                continue;
            }
            let current = from_files.iter().find(|(f, _)| *f == file).and_then(|(_, t)| t.clone()).or_else(|| vf.text(&file)).unwrap_or_default();
            let mut trial = from_files.clone();
            trial.retain(|(f, _)| *f != file);
            trial.push((file.clone(), take_source_out(&current, &file, &conn)?));
            // checked with the base in place for a shared base split out (0.4.32): this space reads the source through it
            if new_errors(&before_f, &with_base(&trial, &to_files)?).is_empty() {
                from_files = trial;
                copied.retain(|c| *c != conn);
                moved_sources.push(conn);
            } else {
                for (_, t) in to_files.iter_mut() {
                    if let Some(stripped) = t.as_deref().filter(|t| t.contains(conn.as_str())).and_then(|t| without_open(t, &conn)) {
                        *t = Some(stripped);
                    }
                }
            }
        }
    }
    // the rules the person may change, pointed at the new home on their branch
    let mut pointed: Vec<Pointed> = Vec::new();
    let mut point_files: Vec<(String, Files)> = Vec::new();
    for (space, file, rule, was, kind, name) in names.iter().filter(|(s, ..)| who.may(s)) {
        let new_name = how.renames.get(&(kind.clone(), name.clone())).cloned().unwrap_or_else(|| name.clone());
        let now = reference(to, kind, &new_name);
        let Ok(v) = View::of(ws, space, who.draft) else { continue };
        let entry = match point_files.iter_mut().find(|(s, _)| s == space) {
            Some(e) => e,
            None => {
                point_files.push((space.clone(), Vec::new()));
                point_files.last_mut().expect("just pushed")
            }
        };
        let current = entry.1.iter().find(|(f, _)| f == file).and_then(|(_, t)| t.clone()).or_else(|| v.text(file)).unwrap_or_default();
        if !current.contains(was.as_str()) {
            continue;
        }
        let changed = current.replace(was.as_str(), &now);
        entry.1.retain(|(f, _)| f != file);
        entry.1.push((file.clone(), Some(changed)));
        pointed.push(Pointed { space: space.clone(), file: file.clone(), rule: rule.clone(), was: was.clone(), now, move_id: id.clone(), save: String::new() });
    }
    // the steps: the new home first, then the old one, then the rules pointed; one save each
    let names_words = |list: &[(String, String, String)]| list.iter().map(|(k, n, _)| format!("{} {}", kind_words(k), n)).collect::<Vec<_>>().join(", ");
    let what = names_words(&found);
    let trailer = format!("{}: {}", TRAILER, id);
    let mut steps: Vec<Step> = Vec::new();
    let subject_in = format!("Moved in: {} from {}", what, if from_named { from } else { "another space" });
    steps.push(Step { space: to.to_string(), what: "in".into(), message: format!("{}\n\n{}", subject_in, trailer), subject: subject_in, files: to_files });
    if !from_files.is_empty() {
        let subject_out = format!("Moved out: {} to {}", what, if to_named { to } else { "another space" });
        steps.push(Step { space: from.to_string(), what: "out".into(), message: format!("{}\n\n{}", subject_out, trailer), subject: subject_out, files: from_files });
    }
    for (space, files) in point_files {
        let subject = format!("Pointed at the new home: {} is in {} now", what, to);
        steps.push(Step { space, what: "point".into(), message: format!("{}\n\n{}", subject, trailer), subject, files });
    }
    let at_now = crate::proposals::now();
    let moved: Vec<Move> = found
        .iter()
        .enumerate()
        .map(|(i, (k, n, f))| Move {
            id: id.clone(),
            kind: k.clone(),
            name: n.clone(),
            from: from.to_string(),
            to: to.to_string(),
            file: f.clone(),
            to_file: at.get(&(k.clone(), n.clone())).cloned().unwrap_or_default(),
            renamed: how.renames.get(&(k.clone(), n.clone())).cloned(),
            replaces: how.replaces.contains(&(k.clone(), n.clone())),
            stub: stubs.contains(&(k.clone(), n.clone())),
            merge: how.merge,
            by: who.by.to_string(),
            at: at_now.clone(),
            in_save: String::new(),
            out_save: String::new(),
            base: base_of(f),
            with: with.get(&(k.clone(), n.clone())).cloned(),
            copied: if i == 0 { copied.clone() } else { Vec::new() },
            area: if k == "entity" { area_of.get(n).cloned() } else { None },
            checked: !(k == "entity" && joined.contains(n)) && vf.ont.grade_of(trust_kind(k), n).grade == Some(crate::schema::Grade::Checked),
            joined: k == "entity" && joined.contains(n),
            rows: if k == "entity" && joined.contains(n) { crate::join_rows::row_names(&vf.ont, n) } else { Vec::new() },
            kept: if k == "entity" && joined.contains(n) { crate::join_rows::kept(&vf.ont, &vt.ont, n, to) } else { String::new() },
        })
        .collect();
    let stub_words = if stubs.is_empty() { String::new() } else { format!("; {} stay{} in {} as {}, since something still names {}", stubs.iter().map(|(_, n)| n.as_str()).collect::<Vec<_>>().join(", "), if stubs.len() == 1 { "s" } else { "" }, from, if stubs.len() == 1 { "a retired stub" } else { "retired stubs" }, if stubs.len() == 1 { "it" } else { "them" }) };
    let point_words = match (pointed.is_empty(), retargeted.is_empty()) {
        (true, true) => String::new(),
        (false, true) => format!("; {} pointed at the new home", count(pointed.len(), "rule")),
        (true, false) => format!("; {} in {} pointed at the new home", count(retargeted.len(), "retired definition"), from),
        (false, false) => format!("; {}, and {} in {}, pointed at the new home", count(pointed.len(), "rule"), count(retargeted.len(), "retired definition"), from),
    };
    // in the order they were found, which is the order the preview and the card show
    let came: Vec<&str> = found.iter().filter(|(k, n, _)| with.contains_key(&(k.clone(), n.clone()))).map(|(_, n, _)| n.as_str()).collect();
    let mut owners: Vec<&str> = Vec::new();
    for o in found.iter().filter_map(|(k, n, _)| with.get(&(k.clone(), n.clone())).map(|s| s.as_str())) {
        if !owners.contains(&o) {
            owners.push(o);
        }
    }
    let along_words = if came.is_empty() { String::new() } else { format!("; {} came with {}", came.join(", "), owners.join(", ")) };
    let mut copy_words = if copied.is_empty() { String::new() } else { format!("; the source{} {} {} copied into {} and kept in {} too", if copied.len() == 1 { "" } else { "s" }, copied.join(", "), if copied.len() == 1 { "is" } else { "are" }, to, from) };
    if !moved_sources.is_empty() {
        copy_words.push_str(&format!("; the source{} {} {} moved to {} with {}, since nothing left in {} reads {}", if moved_sources.len() == 1 { "" } else { "s" }, moved_sources.join(", "), if moved_sources.len() == 1 { "is" } else { "are" }, to, if moved_sources.len() == 1 { "it" } else { "them" }, from, if moved_sources.len() == 1 { "it" } else { "them" }));
    }
    let held_words = if held.is_empty() { String::new() } else { format!("; {} stay{} in {}, since something there still names {}", held.join(", "), if held.len() == 1 { "s" } else { "" }, from, if held.len() == 1 { "it" } else { "them" }) };
    let checked: Vec<&str> = moved.iter().filter(|m| m.checked).map(|m| m.name.as_str()).collect();
    let checked_words = if checked.is_empty() { String::new() } else { format!("; {} {} checked against {}'s data: in {} {} graded again at Publish, and checked there again", checked.join(", "), if checked.len() == 1 { "was" } else { "were" }, from, to, if checked.len() == 1 { "it is" } else { "they are" }) };
    let one = found.len() == 1;
    // what stays behind is said with it: whose words are kept
    let kept: String = moved.iter().filter(|m| !m.kept.is_empty()).map(|m| format!("; {}", m.kept)).collect();
    let join_words = if joined.is_empty() { String::new() } else { format!("; {} had {} already, so {} rows went into {}{}", to, joined.join(", "), if joined.len() == 1 { "its" } else { "their" }, if joined.len() == 1 { "that one" } else { "those" }, kept) };
    let said = format!("Moved {} from {} to {} on your branch{}{}{}{}{}{}{}. Your AIs read {} in {} now; everyone else reads main until you publish.{}", if one { what.clone() } else { count(found.len(), "definition") }, from, to, join_words, along_words, held_words, copy_words, stub_words, point_words, checked_words, if one { "it" } else { "them" }, to, if how.as_base { format!("{} {}", base_builds_words(to, &base_needs, true), publish_to_finish(from, to)) } else { String::new() });
    Ok(Planned { version: super::VERSION, draft: who.draft.to_string(), person: who.person.to_string(), by: who.by.to_string(), id, steps, moved, pointed, said, held, retargeted, moved_sources })
}

/// A move planned, as the record of a move in progress keeps it (`workspace-moving-<draft>.json`): what each space's
/// save writes, and the entries the person's record gets once every save is in.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Planned {
    pub version: u32,
    pub draft: String,
    pub person: String,
    pub by: String,
    pub id: String,
    pub steps: Vec<Step>,
    pub moved: Vec<Move>,
    pub pointed: Vec<Pointed>,
    pub said: String,
    /// What would have come along and stays, since something that stays still names it (an action's `checks`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub held: Vec<String>,
    /// Retired definitions of the old home whose `use:` named what moves, pointed at its new home (0.4.31).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub retargeted: Vec<String>,
    /// Sources moved with what reads them, since nothing left in the old home reads them (0.4.31).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub moved_sources: Vec<String>,
}

/// One space's part of a move: one commit on the person's branch there.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    pub space: String,
    /// `in`, `out` or `point`.
    pub what: String,
    pub subject: String,
    pub message: String,
    pub files: Files,
}

/// The record of a person's move in progress.
pub fn moving_name(draft: &str) -> String {
    format!("moving-{}", super::name_of(draft).trim_start_matches("branch-"))
}

/// Do a planned move: the move in progress kept where any server finds it, then one save for each space, then the
/// person's record (`finish`).
fn apply(ws: &Ws, p: Planned) -> Result<Done, String> {
    let name = moving_name(&p.draft);
    let text = serde_json::to_string_pretty(&p).map_err(|e| e.to_string())? + "\n";
    ws.save(|| match ws.records.write(&name, &text, None) {
        Ok(_) => Ok(()),
        Err(super::records::Swap::Moved) => Err("another move of yours is under way: wait a moment and look again".into()),
        Err(super::records::Swap::Failed(e)) => Err(e),
    })?;
    finish(ws, &p.draft)?;
    let r = super::load(ws.records, &p.draft)?.map(|(r, _)| r).unwrap_or_default();
    let moved: Vec<Move> = r.moves.iter().filter(|m| m.id == p.id).cloned().collect();
    let pointed: Vec<Pointed> = r.pointed.iter().filter(|x| x.move_id == p.id).cloned().collect();
    Ok(Done { id: p.id, moved, pointed, said: p.said })
}

/// Finish a person's move in progress, when there is one: each space's save that isn't in yet (found by its
/// `Lorefile-Move:` line), then the record. Run first by every change of structure of theirs and by Publish, so a
/// server that stopped half way leaves nothing half done. A step refused takes the saves made back out.
pub fn finish(ws: &Ws, draft: &str) -> Result<(), String> {
    let name = moving_name(draft);
    let Some((text, _)) = ws.records.read(&name)? else { return Ok(()) };
    let p: Planned = serde_json::from_str(&text).map_err(|e| format!("the move in progress could not be read: {}", e))?;
    let mut made: Vec<(String, String, String)> = Vec::new(); // (space, what, commit)
    for st in &p.steps {
        let mut c: Option<String> = None;
        let done = ws.save(|| {
            let (_, repo) = ws.repo_of(&st.space)?;
            if let Some(was) = super::committed(&repo, &p.draft, &p.id, &st.subject)? {
                c = Some(was);
                return Ok(());
            }
            c = Some(super::commit_in(&repo, &p.draft, &st.files, &p.by, &st.message)?.1);
            Ok(())
        });
        match (done, c) {
            (Ok(()), Some(c)) => made.push((st.space.clone(), st.what.clone(), c)),
            (r, _) => {
                let e = r.err().unwrap_or_else(|| "a step of the move was not saved".to_string());
                // what went in goes back out, the latest first; the move in progress goes
                for (space, _, commit) in made.iter().rev() {
                    let _ = ws.save(|| take_back(ws, &p.draft, space, commit, &p.by));
                }
                let _ = ws.save(|| match ws.records.read(&name)? {
                    Some((_, v)) => ws.records.remove(&name, &v).map_err(|e| e.to_string()),
                    None => Ok(()),
                });
                return Err(e);
            }
        }
    }
    let save_of = |what: &str| made.iter().find(|(_, w, _)| w == what).map(|(_, _, c)| crate::mine::id_of(c)).unwrap_or_default();
    let (in_save, out_save) = (save_of("in"), save_of("out"));
    ws.save(|| {
        let mut moved = p.moved.clone();
        for m in moved.iter_mut() {
            m.in_save = in_save.clone();
            m.out_save = out_save.clone();
        }
        let mut pointed = p.pointed.clone();
        for x in pointed.iter_mut() {
            x.save = made.iter().find(|(s, w, _)| *s == x.space && w == "point").map(|(_, _, c)| crate::mine::id_of(c)).unwrap_or_default();
        }
        super::change(ws.records, &p.draft, &p.person, |r| {
            if !r.moves.iter().any(|m| m.id == p.id) {
                r.moves.extend(moved.iter().cloned());
                r.pointed.extend(pointed.iter().cloned());
            }
            r.not_now = None;
            Ok(())
        })?;
        match ws.records.read(&name)? {
            Some((_, v)) => ws.records.remove(&name, &v).map_err(|e| e.to_string()),
            None => Ok(()),
        }
    })
}

/// Take a save of a move back out of the person's branch in one space (a revert, as Take out makes it).
fn take_back(ws: &Ws, draft: &str, space: &str, commit: &str, by: &str) -> Result<(), String> {
    let (_, repo) = ws.repo_of(space)?;
    let Some(d) = crate::branch::draft(&repo, draft)? else { return Ok(()) };
    let id = crate::mine::id_of(commit);
    let all = crate::mine::saves(&repo, &d)?;
    if all.iter().any(|s| s.id == id && s.live()) {
        crate::mine::take_out(&repo, &d, &id, by)?;
    }
    Ok(())
}

pub(crate) fn private_kind(kind: &str) -> crate::private::Kind {
    use crate::private::Kind;
    match kind {
        "entity" => Kind::Entity,
        "term" => Kind::Word,
        "metric" => Kind::Metric,
        "action" => Kind::Action,
        "guardrail" => Kind::Guardrail,
        _ => Kind::Function,
    }
}

/// The saves on the person's branch in one space that a change of structure made for the move `id` (each ends
/// `Lorefile-Move: <id>`), the latest first.
fn made_for(ws: &Ws, draft: &str, space: &str, id: &str) -> Result<Vec<String>, String> {
    let (_, repo) = ws.repo_of(space)?;
    let Some(d) = crate::branch::draft(&repo, draft)? else { return Ok(Vec::new()) };
    let range = format!("{}..{}", d.base, d.tip);
    let rows = crate::history::current().log(&repo.top, &crate::history::LogAsk { rev: &range, no_merges: true, ..Default::default() }, crate::history::How::Plumb)?;
    let mark = format!("{}: {}", TRAILER, id);
    Ok(rows.iter().filter(|e| e.body.lines().any(|l| l.trim() == mark)).map(|e| crate::mine::id_of(&e.id)).collect())
}

/// What main changed, in the files a move's save took definitions out of, between the move and the branch's last Update
/// my branch: taking the save out puts back what the branch had before, without it, and publishing that would undo it on
/// main. Each such file as it should be instead; `Err` names one both changed in the same lines.
fn mains_since(repo: &crate::branch::Repo, d: &crate::branch::Draft, s: &crate::mine::Save) -> Result<Vec<(String, Option<String>)>, String> {
    let began = crate::history::current().merge_base(&repo.top, &d.base, &s.before)?;
    if began == d.base {
        return Ok(Vec::new());
    }
    let (was, now) = (repo.read(&began, &s.files)?, repo.read(&d.base, &s.files)?);
    let text = |all: &HashMap<String, Option<String>>, f: &str| all.get(f).cloned().flatten();
    let mut out = Vec::new();
    for (f, back) in crate::mine::without(repo, d, s)? {
        let (was, now) = (text(&was, &f), text(&now, &f));
        if was != now {
            let both = crate::mine::lay(now.as_deref(), was.as_deref(), back.as_deref(), &f)?;
            if both != back {
                out.push((f, both));
            }
        }
    }
    Ok(out)
}

/// Undo one move (every definition moved in that change): its commits taken out of the person's branch in each
/// space, the old home's first, and its entries gone from the record.
pub fn undo(ws: &Ws, who: &Who, id: &str) -> Result<String, String> {
    let Some((r, _)) = super::load(ws.records, who.draft)? else { return Err("your branch changes no space's structure".into()) };
    let moved: Vec<&Move> = r.moves.iter().filter(|m| m.id == id).collect();
    let Some(first) = moved.first() else { return Err(format!("there is no move {} on your branch", id)) };
    if moved.iter().any(|m| m.merge) {
        return Err("that move is part of a merge: undo the merge instead".into());
    }
    let mut saves: Vec<(String, String)> = Vec::new();
    if !first.out_save.is_empty() {
        saves.push((first.from.clone(), first.out_save.clone()));
    }
    for p in r.pointed.iter().filter(|p| p.move_id == id && !p.save.is_empty()) {
        if !saves.iter().any(|(sp, sv)| *sp == p.space && *sv == p.save) {
            saves.push((p.space.clone(), p.save.clone()));
        }
    }
    super::shape::busy(ws, who.draft)?;
    // at the new home: what Update my branch or a choice wrote for this move after it came in ("Followed main",
    // "Took main's"), the latest first, then the save that brought it in. What other saves added there stays.
    let mut there = made_for(ws, who.draft, &first.to, id)?;
    there.retain(|s| *s != first.in_save);
    there.push(first.in_save.clone());
    // the latest of them checked first, so a later save that changed the same rows is named before anything is undone
    {
        let (_, repo) = ws.repo_of(&first.to)?;
        if let Some(d) = crate::branch::draft(&repo, who.draft)? {
            let all = crate::mine::saves(&repo, &d)?;
            if let Some(s) = there.iter().find_map(|id| all.iter().find(|s| s.id == *id && s.live())) {
                crate::mine::without(&repo, &d, s).map_err(|f| format!("{} changed in {} after the move, in the same lines of {}: take that save out first, then undo the move (nothing was undone)", first.name, first.to, f))?;
                // a row it brought that was changed there since would stay there, and be here again too
                for m in moved.iter().filter(|m| m.joined) {
                    let rows = super::update::rows_changed_since(ws, who.draft, m, s.commits.last().map(String::as_str).unwrap_or_default())?;
                    if !rows.is_empty() {
                        return Err(format!("In {}, {} of {} changed after the move: set {} back first, then undo the move (nothing was undone)", m.to, rows, m.name, if rows.starts_with("row ") || rows.starts_with("1 ") { "it" } else { "them" }));
                    }
                }
            }
        }
    }
    saves.extend(there.into_iter().map(|s| (first.to.clone(), s)));
    // and what main changed in the old home since goes with what is put back there
    let live_out = |repo: &crate::branch::Repo, d: &crate::branch::Draft| -> Result<Option<crate::mine::Save>, String> { Ok(crate::mine::saves(repo, d)?.into_iter().find(|s| s.id == first.out_save && s.live())) };
    let mut mains: Vec<(String, Option<String>)> = Vec::new();
    {
        let (_, repo) = ws.repo_of(&first.from)?;
        if let Some(d) = crate::branch::draft(&repo, who.draft)? {
            if let Some(s) = live_out(&repo, &d)? {
                mains = mains_since(&repo, &d, &s).map_err(|f| format!("{} changed on main in {} and on your branch, in the same lines of {}: this move can't be undone by itself (nothing was undone)", first.name, first.from, f))?;
            }
        }
    }
    // one save for each space, the old home's first
    for (space, save) in &saves {
        ws.save(|| {
            let (_, repo) = ws.repo_of(space)?;
            let Some(d) = crate::branch::draft(&repo, who.draft)? else { return Ok(()) };
            let all = crate::mine::saves(&repo, &d)?;
            if all.iter().any(|s| s.id == *save && s.live()) {
                crate::mine::take_out(&repo, &d, save, who.by)?;
                if *save == first.out_save && !mains.is_empty() {
                    // as Update my branch writes it: no save of anybody's
                    let Some(d) = crate::branch::draft(&repo, who.draft)? else { return Ok(()) };
                    let mut files: Vec<(String, Option<String>)> = d.files.iter().filter(|(f, _)| !mains.iter().any(|(m, _)| m == f)).cloned().collect();
                    files.extend(mains.iter().cloned());
                    let lock = crate::edit::repo_lock(&repo.top);
                    let _one = lock.lock().unwrap_or_else(|e| e.into_inner());
                    let c = repo.commit(&d.base, &[&d.tip, &d.base], &files, who.by, None, &format!("Update the branch with {}, what moved back as it is there now", repo.main))?;
                    repo.set(&d.refname, &c, Some(&d.tip))?;
                }
            }
            Ok(())
        })?;
    }
    let n = moved.len();
    let (from, to) = (first.from.clone(), first.to.clone());
    ws.record(who.draft, who.person, |r| {
        r.moves.retain(|m| m.id != id);
        r.pointed.retain(|p| p.move_id != id);
        // a choice about what isn't moved any more waits for nobody
        let left: Vec<(String, String, String)> = r.moves.iter().map(|m| (m.kind.clone(), m.name.clone(), m.from.clone())).collect();
        r.clashes.retain(|c| left.contains(&(c.kind.clone(), c.name.clone(), c.from.clone())));
        Ok(())
    })?;
    Ok(format!("Undid the move of {} from {} to {}: they are where they were, on your branch too", count(n, "definition"), from, to))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stub_keeps_the_definition_and_says_where_it_went() {
        let text = "terms:\n  - term: Globex week\n    means: Campaign\n    description: Monday to Sunday.\n  - term: ROAS\n    means: Campaign\n    description: Return on ad spend.\n";
        let items = vec![("term".to_string(), "Globex week".to_string())];
        let gone = take_out_of(text, "glossary.yaml", &items, "globex-eu", &|_, _| false).unwrap().unwrap();
        assert!(!gone.contains("Globex week") && gone.contains("ROAS"), "{}", gone);
        let stub = take_out_of(text, "glossary.yaml", &items, "globex-eu", &|_, _| true).unwrap().unwrap();
        assert!(stub.contains("use: globex-eu:word:Globex week") && stub.contains("Moved to globex-eu."), "{}", stub);
        let one = "entity: Order\ndescription: One order.\nproperties:\n  order_id: { type: string, key: true }\n";
        assert_eq!(take_out_of(one, "types/order.yaml", &[("entity".into(), "Order".into())], "globex-eu", &|_, _| false).unwrap(), None, "a file of one definition goes");
        let kept = take_out_of(one, "types/order.yaml", &[("entity".into(), "Order".into())], "globex-eu", &|_, _| true).unwrap().unwrap();
        assert!(kept.contains("entity: Order") && kept.contains("use: globex-eu:entity:Order"), "{}", kept);
    }

    #[test]
    fn a_rename_changes_whole_words_only() {
        assert_eq!(renamed("entity: Order\nlinks to OrderLine and Order.", "Order", "OrderEu"), "entity: OrderEu\nlinks to OrderLine and OrderEu.");
    }
}
