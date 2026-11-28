//! Spaces: one server, many ontologies. A "space" is one ontology folder.
//!
//! * Pointed at a folder that has an `ontology.yaml`, the server has one space
//!   (the old behaviour).
//! * Pointed at any other folder, every sub-folder with an `ontology.yaml` is a
//!   space: `spaces/acme/`, `spaces/brand-two/`. New spaces are created there.
//! * The examples and packs compiled into the binary are shipped spaces: their
//!   ids start with `@` (`@supply-chain`, `@meta-ads`), they are read-only, and
//!   they are written out under `<root>/.lorefile/examples/` at start-up so the
//!   loader and DuckDB can read them like any folder.

use crate::data::DataLayer;
#[cfg(feature = "duckdb")]
use crate::duck::Db;
use crate::load_ontology;
use crate::ontology::Ontology;
use crate::validate::Report;
use anyhow::{anyhow, bail, Context, Result};
use indexmap::IndexMap;
use serde::Serialize;
use serde_json::{json, Value as Json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
#[cfg(feature = "duckdb")]
use std::sync::Arc;

mod builtin {
    include!(concat!(env!("OUT_DIR"), "/builtin.rs"));
}

/// Files `lorefile init` writes, also the "starter" choice for a new space.
pub const STARTER: [(&str, &str); 5] = [
    ("ontology.yaml", include_str!("starter/ontology.yaml")),
    ("glossary.yaml", include_str!("starter/glossary.yaml")),
    ("types/customer.yaml", include_str!("starter/types/customer.yaml")),
    ("constraints/basics.yaml", include_str!("starter/constraints/basics.yaml")),
    ("actions/close_account.yaml", include_str!("starter/actions/close_account.yaml")),
];

#[derive(Debug, Clone, Serialize)]
pub struct Space {
    /// URL- and tool-safe id: the folder name, or `@name` for a shipped one.
    pub id: String,
    /// Shown in the picker: the folder name until the manifest is read.
    pub name: String,
    pub dir: PathBuf,
    /// Shipped inside the binary; always read-only.
    pub builtin: bool,
    /// `space` (yours), `example` or `pack`.
    pub group: String,
    /// Filled lazily from the manifest: title, description, counts, validity.
    #[serde(flatten)]
    pub stats: Option<Json>,
    /// Set when the space was just created: `on`, or why history is off.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub history: Option<String>,
    /// The people its owner fields and grades name, worked out with the stats: the page's owner
    /// picker suggests them in the other spaces (never shipped ones). Dropped with the stats.
    #[serde(skip)]
    pub owners: Option<Vec<String>>,
}

/// One compiled space plus its DuckDB, when that feature is on.
pub struct Loaded {
    pub dir: PathBuf,
    pub ont: Ontology,
    pub report: Report,
    /// What the YAML files looked like when this was loaded (count, bytes, newest change).
    pub fp: Fingerprint,
    /// The space's DuckDB, opened by the first request that asks a question of the rows (not
    /// when the space loads: a load, or the reload after a save, opens no database nobody uses).
    #[cfg(feature = "duckdb")]
    db: std::cell::OnceCell<Arc<Db>>,
    /// Opening DuckDB failed once (and said so): each request after opens its own.
    #[cfg(feature = "duckdb")]
    db_failed: std::cell::Cell<bool>,
    with_db: bool,
}

impl Loaded {
    pub fn open(dir: &Path, with_db: bool) -> Result<Loaded> {
        let (ont, report) = load_ontology(dir)?;
        Ok(Loaded {
            dir: dir.to_path_buf(),
            fp: fingerprint(dir),
            ont,
            report,
            #[cfg(feature = "duckdb")]
            db: std::cell::OnceCell::new(),
            #[cfg(feature = "duckdb")]
            db_failed: std::cell::Cell::new(false),
            with_db,
        })
    }

    /// Re-read the folder if any YAML file changed since it was loaded: the
    /// page, an agent over MCP, git and a text editor all write the same files.
    pub fn refresh(&mut self) -> bool {
        let now = fingerprint(&self.dir);
        if now == self.fp {
            return false;
        }
        self.reload();
        true
    }

    pub fn data(&self) -> DataLayer<'_> {
        #[cfg(feature = "duckdb")]
        if self.with_db {
            if let Some(db) = self.db.get() {
                return DataLayer::with_db(&self.ont, db.clone());
            }
            if !self.db_failed.get() {
                return DataLayer::sharing(&self.ont, crate::data::Shared { db: &self.db, failed: &self.db_failed, dir: &self.dir });
            }
        }
        DataLayer::new(&self.ont)
    }

    /// After a written save: take the space its check compiled (`Outcome::state`) as the new
    /// state, which is what reading the files again would give; with none, read them again.
    pub fn take_saved(&mut self, saved: Option<crate::edit::Kept>) {
        let Some(kept) = saved else { return self.reload() };
        let (ont, report) = *kept.0;
        *self = Loaded {
            dir: self.dir.clone(),
            fp: fingerprint(&self.dir),
            ont,
            report,
            #[cfg(feature = "duckdb")]
            db: std::cell::OnceCell::new(),
            #[cfg(feature = "duckdb")]
            db_failed: std::cell::Cell::new(false),
            with_db: self.with_db,
        };
    }

    /// Re-read the folder after a write. Keeps the old state if the reload fails.
    pub fn reload(&mut self) {
        match Loaded::open(&self.dir, self.with_db) {
            Ok(l) => *self = l,
            Err(e) => eprintln!("warn  reload of {} failed: {:#}", self.dir.display(), e),
        }
    }
}

