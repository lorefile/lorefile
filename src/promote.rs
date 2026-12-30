//! Promote (#75): a proposal that moves one definition, or one decided fact, from this space up into
//! a space it builds on (`uses: [{ space: … }]`). It is queued in that space's inbox, under that
//! space's decide lock, and waits there for a person, whoever asked: a person on the command line or
//! the page, or an agent. Nothing is written in either space until a person there accepts it, and
//! the lower space's copy stays until a person removes it (W168 says when it is the same).
//!
//! The target is found by whoever asks: the command line as `compose` finds `uses: {space}`, a
//! folder beside this one; the page and MCP through `spaces::Registry`. Never a path from a request.

// Called by the command line, the page and MCP; a library-only build reaches it through none.
#![cfg_attr(not(feature = "serve"), allow(dead_code))]

use crate::edit::{self, EditConfig};
use crate::ontology::{snake, Ontology};
use crate::proposals::{self, Proposal};
use serde_json::{json, Value as Json};
use serde_yaml::{Mapping, Value as Yaml};
use std::collections::HashMap;
use std::path::Path;

/// The kinds of definition a promote moves: (word a person writes, the list a file holds them in,
/// the key that names one, the folder a new file of one goes in).
pub const KINDS: [(&str, &str, &str, &str); 6] = [
    ("entity", "entities", "entity", "types"),
    ("term", "terms", "term", ""),
    ("metric", "metrics", "metric", "metrics"),
    ("action", "actions", "action", "actions"),
    ("guardrail", "constraints", "id", ""),
    ("function", "functions", "function", "functions"),
];

/// What to promote and who asks.
#[derive(Debug, Clone, Default)]
pub struct Ask<'a> {
    /// entity, term (or word), metric, action, guardrail, function
    pub kind: &'a str,
    pub name: &'a str,
    /// One decided fact of the definition, by its `id`: promoted as one `add_decision` on the
    /// target's own definition of the same name.
    pub decision: Option<&'a str>,
    pub reason: &'a str,
    /// "Sam via CLI", "Sam via page", the agent's words.
    pub via: &'a str,
    /// The caller may see private definitions: a private one is promoted, and lands private.
    pub include_private: bool,
}

/// The space a promote goes into, as whoever asked found it.
#[derive(Debug, Clone)]
pub struct Target<'a> {
    pub id: &'a str,
    pub dir: &'a Path,
    /// A shipped pack or example: never promoted into (rule 9).
    pub shipped: bool,
}

/// What a promote proposal carries beside its files: where it came from and who it waits for.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Origin {
    /// The space it came from, by id.
    pub space: String,
    /// The file it is written in there.
    pub file: String,
    pub kind: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision: Option<String>,
    /// The reviewers of the areas the definition sits in there (`areas::stewards`), before the change
    /// and after it, shown as "suggested reviewer: …". Anyone signed in to the target may still
    /// accept it, as for every proposal, until approvals bind a reviewer (#76).
    #[serde(default, rename = "suggested_reviewers", skip_serializing_if = "Vec::is_empty")]
    pub for_: Vec<String>,
    /// Where a private definition lands, in words, when it is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lands: Option<String>,
}

/// `term` and `word` are one kind; `rule` and `constraint` are a guardrail; `type` is an entity.
pub fn kind_word(kind: &str) -> Option<&'static (&'static str, &'static str, &'static str, &'static str)> {
    let k = match kind.trim().to_ascii_lowercase().as_str() {
        "word" | "term" => "term",
        "rule" | "constraint" | "guardrail" => "guardrail",
        "type" | "entity" => "entity",
        other => return KINDS.iter().find(|(w, ..)| *w == other),
    };
    KINDS.iter().find(|(w, ..)| *w == k)
}

/// How the kind reads in a sentence: "the word", "the entity".
fn the(kind: &str) -> &'static str {
    match kind {
        "term" => "the word",
        "entity" => "the entity",
        "metric" => "the metric",
        "action" => "the action",
        "guardrail" => "the guardrail",
        _ => "the function",
    }
}

