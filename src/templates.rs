//! Business templates (experimental; `specs/2026-12-18-starting-templates.md`): the shape of a kind
//! of business that a new space starts from. A template is definitions only: entities with their keys,
//! links, words, guardrails, and questions only the owner can answer (open decisions). It is copied
//! into the space, where it is the space's own to rename or delete. It has no rows, no sources and no
//! bindings, and it never `uses:` a pack: it only suggests packs.
//!
//! `templates/` beside `packs/` holds three kinds of folder: `_core` (Customer, Person, Offer, written
//! once whichever templates are picked), `_shared/<part>` (written once when a picked template needs
//! it) and one folder per template with its `template.yaml`. `build.rs` compiles the folder in for
//! every build, whatever packs it carries.
//!
//! Two templates never define the same entity, and a file is written by one part only; a glossary is
//! merged word by word and areas of the same name entity by entity (`assemble`). Adding templates to a
//! space that has definitions keeps what is there (`plan_add`): the answer names each thing kept.

use serde::Deserialize;
use serde_json::{json, Value as Json};
use serde_yaml::Value as Yaml;

mod embedded {
    include!(concat!(env!("OUT_DIR"), "/templates.rs"));
}

/// What a part's `template.yaml` says. `_core` has one too, with its areas; a shared part has none.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Meta {
    pub name: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub summary: String,
    pub version: u32,
    /// Where the page shows it: lowest first.
    #[serde(default)]
    pub order: u32,
    /// The shared parts it needs (`_shared/<name>`).
    #[serde(default)]
    pub needs: Vec<String>,
    /// Packs worth adding after the space is made; shown, never added.
    #[serde(default)]
    pub suggested_packs: Vec<String>,
    #[serde(default)]
    pub areas: Vec<AreaSpec>,
    /// What to say when another template is picked with this one, by that template's name: `{d2c: "…"}`.
    #[serde(default)]
    pub with: std::collections::BTreeMap<String, String>,
}

/// The last sentence of a new space's description until a person writes what the business does: a plain fact,
/// never an instruction. Core's open question `what-we-sell` asks for it.
pub const NOT_WRITTEN: &str = "What this business does is not written here yet.";

/// The core's question whose answer is the space's description: left out when a space has one already.
const DESCRIPTION_QUESTION: &str = "what-we-sell";

/// An area a part places its entities in.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AreaSpec {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub entities: Vec<String>,
}

/// One file a part writes (an entity, a file of guardrails, a link of its own), with what it defines.
#[derive(Debug, Clone)]
pub struct Def {
    /// Where it goes in the space: `types/order.yaml`.
    pub rel: String,
    pub text: String,
    /// The part it comes from: `core`, `invoice`, `saas`.
    pub part: String,
    pub what: What,
    /// Its open questions, in words.
    pub questions: Vec<String>,
}

/// What a file defines.
#[derive(Debug, Clone)]
pub enum What {
    /// An entity: its name, the parent it is a kind of and the field its `where:` reads, and its links (name, to).
    Entity { name: String, extends: Option<String>, where_field: Option<String>, links: Vec<(String, String)> },
    /// Guardrails: each id with what it applies to and its text block.
    Guardrails { head: String, items: Vec<(String, String, String)> },
    /// A link in a file of its own: name, from, to.
    Link { name: String, from: String, to: String },
}

/// One word of a part's glossary, with its text block.
#[derive(Debug, Clone)]
pub struct Word {
    pub term: String,
    pub means: String,
    pub part: String,
    pub block: String,
    pub questions: Vec<String>,
}

/// The picked templates put together: the core, each shared part once, then each template.
#[derive(Debug, Clone)]
pub struct Bundle {
    pub templates: Vec<Meta>,
    pub defs: Vec<Def>,
    pub words: Vec<Word>,
    pub areas: Vec<AreaSpec>,
    /// Words two parts both have, or that name an entity here with another meaning: left out, in words.
    pub left_out: Vec<String>,
}

fn text_of(rel: &str) -> Option<&'static str> {
    embedded::FILES.iter().find(|(_, r, _)| *r == rel).and_then(|(_, _, b)| std::str::from_utf8(b).ok())
}

fn meta_of(dir: &str) -> Option<Meta> {
    text_of(&format!("{}/template.yaml", dir)).and_then(|t| serde_yaml::from_str(t).ok())
}

/// A part's YAML files but its `template.yaml`, as (path inside the part, text), in path order.
fn files_of(dir: &str) -> Vec<(&'static str, &'static str)> {
    let head = format!("{}/", dir);
    embedded::FILES
        .iter()
        .filter(|(_, rel, _)| rel.starts_with(&head))
        .filter_map(|(_, rel, bytes)| {
            let inner: &'static str = &rel[head.len()..];
            (inner.ends_with(".yaml") && inner != "template.yaml").then_some(())?;
            std::str::from_utf8(bytes).ok().map(|t| (inner, t))
        })
        .collect()
}

