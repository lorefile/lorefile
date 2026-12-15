//! Walks an ontology folder and parses every YAML file into raw schema objects.
//! Files are classified by their top-level keys, not by folder name, so people
//! can organise folders however they like.

use crate::schema::*;
use anyhow::{Context, Result};
use serde_yaml::Value as Yaml;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

#[derive(Debug, Default)]
pub struct Raw {
    pub root: PathBuf,
    /// The folder as the caller named it, which may be a link: the spaces beside it are beside this one.
    pub named: PathBuf,
    pub manifest: Option<Manifest>,
    pub types: Vec<TypeDef>,
    pub relationships: Vec<RelationshipStandalone>,
    pub constraints: Vec<Constraint>,
    pub actions: Vec<ActionDef>,
    pub sources: Vec<SourceDef>,
    pub glossary: Vec<GlossaryTerm>,
    pub metrics: Vec<MetricDef>,
    pub functions: Vec<FunctionDef>,
    /// Known questions (preview `known-questions@1`, 0.4.22): files whose top key is `questions:`.
    pub questions: Vec<crate::questions::QuestionDef>,
    /// `fields/*.yaml`: named groups of fields entities include (format 3).
    pub field_sets: Vec<FieldSet>,
    /// Files that hold both `metrics:` and `functions:` (format 3).
    pub logic_files: Vec<String>,
    /// `trust.yaml`: who stands behind what. `None` when the space has no such file.
    pub trust: Option<TrustBook>,
    /// `people.yaml`: other spellings, teams, who left. `None` when the space has no such file.
    pub people: Option<PeopleFile>,
    pub files: Vec<String>,
    /// Problems found while loading (bad YAML, unrecognised files).
    pub problems: Vec<String>,
    /// The files that did not load, each with the names its text seems to define: what the
    /// errors about unknown names that follow from it are about.
    pub failed: Vec<(String, Vec<String>)>,
    /// `format:` in ontology.yaml, read before anything else is parsed.
    pub format: Option<u32>,
    /// The space needs a newer Lorefile: its format is above `schema::FORMAT`. The
    /// unknown-field problems such a space gives are folded into this one sentence.
    pub newer_format: Option<u32>,
    /// The bases (`uses:`) whose own format is newer than this binary reads: label and format.
    /// They are not loaded, and the space is refused in E019's sentence naming the first.
    pub newer_bases: Vec<(String, u32)>,
    /// A `format:` that is not a whole number (`5.0`, `"5"`, `-1`, a number too big to read):
    /// whose (`None` for this space, else the base's label) and what it says. Refused like a newer
    /// format, since this build can't tell which format the space is in.
    pub odd_formats: Vec<(Option<String>, String)>,
    /// What the space's own files write that format 4 added, read from their text
    /// (`format4::uses_4`): the spellings a compiled space no longer shows (a key list of one, an
    /// input's long form, a format-4 key written empty) count as much as the rest.
    pub spelled_4: Vec<&'static str>,
    /// Keys in a conversion's `{ divide_by: n }` that Lorefile doesn't read (W165): (file, entity,
    /// words). Serde can't refuse them there (the conversion is a word or that mapping), and
    /// refusing them would refuse a space 0.3.4 reads; format 5 does.
    pub unread: Vec<(String, String, String)>,
    /// The space's own format on disk is older than this binary writes (`schema::FORMAT`): the
    /// number it says (1 when it says none). Its files were read through the migrate steps in
    /// memory (`migrate::up`), `validate` warns W157, and every save is refused until a person
    /// runs `lorefile migrate`.
    pub older_format: Option<u32>,
    /// What the migrate steps changed, file by file, reading an older space in memory: what
    /// `lorefile migrate --dry-run` lists.
    pub migrated: Vec<crate::migrate::Change>,
    /// Load problems with a code of their own (not E001): `(code, file, sentence)`. E039, a format 4
    /// spelling in a format 5 file.
    pub coded: Vec<(&'static str, String, String)>,
    /// `preview:` as the manifest writes it, and the entries that read (format freeze spec, 3a).
    pub previews_listed: Vec<String>,
    pub previews_on: Vec<crate::preview::Named>,
    /// Every place a file (this space's or a base's) writes a key a preview adds.
    pub preview_uses: Vec<crate::preview::Use>,
    /// E036 and E037, judged on the YAML before the strict parse.
    pub preview_diags: Vec<crate::validate::Diag>,
    /// The space says this binary's format on disk (`format: 5`): its files are read as written,
    /// and a format 4 spelling in one is E039.
    pub current: bool,
    /// What `uses:` loaded (format 4): "pack shopify", "space client-base".
    pub used: Vec<String>,
    /// Every base loaded beneath this space, at any depth: what `uses:` brought, and their bases.
    pub reached: Vec<String>,
    /// For each base loaded (by label), the base this space's `uses:` lists that brought it (itself
    /// for one listed directly): "space deep" → "space mid" (#75, the 0.4.4 review, ontology 2).
    pub through: indexmap::IndexMap<String, String>,
    /// The used definitions this space writes again, and so overrides (W147).
    pub overrides: Vec<crate::compose::Override>,
    /// The params the used bases declare: name → `{description, values, default}` or a value.
    pub declared_params: indexmap::IndexMap<String, Yaml>,
    /// The changes laid over the folder to load it (`load_with`): what `validate`'s second compile
    /// without `private/` lays over too (E041), so a proposed change is checked as it would be.
    pub applied: Overrides,
    /// For a space kept in a store (#72): the folder its rows are read from (`Store::rows`), or
    /// `None` when the store names none. A folder's rows are under its root, as always.
    pub rows: Option<PathBuf>,
    /// For a space kept in a store (#72): its manifest's name and text as the store held them when
    /// this was loaded, whatever `applied` lays over it. What is private is worked out from this,
    /// long after the load, and never from a read that may fail then.
    pub own_manifest: Option<(String, String)>,
}

/// Changes laid over the folder without touching the disk: relative path →
/// `Some(text)` for a new or replaced file, `None` for a deleted one. The edit
/// flow checks a proposed change by loading the folder with it applied.
pub type Overrides = HashMap<String, Option<String>>;

pub fn load(root: &Path) -> Result<Raw> {
    load_with(root, &Overrides::new())
}

/// Load the folder as it would look with `overrides` applied. A space kept in a store (#72) is read
/// through it: its anchor names no folder, and its files are the store's (`store::listed`).
pub fn load_with(root: &Path, overrides: &Overrides) -> Result<Raw> {
    let bound = crate::store::binding(root);
    let named = root.to_path_buf();
    let root = match &bound {
        Some(b) => b.root.clone(),
        None => root
            .canonicalize()
            .with_context(|| format!("ontology folder not found: {}", root.display()))?,
    };
    let mut raw = Raw {
        root: root.clone(),
        named,
        applied: overrides.clone(),
        // made whole, as a folder's root is, so a row's path reads the same through a store
        rows: bound.as_ref().map(|b| b.store.rows().map(|r| r.canonicalize().unwrap_or(r)).unwrap_or_else(|| b.root.clone())),
        ..Default::default()
    };
    let mut seen: HashSet<String> = HashSet::new();
    // `params:` in ontology.yaml (format 4) fill `{{name}}` in every file as it is read
    let manifest_rel = manifest_rel(&root, overrides);
    let manifest_text = match overrides.get(manifest_rel) {
        Some(Some(t)) => Some(t.clone()),
        Some(None) => None,
        None => crate::store::read(&root, manifest_rel).ok(),
    };
    // the space's own number, read first: an older space's files go through the migrate steps in
    // memory, and its manifest too before its params are read
    let manifest_value: Option<Yaml> = manifest_text.as_deref().filter(|t| crate::plainyaml::too_deep(manifest_rel, t).is_none()).and_then(|t| serde_yaml::from_str(t).ok());
    let disk = manifest_value.as_ref().map(format_of).unwrap_or(Ok(None));
    raw.older_format = match disk {
        Ok(f) if f.unwrap_or(1) < FORMAT => Some(f.unwrap_or(1)),
        _ => None,
    };
    raw.current = matches!(disk, Ok(Some(f)) if f == FORMAT);
    // `preview:` as written, for a manifest that doesn't parse (a typo inside `policy:`): the gate
    // still knows which previews are on, so it never says to turn on one that is (0.4.4 review, S6)
    let listed_as_written: Vec<String> = match manifest_value.as_ref().and_then(|v| v.get("preview")) {
        Some(Yaml::Sequence(list)) => list.iter().filter_map(|x| x.as_str().map(str::to_string)).collect(),
        _ => Vec::new(),
    };
    let manifest: Option<Manifest> = manifest_value.map(|mut v| {
        if raw.older_format.is_some() {
            crate::migrate::up(manifest_rel, &mut v);
        }
        v
    }).and_then(|v| serde_yaml::from_value(v).ok());
    // previews (format freeze spec, 3a): the space's own list, read before any file is parsed, so
    // the gate can judge each file's preview keys
    raw.previews_listed = manifest.as_ref().map(|m| m.preview.clone()).unwrap_or(listed_as_written);
    raw.previews_on = crate::preview::read(&raw.previews_listed).0;
    // a value that could change what the files define, not just a value in them, fills nothing
    // and is a load error (E001) that names the param
    for p in manifest.as_ref().map(crate::compose::param_problems).unwrap_or_default() {
        raw.problems.push(format!("ontology.yaml: {}", p));
    }
    let params = manifest.as_ref().map(crate::compose::param_values).unwrap_or_default();

    // a store's files, in the order a folder's walk gives them (#72)
    if let Some(b) = &bound {
        let listed = crate::store::listed(b).map_err(anyhow::Error::msg)?;
        let own = self::manifest_rel(&root, &Overrides::new());
        if let Ok(text) = b.read(own) {
            // read by its name above and through the list below: a list without it would give a space
            // with its format and without its policy and its packs
            if !listed.iter().any(|f| f == own) {
                anyhow::bail!("the store gives {} when asked for it and leaves it out of its list, so the space can't be read whole: `Store::list` names every file", own);
            }
            raw.own_manifest = Some((own.to_string(), text));
        }
        for rel in listed {
            seen.insert(rel.clone());
            let text = match overrides.get(&rel) {
                Some(None) => continue,
                Some(Some(text)) => text.clone(),
                None => b.read(&rel).with_context(|| format!("reading {}", rel))?,
            };
            let text = if rel == manifest_rel { text } else { crate::compose::fill(&text, &params) };
            ingest(&mut raw, &rel, &text);
        }
    }
    // a folder's files (a store's anchor is no folder: never walked)
    let walk = bound.is_none().then(|| {
        WalkDir::new(&root).sort_by_file_name().into_iter().filter_entry(|e| {
            let name = e.file_name().to_string_lossy();
            !(name == "data" || name.starts_with('.') || name == "target")
        })
    });
    for entry in walk.into_iter().flatten() {
        let entry = entry?;
        let path = entry.path();
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
        if !entry.file_type().is_file() || !(ext == "yaml" || ext == "yml") {
            continue;
        }
        let rel = path
            .strip_prefix(&root)
            .unwrap_or(path)
            .to_string_lossy()
            .to_string();
        seen.insert(rel.clone());
        let text = match overrides.get(&rel) {
            // deleted in this proposal
            Some(None) => continue,
            Some(Some(text)) => text.clone(),
            None => std::fs::read_to_string(path).with_context(|| format!("reading {}", rel))?,
        };
        let text = if rel == manifest_rel { text } else { crate::compose::fill(&text, &params) };
        ingest(&mut raw, &rel, &text);
    }

    // files the proposal adds
    let mut added: Vec<(&String, &String)> = overrides
        .iter()
        .filter_map(|(rel, text)| text.as_ref().map(|t| (rel, t)))
        .filter(|(rel, _)| !seen.contains(*rel))
        .collect();
    added.sort();
    for (rel, text) in added {
        let text = if rel == manifest_rel { text.clone() } else { crate::compose::fill(text, &params) };
        ingest(&mut raw, rel, &text);
    }
    // a store's file that could not be read is not a file that isn't there (#72): the manifest above
    // reads as none then, and the space as an old one
    if let Some(e) = bound.as_ref().and_then(|_| crate::store::failure()) {
        anyhow::bail!("{}", e);
    }
    // the packs and spaces this one is built on (format 4), and the variants its params rule out
    crate::compose::apply(&mut raw, &root);
    crate::compose::drop_variants(&mut raw);
    // an older space answers who approves as 0.3.x did: its one approver as written, `Nobody` too
    // (0.4.0 review, E7)
    if raw.older_format.is_some() {
        for a in raw.actions.iter_mut() {
            a.requires_approval_from = Approval::words_for_format_4(&a.approvals, a.file.starts_with("uses/pack-"));
        }
    }
    raw.spelled_4.sort();
    raw.spelled_4.dedup();
    if let Some(f) = raw.format.filter(|f| *f > FORMAT) {
        raw.newer_format = Some(f);
        // what a newer format adds (new keys, new kinds of file) is folded into E019's one sentence
        raw.problems.retain(|p| !p.contains("unknown field") && !p.contains("unknown variant") && !p.contains("unrecognised file"));
    }
    // a preview this copy doesn't have (E036): its keys are folded into that sentence, as E019's are
    let e036 = crate::preview::e036(&raw.previews_listed, &raw.preview_uses);
    if !e036.is_empty() {
        raw.problems.retain(|p| !p.contains("unknown field"));
        raw.preview_diags.extend(e036);
    }
    Ok(raw)
}

/// A manifest's `format:`: `None` when it says none (or nothing after the key), the number when it
/// is a whole number, and `Err` with what it says otherwise: `5.0`, `"5"`, `-1`, a list, a number
/// too big to be a format. `4.0` is refused too: a format is
/// written as a whole number, and a space that isn't can't say which format it is in.
pub fn format_of(manifest: &Yaml) -> std::result::Result<Option<u32>, String> {
    match manifest.get("format") {
        None | Some(Yaml::Null) => Ok(None),
        Some(Yaml::Number(n)) if n.as_u64().and_then(|f| u32::try_from(f).ok()).is_some() => Ok(n.as_u64().and_then(|f| u32::try_from(f).ok())),
        Some(other) => Err(serde_yaml::to_string(other).map(|t| t.trim().to_string()).unwrap_or_else(|_| "?".into())),
    }
}

/// The space's own `format:` read into `raw`: the larger of what its manifests say, or the words of
/// one that is no whole number.
fn read_format(raw: &mut Raw, value: &Yaml) {
    match format_of(value) {
        Ok(Some(f)) => raw.format = Some(raw.format.map_or(f, |g| g.max(f))),
        Ok(None) => {}
        Err(said) => {
            if !raw.odd_formats.iter().any(|(w, s)| w.is_none() && *s == said) {
                raw.odd_formats.push((None, said));
            }
        }
    }
}

/// The manifest's file at the root of a space: `ontology.yaml`, or `ontology.yml` when only that
/// one is there (with `overrides` laid over the folder). Its `params:` fill the other files, and
/// a save that raises the format writes this file.
pub fn manifest_rel(root: &Path, overrides: &Overrides) -> &'static str {
    let there = |n: &str| match overrides.get(n) {
        Some(t) => t.is_some(),
        None => crate::store::is_file(root, n),
    };
    if !there("ontology.yaml") && there("ontology.yml") {
        "ontology.yml"
    } else {
        "ontology.yaml"
    }
}