pub struct Registry {
    pub root: PathBuf,
    /// True when `root` itself is an ontology folder (one space, no creating).
    pub single: bool,
    pub spaces: IndexMap<String, Space>,
    /// Where shipped examples were written, if they were.
    pub examples_dir: Option<PathBuf>,
    loaded: HashMap<String, Loaded>,
    with_db: bool,
}

/// (files, bytes, newest modification) over the YAML files of a folder. Cheap
/// enough to compute per request: an ontology is a few dozen small files.
pub type Fingerprint = (usize, u64, u128);

pub fn fingerprint(dir: &Path) -> Fingerprint {
    let mut n = 0usize;
    let mut bytes = 0u64;
    let mut newest = 0u128;
    for e in walkdir::WalkDir::new(dir)
        .into_iter()
        .filter_entry(|e| {
            let name = e.file_name().to_string_lossy();
            !(name.starts_with('.') || name == "data" || name == "target")
        })
        .filter_map(|e| e.ok())
    {
        if !e.file_type().is_file() {
            continue;
        }
        let name = e.file_name().to_string_lossy();
        if !(name.ends_with(".yaml") || name.ends_with(".yml")) {
            continue;
        }
        if let Ok(m) = e.metadata() {
            n += 1;
            bytes += m.len();
            if let Ok(t) = m.modified() {
                if let Ok(d) = t.duration_since(std::time::UNIX_EPOCH) {
                    newest = newest.max(d.as_nanos());
                }
            }
        }
    }
    (n, bytes, newest)
}

fn has_manifest(dir: &Path) -> bool {
    dir.join("ontology.yaml").is_file() || dir.join("ontology.yml").is_file()
}

/// `<root>/.lorefile`, created with a `.gitignore` that hides itself from git.
pub fn lorefile_dir(root: &Path) -> PathBuf {
    let d = root.join(".lorefile");
    if std::fs::create_dir_all(&d).is_ok() {
        let gi = d.join(".gitignore");
        if !gi.exists() {
            let _ = std::fs::write(gi, "*\n");
        }
    }
    d
}

/// Lower-case letters, digits and dashes; what a folder and a URL both accept.
pub fn slug(name: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for c in name.trim().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
            dash = false;
        } else if !dash && !out.is_empty() {
            out.push('-');
            dash = true;
        }
    }
    let s = out.trim_end_matches('-').to_string();
    s.chars().take(48).collect::<String>().trim_end_matches('-').to_string()
}