/// Every template this copy carries, in the order the page shows them.
pub fn all() -> Vec<Meta> {
    let mut dirs: Vec<&str> = embedded::FILES.iter().filter_map(|(_, rel, _)| rel.strip_suffix("/template.yaml")).filter(|d| !d.starts_with('_') && !d.contains('/')).collect();
    dirs.sort();
    dirs.dedup();
    let mut out: Vec<Meta> = dirs.into_iter().filter_map(meta_of).collect();
    out.sort_by(|a, b| (a.order, &a.name).cmp(&(b.order, &b.name)));
    out
}

/// The templates' names, in the page's order.
pub fn names() -> Vec<String> {
    all().into_iter().map(|m| m.name).collect()
}

/// The names asked for (`saas,services`, `template:saas`, or a list), each once, in the page's order.
/// A name that is no template is refused with the list.
pub fn parse(asked: &[String]) -> Result<Vec<String>, String> {
    let want: Vec<String> = asked.iter().flat_map(|a| a.strip_prefix("template:").unwrap_or(a).split(',').map(|s| s.trim().to_ascii_lowercase()).collect::<Vec<_>>()).filter(|s| !s.is_empty()).collect();
    let known = names();
    if want.is_empty() {
        return Err(format!("name one template or more: {}", known.join(", ")));
    }
    if let Some(bad) = want.iter().find(|w| !known.contains(w)) {
        return Err(format!("there is no template called '{}'. The templates are: {}", bad, known.join(", ")));
    }
    Ok(known.into_iter().filter(|n| want.contains(n)).collect())
}

/// `parse` of one text: `saas,services` or `template:saas,services`.
pub fn parse_text(spec: &str) -> Result<Vec<String>, String> {
    parse(&[spec.to_string()])
}

/// The open questions anywhere under this YAML: each `decided:` entry with `status: open`, in words.
fn questions_in(y: &Yaml, out: &mut Vec<String>) {
    match y {
        Yaml::Mapping(m) => {
            for (k, v) in m {
                if k.as_str() == Some("decided") {
                    for d in v.as_sequence().into_iter().flatten() {
                        if d.get("status").and_then(|s| s.as_str()) == Some("open") {
                            out.push(d.get("statement").and_then(|s| s.as_str()).unwrap_or("").to_string());
                        }
                    }
                } else {
                    questions_in(v, out);
                }
            }
        }
        Yaml::Sequence(s) => s.iter().for_each(|v| questions_in(v, out)),
        _ => {}
    }
}

/// A list file split at each line that starts an item (`  - id:`, `  - term:`): what comes before the
/// first, and each item's lines. The templates' own files are written that way; a test holds them to it.
fn blocks(text: &str, starts: &str) -> (String, Vec<String>) {
    let mut head = String::new();
    let mut items: Vec<String> = Vec::new();
    for line in text.lines() {
        if line.starts_with(starts) {
            items.push(String::new());
        }
        let to = items.last_mut().unwrap_or(&mut head);
        to.push_str(line);
        to.push('\n');
    }
    (head, items)
}

fn str_at<'a>(y: &'a Yaml, k: &str) -> &'a str {
    y.get(k).and_then(|v| v.as_str()).unwrap_or("")
}

/// One part's files as definitions and words.
fn read_part(dir: &str, part: &str) -> Result<(Vec<Def>, Vec<Word>), String> {
    let mut defs = Vec::new();
    let mut words = Vec::new();
    for (rel, text) in files_of(dir) {
        let y: Yaml = serde_yaml::from_str(text).map_err(|e| format!("template file {}/{} does not parse: {}", dir, rel, e))?;
        if let Some(terms) = y.get("terms").and_then(|t| t.as_sequence()) {
            let (_, items) = blocks(text, "  - term:");
            if items.len() != terms.len() {
                return Err(format!("template file {}/{}: each word starts with `  - term:`", dir, rel));
            }
            for (t, block) in terms.iter().zip(items) {
                let mut questions = Vec::new();
                questions_in(t, &mut questions);
                words.push(Word { term: str_at(t, "term").to_string(), means: str_at(t, "means").to_string(), part: part.to_string(), block, questions });
            }
            continue;
        }
        let mut questions = Vec::new();
        questions_in(&y, &mut questions);
        let what = if let Some(name) = y.get("entity").and_then(|v| v.as_str()) {
            let links = y.get("relationships").and_then(|r| r.as_mapping()).into_iter().flatten().map(|(k, v)| (k.as_str().unwrap_or("").to_string(), str_at(v, "to").to_string())).collect();
            let where_field = y.get("where").and_then(|w| w.as_mapping()).and_then(|m| m.keys().next()).and_then(|k| k.as_str()).map(str::to_string);
            What::Entity { name: name.to_string(), extends: y.get("extends").and_then(|v| v.as_str()).map(str::to_string), where_field, links }
        } else if let Some(cs) = y.get("constraints").and_then(|c| c.as_sequence()) {
            let (head, items) = blocks(text, "  - id:");
            if items.len() != cs.len() {
                return Err(format!("template file {}/{}: each guardrail starts with `  - id:`", dir, rel));
            }
            What::Guardrails { head, items: cs.iter().zip(items).map(|(c, b)| (str_at(c, "id").to_string(), str_at(c, "applies_to").to_string(), b)).collect() }
        } else if let Some(name) = y.get("relationship").and_then(|v| v.as_str()) {
            What::Link { name: name.to_string(), from: str_at(&y, "from").to_string(), to: str_at(&y, "to").to_string() }
        } else {
            return Err(format!("template file {}/{} is not an entity, a list of guardrails, a link or a glossary", dir, rel));
        };
        defs.push(Def { rel: rel.to_string(), text: text.to_string(), part: part.to_string(), what, questions });
    }
    Ok((defs, words))
}