/// Parse one file's text and file it under the right list.
fn ingest(raw: &mut Raw, rel: &str, text: &str) {
    if text.trim().is_empty() {
        return;
    }
    raw.files.push(rel.to_string());
    // brackets nested past what the parser reads in fair time: refused in one sentence before it
    // is parsed, whoever wrote the file (0.4.0 review, S7)
    if let Some(s) = crate::plainyaml::too_deep(rel, text) {
        raw.problems.push(s);
        raw.failed.push((rel.to_string(), names_in(text)));
        return;
    }
    let value: Yaml = match serde_yaml::from_str(text) {
        Ok(v) => v,
        Err(e) => {
            raw.problems.push(format!("{}: invalid YAML: {}", rel, e));
            raw.failed.push((rel.to_string(), names_in(text)));
            // a manifest that doesn't parse still says its format on a line of its own (a number
            // too big to read is one reason it doesn't): read from the line, as for one that parses
            if rel == "ontology.yaml" || rel == "ontology.yml" {
                if let Some(line) = text.lines().find_map(|l| l.strip_prefix("format:")) {
                    let said = line.split(" #").next().unwrap_or("").trim();
                    let value = serde_yaml::from_str::<Yaml>(&format!("format: {}", said)).unwrap_or_else(|_| {
                        let mut m = serde_yaml::Mapping::new();
                        m.insert(Yaml::String("format".into()), Yaml::String(said.to_string()));
                        Yaml::Mapping(m)
                    });
                    read_format(raw, &value);
                }
            }
            return;
        }
    };
    // the manifest's number, read before anything is parsed strictly (and again where `classify`
    // finds a manifest under another path): a newer format's keys fold into E019's one sentence
    if rel == "ontology.yaml" || rel == "ontology.yml" {
        read_format(raw, &value);
    }
    let mut value = value;
    if raw.older_format.is_some() {
        // what format 4 added, as the file spells it: a compiled space has lost some spellings
        raw.spelled_4.extend(crate::format4::uses_4(rel, &value));
        // an older space is read as it would be in format 5 (W157 says so; nothing is written)
        let changes = crate::migrate::up(rel, &mut value);
        raw.migrated.extend(changes);
    } else if raw.current {
        // plain YAML (D7): a tag, an anchor or alias, a merge key or a second document is E043
        raw.coded.extend(crate::plainyaml::coded(rel, text));
        // a format 4 spelling in a format 5 file: one sentence naming the new word (E039), and the
        // file still loads, so nothing else is said about it
        for c in crate::migrate::spellings(rel, &mut value) {
            raw.coded.push(("E039", rel.to_string(), c.e039()));
        }
    }
    for (entity, words) in unread_keys(&value) {
        if raw.older_format.is_some() {
            raw.unread.push((rel.to_string(), entity, words));
        } else {
            // format 5 refuses a key beside `divide_by` as it refuses any unknown key
            raw.problems.push(format!("{}: unknown field: {}", rel, words));
        }
    }
    // a key a preview adds, judged before the strict parse (E037), and counted for E036 and W154
    raw.preview_uses.extend(crate::preview::uses_in(rel, &value));
    let gated = crate::preview::gate(&raw.previews_on, rel, &value);
    raw.preview_diags.extend(gated);
    if let Err(e) = classify(raw, rel, value) {
        // keep the cause: "parsing constraints: unknown field `severty`, expected one of …"
        raw.problems.push(format!("{}: {:#}", rel, e));
        raw.failed.push((rel.to_string(), names_in(text)));
    }
}