/// Write the shipped examples and packs under `dest`. Only files whose bytes
/// differ are rewritten, so a restart is cheap. Returns the shipped spaces.
fn extract_builtin(dest: &Path) -> Result<Vec<Space>> {
    let mut seen: IndexMap<String, String> = IndexMap::new();
    for (group, rel, bytes) in builtin::FILES {
        let (name, _) = rel.split_once('/').ok_or_else(|| anyhow!("bad embedded path {}", rel))?;
        seen.entry(name.to_string()).or_insert_with(|| group.to_string());
        let p = dest.join(rel);
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
        }
        let same = std::fs::read(&p).map(|cur| cur.as_slice() == *bytes).unwrap_or(false);
        if !same {
            std::fs::write(&p, bytes).with_context(|| format!("writing {}", p.display()))?;
        }
    }
    Ok(seen
        .into_iter()
        .map(|(name, group)| Space { id: format!("@{}", name), name: name.clone(), dir: dest.join(&name), builtin: true, group, stats: None, history: None, owners: None })
        .collect())
}

impl Registry {
    /// Find the spaces under `root`. With `with_examples`, the shipped examples
    /// are written out and listed too. `with_db` says whether `get` opens DuckDB.
    pub fn discover(root: &Path, with_examples: bool, with_db: bool) -> Result<Registry> {
        let single = has_manifest(root);
        if !single && !root.exists() {
            std::fs::create_dir_all(root).with_context(|| format!("creating {}", root.display()))?;
        }
        let mut reg = Registry { root: root.to_path_buf(), single, spaces: IndexMap::new(), examples_dir: None, loaded: HashMap::new(), with_db };
        reg.scan_user_spaces();
        if with_examples {
            let mut dest = lorefile_dir(root).join("examples");
            let mut shipped = extract_builtin(&dest);
            if shipped.is_err() {
                // a read-only folder: fall back to the temp dir
                dest = std::env::temp_dir().join("lorefile").join("examples");
                shipped = extract_builtin(&dest);
            }
            match shipped {
                Ok(list) => {
                    reg.examples_dir = Some(dest);
                    for s in list {
                        reg.spaces.insert(s.id.clone(), s);
                    }
                }
                Err(e) => eprintln!("warn  shipped examples are unavailable: {:#}", e),
            }
        }
        Ok(reg)
    }

    /// Re-read the user spaces: picks up folders added or removed outside the server.
    pub fn rescan(&mut self) {
        let builtins: Vec<Space> = self.spaces.values().filter(|s| s.builtin).cloned().collect();
        self.spaces.retain(|_, s| s.builtin);
        self.scan_user_spaces();
        for b in builtins {
            self.spaces.entry(b.id.clone()).or_insert(b);
        }
        self.loaded.retain(|id, _| self.spaces.contains_key(id));
    }