/// The picked templates put together, with the core and each shared part they need once. The names
/// must be templates (`parse` first). Words are merged word by word, the first part's kept; a word
/// that names an entity of the bundle with another meaning is left out, so the space never says one
/// name two ways. Areas of the same name are merged, each entity placed in the first that lists it.
pub fn assemble(names: &[String]) -> Result<Bundle, String> {
    let templates: Vec<Meta> = all().into_iter().filter(|m| names.contains(&m.name)).collect();
    if templates.len() != names.len() {
        return Err(parse(names).err().unwrap_or_else(|| "a template was asked for twice".into()));
    }
    let core = meta_of("_core").ok_or("this copy of Lorefile carries no template core")?;
    let mut shared: Vec<String> = Vec::new();
    for t in &templates {
        for s in &t.needs {
            if !shared.contains(s) {
                shared.push(s.clone());
            }
        }
    }
    let mut parts: Vec<(String, String, Option<&Meta>)> = vec![("_core".into(), core.name.clone(), Some(&core))];
    parts.extend(shared.iter().map(|s| (format!("_shared/{}", s), s.clone(), None)));
    parts.extend(templates.iter().map(|t| (t.name.clone(), t.name.clone(), Some(t))));
    let mut defs: Vec<Def> = Vec::new();
    let mut words: Vec<Word> = Vec::new();
    let mut areas: Vec<AreaSpec> = Vec::new();
    for (dir, part, meta) in &parts {
        let (d, w) = read_part(dir, part)?;
        if d.is_empty() && w.is_empty() {
            return Err(format!("the template part {} has no files", dir));
        }
        for def in d {
            if let Some(other) = defs.iter().find(|x| x.rel == def.rel) {
                return Err(format!("{} and {} both write {}", other.part, def.part, def.rel));
            }
            if let Some(n) = entity_name(&def) {
                if let Some(other) = defs.iter().find(|x| entity_name(x).as_deref() == Some(n.as_str())) {
                    return Err(format!("{} and {} both define the entity {}", other.part, def.part, n));
                }
            }
            defs.push(def);
        }
        words.extend(w);
        for a in meta.map(|m| m.areas.as_slice()).unwrap_or(&[]) {
            let at = match areas.iter().position(|x| x.name.eq_ignore_ascii_case(&a.name)) {
                Some(i) => i,
                None => {
                    areas.push(AreaSpec { name: a.name.clone(), description: a.description.clone(), entities: vec![] });
                    areas.len() - 1
                }
            };
            for e in &a.entities {
                if !areas.iter().any(|x| x.entities.contains(e)) {
                    areas[at].entities.push(e.clone());
                }
            }
        }
    }
    let entities: Vec<String> = defs.iter().filter_map(entity_name).collect();
    let mut kept: Vec<Word> = Vec::new();
    let mut left_out = Vec::new();
    for w in words {
        if let Some(k) = kept.iter().find(|k| k.term.eq_ignore_ascii_case(&w.term)) {
            left_out.push(format!("the word \"{}\" from {} ({} already says what it means)", w.term, w.part, k.part));
        } else if let Some(e) = entities.iter().find(|e| e.eq_ignore_ascii_case(&w.term) && **e != w.means) {
            left_out.push(format!("the word \"{}\" from {} ({} is an entity here)", w.term, w.part, e));
        } else {
            kept.push(w);
        }
    }
    Ok(Bundle { templates, defs, words: kept, areas, left_out })
}

fn entity_name(d: &Def) -> Option<String> {
    match &d.what {
        What::Entity { name, .. } => Some(name.clone()),
        _ => None,
    }
}

/// How much a set of templates starts a space with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize)]
pub struct Counts {
    pub entities: usize,
    pub guardrails: usize,
    pub words: usize,
    pub questions: usize,
}

impl Bundle {
    pub fn entities(&self) -> Vec<String> {
        self.defs.iter().filter_map(entity_name).collect()
    }

    pub fn guardrails(&self) -> Vec<String> {
        self.defs.iter().flat_map(|d| match &d.what { What::Guardrails { items, .. } => items.iter().map(|(id, _, _)| id.clone()).collect(), _ => vec![] }).collect()
    }

    pub fn questions(&self) -> Vec<String> {
        self.defs.iter().flat_map(|d| d.questions.clone()).chain(self.words.iter().flat_map(|w| w.questions.clone())).collect()
    }

    pub fn counts(&self) -> Counts {
        Counts { entities: self.entities().len(), guardrails: self.guardrails().len(), words: self.words.len(), questions: self.questions().len() }
    }

    /// What to say about the templates picked together (`with:`), each once.
    pub fn notes(&self) -> Vec<String> {
        let names: Vec<&str> = self.templates.iter().map(|t| t.name.as_str()).collect();
        let mut out: Vec<String> = Vec::new();
        for t in &self.templates {
            for (other, said) in &t.with {
                if names.contains(&other.as_str()) && !out.contains(said) {
                    out.push(said.clone());
                }
            }
        }
        out
    }