/// The definition `kind`/`name` in `ont`: its name as written and the file it is in.
fn find(ont: &Ontology, kind: &str, name: &str) -> Option<(String, String)> {
    match kind {
        // by the entity's own name only: `type_` also follows a word ("deal" means Lead), and a promote
        // of an entity called Deal must never land on Lead
        "entity" => ont.types.get(name.trim()).or_else(|| ont.types.values().find(|t| t.name.eq_ignore_ascii_case(name.trim()))).map(|t| (t.name.clone(), t.file.clone())),
        "term" => ont.glossary.iter().find(|g| g.term.eq_ignore_ascii_case(name.trim())).map(|g| (g.term.clone(), g.file.clone())),
        "metric" => ont.metrics.get(name).map(|m| (m.name.clone(), m.file.clone())),
        "action" => ont.action(name).map(|a| (a.name.clone(), a.file.clone())),
        "guardrail" => ont.constraint(name).map(|c| (c.id.clone(), c.file.clone())),
        "function" => ont.functions.get(name).map(|f| (f.name.clone(), f.file.clone())),
        _ => None,
    }
}

fn private_kind(kind: &str) -> crate::private::Kind {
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

/// Whether `on` (an entry's owner) is `owner` or a part of it, up the chain of owners.
fn belongs<'a>(set: &'a crate::private::PrivateSet, mut on: Option<&'a crate::private::Item>, owner: &crate::private::Item) -> bool {
    for _ in 0..8 {
        match on {
            Some(o) if o == owner => return true,
            Some(o) => on = set.entry(o.kind, &o.name).and_then(|e| e.on.as_ref()),
            None => return false,
        }
    }
    false
}

/// How many of a definition's parts (a field, a link, a decided fact) are private.
fn private_parts(set: &crate::private::PrivateSet, owner: &crate::private::Item) -> usize {
    set.iter().filter(|(i, e)| *i != owner && belongs(set, e.on.as_ref(), owner)).count()
}

/// The links an entity writes in its own text (`relationships:`) that are private, or that hold a
/// private field: a link has no owner in `PrivateSet`, so `private_parts` doesn't count it (the
/// 0.4.4 re-check, 1).
fn private_links(set: &crate::private::PrivateSet, kind: &str, name: &str, item: &Mapping) -> usize {
    use crate::private::Kind;
    if kind != "entity" {
        return 0;
    }
    let Some(links) = item.get(Yaml::String("relationships".into())).and_then(|r| r.as_mapping()) else { return 0 };
    links
        .iter()
        .filter_map(|(k, v)| k.as_str().map(|k| (k, v)))
        .filter(|(k, v)| {
            let link = format!("{}.{}", name, k);
            set.is_private(Kind::Link, &link) || v.get("properties").and_then(|p| p.as_mapping()).map(|ps| ps.keys().filter_map(|f| f.as_str()).any(|f| set.is_private(Kind::Field, &format!("{}.{}", link, f)))).unwrap_or(false)
        })
        .count()
}

/// The areas a definition sits in, in the target as it would be: an entity's own; a word's entity's;
/// a guardrail's entity's (or its action's); a metric's, an action's or a function's entities'.
fn areas_of(ont: &Ontology, kind: &str, name: &str) -> Vec<String> {
    use crate::ontology::Listed;
    let listed = match kind {
        "entity" => return ont.domain_of(name).into_iter().collect(),
        "term" => {
            let means = ont.glossary.iter().find(|g| g.term.eq_ignore_ascii_case(name)).map(|g| g.means.clone()).unwrap_or_default();
            return ont.domain_of(&means).into_iter().collect();
        }
        "guardrail" => {
            let on = ont.constraint(name).map(|c| c.applies_to.clone()).unwrap_or_default();
            if let Some(d) = ont.domain_of(&on) {
                return vec![d];
            }
            return ont.areas_of(Listed::Action, &on);
        }
        "metric" => Listed::Metric,
        "action" => Listed::Action,
        _ => Listed::Function,
    };
    ont.areas_of(listed, name)
}