    fn scan_user_spaces(&mut self) {
        let mut found: Vec<Space> = Vec::new();
        if self.single {
            let name = self.root.canonicalize().ok().and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_string())).unwrap_or_else(|| "ontology".into());
            let id = { let s = slug(&name); if s.is_empty() { "ontology".to_string() } else { s } };
            found.push(Space { id, name, dir: self.root.clone(), builtin: false, group: "space".into(), stats: None, history: None, owners: None });
        } else if let Ok(rd) = std::fs::read_dir(&self.root) {
            let mut dirs: Vec<PathBuf> = rd.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.is_dir()).collect();
            dirs.sort();
            for d in dirs {
                let name = d.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                if name.starts_with('.') || !has_manifest(&d) {
                    continue;
                }
                found.push(Space { id: name.clone(), name, dir: d, builtin: false, group: "space".into(), stats: None, history: None, owners: None });
            }
        }
        // user spaces first, shipped ones after
        let mut rebuilt: IndexMap<String, Space> = IndexMap::new();
        for s in found {
            rebuilt.insert(s.id.clone(), s);
        }
        for (id, s) in self.spaces.drain(..) {
            rebuilt.entry(id).or_insert(s);
        }
        self.spaces = rebuilt;
    }

    pub fn user_spaces(&self) -> Vec<&Space> {
        self.spaces.values().filter(|s| !s.builtin).collect()
    }

    pub fn info(&self, id: &str) -> Option<&Space> {
        self.spaces.get(id)
    }

    /// The space a request gets when it names none: the first of yours, else the first example.
    pub fn default_id(&self) -> Option<String> {
        self.user_spaces().first().map(|s| s.id.clone()).or_else(|| self.spaces.keys().next().cloned())
    }

    /// Pick a space for a caller that may not have named one. Exactly one space
    /// of yours means it is implied; otherwise the caller has to say.
    pub fn resolve(&self, want: Option<&str>) -> Result<String, String> {
        if let Some(w) = want.map(str::trim).filter(|w| !w.is_empty()) {
            if self.spaces.contains_key(w) {
                return Ok(w.to_string());
            }
            let lower = w.to_ascii_lowercase();
            if let Some(s) = self.spaces.values().find(|s| s.id.to_ascii_lowercase() == lower || s.name.to_ascii_lowercase() == lower || s.id.trim_start_matches('@') == lower) {
                return Ok(s.id.clone());
            }
            return Err(format!("no space named '{}'. Spaces here: {}", w, self.ids_sentence()));
        }
        let mine = self.user_spaces();
        match mine.len() {
            1 => Ok(mine[0].id.clone()),
            0 => match self.spaces.keys().next() {
                Some(first) if self.spaces.len() == 1 => Ok(first.clone()),
                _ => Err(format!("no space of your own yet. Say which shipped example you mean (space: \"@supply-chain\") or create a space. Spaces here: {}", self.ids_sentence())),
            },
            _ => Err(format!("say which space you mean (space: \"{}\"). Spaces here: {}", mine[0].id, self.ids_sentence())),
        }
    }

    fn ids_sentence(&self) -> String {
        self.spaces.keys().map(|k| k.as_str()).collect::<Vec<_>>().join(", ")
    }

    /// The compiled space, loaded on first use.
    pub fn get(&mut self, id: &str) -> Result<&mut Loaded> {
        let space = self.spaces.get(id).ok_or_else(|| anyhow!("no space named '{}'", id))?.clone();
        if !self.loaded.contains_key(id) {
            let l = Loaded::open(&space.dir, self.with_db)?;
            self.loaded.insert(id.to_string(), l);
        }
        let l = self.loaded.get_mut(id).unwrap();
        if l.refresh() {
            if let Some(s) = self.spaces.get_mut(id) {
                s.stats = None;
                s.owners = None;
            }
        }
        Ok(l)
    }

    /// Drop the cached stats of one space (after a write).
    pub fn touched(&mut self, id: &str) {
        if let Some(s) = self.spaces.get_mut(id) {
            s.stats = None;
            s.owners = None;
        }
    }

    /// Names from the other spaces of yours this server serves, for the page's owner picker: up
    /// to 200, worked out once per space (with its stats) and kept until the space changes.
    pub fn other_names(&mut self, except: &str) -> Vec<String> {
        let ids: Vec<String> = self.spaces.values().filter(|s| !s.builtin && s.id != except).map(|s| s.id.clone()).collect();
        let mut out: Vec<String> = Vec::new();
        for id in ids {
            if self.spaces[&id].owners.is_none() {
                // what is loaded to work this out is kept: the next request for that space uses it
                let _ = self.keep_loaded(&id);
                let names = self.loaded.get(&id).map(|l| owner_names(&l.ont)).unwrap_or_default();
                self.spaces.get_mut(&id).unwrap().owners = Some(names);
            }
            // an address can't be a new owner anywhere else: names only
            for n in self.spaces[&id].owners.clone().unwrap_or_default().into_iter().filter(|n| !n.contains('@')) {
                if out.len() < 200 && !out.iter().any(|x| crate::people::fold(x) == crate::people::fold(&n)) {
                    out.push(n);
                }
            }
        }
        out
    }

    /// Load a space that is not loaded yet and keep it. A space loaded earlier is used as it is,
    /// as before. The error is the load's, in words.
    fn keep_loaded(&mut self, id: &str) -> Result<(), String> {
        if self.loaded.contains_key(id) {
            return Ok(());
        }
        let l = Loaded::open(&self.spaces[id].dir, self.with_db).map_err(|e| e.to_string())?;
        self.loaded.insert(id.to_string(), l);
        Ok(())
    }

    /// Every space with its manifest title, counts and validity, for the picker.
    pub fn summaries(&mut self) -> Vec<Json> {
        let ids: Vec<String> = self.spaces.keys().cloned().collect();
        let mut out = Vec::new();
        for id in ids {
            if self.spaces[&id].stats.is_none() {
                let builtin = self.spaces[&id].builtin;
                // the space loaded to count it is kept, so the page's next request does not load it again
                let failed = self.keep_loaded(&id).err();
                let (stats, names) = match (self.loaded.get(&id), failed) {
                    (Some(l), _) => (Some(stats_json(&l.ont, &l.report)), (!builtin).then(|| owner_names(&l.ont))),
                    (None, e) => (Some(json!({ "title": self.spaces[&id].name, "description": "", "types": 0, "rules": 0, "ok": false, "error": e.unwrap_or_default() })), None),
                };
                let sp = self.spaces.get_mut(&id).unwrap();
                sp.stats = stats;
                if names.is_some() {
                    sp.owners = names;
                }
            }
            let s = &self.spaces[&id];
            let mut j = json!({ "id": s.id, "name": s.name, "dir": s.dir.display().to_string(), "builtin": s.builtin, "group": s.group });
            if let Some(Json::Object(st)) = &s.stats {
                for (k, v) in st {
                    j[k] = v.clone();
                }
            }
            out.push(j);
        }
        out
    }

    /// Create a space folder under the root. `from` is `blank`, `starter`, or
    /// the id of a space to copy (a shipped example, or one of yours). The new
    /// folder starts its own git history when it can (`Space::history` says).
    pub fn create(&mut self, name: &str, from: &str) -> Result<Space, String> {
        if self.single {
            return Err(format!(
                "this server was started on one ontology folder ({}). To hold several spaces, start it on a folder that contains them: lorefile serve --dir ./spaces",
                self.root.display()
            ));
        }
        let id = slug(name);
        if id.is_empty() || !id.chars().next().map(|c| c.is_ascii_alphabetic()).unwrap_or(false) {
            return Err("give the space a name that starts with a letter".into());
        }
        if self.spaces.contains_key(&id) || self.root.join(&id).exists() {
            return Err(format!("a space called '{}' already exists", id));
        }
        let dir = self.root.join(&id);
        let result = match from {
            "" | "blank" => write_blank(&dir, &id, name.trim()),
            "starter" => write_starter(&dir).and_then(|_| rename_manifest(&dir, &id, name.trim())),
            other => match self.spaces.get(other).cloned() {
                // a copy is a new place: nobody has stood behind its definitions there, so trust.yaml stays behind
                Some(src) => copy_tree(&src.dir, &dir).and_then(|_| rename_manifest(&dir, &id, name.trim())).map(|_| {
                    let _ = std::fs::remove_file(dir.join(crate::trust::FILE));
                    let _ = std::fs::remove_file(dir.join("trust.yml"));
                }),
                None => Err(anyhow!("nothing to copy: no space named '{}'", other)),
            },
        };
        if let Err(e) = result {
            let _ = std::fs::remove_dir_all(&dir);
            return Err(format!("{:#}", e));
        }
        // compile it once so a broken copy never becomes a space (a blank one
        // is allowed to fail validation until its first thing is added)
        if let Err(e) = load_ontology(&dir) {
            let _ = std::fs::remove_dir_all(&dir);
            return Err(format!("the new space does not compile: {:#}", e));
        }
        // history starts with the space: its own git repository and a first commit
        let history = crate::edit::init_space(&dir, &self.root, crate::edit::PAGE);
        let space = Space { id: id.clone(), name: id.clone(), dir, builtin: false, group: "space".into(), stats: None, history: Some(history), owners: None };
        let at = self.user_spaces().len();
        self.spaces.shift_insert(at, id, space.clone());
        Ok(space)
    }
}