    /// The packs worth adding, each once, in the templates' order.
    pub fn suggested_packs(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for p in self.templates.iter().flat_map(|t| t.suggested_packs.iter()) {
            if !out.contains(p) {
                out.push(p.clone());
            }
        }
        out
    }

    /// `started_from` in the manifest's `extra:`: `[saas@1, services@1]`.
    pub fn started_from(&self) -> Vec<String> {
        self.templates.iter().map(|t| format!("{}@{}", t.name, t.version)).collect()
    }

    /// The glossary of a new space: every word kept, as its part writes it.
    pub fn glossary(&self) -> String {
        let mut out = String::from("# Business words and what they mean here. From the templates; rename or delete freely.\nterms:\n");
        for w in &self.words {
            out.push_str(&w.block);
        }
        out
    }

    /// The manifest of a new space: its name as it was typed (its folder is `id`), a plain description, the
    /// format, the areas and where it started from.
    pub fn manifest(&self, id: &str, title: &str) -> String {
        // plain where YAML reads it back as the same text, else quoted: a typed name is only ever a name
        let q = |s: &str| -> String {
            let plain = crate::people::yaml_scalar(s);
            let same = serde_yaml::from_str::<Yaml>(&plain).ok().is_some_and(|v| v.as_str() == Some(s));
            if same { plain } else { serde_json::to_string(s).unwrap_or_default() }
        };
        let titles: Vec<String> = self.templates.iter().map(|t| t.title.clone()).collect();
        let name = if title.trim().is_empty() { id } else { title.trim() };
        let mut out = format!(
            "name: {}\nversion: 0.1.0\ndescription: {}\nformat: {}\nareas:\n",
            q(name),
            q(&format!("{}. Started from the {} template{}. {}", name, titles.join(" and "), if titles.len() == 1 { "" } else { "s" }, NOT_WRITTEN)),
            crate::schema::FORMAT
        );
        for a in &self.areas {
            out.push_str(&format!("  - name: {}\n    description: {}\n    entities: [{}]\n", q(&a.name), q(&a.description), a.entities.join(", ")));
        }
        out.push_str(&format!("extra:\n  started_from: [{}]\n", self.started_from().join(", ")));
        out
    }

    /// Write a new space into `dir` (made if missing; it must hold no `ontology.yaml`): every file of
    /// the bundle, the glossary and the manifest. Nothing else: no rows, no sources, no `template.yaml`.
    pub fn write(&self, dir: &std::path::Path, id: &str, title: &str) -> anyhow::Result<Vec<String>> {
        if dir.join("ontology.yaml").exists() || dir.join("ontology.yml").exists() {
            anyhow::bail!("{} already has an ontology.yaml", dir.display());
        }
        let mut written = Vec::new();
        let files = self.defs.iter().map(|d| (d.rel.clone(), d.text.clone())).chain([("glossary.yaml".to_string(), self.glossary()), ("ontology.yaml".to_string(), self.manifest(id, title))]);
        for (rel, text) in files {
            let p = dir.join(&rel);
            if let Some(parent) = p.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(&p, text)?;
            written.push(rel);
        }
        Ok(written)
    }

    /// What `list_templates` and the page say about it.
    pub fn json(&self) -> Json {
        json!({
            "entities": self.entities(),
            "guardrails": self.guardrails(),
            "words": self.words.iter().map(|w| w.term.clone()).collect::<Vec<_>>(),
            "questions": self.questions(),
            "counts": self.counts(),
            "suggested_packs": self.suggested_packs(),
            "started_from": self.started_from(),
            "left_out": self.left_out,
            "notes": self.notes(),
        })
    }
}

/// Write a new space from `names` into `dir`: what `Source::Templates`, `lorefile init --template` and
/// the library call.
pub fn write_new(dir: &std::path::Path, id: &str, title: &str, names: &[String]) -> anyhow::Result<Vec<String>> {
    let b = assemble(names).map_err(|e| anyhow::anyhow!(e))?;
    b.write(dir, id, title)
}

/// The prefix a suggested pack is used with (`uses: [{pack: stripe, prefix: Stripe}]`), so its names never
/// meet a template's (`Customer`, `Campaign`, `MRR`); none for a pack whose names are its own already (`crm`'s
/// all start `Crm`, `google-sheets`'s `Sheet`). A test uses each beside every template that suggests it.
pub fn pack_prefix(pack: &str) -> Option<&'static str> {
    match pack {
        "shopify" => Some("Shopify"),
        "stripe" => Some("Stripe"),
        "amplitude" => Some("Amplitude"),
        "meta-ads" => Some("Meta"),
        "google-ads" => Some("Google"),
        _ => None,
    }
}