/// Who a promote waits for in the target: the reviewer of each area the definition sits in (an
/// area's own, else its area's for a sub-area), in order, each once.
pub fn reviewers(ont: &Ontology, kind: &str, name: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for a in areas_of(ont, kind, name) {
        if let Some(r) = crate::areas::stewards(ont, &a).reviewer {
            if !out.contains(&r.name) {
                out.push(r.name);
            }
        }
    }
    out
}

/// "suggested reviewer: Sales lead", "suggested reviewers: Sales lead and Data team", or "no
/// suggested reviewer (anyone signed in to acme-sales may accept)" when no area there names one.
/// Suggested, not bound: anyone signed in may accept until approvals say otherwise (#76).
pub fn for_words(names: &[String], target: &str) -> String {
    match names {
        [] => format!("no suggested reviewer (anyone signed in to {} may accept)", target),
        [one] => format!("suggested reviewer: {}", one),
        many => format!("suggested reviewers: {} and {}", many[..many.len() - 1].join(", "), many[many.len() - 1]),
    }
}

/// The definition's mapping as its file writes it, `decided:` facts included.
fn written(ont: &Ontology, file: &str, list: &str, id_key: &str, name: &str) -> Result<Mapping, String> {
    let text = std::fs::read_to_string(ont.root.join(file)).map_err(|e| format!("reading {}: {}", file, e))?;
    let mut doc: Yaml = serde_yaml::from_str(&text).map_err(|e| format!("{} does not parse: {}", file, e))?;
    crate::patch::find_item(&mut doc, list, id_key, name).cloned().ok_or_else(|| format!("could not find `{}` inside {}", name, file))
}

/// Is `dir` one of the spaces `ont` builds on (`uses:`, at any depth)?
fn is_base(ont: &Ontology, dir: &Path) -> bool {
    let want = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
    crate::compose::base_dirs(&ont.root).iter().any(|d| d.canonicalize().unwrap_or_else(|_| d.clone()) == want)
}