/// The keys a file's conversions write beside `divide_by`, which Lorefile doesn't read: (entity,
/// words). Format 4 keeps them with W165 (`{ divide_by: 100, roundd: 2 }` loads, and `roundd` does
/// nothing); format 5 refuses them. Read after the migrate steps, so in format 5's spelling.
fn unread_keys(v: &Yaml) -> Vec<(String, String)> {
    let types: Vec<&Yaml> = if v.get("entity").is_some() { vec![v] } else { v.get("entities").and_then(|l| l.as_sequence()).map(|l| l.iter().collect()).unwrap_or_default() };
    let mut out = Vec::new();
    for t in types {
        let name = t.get("entity").and_then(|n| n.as_str()).unwrap_or("").to_string();
        let mut bindings: Vec<(String, &Yaml)> = Vec::new();
        for (which, key) in [("binding", "source"), ("sample", "sample")] {
            if let Some(b) = t.get(key) {
                bindings.push((which.to_string(), b));
            }
        }
        for (i, c) in t.get("copies").and_then(|l| l.as_sequence()).into_iter().flatten().enumerate() {
            bindings.push((format!("copy {}", i + 1), c));
        }
        for (which, b) in bindings {
            for (field, c) in b.get("convert").and_then(|c| c.as_mapping()).into_iter().flatten() {
                let Some(m) = c.as_mapping().filter(|m| m.contains_key("divide_by")) else { continue };
                let field = field.as_str().unwrap_or("");
                for k in m.keys().filter_map(|k| k.as_str()).filter(|k| *k != "divide_by") {
                    out.push((name.clone(), format!("{}: its {}'s conversion of `{}` says `{}:`, which Lorefile doesn't read: a conversion is a word ({}) or `{{ divide_by: n }}`, and this key does nothing", name, which, field, k, CONVERT_WORDS.join(", "))));
                }
            }
        }
    }
    out
}