/// Every template with what it starts a space with (its core and shared parts included): `list_templates`,
/// `GET /api/templates` and `lorefile templates`.
pub fn list_json() -> Json {
    let list: Vec<Json> = all()
        .into_iter()
        .filter_map(|m| {
            let b = assemble(std::slice::from_ref(&m.name)).ok()?;
            let mut j = json!({ "name": m.name, "title": m.title, "summary": m.summary, "version": m.version, "with": m.with });
            if let (Some(o), Json::Object(more)) = (j.as_object_mut(), b.json()) {
                o.extend(more);
            }
            Some(j)
        })
        .collect();
    let mut prefixes = serde_json::Map::new();
    for p in all().iter().flat_map(|m| m.suggested_packs.iter()) {
        if let Some(x) = pack_prefix(p) {
            prefixes.insert(p.clone(), json!(x));
        }
    }
    json!({
        "templates": list,
        "pack_prefixes": prefixes,
        "note": "Pick one or more: a business may be two (software and services). Each brings Customer, Person and Offer (written once), its own entities with keys, links, words, a few guardrails and open questions only the owner can answer. No rows, no sources, no made-up company: everything is the space's own to rename or delete. To use them on a space, propose_patch {op: add_template, templates: [...], reason}: one change a person accepts, never written straight away; what the space has already is kept. Suggested packs are only suggested: add one with `uses:` if the business uses that tool, with its prefix from `pack_prefixes` (`{pack: stripe, prefix: Stripe}`) so its names never meet the template's.",
    })
}

// ---------------- adding templates to a space that may have definitions ----------------