/// Promote `ask` from `from` (the space `from_id`) into `to`: checked against the target, queued in
/// its inbox as one proposal of kind `promote`, under its decide lock, never written. `spaces_root`
/// is the folder of spaces, for the proposal's branch when the target keeps history.
pub fn promote(from: &Ontology, from_id: &str, to: &Target, spaces_root: &Path, ask: &Ask) -> Result<Proposal, String> {
    let &(kind, list, id_key, folder) = kind_word(ask.kind).ok_or_else(|| format!("promote moves an entity, a word (term), a metric, an action, a guardrail or a function; not `{}`", ask.kind))?;
    if to.shipped {
        return Err(format!("{} ships with Lorefile: a pack's definitions are the release's (rule 9), so nothing is promoted into one. Promote into a space of your own that {} builds on.", to.id, from_id));
    }
    if to.dir.canonicalize().ok() == from.root.canonicalize().ok() {
        return Err(format!("{} is this space: promote moves a definition up into a space it builds on", to.id));
    }
    if !is_base(from, to.dir) {
        return Err(format!("{} is not a space {} builds on: promote moves a definition up into one of the spaces its `uses:` names (a space beside it)", to.id, from_id));
    }
    // a base used under a prefix has other names here than there: moved by hand
    if let Some(p) = from.manifest.uses.iter().find(|u| u.space.as_deref().map(str::trim) == Some(to.id) && u.prefix.as_deref().map(|p| !p.trim().is_empty()).unwrap_or(false)).and_then(|u| u.prefix.clone()) {
        return Err(format!("{} is used here under the prefix `{}`, so its names differ from this space's: promote can't say which name it would have there", to.id, p.trim()));
    }
    let (name, file) = find(from, kind, ask.name).ok_or_else(|| format!("{} has no {} `{}`", from_id, if kind == "term" { "word" } else { kind }, ask.name.trim()))?;
    if let Some(base) = from.layer_of(&file) {
        return Err(format!("{} {} comes from {}, not from {}: promote moves this space's own definitions", the(kind), name, base, from_id));
    }
    // a private definition, or a private part of one (a field, a link, a decided fact), moves only
    // for a caller who may see it, and lands private (the 0.4.4 review, security 2)
    let set = crate::private::PrivateSet::of(from);
    let private = set.is_private(private_kind(kind), &name);
    let owner = crate::private::Item::new(private_kind(kind), name.clone());
    let decision = ask.decision.map(str::trim).filter(|d| !d.is_empty());
    let mut item = written(from, &file, list, id_key, &name)?;
    let fact_private = decision.map(|id| item.get(Yaml::String("decided".into())).and_then(|d| d.as_sequence()).map(|fs| fs.iter().any(|f| f.get("id").map(crate::ontology::yaml_words).as_deref() == Some(id) && f.get("private").and_then(|p| p.as_bool()) == Some(true))).unwrap_or(false)).unwrap_or(false);
    if !ask.include_private {
        if private || fact_private {
            return Err(format!("{} {} is private in {}: promote it with `include_private` (`--include-private` on the command line), and it lands private in {}", if fact_private { format!("the decided fact {} of {}", decision.unwrap_or(""), the(kind)) } else { the(kind).to_string() }, name, from_id, to.id));
        }
        let parts = if decision.is_some() { 0 } else { private_parts(&set, &owner) + private_links(&set, kind, &name, &item) };
        if parts > 0 {
            return Err(format!("{} {} in {} holds {} private part{} (a field, a link or a decided fact kept private): promote it with `include_private` (`--include-private` on the command line), and each lands private in {}", the(kind), name, from_id, parts, if parts == 1 { "" } else { "s" }, to.id));
        }
    }
    // a definition kept in `private/` (which never leaves this computer) goes into the base's
    // `private/` folder, never into a file the base shares (the 0.4.4 review, security 3)
    let from_private_folder = crate::private::under_private(&file);
    if private && !from_private_folder {
        item.insert(Yaml::String("private".into()), Yaml::Bool(true));
    }
    let target = edit::compile_many(to.dir, &Default::default()).map_err(|e| format!("{} does not load: {:#}", to.id, e))?;
    if let Some(s) = target.newer_refusal() {
        return Err(s);
    }
    let shown = if kind == "term" { format!("\"{}\"", name) } else { name.clone() };
    // its rows go with it, to everybody who reads there (0.4.38: nothing said so)
    let rows = if decision.is_some() { 0 } else { item.get(Yaml::String("instances".into())).and_then(|r| r.as_sequence()).map_or(0, |r| r.len()) };
    let whole = if rows == 0 { shown.clone() } else { format!("{} and its {} row{}", shown, crate::ontology::grouped(rows), if rows == 1 { "" } else { "s" }) };
    let rows = (rows > 0).then(|| format!("Everybody who reads {}, or a space built on it, reads {} there.", to.id, if rows == 1 { "that row" } else { "those rows" }));
    // the change in the target: one decided fact, the target's own definition replaced, or a new one
    let (plan_file, text, summary) = match decision {
        Some(id) => {
            let facts = item.get(Yaml::String("decided".into())).and_then(|d| d.as_sequence()).cloned().unwrap_or_default();
            let fact = facts.into_iter().find(|f| f.get("id").map(crate::ontology::yaml_words).as_deref() == Some(id)).ok_or_else(|| format!("{} {} in {} has no decided fact with id `{}`", the(kind), name, from_id, id))?;
            if find(&target, kind, &name).filter(|(_, f)| target.layer_of(f).is_none()).is_none() {
                return Err(format!("{} has no {} {} of its own to add the decided fact to: promote the whole definition instead", to.id, if kind == "term" { "word" } else { kind }, shown));
            }
            let decided = serde_json::to_value(vec![fact]).map_err(|e| e.to_string())?;
            let op = json!({ "op": "add_decision", "kind": kind, "name": name, "decided": decided });
            let plan = crate::patch::plan_many(&target, &[op]).map_err(|e| format!("in {}: {}", to.id, e))?;
            let (f, t) = plan.files.into_iter().next().ok_or("nothing to promote")?;
            (f, t, format!("promote from {}: the decided fact {} of {} {}", from_id, id, the(kind), shown))
        }
        None => {
            let pending: HashMap<String, String> = HashMap::new();
            let ws = crate::patch::Workspace { ont: &target, pending: &pending };
            match find(&target, kind, &name).filter(|(_, f)| target.layer_of(f).is_none()) {
                // the target's own older definition, replaced where its file has it (shown as a diff)
                Some((n, f)) if from_private_folder && !crate::private::under_private(&f) => {
                    return Err(format!("{} {} is kept in {}'s private/ folder, and {}'s own {} is in a file it shares ({}): a promote would put private text there, so it isn't queued. Move {}'s into its private/ folder first, or promote a copy that isn't private", the(kind), n, from_id, to.id, n, f, to.id));
                }
                Some((n, f)) => {
                    // the base already says this, word for word: nothing to promote (the 0.4.4 review, notes)
                    if written(&target, &f, list, id_key, &n).map(|theirs| theirs == item).unwrap_or(false) {
                        return Err(format!("{} already says {} {} word for word, so there is nothing to promote", to.id, the(kind), shown));
                    }
                    let before = std::fs::read_to_string(target.root.join(&f)).map_err(|e| format!("reading {} in {}: {}", f, to.id, e))?;
                    let after = crate::patch::edit_item(&before, &f, list, id_key, &n, |m| {
                        *m = item.clone();
                        Ok(())
                    })?;
                    (f, after, format!("promote from {}: {} {}, in place of {}'s own", from_id, the(kind), whole, to.id))
                }
                None if folder.is_empty() => {
                    // a word or a guardrail joins a file of them the target already has; one kept in
                    // `private/` joins the same file in the base's `private/` folder
                    let own = |f: &String| target.layer_of(f).is_none() && !f.starts_with("private/");
                    let existing = if from_private_folder { None } else if kind == "term" { target.glossary.iter().map(|g| g.file.clone()).find(own) } else { target.constraints.values().map(|c| c.file.clone()).find(own) };
                    let f = existing.unwrap_or_else(|| ws.made(if from_private_folder { &file } else if kind == "term" { "glossary.yaml" } else { "constraints/rules.yaml" }));
                    let (f, t) = crate::patch::append_list_item(&ws, &f, list, Yaml::Mapping(item.clone()))?;
                    (f, t, format!("promote from {}: {} {}", from_id, the(kind), whole))
                }
                None => {
                    let slug = snake(&name).replace('_', "-");
                    let folder = if from_private_folder { format!("private/{}", folder) } else { folder.to_string() };
                    let f = std::iter::once(format!("{}/{}.yaml", folder, slug)).chain((2..100).map(|n| format!("{}/{}-{}.yaml", folder, slug, n))).map(|f| ws.made(&f)).find(|f| !target.root.join(f).exists()).ok_or("no free file name")?;
                    // a new file in the house style (#63)
                    let t = crate::patch::write_yaml("", &Yaml::Mapping(item.clone()))?;
                    (f, format!("# Promoted from {} ({}).\n{}", from_id, file, t), format!("promote from {}: {} {}", from_id, the(kind), whole))
                }
            }
        }
    };
    // who it is suggested to, read from the target before the change and as it would be with it, so a
    // copy that drops its `area:` can't steer it (the 0.4.4 review, security 4)
    let ov: crate::loader::Overrides = [(plan_file.clone(), Some(text.clone()))].into_iter().collect();
    let after = edit::compile_many(to.dir, &ov).map_err(|e| format!("{} does not load with it: {:#}", to.id, e))?;
    let mut for_ = reviewers(&target, kind, &name);
    for r in reviewers(&after, kind, &name) {
        if !for_.contains(&r) {
            for_.push(r);
        }
    }
    let summary = format!("{} ({})", summary, for_words(&for_, to.id));
    let plan = crate::patch::BatchPlan { files: vec![(plan_file.clone(), text)], summaries: vec![summary.clone()], kinds: vec![(kind.to_string(), name.clone())], op_files: vec![plan_file.clone()] };
    // one promote at a time into a space, as one Accept at a time
    let _lock = edit::SpaceLock::take(to.dir, edit::DECIDE_LOCK)?;
    // the same promote waiting already: one card, not two (the 0.4.4 review, notes)
    if let Some(w) = proposals::waiting(to.dir).into_iter().find(|p| p.status == "pending" && p.promote.is_some() && p.parts().iter().map(|(f, t, _)| (f.clone(), t.clone())).collect::<Vec<_>>() == plan.files) {
        return Err(format!("the same promote already waits in {} as {}, so nothing new was queued", to.id, w.id));
    }
    let before = crate::validate::validate(&target);
    // never written: edits are off for this save, so it is checked and queued
    let (out, queued) = crate::mcp::Server::propose_many_titled(&target, EditConfig::default(), &before, &plan, ask.reason, ask.via, Some(&summary), None, |_| {});
    if let Some(r) = out.refused {
        return Err(format!("{}: {}", to.id, r));
    }
    if !out.ok {
        let first = out.diagnostics.iter().find(|d| d.level == crate::validate::Level::Error).map(|d| format!("{} {}", d.code, d.message)).unwrap_or_default();
        return Err(format!("{} {} does not check in {}, so nothing was queued: {}", the(kind), shown, to.id, first));
    }
    let mut p = queued.ok_or_else(|| format!("{} {} was not queued in {}", the(kind), shown, to.id))?;
    p.kind = "promote".into();
    p.name = name.clone();
    let into_private = crate::private::under_private(&plan_file);
    let lands = if into_private {
        Some(format!("It goes into {}'s private/ folder ({}), which never leaves that computer: its text is on no branch and in no commit, though the commit that accepts it names it in its message.", to.id, plan_file))
    } else if private || fact_private {
        Some(format!("It lands `private: true` in {}'s {}, a file it shares: hidden from agents and exports, and kept in its history.", to.id, plan_file))
    } else {
        None
    };
    let lands = Some([rows, lands].into_iter().flatten().collect::<Vec<_>>().join(" ")).filter(|l| !l.is_empty());
    p.promote = Some(Origin { space: from_id.to_string(), file, kind: kind.to_string(), name, decision: decision.map(str::to_string), for_, lands });
    proposals::save(to.dir, &p)?;
    // a file under `private/` is never on a branch: a branch is part of the history
    if !into_private {
        proposals::open_branch(to.dir, spaces_root, &mut p);
    }
    Ok(p)
}