/// The names a space's owner fields and grades give: people and teams, never agents.
fn owner_names(o: &crate::ontology::Ontology) -> Vec<String> {
    crate::people::derive(o, &[]).people.into_iter().map(|p| p.name).collect()
}

fn stats_json(ont: &Ontology, report: &Report) -> Json {
    let st = ont.stats();
    json!({
        "title": ont.manifest.name,
        "description": ont.manifest.description,
        "types": st.types, "relationships": st.relationships, "rules": st.constraints, "actions": st.actions, "sources": st.sources,
        "ok": report.ok(), "errors": report.errors().len(), "warnings": report.warnings().len(),
        // a blank space's only error is "no types found": the picker says "empty", not "has errors"
        "empty": report.errors().len() == 1 && report.errors().iter().all(|d| d.code == "E000" && st.types == 0),
    })
}

fn write_blank(dir: &Path, id: &str, title: &str) -> Result<()> {
    std::fs::create_dir_all(dir.join("types"))?;
    let text = format!(
        "name: {id}\nversion: 0.1.0\ndescription: >\n  {title}. Say in one or two sentences what this business does and what the\n  agents reading this should know first.\ndomains:\n  - name: Core\n    description: The main things this business works with.\n    types: []\n",
    );
    std::fs::write(dir.join("ontology.yaml"), text)?;
    std::fs::write(dir.join("glossary.yaml"), "# Business words and what they mean here, e.g. `basket` means Order.\nterms: []\n")?;
    Ok(())
}