/// `add_template {templates, reason}`: the picked templates added to the space `ws` plans against, as
/// one change. What the space has wins: an entity, a guardrail, a link or a word it has already is kept
/// as it is; a guardrail about an entity of the space's own is left out (its fields may differ), and so
/// is a word that names a field the space's entity hasn't. The template's links to an entity it kept
/// point at the space's. Returns the files to write, the manifest last (its areas and `started_from`).
/// The first file carries the one sentence the change is said in, with what was kept and left out;
/// the others say nothing of their own.
pub(crate) fn plan_add(ws: &crate::patch::Workspace, op: &Json) -> Result<Vec<crate::patch::Patch>, String> {
    let asked: Vec<String> = match op.get("templates") {
        Some(Json::Array(a)) => a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect(),
        Some(Json::String(s)) => vec![s.clone()],
        _ => return Err("add_template needs `templates`: the names of one template or more, such as [\"saas\", \"services\"] (list_templates names them)".into()),
    };
    let names = parse(&asked)?;
    let ont = ws.ont;
    let before: Vec<String> = match ont.manifest.extra.get("started_from") {
        Some(Yaml::Sequence(s)) => s.iter().filter_map(|v| v.as_str().map(str::to_string)).collect(),
        Some(Yaml::String(s)) => vec![s.clone()],
        _ => vec![],
    };
    let started = |n: &str| before.iter().any(|b| b.split('@').next() == Some(n));
    if names.iter().all(|n| started(n)) {
        return Err(format!("this space already started from {}: nothing to add", names.join(" and ")));
    }
    let b = assemble(&names)?;
    let has_entity = |n: &str| ont.types.keys().any(|k| k.eq_ignore_ascii_case(n));
    let fields_of = |n: &str| -> Vec<String> { ont.types.iter().find(|(k, _)| k.eq_ignore_ascii_case(n)).map(|(_, t)| t.properties.keys().cloned().collect()).unwrap_or_default() };
    let kept_entities: Vec<String> = b.entities().into_iter().filter(|e| has_entity(e)).collect();
    let is_kept = |e: &str| kept_entities.iter().any(|k| k.eq_ignore_ascii_case(e));
    // the two ends of each link the bundle writes, to tell what a guardrail on a link is about
    let mut link_ends: Vec<(String, String, String)> = Vec::new();
    for d in &b.defs {
        match &d.what {
            What::Entity { name, links, .. } => link_ends.extend(links.iter().map(|(l, to)| (l.clone(), name.clone(), to.clone()))),
            What::Link { name, from, to } => link_ends.push((name.clone(), from.clone(), to.clone())),
            _ => {}
        }
    }
    let about = |applies_to: &str| -> Vec<String> {
        match link_ends.iter().find(|(l, _, _)| l == applies_to) {
            Some((_, from, to)) => vec![from.clone(), to.clone()],
            None => vec![applies_to.to_string()],
        }
    };
    let mut kept: Vec<String> = kept_entities.iter().map(|e| format!("entity {}", e)).collect();
    let mut left: Vec<String> = Vec::new();
    let mut patches: Vec<crate::patch::Patch> = Vec::new();
    let mut taken: Vec<String> = Vec::new();
    let mut free = |rel: &str| -> String {
        let exists = |r: &str| ws.pending.contains_key(r) || crate::store::is_file(&ont.root, r) || taken.iter().any(|t| t == r);
        let mut at = rel.to_string();
        let mut n = 1;
        while exists(&at) {
            n += 1;
            at = match rel.rsplit_once('.') {
                Some((stem, ext)) => format!("{}-{}.{}", stem, n, ext),
                None => format!("{}-{}", rel, n),
            };
        }
        taken.push(at.clone());
        at
    };
    let mut placed: Vec<String> = Vec::new();
    // the space says what the business does already: the core's question asking for it is not asked
    let described = !description_unwritten(&ont.manifest.description);
    // a space with actions runs a guardrail only from an action that takes its entity, and none of its actions takes
    // an entity a template adds: each would only warn (W127), so they are left out and named
    let acts = !ont.actions.is_empty();
    for d in &b.defs {
        match &d.what {
            What::Entity { name, extends, where_field, .. } => {
                if is_kept(name) {
                    continue;
                }
                let mut text = d.text.clone();
                if described {
                    text = without_question(&text, DESCRIPTION_QUESTION);
                }
                // a kind of an entity the space kept, whose rows it picks by a field that entity hasn't
                if let (Some(p), Some(f)) = (extends, where_field) {
                    if is_kept(p) && !fields_of(p).iter().any(|x| x == f) {
                        text = text.lines().filter(|l| !l.starts_with("where:")).map(|l| format!("{}\n", l)).collect();
                        left.push(format!("{}'s `where: {{{}: …}}` (your {} has no field {})", name, f, p, f));
                    }
                }
                patches.push(crate::patch::Patch { file: free(&d.rel), text, kind: "entity".into(), name: name.clone(), summary: format!("added the entity {} (template {})", name, d.part) });
                placed.push(name.clone());
            }
            What::Guardrails { head, items } => {
                let mut body = String::new();
                let mut ids = Vec::new();
                for (id, applies_to, block) in items {
                    if ont.constraints.contains_key(id) {
                        kept.push(format!("guardrail {}", id));
                    } else if let Some(e) = about(applies_to).into_iter().find(|e| is_kept(e)) {
                        left.push(format!("guardrail {} (it is about your {})", id, e));
                    } else if acts {
                        left.push(format!("guardrail {} (no action of yours takes {}; it would never run)", id, about(applies_to).join(" or ")));
                    } else {
                        body.push_str(block);
                        ids.push(id.clone());
                    }
                }
                if !ids.is_empty() {
                    patches.push(crate::patch::Patch { file: free(&d.rel), text: format!("{}{}", head, body), kind: "guardrail".into(), name: ids.join(", "), summary: format!("added the guardrail{} {} (template {})", if ids.len() == 1 { "" } else { "s" }, ids.join(", "), d.part) });
                }
            }
            What::Link { name, from, to } => {
                if ont.relationship(name).iter().any(|r| r.from.eq_ignore_ascii_case(from)) {
                    kept.push(format!("link {}", name));
                } else if is_kept(from) {
                    left.push(format!("the link {} (it starts at your {})", name, from));
                } else {
                    patches.push(crate::patch::Patch { file: free(&d.rel), text: d.text.clone(), kind: "relationship".into(), name: name.clone(), summary: format!("added the link {} from {} to {} (template {})", name, from, to, d.part) });
                }
            }
        }
    }
    // the words, each with its questions: as their own glossary when the space has none yet, else in a file
    // of their own beside the space's (a word the space has is kept, and so is its file)
    let mut words = String::new();
    let mut n_words = 0;
    let mut questions: usize = patches.iter().map(|p| p.text.matches("status: open").count()).sum();
    for w in &b.words {
        let target_entity = w.means.split('.').next().unwrap_or("");
        let target_field = w.means.split_once('.').map(|(_, f)| f);
        if ont.glossary.iter().any(|g| g.term.eq_ignore_ascii_case(&w.term)) {
            kept.push(format!("the word \"{}\"", w.term));
        } else if let Some(e) = ont.types.keys().find(|e| e.eq_ignore_ascii_case(&w.term) && **e != w.means) {
            left.push(format!("the word \"{}\" ({} is an entity here)", w.term, e));
        } else if let (true, Some(f)) = (is_kept(target_entity), target_field) {
            if fields_of(target_entity).iter().any(|x| x == f) {
                words.push_str(&w.block);
                n_words += 1;
                questions += w.questions.len();
            } else {
                left.push(format!("the word \"{}\" (your {} has no field {})", w.term, target_entity, f));
            }
        } else if !is_kept(target_entity) && !placed.iter().any(|e| e == target_entity) {
            left.push(format!("the word \"{}\" ({} is not here)", w.term, target_entity));
        } else {
            words.push_str(&w.block);
            n_words += 1;
            questions += w.questions.len();
        }
    }
    if n_words > 0 {
        let header = "# Business words and what they mean here. From the templates; rename or delete freely.\nterms:\n";
        // the space's glossary.yaml when it holds no word (a blank space's `terms: []`), else a file of their own
        let no_words = |t: &str| serde_yaml::from_str::<Yaml>(t).ok().is_some_and(|y| y.get("terms").and_then(|t| t.as_sequence()).is_none_or(|t| t.is_empty()));
        let blank_glossary = ont.glossary.is_empty() && !ws.pending.contains_key("glossary.yaml") && crate::store::read(&ont.root, "glossary.yaml").map_or(true, |t| no_words(&t));
        let file = if blank_glossary { "glossary.yaml".to_string() } else { free("glossary/templates.yaml") };
        patches.push(crate::patch::Patch { file, text: format!("{}{}", header, words), kind: "term".into(), name: format!("{} words", n_words), summary: String::new() });
    }
    if patches.is_empty() {
        return Err(format!("everything in {} is already here: kept yours ({})", names.join(" and "), kept.join(", ")));
    }
    // the areas (a new one for each the space hasn't, entities added to one it has; an entity the space kept
    // stays where it is) and `started_from`, in the manifest
    let (text, mut domains) = crate::patch::domains_now(ws)?;
    for a in &b.areas {
        let new: Vec<String> = a.entities.iter().filter(|e| placed.contains(e)).filter(|e| !domains.iter().any(|d| d.types.contains(e))).cloned().collect();
        if new.is_empty() {
            continue;
        }
        match domains.iter_mut().find(|d| d.name.eq_ignore_ascii_case(&a.name)) {
            Some(d) => d.types.extend(new),
            None => domains.push(crate::schema::Domain { name: a.name.clone(), description: a.description.clone(), types: new, ..Default::default() }),
        }
    }
    let mut manifest = crate::patch::manifest_patch(&text, &domains, String::new(), "started_from");
    let mut from: Vec<String> = before.clone();
    for s in b.started_from() {
        if !from.iter().any(|f| f.split('@').next() == s.split('@').next()) {
            from.push(s);
        }
    }
    let doc: Yaml = serde_yaml::from_str(&manifest.text).map_err(|e| format!("ontology.yaml does not parse: {}", e))?;
    let mut extra = doc.get("extra").and_then(|x| x.as_mapping()).cloned().unwrap_or_default();
    extra.insert(Yaml::String("started_from".into()), Yaml::Sequence(from.into_iter().map(Yaml::String).collect()));
    manifest.text = crate::patch::with_top_key(&manifest.text, "extra", Some(&Yaml::Mapping(extra)));
    manifest.kind = "space".into();
    patches.push(manifest);
    // one sentence for the whole change: what it adds, what it kept and what it left out
    let n_guardrails: usize = patches.iter().filter(|p| p.kind == "guardrail").map(|p| p.name.split(", ").count()).sum();
    let mut said = format!(
        "Start from the {} template{}: {} entities, {} guardrails, {} words, {} open questions",
        b.templates.iter().map(|t| t.title.as_str()).collect::<Vec<_>>().join(" and "),
        if b.templates.len() == 1 { "" } else { "s" },
        placed.len(),
        n_guardrails,
        n_words,
        questions
    );
    if !kept.is_empty() {
        said.push_str(&format!(". Kept yours: {}", kept.join(", ")));
    }
    if !left.is_empty() {
        said.push_str(&format!(". Left out: {}", left.join(", ")));
    }
    for n in b.notes() {
        said.push_str(&format!(". {}", n.trim_end_matches('.')));
    }
    for p in patches.iter_mut() {
        p.summary = String::new();
    }
    patches[0].summary = said;
    Ok(patches)
}