/// The answer a promote gives, the same on every route: where it waits, as what, and for whom.
pub fn answer(p: &Proposal, target: &str) -> Json {
    let from = p.promote.clone().unwrap_or_default();
    json!({
        "queued": true,
        "space": target,
        "proposal": p.id,
        "kind": "promote",
        "from": from.space,
        "suggested_reviewers": from.for_,
        "summary": p.summary,
        "words": format!("Queued in {} as {} (promote from {}): it waits there for a person; {}.{}", target, p.id, from.space, for_words(&from.for_, target), from.lands.as_ref().map(|l| format!(" {}", l)).unwrap_or_default()),
    })
}

/// Files a save writes, each with its new text or `None` to delete it (`edit::apply_files`).
pub type Files = Vec<(String, Option<String>)>;

/// "Remove my copy" (W168, #75): the files a save writes to take this space's own definition out,
/// where a base defines the same name, so the base's is read here again. A file that held only it
/// is deleted (`None`); a list loses its item. Refused for a definition no base defines (removing
/// it would lose it) and for one that isn't this space's own.
pub fn remove_copy_files(ont: &Ontology, kind: &str, name: &str) -> Result<(Files, String), String> {
    let &(kind, list, id_key, _) = kind_word(kind).ok_or_else(|| format!("Remove my copy takes an entity, a word (term), a metric, an action, a guardrail or a function; not `{}`", kind))?;
    let (name, file) = find(ont, kind, name).ok_or_else(|| format!("this space has no {} `{}`", if kind == "term" { "word" } else { kind }, name.trim()))?;
    if let Some(base) = ont.layer_of(&file) {
        return Err(format!("{} {} comes from {}: there is no copy of it in this space to remove", the(kind), name, base));
    }
    let okind = match kind {
        "term" => "word",
        k => k,
    };
    let lower = name.to_lowercase();
    let o = ont
        .overrides
        .iter()
        .find(|o| !o.between_bases && o.kind == okind && (o.name == name || (okind == "word" && o.name.split('=').next() == Some(lower.as_str()))))
        .ok_or_else(|| format!("{} {} is this space's own and no base defines it, so removing it would lose it: nothing was removed", the(kind), name))?;
    // only a copy that says what the base's says (W168): a real override is the space's own meaning
    // (the 0.4.4 review, engineer 2)
    if !o.same {
        return Err(format!("this space's {} {} differs from {}'s, so Remove my copy leaves it: it takes out only a copy that is the same, word for word (W168). Delete it by hand if you mean to drop this space's meaning; nothing was removed", if kind == "term" { "word" } else { kind }, name, o.from));
    }
    let text = std::fs::read_to_string(ont.root.join(&file)).map_err(|e| format!("reading {}: {}", file, e))?;
    let mut doc: Yaml = serde_yaml::from_str(&text).map_err(|e| format!("{} does not parse: {}", file, e))?;
    let single = doc.get(id_key).and_then(|v| v.as_str()) == Some(name.as_str());
    let summary = format!("removed this space's copy of {} {}: {}'s is read here again", the(kind), name, o.from);
    if single {
        return Ok((vec![(file, None)], summary));
    }
    let items = doc.get_mut(list).and_then(|l| l.as_sequence_mut()).ok_or_else(|| format!("could not find `{}` inside {}", name, file))?;
    let before = items.len();
    items.retain(|i| i.get(id_key).and_then(|v| v.as_str()) != Some(name.as_str()));
    if items.len() == before {
        return Err(format!("could not find `{}` inside {}", name, file));
    }
    if items.is_empty() && doc.as_mapping().map(|m| m.len() == 1).unwrap_or(false) {
        return Ok((vec![(file, None)], summary));
    }
    // the list without the item, in the file's own style (#63)
    let out = crate::patch::write_yaml(&text, &doc)?;
    Ok((vec![(file, Some(out))], summary))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(tag: &str, files: &[(&str, &str)]) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("lorefile-promote-unit-{}-{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for (rel, text) in files {
            let p = dir.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
        dir
    }

    const BASE: &str = "name: base\nformat: 5\n";
    const LEAD: &str = "entity: Lead\ndescription: Someone sales spoke to.\nproperties:\n  lead_id: { type: string, key: true, description: The id. }\n";
    const WORDS: &str = "terms:\n  - { term: deal, means: Lead, description: A lead with a price. }\n  - { term: hot lead, means: Lead, description: A lead that called back. }\n";

    #[test]
    fn remove_my_copy_takes_out_only_a_copy_a_base_defines() {
        let dir = folder("remove", &[("base/ontology.yaml", BASE), ("base/types/lead.yaml", LEAD), ("base/glossary.yaml", WORDS), ("me/ontology.yaml", "name: me\nformat: 5\nuses:\n  - { space: base }\n"), ("me/types/lead.yaml", LEAD), ("me/glossary.yaml", WORDS)]);
        let ont = Ontology::from_raw(crate::loader::load(&dir.join("me")).unwrap());
        // the same, word for word: W168, and each copy is said once
        let report = crate::validate::validate(&ont);
        let w168: Vec<&str> = report.diags.iter().filter(|d| d.code == "W168").map(|d| d.message.as_str()).collect();
        assert_eq!(w168.len(), 3, "{:?}", report.diags);
        assert!(w168.iter().any(|m| m.starts_with("entity Lead is the same as space base's; remove this copy")), "{:?}", w168);
        assert!(w168.iter().any(|m| m.starts_with("word deal is the same as space base's")), "{:?}", w168);
        assert!(!report.diags.iter().any(|d| d.code == "W147"), "{:?}", report.diags);
        // a file of one definition is deleted
        let (files, summary) = remove_copy_files(&ont, "entity", "Lead").unwrap();
        assert_eq!(files, vec![("types/lead.yaml".to_string(), None)]);
        assert_eq!(summary, "removed this space's copy of the entity Lead: space base's is read here again");
        // a list loses the one item
        let (files, _) = remove_copy_files(&ont, "term", "deal").unwrap();
        assert_eq!(files.len(), 1);
        let text = files[0].1.clone().unwrap();
        assert!(!text.contains("term: deal") && text.contains("hot lead"), "{}", text);
        // the page shows the button where the copy is the same
        let j = ont.layer_json("entity", "Lead", "types/lead.yaml").unwrap();
        assert_eq!(j["same_as"], "space base");
        assert_eq!(j["comes_from"], "this space (overrides space base)");
        assert_eq!(j["promote_to"], serde_json::json!(["base"]));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_copy_recorded_in_overrides_stays_silent_as_in_0_4_3() {
        let me = "name: me\nformat: 5\nuses:\n  - { space: base }\n";
        let dir = folder("recorded", &[("base/ontology.yaml", BASE), ("base/types/lead.yaml", LEAD), ("me/ontology.yaml", me), ("me/types/lead.yaml", LEAD)]);
        let ont = Ontology::from_raw(crate::loader::load(&dir.join("me")).unwrap());
        let fp = ont.overrides.iter().find(|o| o.name == "Lead").unwrap().base.clone();
        std::fs::write(dir.join("me/ontology.yaml"), format!("{}overrides:\n  - {{ kind: entity, name: Lead, base: {} }}\n", me, fp)).unwrap();
        let ont = Ontology::from_raw(crate::loader::load(&dir.join("me")).unwrap());
        let report = crate::validate::validate(&ont);
        assert!(!report.diags.iter().any(|d| matches!(d.code, "W147" | "W151" | "W168")), "{:?}", report.diags);
        assert!(ont.layer_json("entity", "Lead", "types/lead.yaml").unwrap().get("same_as").is_none());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn remove_my_copy_never_loses_a_definition_of_this_space_alone() {
        let dir = folder("keep", &[("base/ontology.yaml", BASE), ("base/types/lead.yaml", LEAD), ("me/ontology.yaml", "name: me\nformat: 5\nuses:\n  - { space: base }\n"), ("me/glossary.yaml", WORDS)]);
        let ont = Ontology::from_raw(crate::loader::load(&dir.join("me")).unwrap());
        let e = remove_copy_files(&ont, "term", "deal").unwrap_err();
        assert!(e.contains("is this space's own and no base defines it, so removing it would lose it"), "{}", e);
        let e = remove_copy_files(&ont, "entity", "Lead").unwrap_err();
        assert!(e.contains("comes from space base: there is no copy of it in this space to remove"), "{}", e);
        let _ = std::fs::remove_dir_all(dir);
        // a copy that differs is a real override: refused, by every route (the 0.4.4 review, engineer 2)
        let dir = folder("differs", &[("base/ontology.yaml", BASE), ("base/glossary.yaml", WORDS), ("me/ontology.yaml", "name: me\nformat: 5\nuses:\n  - { space: base }\n"), ("me/glossary.yaml", "terms:\n  - { term: deal, means: Lead, description: A lead with a signed price. }\n")]);
        let ont = Ontology::from_raw(crate::loader::load(&dir.join("me")).unwrap());
        let e = remove_copy_files(&ont, "term", "deal").unwrap_err();
        assert!(e.starts_with("this space's word deal differs from space base's, so Remove my copy leaves it") && e.ends_with("nothing was removed"), "{}", e);
        assert!(ont.layer_json("word", "deal", "glossary.yaml").unwrap().get("same_as").is_none());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn who_a_promote_waits_for_in_words() {
        assert_eq!(for_words(&[], "acme-sales"), "no suggested reviewer (anyone signed in to acme-sales may accept)");
        assert_eq!(for_words(&["Sales lead".into()], "x"), "suggested reviewer: Sales lead");
        assert_eq!(for_words(&["A".into(), "B".into(), "C".into()], "x"), "suggested reviewers: A, B and C");
        assert_eq!(kind_word("word").map(|k| k.0), Some("term"));
        assert_eq!(kind_word("rule").map(|k| k.0), Some("guardrail"));
        assert!(kind_word("source").is_none());
    }
}