/// A used base's file, already parsed (and renamed under its prefix), filed as `classify` files
/// one read from disk; a problem is kept as `ingest` keeps it.
pub(crate) fn classify_value(raw: &mut Raw, rel: &str, value: Yaml) {
    raw.files.push(rel.to_string());
    if let Err(e) = classify(raw, rel, value) {
        raw.problems.push(format!("{}: {:#}", rel, e));
    }
}

/// The names a file that did not load looks like it defines, read from its text: a top-level
/// `entity:` (or format 4's `type:`), `connection:`, `metric:`, `function:`, `action:` or
/// `relationship:`, and the same keys (and `id:`, `term:`) at the start of a list item.
fn names_in(text: &str) -> Vec<String> {
    static RE: std::sync::OnceLock<Option<regex::Regex>> = std::sync::OnceLock::new();
    let Some(re) = RE.get_or_init(|| regex::Regex::new(r#"(?m)^(?:\s*-\s*\{?\s*)?(entity|type|connection|metric|function|action|relationship|field_set|id|term)\s*:\s*["']?([A-Za-z0-9_.\-]+)"#).ok()).as_ref() else { return vec![] };
    let mut out: Vec<String> = Vec::new();
    for c in re.captures_iter(text) {
        let whole = c.get(0).map(|m| m.as_str()).unwrap_or("");
        // `id:` and `term:` name something only as a list item
        if matches!(&c[1], "id" | "term") && !whole.trim_start().starts_with('-') {
            continue;
        }
        let name = c[2].to_string();
        if !out.contains(&name) {
            out.push(name);
        }
    }
    out
}

fn has(value: &Yaml, key: &str) -> bool {
    value.get(key).is_some()
}

fn classify(raw: &mut Raw, rel: &str, value: Yaml) -> Result<()> {
    let file_name = Path::new(rel)
        .file_name()
        .map(|f| f.to_string_lossy().to_string())
        .unwrap_or_default();

    if has(&value, "entity") {
        let mut t: TypeDef = serde_yaml::from_value(value).context("parsing entity")?;
        t.file = rel.to_string();
        raw.types.push(t);
    } else if has(&value, "entities") {
        let f: TypesFile = serde_yaml::from_value(value).context("parsing entities list")?;
        for mut t in f.types {
            t.file = rel.to_string();
            raw.types.push(t);
        }
    } else if has(&value, "relationship") {
        let mut r: RelationshipStandalone =
            serde_yaml::from_value(value).context("parsing relationship")?;
        r.file = rel.to_string();
        raw.relationships.push(r);
    } else if has(&value, "relationships") {
        let f: RelationshipsFile =
            serde_yaml::from_value(value).context("parsing relationships list")?;
        for mut r in f.relationships {
            r.file = rel.to_string();
            raw.relationships.push(r);
        }
    } else if has(&value, "constraints") {
        let f: ConstraintsFile =
            serde_yaml::from_value(value).context("parsing constraints")?;
        for mut c in f.constraints {
            c.file = rel.to_string();
            raw.constraints.push(c);
        }
    } else if has(&value, "action") {
        let mut a: ActionDef = serde_yaml::from_value(value).context("parsing action")?;
        a.file = rel.to_string();
        a.requires_approval_from = Approval::words(&a.approvals);
        raw.actions.push(a);
    } else if has(&value, "actions") {
        let f: ActionsFile = serde_yaml::from_value(value).context("parsing actions list")?;
        for mut a in f.actions {
            a.file = rel.to_string();
            a.requires_approval_from = Approval::words(&a.approvals);
            raw.actions.push(a);
        }
    } else if has(&value, "connection") {
        let mut s: SourceDef = serde_yaml::from_value(value).context("parsing source")?;
        s.file = rel.to_string();
        raw.sources.push(s);
    } else if has(&value, "sources") {
        let f: SourcesFile = serde_yaml::from_value(value).context("parsing sources list")?;
        for mut s in f.sources {
            s.file = rel.to_string();
            raw.sources.push(s);
        }
    } else if has(&value, "metrics") && has(&value, "functions") {
        // `logic/<area>.yaml` with both (format 3)
        let f: LogicFile = serde_yaml::from_value(value).context("parsing metrics and functions")?;
        for mut m in f.metrics {
            m.file = rel.to_string();
            raw.metrics.push(m);
        }
        for mut x in f.functions {
            x.file = rel.to_string();
            raw.functions.push(x);
        }
        raw.logic_files.push(rel.to_string());
    } else if has(&value, "field_set") {
        let mut s: FieldSet = serde_yaml::from_value(value).context("parsing field set")?;
        s.file = rel.to_string();
        raw.field_sets.push(s);
    } else if has(&value, "field_sets") {
        let f: FieldSetsFile = serde_yaml::from_value(value).context("parsing field sets list")?;
        for mut s in f.field_sets {
            s.file = rel.to_string();
            raw.field_sets.push(s);
        }
    } else if has(&value, "metric") {
        let mut m: MetricDef = serde_yaml::from_value(value).context("parsing metric")?;
        m.file = rel.to_string();
        raw.metrics.push(m);
    } else if has(&value, "metrics") {
        let f: MetricsFile = serde_yaml::from_value(value).context("parsing metrics list")?;
        for mut m in f.metrics {
            m.file = rel.to_string();
            raw.metrics.push(m);
        }
    } else if has(&value, "function") {
        let mut f: FunctionDef = serde_yaml::from_value(value).context("parsing function")?;
        f.file = rel.to_string();
        raw.functions.push(f);
    } else if has(&value, "functions") {
        let f: FunctionsFile = serde_yaml::from_value(value).context("parsing functions list")?;
        for mut x in f.functions {
            x.file = rel.to_string();
            raw.functions.push(x);
        }
    } else if has(&value, "questions") {
        // known questions (preview `known-questions@1`): the gate before the parse said E037 when it is off
        let f: crate::questions::QuestionsFile = serde_yaml::from_value(value).context("parsing known questions")?;
        for mut q in f.questions {
            q.file = rel.to_string();
            raw.questions.push(q);
        }
    } else if has(&value, "trust") {
        // the grades of private definitions live in private/trust.yaml, never in trust.yaml (format 5 spec, B2)
        let private = rel == crate::trust::PRIVATE_FILE;
        if rel != crate::trust::FILE && !private {
            anyhow::bail!("a `trust:` file is written by Lorefile as trust.yaml at the root of the space (or private/trust.yaml for private definitions), not here (and not under another name: rename a trust.yml to trust.yaml)");
        }
        let t: TrustFile = serde_yaml::from_value(value).with_context(|| format!("parsing {}", rel))?;
        match raw.trust.as_mut() {
            // private/trust.yaml's grade wins for a name both files hold
            Some(book) => crate::trust::merge(book, t.trust, private),
            None => raw.trust = Some(t.trust),
        }
    } else if has(&value, "people") {
        if rel != crate::people::FILE {
            anyhow::bail!("a `people:` file is written by Lorefile as people.yaml at the root of the space, not here (and not under another name)");
        }
        let f: PeopleFile = serde_yaml::from_value(value).context("parsing people.yaml")?;
        raw.people = Some(f);
    } else if has(&value, "terms") {
        let g: Glossary = serde_yaml::from_value(value).context("parsing glossary")?;
        raw.glossary.extend(g.terms.into_iter().map(|mut t| {
            t.file = rel.to_string();
            t
        }));
    } else if file_name == "ontology.yaml" || file_name == "ontology.yml" || has(&value, "areas") {
        // read before the strict parse: a newer format's keys are refused in E019's one sentence
        read_format(raw, &value);
        let m: Manifest = serde_yaml::from_value(value).context("parsing manifest")?;
        if raw.manifest.is_some() {
            anyhow::bail!("second manifest found; only one ontology.yaml is allowed");
        }
        raw.manifest = Some(m);
    } else {
        anyhow::bail!(
            "unrecognised file: expected one of entity/entities, relationship(s), constraints, action(s), connection/sources, metric(s), function(s), field_set(s), terms, trust, people, or ontology.yaml"
        );
    }
    Ok(())
}