/// Whether a space's description says nothing yet of what the business does: empty, or a new space's own
/// placeholder (this one, or the instruction earlier builds wrote).
fn description_unwritten(d: &str) -> bool {
    let d = d.trim();
    d.is_empty() || d.ends_with(NOT_WRITTEN) || d.contains("Say in one or two sentences what this business does")
}

/// A definition's text without its open question `id`: the entry's lines, and `decided:` when it was the only one.
/// The templates' own files write an entry as `  - id:` lines under a top-level `decided:`; a test holds them to it.
fn without_question(text: &str, id: &str) -> String {
    let Some(at) = text.find("\ndecided:\n") else { return text.to_string() };
    let (head, rest) = text.split_at(at + 1);
    let (_, items) = blocks(&rest["decided:\n".len()..], "  - id:");
    let want = format!("- id: {}", id);
    let kept: Vec<&String> = items.iter().filter(|b| b.lines().next().map(str::trim) != Some(want.as_str())).collect();
    if kept.len() == items.len() {
        return text.to_string();
    }
    if kept.is_empty() {
        return head.to_string();
    }
    format!("{}decided:\n{}", head, kept.into_iter().cloned().collect::<String>())
}

/// What `plan_add` would keep and leave out, for an answer that lists them: the first sentence of its plan.
pub(crate) fn kept_sentence(summaries: &[String]) -> Option<String> {
    summaries.iter().find(|s| s.starts_with("Start from the ")).cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What `build.rs` compiled in is the folder, file for file and byte for byte.
    #[test]
    fn the_embedded_templates_are_the_folder() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("templates");
        let mut on_disk: Vec<(String, Vec<u8>)> = Vec::new();
        let mut stack = vec![root.clone()];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(&d).unwrap().flatten() {
                let p = e.path();
                if e.file_name().to_string_lossy().starts_with('.') {
                    continue;
                }
                if p.is_dir() {
                    stack.push(p);
                } else {
                    on_disk.push((p.strip_prefix(&root).unwrap().to_string_lossy().replace('\\', "/"), std::fs::read(&p).unwrap()));
                }
            }
        }
        on_disk.sort();
        let mut embedded: Vec<(String, Vec<u8>)> = embedded::FILES.iter().map(|(_, rel, b)| (rel.to_string(), b.to_vec())).collect();
        embedded.sort();
        assert_eq!(embedded.iter().map(|(r, _)| r.clone()).collect::<Vec<_>>(), on_disk.iter().map(|(r, _)| r.clone()).collect::<Vec<_>>());
        assert!(embedded == on_disk, "a file's bytes differ from the folder's");
    }

    #[test]
    fn every_template_file_splits_into_its_items() {
        for m in all() {
            let b = assemble(&[m.name.clone()]).unwrap_or_else(|e| panic!("{}: {}", m.name, e));
            // `without_question` cuts an entry out of `decided:`, which comes last, each entry an `  - id:` line
            for d in &b.defs {
                if let Some(at) = d.text.find("\ndecided:\n") {
                    let rest = &d.text[at + "\ndecided:\n".len()..];
                    assert!(rest.lines().all(|l| l.starts_with("  ")), "{}: `decided:` comes last in {}", d.part, d.rel);
                    assert_eq!(rest.lines().filter(|l| l.starts_with("  - ")).count(), rest.lines().filter(|l| l.starts_with("  - id: ")).count(), "{}", d.rel);
                }
            }
        }
        assert_eq!(names(), ["d2c", "saas", "services", "agency"]);
    }

    #[test]
    fn a_question_is_cut_out_of_decided() {
        let text = "entity: Offer\ndecided:\n  - id: a\n    by: X\n    statement: A?\n    status: open\n  - id: b\n    by: X\n    statement: B?\n    status: open\n";
        assert_eq!(without_question(text, "a"), "entity: Offer\ndecided:\n  - id: b\n    by: X\n    statement: B?\n    status: open\n");
        assert_eq!(without_question(&without_question(text, "a"), "b"), "entity: Offer\n");
        assert_eq!(without_question(text, "c"), text);
        let offer = assemble(&["d2c".into()]).unwrap().defs.into_iter().find(|d| d.rel == "types/offer.yaml").unwrap();
        assert!(offer.text.contains("what-we-sell") && !without_question(&offer.text, DESCRIPTION_QUESTION).contains("decided:"));
        assert!(description_unwritten("") && description_unwritten(&format!("Acme. {}", NOT_WRITTEN)) && !description_unwritten("We sell socks."));
    }

    #[test]
    fn saas_and_services_start_as_the_spec_says() {
        let b = assemble(&["saas".into(), "services".into()]).unwrap();
        assert_eq!(b.counts(), Counts { entities: 14, guardrails: 7, words: 14, questions: 12 });
        assert_eq!(b.suggested_packs(), ["stripe", "amplitude", "crm"]);
        assert_eq!(b.started_from(), ["saas@1", "services@1"]);
        assert_eq!(b.entities().iter().filter(|e| *e == "Invoice").count(), 1);
        // revenue is what is billed in a business that invoices (0.4.27 review, B7): never the price list
        assert_eq!(b.words.iter().find(|w| w.term == "revenue").map(|w| w.means.as_str()), Some("Invoice.amount"));
        assert!(b.left_out.is_empty(), "{:?}", b.left_out);
    }

    #[test]
    fn revenue_is_what_a_shop_takes_or_what_is_billed() {
        let shop = assemble(&["d2c".into()]).unwrap();
        assert_eq!(shop.words.iter().find(|w| w.term == "revenue").map(|w| w.means.as_str()), Some("Order.total"));
        // with a template that invoices, the invoice part comes first and its revenue is kept, said once
        let both = assemble(&["d2c".into(), "saas".into()]).unwrap();
        assert_eq!(both.words.iter().filter(|w| w.term == "revenue").map(|w| w.means.as_str()).collect::<Vec<_>>(), ["Invoice.amount"]);
        assert!(both.left_out.iter().any(|l| l.contains("\"revenue\" from d2c")), "{:?}", both.left_out);
        assert_eq!(both.questions().iter().filter(|q| q.starts_with("What counts as revenue")).count(), 1);
    }

    #[test]
    fn an_unknown_name_is_refused_with_the_list() {
        let e = parse_text("template:saas,shop").unwrap_err();
        assert!(e.contains("no template called 'shop'") && e.contains("d2c, saas, services, agency"), "{}", e);
        assert_eq!(parse_text("Services, saas").unwrap(), ["saas", "services"]);
    }

    #[test]
    fn services_and_agency_share_one_retainer() {
        // a retainer is one thing in both (0.4.27 review, S4, S9): a kind of Engagement, written once with the time spent on it
        let b = assemble(&["services".into(), "agency".into()]).unwrap();
        let retainer: Vec<&Word> = b.words.iter().filter(|w| w.term == "retainer").collect();
        assert_eq!((retainer.len(), retainer[0].means.as_str(), retainer[0].part.as_str()), (1, "Retainer", "work"));
        assert!(b.left_out.is_empty(), "{:?}", b.left_out);
        for e in ["Engagement", "Retainer", "Deliverable", "TimeEntry"] {
            assert_eq!(b.entities().iter().filter(|x| *x == e).count(), 1, "{}", e);
        }
        let agency = assemble(&["agency".into()]).unwrap();
        assert!(agency.entities().contains(&"TimeEntry".to_string()), "{:?}", agency.entities());
    }

    #[test]
    fn agency_and_d2c_say_what_picking_both_means() {
        assert!(assemble(&["agency".into()]).unwrap().notes().is_empty());
        let both = assemble(&["d2c".into(), "agency".into()]).unwrap();
        assert_eq!(both.notes().len(), 1);
        assert!(both.notes()[0].contains("Add a client space"), "{:?}", both.notes());
    }
}