/// The small starter ontology `init` writes.
pub fn write_starter(dir: &Path) -> Result<()> {
    for (rel, content) in STARTER {
        let p = dir.join(rel);
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&p, content)?;
    }
    Ok(())
}

/// Point the copied manifest's `name:` at the new space, leaving the rest of the file as it was.
fn rename_manifest(dir: &Path, id: &str, title: &str) -> Result<()> {
    let p = if dir.join("ontology.yaml").exists() { dir.join("ontology.yaml") } else { dir.join("ontology.yml") };
    let text = std::fs::read_to_string(&p)?;
    let mut out = String::new();
    let mut renamed = false;
    for line in text.lines() {
        if !renamed && line.starts_with("name:") {
            out.push_str(&format!("name: {}\n", id));
            renamed = true;
        } else {
            out.push_str(line);
            out.push('\n');
        }
    }
    if !renamed {
        out = format!("name: {}\n{}", id, out);
    }
    let _ = title;
    std::fs::write(p, out)?;
    Ok(())
}

fn copy_tree(src: &Path, dst: &Path) -> Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') || name == "target" {
            continue;
        }
        let from = entry.path();
        let to = dst.join(&name);
        if from.is_dir() {
            copy_tree(&from, &to)?;
        } else {
            std::fs::copy(&from, &to).with_context(|| format!("copying {}", from.display()))?;
        }
    }
    Ok(())
}

/// Validate every space of yours; the exit code of `validate` on a spaces folder.
pub fn validate_all(reg: &mut Registry, all: bool) -> Result<bool> {
    let ids: Vec<String> = reg.user_spaces().iter().map(|s| s.id.clone()).collect();
    if ids.is_empty() {
        bail!("{} holds no space yet. Create one in the web page, or validate a shipped example with --space @supply-chain", reg.root.display());
    }
    let mut all_ok = true;
    for id in ids {
        let l = reg.get(&id)?;
        eprintln!("── {} ({})", id, l.dir.display());
        crate::print_report(&l.ont, &l.report, all);
        all_ok &= l.report.ok();
    }
    Ok(all_ok)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("lorefile-spaces-{}-{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn a_blank_space_is_empty_and_a_broken_one_is_not() {
        let d = scratch("empty");
        write_blank(&d, "branda", "Branda").unwrap();
        let (o, r) = load_ontology(&d).unwrap();
        let j = stats_json(&o, &r);
        assert_eq!((j["empty"].as_bool(), j["ok"].as_bool()), (Some(true), Some(false)), "{}", j);
        // E000 and another error: "2 errors", not "empty"
        let m = std::fs::read_to_string(d.join("ontology.yaml")).unwrap().replace("types: []", "types: [Ghost]");
        std::fs::write(d.join("ontology.yaml"), m).unwrap();
        let (o, r) = load_ontology(&d).unwrap();
        let j = stats_json(&o, &r);
        assert!(j["errors"].as_u64().unwrap() >= 2 && j["empty"] == false, "{}", j);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn slugs_are_folder_and_url_safe() {
        assert_eq!(slug("Brand Two!"), "brand-two");
        assert_eq!(slug("  ACME   Retail  "), "acme-retail");
        assert_eq!(slug("@shipped"), "shipped");
        assert_eq!(slug("---"), "");
    }

    #[test]
    fn a_folder_with_a_manifest_is_one_space_and_cannot_grow() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/supply-chain");
        let mut reg = Registry::discover(&root, false, false).unwrap();
        assert!(reg.single);
        assert_eq!(reg.user_spaces().len(), 1);
        assert_eq!(reg.default_id().as_deref(), Some("supply-chain"));
        assert!(reg.create("Other", "blank").is_err());
        assert_eq!(reg.resolve(None).unwrap(), "supply-chain");
    }

    #[test]
    fn an_empty_folder_holds_shipped_examples_and_grows_by_creating() {
        let root = scratch("multi");
        let mut reg = Registry::discover(&root, true, false).unwrap();
        assert!(!reg.single);
        assert!(reg.user_spaces().is_empty());
        assert!(reg.spaces.contains_key("@supply-chain"), "shipped examples are listed");
        assert!(reg.spaces.contains_key("@meta-ads"), "packs too");
        assert!(root.join(".lorefile/.gitignore").exists(), ".lorefile hides itself from git");
        // nothing of yours yet: a caller has to name the example
        assert!(reg.resolve(None).is_err());
        assert_eq!(reg.resolve(Some("supply-chain")).unwrap(), "@supply-chain");

        let s = reg.create("Brand One", "blank").unwrap();
        assert_eq!(s.id, "brand-one");
        assert!(root.join("brand-one/ontology.yaml").exists());
        if crate::edit::git_available() {
            assert_eq!(s.history.as_deref(), Some("on"), "a new space starts its own history");
            assert!(root.join("brand-one/.git").is_dir());
        }
        assert_eq!(reg.resolve(None).unwrap(), "brand-one", "one space of yours is implied");
        assert_eq!(reg.spaces.keys().next().unwrap(), "brand-one", "yours come first");

        let c = reg.create("Brand Two", "@ecommerce").unwrap();
        let manifest = std::fs::read_to_string(root.join("brand-two/ontology.yaml")).unwrap();
        assert!(manifest.starts_with("name: brand-two\n"), "copied manifest is renamed: {}", manifest);
        assert!(root.join("brand-two/types").is_dir());
        // state folders are not copied; the new space's own holds only the line that hides it from git
        let state: Vec<String> = std::fs::read_dir(root.join("brand-two/.lorefile")).map(|d| d.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().to_string()).collect()).unwrap_or_default();
        assert!(state.iter().all(|f| f == ".gitignore"), "state folders are not copied: {:?}", state);
        assert_eq!(c.group, "space");
        assert!(reg.resolve(None).is_err(), "two of yours: the caller must say which");
        assert!(reg.create("brand two", "blank").is_err(), "same slug twice is refused");
        assert!(reg.create("Nope", "@nothing").is_err());

        let loaded = reg.get("brand-two").unwrap();
        assert!(loaded.report.ok());
        assert!(reg.get("@shopify").unwrap().report.ok());
        let summaries = reg.summaries();
        assert_eq!(summaries[0]["id"], "brand-one");
        assert!(summaries.iter().any(|s| s["id"] == "@google-ads" && s["group"] == "pack"));

        // a second discovery sees the folders that were created
        let reg2 = Registry::discover(&root, false, false).unwrap();
        assert_eq!(reg2.user_spaces().len(), 2);
        let _ = std::fs::remove_dir_all(&root);
    }
}
