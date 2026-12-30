//! A space built on a shared base (format 4, 0.3.4 item 3). `uses:` in `ontology.yaml` loads
//! shipped packs and other spaces into this one, each under a `prefix:` when asked (`Campaign`
//! becomes `MetaCampaign`, `pause_campaign` `meta_pause_campaign`, the word "ROAS" "Meta ROAS"), and
//! `params:` fills `{{name}}` wherever the files say it. Nothing is copied: the used files are read
//! where they are, every time. A definition this space writes under a used name overrides it, and
//! the override is said (W147).

use crate::loader::Raw;
use crate::ontology::snake;
use crate::schema::{Manifest, UseSpec};
use indexmap::IndexMap;
use serde_yaml::{Mapping, Value as Yaml};
use std::path::{Path, PathBuf};

/// How deep `uses:` may go (a base that uses a base …).
const MAX_DEPTH: usize = 4;

/// The words of the sentence that says a build left a pack out (`choose-packs`): `Space::load`
/// finds them among the load problems and refuses the space.
pub const PACK_LEFT_OUT: &str = "this build of Lorefile left the pack";

/// One definition this space overrides: what kind, its name, and what it came from.
#[derive(Debug, Clone)]
pub struct Override {
    pub kind: &'static str,
    pub name: String,
    pub from: String,
    pub file: String,
    /// The fingerprint of the base's version, as compiled from its file: what a space records in
    /// `overrides:` and `validate` compares (format 4).
    pub base: String,
    /// The definition that wins is an earlier base's, not this space's own (#75): two bases define
    /// the name and the first listed in `uses:` wins. W147 names both bases.
    pub between_bases: bool,
    /// This space's copy is the same as the base's, word for word (#75): W168 says to remove it.
    pub same: bool,
}

/// Whether a `params:` value may be written into the files it fills. A value is spliced into each
/// file's text before the YAML is parsed, so one that could close a quoted string (`xx" || true`),
/// start a new key or list item, or hide a `{{…}}` would change what the files define, not just a
/// value in them, and `validate` would see nothing. Refused: a newline or carriage return, a
/// double or single quote, `#`, `{{` or `}}`, a backslash, `: ` (a colon before whitespace) or a
/// trailing colon, and a value that starts with whitespace or one of `- [ ] { } * & ! | > % @ \``.
/// Everything else (letters, digits, spaces, `. , _ / + ( ) < > = ;`) is a value.
pub fn param_value_ok(v: &str) -> Result<(), String> {
    let inside = ['\n', '\r', '"', '\'', '#', '\\'].iter().any(|c| v.contains(*c)) || v.contains("{{") || v.contains("}}") || v.contains(": ") || v.contains(":\t") || v.ends_with(':');
    let start = v.chars().next().map(|c| c.is_whitespace() || "-[]{}*&!|>%@`".contains(c)).unwrap_or(false);
    if inside || start {
        return Err("a value may not contain a quote, `#`, `{{`, a newline or `: `, or start with `-`, `[`, `{`, `*`, `&`, `!`, `|`, `>`, `%`, `@` or a backtick, because it is written into the files it fills".into());
    }
    Ok(())
}

/// Why a param's value is refused, said with the param's name and the value (one line, cut
/// short), or `None` when the value is fine.
pub fn param_problem(name: &str, v: &str) -> Option<String> {
    let why = param_value_ok(v).err()?;
    let mut shown: String = v.chars().take(60).map(|c| match c { '\n' => "\\n".to_string(), '\r' => "\\r".to_string(), '\t' => "\\t".to_string(), c => c.to_string() }).collect();
    if v.chars().count() > 60 {
        shown.push('…');
    }
    Some(format!("param `{}` holds `{}`: {}", name, shown, why))
}

/// The keys a `params:` entry written as a mapping is read by: a base's declaration
/// (`description`, `values`, `default`) or a filled `{ value: … }`. Another key is kept and does
/// nothing (W165); format 5 refuses it.
pub const PARAM_KEYS: [&str; 4] = ["description", "values", "default", "value"];

/// The value one `params:` entry gives: a scalar is a value; a mapping declares the param
/// (`description`, `values`, `default`), and its `default` is the value until a space using it
/// fills one.
fn param_value(v: &Yaml) -> Option<String> {
    let val = match v {
        Yaml::Mapping(mm) => mm.get(Yaml::String("value".into())).or_else(|| mm.get(Yaml::String("default".into()))).cloned(),
        other => Some(other.clone()),
    }?;
    Some(crate::ontology::yaml_words(&val))
}

/// The values `params:` gives, each one that `param_value_ok` allows; a refused value fills
/// nothing, and `param_problems` says why.
pub fn param_values(m: &Manifest) -> IndexMap<String, String> {
    m.params.iter().filter_map(|(k, v)| param_value(v).filter(|x| param_value_ok(x).is_ok()).map(|x| (k.clone(), x))).collect()
}

/// The `params:` values a manifest gives that may not be written into the files, each said.
pub fn param_problems(m: &Manifest) -> Vec<String> {
    m.params.iter().filter_map(|(k, v)| param_value(v).and_then(|x| param_problem(k, &x))).collect()
}

/// `text` with each `{{name}}` of a known param replaced by its value. Other `{{…}}` (a function's
/// inputs, a guardrail's SQL) are left as they are, and so is a `{{name}}` whose value
/// `param_value_ok` refuses, however it got here.
pub fn fill(text: &str, values: &IndexMap<String, String>) -> String {
    if values.is_empty() || !text.contains("{{") {
        return text.to_string();
    }
    let mut out = String::new();
    let mut rest = text;
    while let Some(i) = rest.find("{{") {
        out.push_str(&rest[..i]);
        let after = &rest[i + 2..];
        match after.find("}}") {
            Some(j) => {
                let name = after[..j].trim();
                match values.get(name) {
                    Some(v) if param_value_ok(v).is_ok() => out.push_str(v),
                    _ => {
                        out.push_str("{{");
                        out.push_str(&after[..j]);
                        out.push_str("}}");
                    }
                }
                rest = &after[j + 2..];
            }
            None => {
                out.push_str(&rest[i..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

/// The folder beside the space in `root` that `uses: [{ space: name }]` names (the 0.4.29 security review, B1): a folder
/// of the same folder whose name, as that folder lists it, is `name` byte for byte, and that holds `ontology.yaml` or
/// `ontology.yml`. Never a spelling this computer's own files take for the same folder (another case, another Unicode
/// form of a letter, a letter that folds to another, a trailing dot or slash, a path into it, a hidden folder), so a space is read
/// only by the exact name every check reads it by (`workspace::bases_of`, the internal mark, access per space). `None`
/// for anything else: the load says there is no such space.
pub(crate) fn beside(root: &Path, name: &str) -> Option<PathBuf> {
    let name = name.trim();
    // a folder whose name starts with a dot is no space of the folder (`Registry`): nothing a check reads
    if name.is_empty() || name.starts_with('.') || name.contains(['/', '\\']) || Path::new(name).is_absolute() {
        return None;
    }
    let parent = root.parent()?;
    let listed = if parent.as_os_str().is_empty() { Path::new(".") } else { parent };
    let dir = parent.join(name);
    if !crate::spaces::has_manifest(&dir) {
        return None;
    }
    std::fs::read_dir(listed).ok()?.flatten().any(|e| e.file_name().as_encoded_bytes() == name.as_bytes()).then_some(dir)
}

/// The sibling space folders `root` is read with: each `uses: [{space: ..}]` of its manifest, and
/// of those spaces' manifests, at most MAX_DEPTH deep, each folder once, in the order found.
/// The same naming rule as `used_files` (`beside`): a folder of the same folder, named exactly so,
/// that holds `ontology.yaml` or `ontology.yml`. A pack is skipped. A manifest that does
/// not parse gives no folders (the load says why).
pub fn base_dirs(root: &Path) -> Vec<PathBuf> {
    // a space in a bucket or a host reads nothing beside its folder, which may be somebody else's
    if crate::rules::is_alone(root) {
        return Vec::new();
    }
    fn spaces_used(root: &Path) -> Vec<PathBuf> {
        let text = std::fs::read_to_string(root.join("ontology.yaml")).or_else(|_| std::fs::read_to_string(root.join("ontology.yml")));
        let Some(manifest) = text.ok().and_then(|t| serde_yaml::from_str::<Yaml>(&t).ok()) else { return vec![] };
        let Some(uses) = manifest.get("uses").and_then(|u| u.as_sequence()) else { return vec![] };
        uses.iter()
            .filter(|u| u.get("pack").is_none())
            .filter_map(|u| u.get("space").and_then(|s| s.as_str()))
            .filter_map(|s| beside(root, s))
            .collect()
    }
    fn walk(root: &Path, depth: usize, out: &mut Vec<PathBuf>, top: &Path) {
        if depth >= MAX_DEPTH {
            return;
        }
        for d in spaces_used(root) {
            if d == top || out.contains(&d) {
                continue;
            }
            out.push(d.clone());
            walk(&d, depth + 1, out, top);
        }
    }
    let mut out = Vec::new();
    walk(root, 0, &mut out, root);
    out
}

/// The spaces beside the one at `root` that are built on it, straight or through another.
pub fn built_on(root: &Path) -> Vec<PathBuf> {
    // a space kept in a store (#72) has no folder, so none beside it; nor one in a bucket or a host, whose
    // neighbours are other people's (`rules::alone`): what they build on it holds nothing here up
    if crate::store::is_bound(root) || crate::rules::is_alone(root) {
        return vec![];
    }
    let Ok(real) = root.canonicalize() else { return vec![] };
    let is_root = |d: &Path| d.canonicalize().is_ok_and(|d| d == real);
    // beside the folder as it is named here, which may be a link, and beside the one it stands for
    let mut beside: Vec<PathBuf> = [root.parent().filter(|p| !p.as_os_str().is_empty()), real.parent()].into_iter().flatten().map(Path::to_path_buf).collect();
    beside.dedup_by_key(|p| p.canonicalize().ok());
    let mut out: Vec<PathBuf> = beside.iter().filter_map(|p| std::fs::read_dir(p).ok()).flat_map(|rd| rd.flatten().map(|e| e.path())).filter(|d| crate::spaces::has_manifest(d) && !is_root(d) && base_dirs(d).iter().any(|b| is_root(b))).collect();
    out.sort();
    out
}

thread_local! {
    /// A person's branch being read (its id, `drafts/<id>`), 0.4.33: a space beside this one that it builds on is read
    /// with that person's branch of it laid over main, when it has one, as the space itself is. So what a person's
    /// branch moved into a base (a shared base split out) is read where it went, before Publish too.
    static BRANCH: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// What `f` gives when a person's branch (`id`) is read: each base beside the space is read with their branch of it.
pub fn on_branch<T>(id: &str, f: impl FnOnce() -> T) -> T {
    struct Back(Option<String>);
    impl Drop for Back {
        fn drop(&mut self) {
            let was = self.0.take();
            BRANCH.with(|b| *b.borrow_mut() = was);
        }
    }
    let was = BRANCH.with(|b| b.borrow_mut().replace(id.to_string()));
    let _back = Back(was);
    f()
}

/// The tips of a person's branch (`id`) in each space beside `dir` it builds on, as one text (empty when none has one):
/// a view of their branch kept by its own tip is kept by these too, so a save in a base reaches what builds on it.
pub fn branch_tips(dir: &Path, id: &str) -> String {
    let mut out = String::new();
    for d in base_dirs(dir) {
        let Some(top) = d.parent() else { continue };
        let tip = crate::branch::Repo::of(&d, top).ok().flatten().and_then(|r| r.refname(crate::branch::Kind::Draft, id).ok().and_then(|n| r.tip(&n).ok().flatten()));
        if let Some(t) = tip {
            out.push(':');
            out.push_str(&t);
        }
    }
    out
}

/// The spaces beside `dir` it builds on where a person (`id`) has a branch, by folder name (0.4.33).
pub fn branch_bases(dir: &Path, id: &str) -> Vec<String> {
    base_dirs(dir)
        .into_iter()
        .filter(|d| d.parent().and_then(|top| crate::branch::Repo::of(d, top).ok().flatten()).is_some_and(|r| r.refname(crate::branch::Kind::Draft, id).ok().and_then(|n| r.tip(&n).ok().flatten()).is_some()))
        .filter_map(|d| d.file_name().and_then(|f| f.to_str()).map(str::to_string))
        .collect()
}

/// A base's files with a person's branch of it laid over them, when one is being read (`on_branch`) and it has one.
fn branch_of_base(dir: &Path, files: &mut Vec<(String, String)>) {
    let Some(id) = BRANCH.with(|b| b.borrow().clone()) else { return };
    let Some(top) = dir.parent() else { return };
    let Ok(Some(repo)) = crate::branch::Repo::of(dir, top) else { return };
    let Ok(Some(d)) = crate::branch::draft(&repo, &id) else { return };
    let yaml = |rel: &str| (rel.ends_with(".yaml") || rel.ends_with(".yml")) && rel != "trust.yaml" && rel != "people.yaml" && !rel.split('/').any(|p| p == "data" || p == "target" || p.starts_with('.'));
    files.retain(|(rel, _)| !d.files.iter().any(|(f, _)| f == rel));
    files.extend(d.files.iter().filter(|(rel, _)| yaml(rel)).filter_map(|(rel, t)| t.clone().map(|t| (rel.clone(), t))));
    files.sort_by(|x, y| Path::new(&x.0).cmp(Path::new(&y.0)));
}

thread_local! {
    /// The spaces a change is being tried on, and the files of each as the change leaves them (`as_if`).
    static AS_IF: std::cell::RefCell<Vec<(PathBuf, crate::loader::Overrides)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// What `f` gives when the space at `root` has these files: a space `f` loads that is built on it reads
/// them as its base's.
pub fn as_if<T>(root: &Path, files: &crate::loader::Overrides, f: impl FnOnce() -> T) -> T {
    as_if_all(&[(root.to_path_buf(), files.clone())], f)
}

/// [`as_if`], of several spaces at once (0.4.38).
pub fn as_if_all<T>(all: &[(PathBuf, crate::loader::Overrides)], f: impl FnOnce() -> T) -> T {
    struct Back(Vec<(PathBuf, crate::loader::Overrides)>);
    impl Drop for Back {
        fn drop(&mut self) {
            let was = std::mem::take(&mut self.0);
            AS_IF.with(|a| *a.borrow_mut() = was);
        }
    }
    let now = all.iter().filter_map(|(root, files)| Some((root.canonicalize().ok()?, files.clone()))).collect();
    let _back = Back(AS_IF.with(|a| a.replace(now)));
    f()
}

/// The files one `uses:` entry names, as (path inside it, text): a shipped pack by name, or a
/// space beside this one (a folder in the same folder of spaces, or a path relative to it).
fn used_files(u: &UseSpec, root: &Path) -> Result<(String, Vec<(String, String)>), String> {
    match (u.pack.as_deref(), u.space.as_deref()) {
        (Some(p), None) => {
            let files = crate::spaces::pack_files(p.trim());
            if files.is_empty() && crate::spaces::pack_left_out(p.trim()) {
                let names = crate::spaces::pack_names();
                let p = p.trim();
                return Err(format!("`uses: {{pack: {}}}`: {} `{}` out (it was built with the `choose-packs` feature). Add the Cargo feature `pack-{}`, or build without `choose-packs`. Packs in this build: {}.", p, PACK_LEFT_OUT, p, p, if names.is_empty() { "none".to_string() } else { names.join(", ") }));
            }
            if files.is_empty() {
                return Err(format!("`uses: {{pack: {}}}`: no pack of that name ships with this Lorefile (packs: {})", p, crate::spaces::pack_names().join(", ")));
            }
            Ok((format!("pack {}", p.trim()), files))
        }
        (None, Some(s)) => {
            let s = s.trim();
            if s.contains("..") || s.contains(['/', '\\']) || Path::new(s).is_absolute() {
                return Err(format!("`uses: {{space: {}}}` names a space beside this one by its folder name", s));
            }
            // a space kept in a store (#72) has no folder beside it: it uses packs only
            if crate::store::is_bound(root) {
                return Err(format!("`uses: {{space: {}}}` reads a space folder beside this one, and this space is kept in a store, which has none: a space in a store uses packs only", s));
            }
            // nor a space in a bucket, or one a host opened among other people's spaces (`rules::alone`):
            // the same answer whether a folder of that name is beside it or not
            if crate::rules::is_alone(root) {
                return Err(format!("`uses: {{space: {}}}`: there is no space `{}` beside this one on this server; a space kept in a bucket, or opened by a host among other people's, uses packs only", s, s));
            }
            // and one whoever reads may read through it (access per space): any other answers as one that isn't there
            // by its exact name only (`beside`): a spelling the computer's files fold to another folder's is no space
            let dir = beside(root, s).filter(|d| crate::rules::may_read_beside(root, d)).ok_or_else(|| format!("`uses: {{space: {}}}`: there is no space `{}` beside this one", s, s))?;
            let mut files = Vec::new();
            for e in walkdir::WalkDir::new(&dir).sort_by_file_name().into_iter().filter_entry(|e| {
                let n = e.file_name().to_string_lossy();
                !(n == "data" || n.starts_with('.') || n == "target")
            }) {
                let Ok(e) = e else { continue };
                let p = e.path();
                let ext = p.extension().and_then(|x| x.to_str()).unwrap_or("");
                if !e.file_type().is_file() || !(ext == "yaml" || ext == "yml") {
                    continue;
                }
                let rel = p.strip_prefix(&dir).unwrap_or(p).to_string_lossy().replace('\\', "/");
                if rel == "trust.yaml" || rel == "people.yaml" {
                    continue;
                }
                if let Ok(t) = std::fs::read_to_string(p) {
                    files.push((rel, t));
                }
            }
            // a person's branch of the base, when theirs is being read (0.4.33); a change tried on it (`as_if`) over that
            branch_of_base(&dir, &mut files);
            AS_IF.with(|a| {
                let a = a.borrow();
                let Some((_, over)) = dir.canonicalize().ok().and_then(|d| a.iter().find(|(root, _)| d == *root)) else { return };
                files.retain(|(rel, _)| !over.contains_key(rel));
                files.extend(over.iter().filter(|(rel, _)| *rel != "trust.yaml" && *rel != "people.yaml").filter_map(|(rel, t)| t.clone().map(|t| (rel.clone(), t))));
                files.sort_by(|x, y| Path::new(&x.0).cmp(Path::new(&y.0)));
            });
            Ok((format!("space {}", s), files))
        }
        _ => Err("each `uses:` entry names one `pack:` or one `space:`".into()),
    }
}

/// The names a prefix renames, from a used base's files: entity → `PrefixEntity`, action, metric
/// and function → `prefix_name`, word → `Prefix word`, area → `Prefix area`.
#[derive(Default)]
struct Renames {
    types: IndexMap<String, String>,
    snakes: IndexMap<String, String>,
    named: IndexMap<String, String>,
    terms: IndexMap<String, String>,
    areas: IndexMap<String, String>,
    /// Each link's name → the entity it starts at (renamed), so a rule on a bare link name stays
    /// on this base's link once another base brings a link of the same name.
    links: IndexMap<String, Vec<String>>,
}

impl Renames {
    fn of(values: &[(String, Yaml)], prefix: &str) -> Renames {
        let mut r = Renames::default();
        let low = snake(prefix);
        let each = |v: &Yaml, one: &str, many: &str| -> Vec<Yaml> {
            if v.get(one).is_some() {
                vec![v.clone()]
            } else {
                v.get(many).and_then(|l| l.as_sequence()).cloned().unwrap_or_default()
            }
        };
        for (_, v) in values {
            for t in each(v, "entity", "entities") {
                if let Some(n) = t.get("entity").and_then(|x| x.as_str()) {
                    let new = format!("{}{}", prefix, n);
                    r.snakes.insert(snake(n), snake(&new));
                    if let Some(rels) = t.get("relationships").and_then(|x| x.as_mapping()) {
                        for k in rels.keys().filter_map(|k| k.as_str()) {
                            r.links.entry(k.to_string()).or_default().push(new.clone());
                        }
                    }
                    r.types.insert(n.to_string(), new);
                }
            }
            for x in each(v, "relationship", "relationships") {
                if let (Some(n), Some(f)) = (x.get("relationship").and_then(|y| y.as_str()), x.get("from").and_then(|y| y.as_str())) {
                    r.links.entry(n.to_string()).or_default().push(format!("{}{}", prefix, f));
                }
            }
            for (one, many) in [("action", "actions"), ("metric", "metrics"), ("function", "functions")] {
                for x in each(v, one, many) {
                    if let Some(n) = x.get(one).and_then(|y| y.as_str()) {
                        r.named.insert(n.to_string(), format!("{}_{}", low, n));
                    }
                }
            }
            if v.get("functions").is_some() || v.get("metrics").is_some() {
                for many in ["functions", "metrics"] {
                    for x in v.get(many).and_then(|l| l.as_sequence()).cloned().unwrap_or_default() {
                        let one = &many[..many.len() - 1];
                        if let Some(n) = x.get(one).and_then(|y| y.as_str()) {
                            r.named.insert(n.to_string(), format!("{}_{}", low, n));
                        }
                    }
                }
            }
            for t in v.get("terms").and_then(|l| l.as_sequence()).cloned().unwrap_or_default() {
                if let Some(n) = t.get("term").and_then(|x| x.as_str()) {
                    r.terms.insert(n.to_string(), format!("{} {}", prefix, n));
                }
            }
            for d in v.get("areas").and_then(|l| l.as_sequence()).cloned().unwrap_or_default() {
                if let Some(n) = d.get("name").and_then(|x| x.as_str()) {
                    r.areas.insert(n.to_string(), format!("{} {}", prefix, n));
                }
            }
        }
        r
    }

    fn ty(&self, n: &str) -> String {
        self.types.get(n).cloned().unwrap_or_else(|| n.to_string())
    }
    /// `Type.link` with its type renamed; a bare link name as it is.
    fn link(&self, n: &str) -> String {
        match n.split_once('.') {
            Some((t, l)) => format!("{}.{}", self.ty(t), l),
            None => n.to_string(),
        }
    }
    /// A rule's `applies_to` that is a bare name of one of this base's links, written with its
    /// entity (`MetaAd.in_campaign`), so it guards this base's link and no other's.
    fn guarded_link(&self, n: &str) -> Option<String> {
        if n.contains('.') || self.types.contains_key(n) || self.named.contains_key(n) {
            return None;
        }
        match self.links.get(n).map(|v| v.as_slice()) {
            Some([one]) => Some(format!("{}.{}", one, n)),
            _ => None,
        }
    }
    fn any(&self, n: &str) -> String {
        self.types.get(n).or_else(|| self.named.get(n)).cloned().unwrap_or_else(|| self.link(n))
    }
    fn area(&self, a: &str) -> String {
        match a.split_once(crate::schema::AREA_SEP) {
            Some((top, sub)) => format!("{}{}{}", self.areas.get(top.trim()).cloned().unwrap_or_else(|| top.to_string()), crate::schema::AREA_SEP, sub),
            None => self.areas.get(a.trim()).cloned().unwrap_or_else(|| a.to_string()),
        }
    }
}

/// A rule's text with the given identifiers renamed: outside strings, never right after a `.`
/// (a field of the same name stays a field).
fn rename_idents(rule: &str, map: &IndexMap<String, String>) -> String {
    if map.is_empty() {
        return rule.to_string();
    }
    let mut out = String::new();
    let chars: Vec<char> = rule.chars().collect();
    let mut i = 0;
    let mut quote: Option<char> = None;
    while i < chars.len() {
        let c = chars[i];
        if let Some(q) = quote {
            out.push(c);
            if c == '\\' && i + 1 < chars.len() {
                out.push(chars[i + 1]);
                i += 2;
                continue;
            }
            if c == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        if c == '"' || c == '\'' {
            quote = Some(c);
            out.push(c);
            i += 1;
            continue;
        }
        if c.is_ascii_alphabetic() || c == '_' {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            let after_dot = start > 0 && chars[start - 1] == '.';
            match map.get(&word) {
                Some(new) if !after_dot => out.push_str(new),
                _ => out.push_str(&word),
            }
            continue;
        }
        out.push(c);
        i += 1;
    }
    out
}

fn s(v: &Yaml) -> Option<String> {
    v.as_str().map(|x| x.to_string())
}

fn key(k: &str) -> Yaml {
    Yaml::String(k.into())
}

fn set(m: &mut Mapping, k: &str, v: String) {
    m.insert(Yaml::String(k.into()), Yaml::String(v));
}

/// An action's `does:` with each function it names renamed, in each form it is written: a name,
/// `{ function, when, with }`, or a list of them. Its `when` reads the action's inputs, which keep
/// their names, so it stays as written.
fn rename_does(v: &mut Yaml, r: &Renames) {
    match v {
        Yaml::String(f) => {
            if let Some(new) = r.named.get(f.trim()) {
                *f = new.clone();
            }
        }
        Yaml::Mapping(m) => {
            if let Some(f) = m.get(key("function")).and_then(s) {
                if let Some(new) = r.named.get(f.trim()) {
                    set(m, "function", new.clone());
                }
            }
        }
        Yaml::Sequence(l) => l.iter_mut().for_each(|x| rename_does(x, r)),
        _ => {}
    }
}

/// A metric's (or one variant's) structure with the names it reads renamed: `time.of` is an
/// entity, `time.zone` may be a row's own `Entity.field`, and `derived.from` names metrics, each
/// with its `[variant]` as written. A link name quoted inside a rule's `rows(x, "Type.link")` is
/// text to `rename_idents`, and stays as the base writes it.
fn rename_metric_structure(m: &mut Mapping, r: &Renames) {
    if let Some(Yaml::Mapping(t)) = m.get_mut(key("time")) {
        if let Some(of) = t.get(key("of")).and_then(s) {
            set(t, "of", r.ty(of.trim()));
        }
        if let Some(z) = t.get(key("zone")).and_then(s) {
            if z.contains('.') && !z.contains("{{") {
                set(t, "zone", r.link(z.trim()));
            }
        }
    }
    if let Some(Yaml::Mapping(d)) = m.get_mut(key("derived")) {
        if let Some(Yaml::Sequence(from)) = d.get_mut(key("from")) {
            for f in from.iter_mut() {
                if let Some(x) = s(f) {
                    let (name, variant) = x.find('[').map(|i| x.split_at(i)).unwrap_or((x.as_str(), ""));
                    if let Some(new) = r.named.get(name.trim()) {
                        *f = Yaml::String(format!("{}{}", new, variant));
                    }
                }
            }
        }
    }
}

/// One used file's value with every name the prefix renames renamed.
fn rename_value(v: &mut Yaml, r: &Renames, types_fields: &IndexMap<String, Vec<String>>) {
    let Some(root) = v.as_mapping_mut() else { return };
    // a list file or a single item
    let lists = ["entities", "relationships", "constraints", "actions", "metrics", "functions", "terms", "areas"];
    let mut items: Vec<&mut Mapping> = Vec::new();
    // one item when the file names one (a type file has `relationships:` of its own, as a map)
    let single = ["entity", "relationship", "action", "metric", "function", "term", "connection"].iter().any(|k| root.contains_key(key(k))) || !lists.iter().any(|l| root.get(key(l)).map(|v| v.is_sequence()).unwrap_or(false));
    if single {
        items.push(root);
    } else {
        for (k, x) in root.iter_mut() {
            if lists.contains(&k.as_str().unwrap_or("")) {
                if let Some(seq) = x.as_sequence_mut() {
                    items.extend(seq.iter_mut().filter_map(|i| i.as_mapping_mut()));
                }
            }
        }
    }
    for m in items {
        if let Some(n) = m.get(key("entity")).and_then(s) {
            set(m, "entity", r.ty(&n));
            if let Some(e) = m.get(key("extends")).and_then(s) {
                set(m, "extends", r.ty(&e));
            }
            if let Some(d) = m.get(key("area")).and_then(s) {
                set(m, "area", r.area(&d));
            }
            if let Some(Yaml::Mapping(rels)) = m.get_mut(key("relationships")) {
                for (_, rel) in rels.iter_mut() {
                    if let Some(rm) = rel.as_mapping_mut() {
                        if let Some(t) = rm.get(key("to")).and_then(s) {
                            set(rm, "to", r.ty(&t));
                        }
                    }
                }
            }
        } else if let Some(_n) = m.get(key("relationship")).and_then(s) {
            for end in ["from", "to"] {
                if let Some(t) = m.get(key(end)).and_then(s) {
                    set(m, end, r.ty(&t));
                }
            }
        } else if m.contains_key(key("applies_to")) && m.contains_key(key("rule")) {
            let applies = m.get(key("applies_to")).and_then(s).unwrap_or_default();
            let renamed = r.any(&applies);
            // the names its rule binds: an entity's own snake_case name (and its parents'); a link's ends
            let mut idents: IndexMap<String, String> = IndexMap::new();
            if let Some(new) = r.types.get(&applies) {
                let fields = types_fields.get(&applies).cloned().unwrap_or_default();
                if let Some(sn) = r.snakes.get(&snake(&applies)) {
                    if !fields.contains(&snake(&applies)) {
                        idents.insert(snake(&applies), sn.clone());
                    }
                }
                let _ = new;
            } else if applies.contains('.') || !r.named.contains_key(&applies) {
                for (old, new) in &r.snakes {
                    idents.insert(old.clone(), new.clone());
                }
            }
            set(m, "applies_to", r.guarded_link(&applies).unwrap_or(renamed));
            if let Some(rule) = m.get(key("rule")).and_then(s) {
                set(m, "rule", rename_idents(&rule, &idents));
            }
        } else if let Some(n) = m.get(key("action")).and_then(s) {
            set(m, "action", r.named.get(&n).cloned().unwrap_or(n));
            if let Some(Yaml::Mapping(ins)) = m.get_mut(key("inputs")) {
                for (_, t) in ins.iter_mut() {
                    if let Some(x) = s(t) {
                        // each entity an input may be (`A | B`, `Client?`); a value input as it is
                        let mut spec = crate::schema::InputSpec::parse(&x);
                        if spec.is_value() {
                            continue;
                        }
                        spec.entities = spec.entities.iter().map(|e| r.ty(e)).collect();
                        *t = Yaml::String(if spec.is_format_4() { spec.text() } else { r.ty(&x) });
                    }
                }
            }
            if let Some(Yaml::Sequence(effs)) = m.get_mut(key("effects")) {
                for e in effs.iter_mut() {
                    for k in ["create", "remove"] {
                        if let Some(em) = e.get_mut(k).and_then(|x| x.as_mapping_mut()) {
                            if let Some(rel) = em.get(key("relationship")).and_then(s) {
                                set(em, "relationship", r.link(&rel));
                            }
                        }
                    }
                }
            }
            if let Some(does) = m.get_mut(key("does")) {
                rename_does(does, r);
            }
        } else if let Some(n) = m.get(key("metric")).and_then(s) {
            set(m, "metric", r.named.get(&n).cloned().unwrap_or(n));
            rename_metric_structure(m, r);
            if let Some(Yaml::Sequence(vs)) = m.get_mut(key("variants")) {
                for v in vs.iter_mut().filter_map(|v| v.as_mapping_mut()) {
                    rename_metric_structure(v, r);
                }
            }
        } else if let Some(n) = m.get(key("function")).and_then(s) {
            set(m, "function", r.named.get(&n).cloned().unwrap_or(n));
            for io in ["inputs", "outputs"] {
                if let Some(Yaml::Mapping(x)) = m.get_mut(key(io)) {
                    for (_, t) in x.iter_mut() {
                        if let Some(y) = s(t) {
                            *t = Yaml::String(r.ty(&y));
                        }
                    }
                }
            }
            // what it writes back: one `{ entity }` or a list of them
            let mut backs: Vec<&mut Mapping> = Vec::new();
            match m.get_mut(key("writes_back")) {
                Some(Yaml::Mapping(w)) => backs.push(w),
                Some(Yaml::Sequence(ws)) => backs.extend(ws.iter_mut().filter_map(|w| w.as_mapping_mut())),
                _ => {}
            }
            for w in backs {
                if let Some(e) = w.get(key("entity")).and_then(s) {
                    set(w, "entity", r.ty(&e));
                }
            }
        } else if let Some(t) = m.get(key("term")).and_then(s) {
            set(m, "term", r.terms.get(&t).cloned().unwrap_or(t));
            if let Some(means) = m.get(key("means")).and_then(s) {
                set(m, "means", r.any(&means));
            }
        } else if m.contains_key(key("name")) && m.contains_key(key("entities")) {
            // an area of the base's ontology.yaml
            if let Some(n) = m.get(key("name")).and_then(s) {
                set(m, "name", r.area(&n));
            }
            if let Some(Yaml::Sequence(ts)) = m.get_mut(key("entities")) {
                for t in ts.iter_mut() {
                    if let Some(x) = s(t) {
                        *t = Yaml::String(r.ty(&x));
                    }
                }
            }
        }
    }
}

/// Loads every `uses:` entry of `raw`'s manifest into it (format 4). A used definition this space
/// also writes is overridden, and said. Problems go to `raw.problems`.
pub fn apply(raw: &mut Raw, root: &Path) {
    let mut chain = vec![root.to_string_lossy().to_string()];
    apply_at(raw, root, 0, &mut chain, None);
    // an extension (`extend: true`, preview `extend@1`) that found no used entity to add to
    for t in raw.types.iter().filter(|t| t.extend) {
        raw.coded.push(("E044", t.file.clone(), format!("{} in {} says `extend: true`, but no pack or space this one uses defines {}: name an entity from `uses:`, or take `extend:` out to define {} here", t.name, t.file, t.name, t.name)));
    }
    // a space built on others lists its definitions in the order of their files, as the same files
    // laid out flat load (an export imported back): its own, then each base's under `uses/`
    if raw.manifest.as_ref().map(|m| !m.uses.is_empty()).unwrap_or(false) {
        fn by_file<T>(xs: &mut [T], file: impl Fn(&T) -> &str) {
            xs.sort_by(|a, b| Path::new(file(a)).components().cmp(Path::new(file(b)).components()));
        }
        by_file(&mut raw.types, |x| &x.file);
        by_file(&mut raw.relationships, |x| &x.file);
        by_file(&mut raw.constraints, |x| &x.file);
        by_file(&mut raw.actions, |x| &x.file);
        by_file(&mut raw.sources, |x| &x.file);
        by_file(&mut raw.glossary, |x| &x.file);
        by_file(&mut raw.metrics, |x| &x.file);
        by_file(&mut raw.functions, |x| &x.file);
        by_file(&mut raw.field_sets, |x| &x.file);
        by_file(&mut raw.questions, |x| &x.file);
    }
}

/// `own`: the label of the space `raw` is, when it is a base being read for another (its files are
/// named `uses/<own>/…`); `None` for the space itself.
fn apply_at(raw: &mut Raw, root: &Path, depth: usize, chain: &mut Vec<String>, own: Option<&str>) {
    let Some(manifest) = raw.manifest.clone() else { return };
    if manifest.uses.is_empty() {
        return;
    }
    if depth >= MAX_DEPTH {
        raw.problems.push(format!("ontology.yaml: `uses:` goes more than {} levels deep", MAX_DEPTH));
        return;
    }
    let values = param_values(&manifest);
    for u in &manifest.uses {
        let (label, files) = match used_files(u, root) {
            Ok(x) => x,
            Err(e) => {
                raw.problems.push(format!("ontology.yaml: {}", e));
                continue;
            }
        };
        if chain.contains(&label) {
            raw.problems.push(format!("ontology.yaml: `uses:` goes round in a circle through {}", label));
            continue;
        }
        let manifest_text = files.iter().find(|(r, _)| r == "ontology.yaml").or_else(|| files.iter().find(|(r, _)| r == "ontology.yml")).map(|(_, t)| t.as_str());
        // a base in a newer format is never read as this one: the space is refused naming it (E019)
        let said = manifest_text.and_then(|t| serde_yaml::from_str::<Yaml>(t).ok()).map(|v| crate::loader::format_of(&v)).unwrap_or(Ok(None));
        match said {
            Ok(Some(f)) if f > crate::schema::FORMAT => {
                raw.newer_bases.push((label.clone(), f));
                continue;
            }
            // a `format:` that is no whole number: this build can't tell which format the base is in
            Err(written) => {
                raw.odd_formats.push((Some(label.clone()), written));
                continue;
            }
            _ => {}
        }
        // a base is read by its own number: an older one through the migrate steps in memory (a
        // format 5 space may use a format 4 base; `migrate` moves bases before the spaces using them)
        let older = matches!(said, Ok(f) if f.unwrap_or(1) < crate::schema::FORMAT);
        // the base's own params are its defaults; this space's values win
        let base_manifest: Option<Manifest> = manifest_text.and_then(|t| serde_yaml::from_str::<Yaml>(t).ok()).map(|mut v| {
            if older {
                crate::migrate::up("ontology.yaml", &mut v);
            }
            v
        }).and_then(|v| serde_yaml::from_value(v).ok());
        // a default the base writes is written into its files too, so it is held to the same check
        for p in base_manifest.as_ref().map(param_problems).unwrap_or_default() {
            raw.problems.push(format!("{} › ontology.yaml: {}", label, p));
        }
        let mut vals = base_manifest.as_ref().map(param_values).unwrap_or_default();
        for (k, v) in &values {
            vals.insert(k.clone(), v.clone());
        }
        for (k, v) in base_manifest.as_ref().map(|m| m.params.clone()).unwrap_or_default() {
            raw.declared_params.entry(k).or_insert(v);
        }
        let prefix = u.prefix.as_deref().map(str::trim).filter(|p| !p.is_empty());
        let mut parsed: Vec<(String, Yaml)> = Vec::new();
        for (rel, text) in &files {
            match serde_yaml::from_str::<Yaml>(&fill(text, &vals)) {
                Ok(mut v) => {
                    if older {
                        crate::migrate::up(rel, &mut v);
                    }
                    parsed.push((rel.clone(), v))
                }
                Err(e) => raw.problems.push(format!("{} › {}: invalid YAML: {}", label, rel, e)),
            }
        }
        if let Some(p) = prefix {
            let renames = Renames::of(&parsed, p);
            let mut fields: IndexMap<String, Vec<String>> = IndexMap::new();
            for (_, v) in &parsed {
                let all = if v.get("entity").is_some() { vec![v.clone()] } else { v.get("entities").and_then(|l| l.as_sequence()).cloned().unwrap_or_default() };
                for t in all {
                    if let (Some(n), Some(ps)) = (t.get("entity").and_then(|x| x.as_str()), t.get("properties").and_then(|x| x.as_mapping())) {
                        fields.insert(n.to_string(), ps.keys().filter_map(|k| k.as_str().map(|x| x.to_string())).collect());
                    }
                }
            }
            for (_, v) in parsed.iter_mut() {
                rename_value(v, &renames, &fields);
            }
        }
        // load them as their own space, with its own `uses:`
        let mut used = Raw { root: root.to_path_buf(), ..Default::default() };
        let mut used_manifest: Option<Manifest> = None;
        for (rel, v) in parsed {
            let shown = format!("uses/{}/{}", label.replace(' ', "-"), rel);
            if rel == "ontology.yaml" || rel == "ontology.yml" {
                used_manifest = serde_yaml::from_value(v).ok();
                continue;
            }
            // a base's preview keys count as this space's (W154), and need this space to name them
            raw.preview_uses.extend(crate::preview::uses_in(&shown, &v));
            crate::loader::classify_value(&mut used, &shown, v);
        }
        // a base that turns on a preview: this space must turn on the same one (E037, naming the base)
        let base_listed = used_manifest.as_ref().map(|m| m.preview.clone()).unwrap_or_default();
        let needs = crate::preview::base_needs(&raw.previews_on, &label, &base_listed);
        raw.preview_diags.extend(needs);
        // its own bases, whose areas come up with it
        used.manifest = used_manifest;
        if used.manifest.as_ref().map(|m| !m.uses.is_empty()).unwrap_or(false) {
            let base_root = u.space.as_deref().and_then(|s| beside(root, s)).unwrap_or_else(|| root.to_path_buf());
            chain.push(label.clone());
            apply_at(&mut used, &base_root, depth + 1, chain, Some(&label));
            chain.pop();
        }
        // a base's extension that found nothing in that base's own `uses:` adds to nothing: never to an
        // entity of another base this space uses (the 0.4.4 review, engineer 5)
        let mut i = 0;
        while i < used.types.len() {
            if used.types[i].extend {
                let t = used.types.remove(i);
                raw.coded.push(("E044", t.file.clone(), format!("{} in {} says `extend: true`, but {} uses no pack or space that defines {}: it adds to nothing here, and never to an entity of another base this space uses", t.name, t.file, label, t.name)));
            } else {
                i += 1;
            }
        }
        raw.problems.append(&mut used.problems);
        raw.coded.append(&mut used.coded);
        raw.newer_bases.append(&mut used.newer_bases);
        // a base's own bases with a `format:` that is no whole number: still the base's, by label
        raw.odd_formats.extend(used.odd_formats.drain(..).map(|(w, s)| (w.or_else(|| Some(label.clone())), s)));
        let used_manifest = used.manifest.take();
        merge(raw, used, used_manifest, &label, own);
    }
}

/// A file under a `private/` folder: this space's (`private/…`) or a base's (`uses/<base>/private/…`).
fn in_private_folder(file: &str) -> bool {
    let f = file.replace('\\', "/");
    match f.strip_prefix("uses/") {
        Some(rest) => rest.split_once('/').map(|(_, inside)| inside.starts_with("private/")).unwrap_or(false),
        None => f.starts_with("private/"),
    }
}

/// The keys an extension (`extend: true`) writes that only a copy of the entity may change: every
/// key but `entity`, `extend`, `properties` and `instances`.
pub fn extension_keys(t: &crate::schema::TypeDef) -> Vec<&'static str> {
    let mut out = Vec::new();
    let mut say = |written: bool, k: &'static str| {
        if written {
            out.push(k);
        }
    };
    say(!t.description.trim().is_empty(), "description");
    say(t.domain.is_some(), "area");
    say(!t.relationships.is_empty(), "relationships");
    say(t.source.is_some(), "source");
    say(!t.owner.trim().is_empty(), "owner");
    say(!t.tags.is_empty(), "tags");
    say(t.iri.is_some(), "iri");
    say(t.extends.is_some(), "extends");
    say(t.where_.is_some(), "where");
    say(!t.includes.is_empty(), "includes");
    say(t.sample.is_some(), "sample");
    say(!t.decided.is_empty(), "decided");
    say(!t.forbidden.is_empty(), "forbidden");
    say(!t.waivers.is_empty(), "waivers");
    say(!t.copies.is_empty(), "copies");
    say(t.rows.is_some(), "rows");
    say(t.private, "private");
    say(t.retired.is_some(), "retired");
    say(!t.extra.is_empty(), "extra");
    out
}

/// A row's key as `set_row` names it: its key fields' values joined with `|`, or `None` when a key
/// field is missing from it.
fn row_key(row: &IndexMap<String, Yaml>, keys: &[String]) -> Option<String> {
    let parts: Option<Vec<String>> = keys.iter().map(|k| row.get(k).filter(|v| !v.is_null()).map(crate::ontology::yaml_words)).collect();
    parts.map(|p| p.join("|"))
}

/// `ext` (an `extend: true` entity of this space, preview `extend@1`, #71) laid onto `base`, the
/// used entity of the same name: its fields added, its rows appended, each remembered with the
/// file it came from. A field or a row key the base already has, a key field, and any key but
/// `properties:` and `instances:` are E044, and left out: an extension only adds.
fn extend_onto(base: &mut crate::schema::TypeDef, ext: &crate::schema::TypeDef, label: &str, coded: &mut Vec<(&'static str, String, String)>) {
    // the layer that defines the entity, and the one that holds each field or row: with two layers
    // extending one entity they differ from the base this space uses (the 0.4.4 review, ontology 5)
    let layer = |file: &str| crate::ontology::layer_of(&[], file).unwrap_or_else(|| label.to_string());
    let root = layer(&base.file);
    let from = root.as_str();
    for k in extension_keys(ext) {
        coded.push(("E044", ext.file.clone(), format!("`{}:` on {} in {}: an extension adds fields and rows to {}'s {}, nothing else; to change its {}, copy the entity (an override)", k, ext.name, ext.file, from, ext.name, k)));
    }
    let keys: Vec<String> = base.properties.iter().filter(|(_, p)| p.normalize().key).map(|(n, _)| n.clone()).collect();
    for (f, p) in &ext.properties {
        if base.properties.contains_key(f) {
            let holder = base.added.get(f).map(|x| layer(x)).unwrap_or_else(|| root.clone());
            let whose_field = if holder.starts_with("pack ") { "a pack field" } else { "a field of a used space" };
            coded.push(("E044", ext.file.clone(), format!("`{}` already exists on {} from {}; a change to {} needs an override (or give the added field another name). That field is in {}, the added one in {}", f, base.name, holder, whose_field, base.added.get(f).unwrap_or(&base.file), ext.file)));
            continue;
        }
        if p.normalize().key {
            coded.push(("E044", ext.file.clone(), format!("`{}` on {} in {} is a key field: {}'s key is {}'s, so a field an extension adds is never a key", f, ext.name, ext.file, base.name, from)));
            continue;
        }
        base.properties.insert(f.clone(), p.clone());
        base.added.insert(f.clone(), ext.file.clone());
    }
    if base.row_from.len() != base.instances.len() {
        base.row_from = vec![base.file.clone(); base.instances.len()];
    }
    let taken: Vec<String> = if keys.is_empty() { vec![] } else { base.instances.iter().filter_map(|r| row_key(r, &keys)).collect() };
    for row in &ext.instances {
        if let Some(k) = (!keys.is_empty()).then(|| row_key(row, &keys)).flatten() {
            if taken.contains(&k) {
                let holder = base.instances.iter().position(|r| row_key(r, &keys).as_deref() == Some(k.as_str())).and_then(|i| base.row_from.get(i)).map(|f| layer(f)).unwrap_or_else(|| root.clone());
                coded.push(("E044", ext.file.clone(), format!("{}'s row `{}` already exists in {}; an extension adds rows, so a change to one of {}'s needs a copy of the entity (an override)", base.name, k, holder, holder)));
                continue;
            }
        }
        base.instances.push(row.clone());
        base.row_from.push(ext.file.clone());
    }
    base.extension = Some(ext.file.clone());
}

/// `used` laid under `raw`: what `raw` writes under the same name wins (an override, said).
fn merge(raw: &mut Raw, mut used: Raw, used_manifest: Option<Manifest>, label: &str, own: Option<&str>) {
    // which of `raw`'s files are its own: not under `uses/`, or, for a base, under its own label
    let own_prefix = own.map(|l| format!("uses/{}/", l.replace(' ', "-")));
    let is_own = |file: &str| match &own_prefix {
        Some(p) => file.starts_with(p.as_str()),
        None => !file.starts_with("uses/"),
    };
    macro_rules! take {
        ($field:ident, $kind:expr, $name:expr) => {
            for x in used.$field {
                let n = ($name)(&x);
                if let Some(mine) = raw.$field.iter().find(|y| ($name)(y) == n) {
                    let file = file_of(mine);
                    let without_file = |v: serde_json::Value| -> serde_json::Value {
                        let mut v = v;
                        if let Some(o) = v.as_object_mut() {
                            o.remove("file");
                        }
                        v
                    };
                    let v = without_file(serde_json::to_value(&x).unwrap_or(serde_json::Value::Null));
                    let base = crate::trust::fingerprint(&v);
                    let between_bases = !is_own(&file);
                    let same = !between_bases && without_file(serde_json::to_value(mine).unwrap_or(serde_json::Value::Null)) == v;
                    raw.overrides.push(Override { kind: $kind, name: n, from: label.to_string(), file, base, between_bases, same });
                    continue;
                }
                raw.$field.push(x);
            }
        };
    }
    trait Filed {
        fn filed(&self) -> String;
    }
    fn file_of<T: Filed>(x: &T) -> String {
        x.filed()
    }
    impl Filed for crate::schema::TypeDef {
        fn filed(&self) -> String {
            self.file.clone()
        }
    }
    impl Filed for crate::schema::RelationshipStandalone {
        fn filed(&self) -> String {
            self.file.clone()
        }
    }
    impl Filed for crate::schema::Constraint {
        fn filed(&self) -> String {
            self.file.clone()
        }
    }
    impl Filed for crate::schema::ActionDef {
        fn filed(&self) -> String {
            self.file.clone()
        }
    }
    impl Filed for crate::schema::SourceDef {
        fn filed(&self) -> String {
            self.file.clone()
        }
    }
    impl Filed for crate::schema::GlossaryTerm {
        fn filed(&self) -> String {
            self.file.clone()
        }
    }
    impl Filed for crate::schema::MetricDef {
        fn filed(&self) -> String {
            self.file.clone()
        }
    }
    impl Filed for crate::schema::FunctionDef {
        fn filed(&self) -> String {
            self.file.clone()
        }
    }
    impl Filed for crate::schema::FieldSet {
        fn filed(&self) -> String {
            self.file.clone()
        }
    }
    // an entity this space extends (`extend: true`) takes the used one's fields and rows and adds
    // its own; any other entity of the same name overrides it
    let mut used_types = Vec::new();
    for x in std::mem::take(&mut used.types) {
        let exts: Vec<usize> = raw.types.iter().enumerate().filter(|(_, y)| y.extend && y.name == x.name).map(|(i, _)| i).collect();
        if exts.is_empty() {
            used_types.push(x);
            continue;
        }
        let mut taken: Vec<crate::schema::TypeDef> = Vec::new();
        for i in exts.into_iter().rev() {
            taken.insert(0, raw.types.remove(i));
        }
        let mut merged = x;
        let mut laid: Option<String> = None;
        for ext in &taken {
            // what an extension adds is shown with the entity: a file under `private/` (which never
            // leaves this computer) can't hold it for an entity that is shown, so it is refused and
            // nothing of it is laid on (the 0.4.4 security review, 1)
            if in_private_folder(&ext.file) && !(merged.private || in_private_folder(&merged.file)) {
                raw.coded.push(("E044", ext.file.clone(), format!("{} in {} extends {}'s {}, which is shown: the fields and rows an extension adds are shown with the entity, so a file under `private/` can't hold them. Keep the extension in a shared file (a field there can say `private: true`), or copy the entity into `private/`", ext.name, ext.file, label, ext.name)));
                continue;
            }
            match &laid {
                None => {
                    extend_onto(&mut merged, ext, label, &mut raw.coded);
                    laid = Some(ext.file.clone());
                }
                Some(first) => raw.coded.push(("E044", ext.file.clone(), format!("{} is extended in two files ({} and {}): keep the fields and rows it adds in one", merged.name, first, ext.file))),
            }
        }
        raw.types.push(merged);
    }
    used.types = used_types;
    take!(types, "entity", |x: &crate::schema::TypeDef| x.name.clone());
    take!(relationships, "link", |x: &crate::schema::RelationshipStandalone| format!("{}.{}", x.from, x.name));
    take!(constraints, "guardrail", |x: &crate::schema::Constraint| x.id.clone());
    take!(actions, "action", |x: &crate::schema::ActionDef| x.name.clone());
    take!(sources, "source", |x: &crate::schema::SourceDef| x.connection.clone());
    take!(glossary, "word", |x: &crate::schema::GlossaryTerm| format!("{}={}", x.term.to_lowercase(), x.means));
    take!(metrics, "metric", |x: &crate::schema::MetricDef| x.name.clone());
    take!(functions, "function", |x: &crate::schema::FunctionDef| x.name.clone());
    take!(field_sets, "field set", |x: &crate::schema::FieldSet| x.name.clone());
    // a base's known questions (preview `known-questions@1`): this space's own of the same name wins
    for q in std::mem::take(&mut used.questions) {
        if !raw.questions.iter().any(|y| y.name == q.name) {
            raw.questions.push(q);
        }
    }
    // the used files are not this space's: they stay out of its Files (each definition's `file`
    // says `uses/<base>/…`, where it came from)
    raw.overrides.extend(used.overrides);
    // its areas, after this space's own
    if let (Some(m), Some(base)) = (raw.manifest.as_mut(), used_manifest) {
        for d in base.domains {
            if !m.domains.iter().any(|x| x.name == d.name) {
                m.domains.push(d);
            }
        }
    }
    raw.used.push(label.to_string());
    // which listed base brought each base: for the words that say why one wins (#75)
    let beneath = std::mem::take(&mut used.reached);
    if own.is_none() {
        raw.through.entry(label.to_string()).or_insert_with(|| label.to_string());
        for l in &beneath {
            raw.through.entry(l.clone()).or_insert_with(|| label.to_string());
        }
    }
    raw.reached.push(label.to_string());
    raw.reached.extend(beneath);
}

/// The variants a space's params rule out, left out of the compiled metric: a variant whose `when`
/// reads only params (`connector_tool == "airbyte"`) and is false for the values given. What was
/// left out is kept on the metric (`not_here`) so `describe` can say so.
pub fn drop_variants(raw: &mut Raw) {
    let mut values = IndexMap::new();
    for (k, v) in &raw.declared_params {
        if let Some(x) = match v {
            Yaml::Mapping(m) => m.get(Yaml::String("default".into())).cloned(),
            other => Some(other.clone()),
        } {
            values.insert(k.clone(), crate::ontology::yaml_words(&x));
        }
    }
    if let Some(m) = &raw.manifest {
        for (k, v) in param_values(m) {
            values.insert(k, v);
        }
    }
    if values.is_empty() {
        return;
    }
    let vars: IndexMap<String, serde_json::Value> = values.iter().map(|(k, v)| (k.clone(), serde_json::Value::String(v.clone()))).collect();
    for m in raw.metrics.iter_mut() {
        let mut kept = Vec::new();
        for v in m.variants.drain(..) {
            let rules_out = crate::rules::compile(&v.when).ok().filter(|p| {
                let used = crate::rules::variables_of(p);
                !used.is_empty() && used.iter().all(|n| vars.contains_key(n))
            });
            match rules_out.map(|p| crate::rules::eval_expr(p.expression(), &vars)) {
                Some(Ok(false)) => m.not_here.push(v.when.clone()),
                _ => kept.push(v),
            }
        }
        m.variants = kept;
    }
}

/// `lorefile new <name> --from <base> --param k=v`: a new space beside the base, one
/// ontology.yaml that uses it and fills its params. Refuses a folder that exists, a base that
/// doesn't, and a param the base doesn't declare.
pub fn new_space(folder: &Path, name: &str, from: &str, params: &[String]) -> Result<serde_json::Value, String> {
    let name = name.trim();
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return Err("a space's name is letters, digits, `-` and `_`, like `acme`".into());
    }
    let dir = folder.join(name);
    if dir.exists() {
        return Err(format!("{} exists already; pick another name", dir.display()));
    }
    let (use_spec, base_manifest): (UseSpec, Option<Manifest>) = match from.strip_prefix("pack:") {
        Some(p) => {
            let files = crate::spaces::pack_files(p.trim());
            if files.is_empty() {
                return Err(format!("no pack `{}` ships with this Lorefile (packs: {})", p, crate::spaces::pack_names().join(", ")));
            }
            let m = files.iter().find(|(r, _)| r == "ontology.yaml").and_then(|(_, t)| serde_yaml::from_str(t).ok());
            (UseSpec { pack: Some(p.trim().to_string()), ..Default::default() }, m)
        }
        None => {
            let base = folder.join(from.trim());
            let text = std::fs::read_to_string(base.join("ontology.yaml")).map_err(|_| format!("there is no space `{}` in {}", from, folder.display()))?;
            // a base this build can't read makes no space on it (E019's sentence, naming it)
            let said = serde_yaml::from_str::<Yaml>(&text).ok().map(|v| crate::loader::format_of(&v)).unwrap_or(Ok(None));
            let whose = format!("The space {}", from.trim());
            match said {
                Ok(Some(f)) if f > crate::schema::FORMAT => return Err(format!("{} Nothing was made.", crate::schema::newer_sentence(&whose, f))),
                Err(written) => return Err(format!("{} Nothing was made.", crate::schema::odd_format_sentence(&whose, &written))),
                _ => {}
            }
            (UseSpec { space: Some(from.trim().to_string()), ..Default::default() }, serde_yaml::from_str(&text).ok())
        }
    };
    let declared = base_manifest.as_ref().map(|m| m.params.clone()).unwrap_or_default();
    let mut filled: IndexMap<String, Yaml> = IndexMap::new();
    for p in params {
        let (k, v) = p.split_once('=').ok_or_else(|| format!("a param is name=value, not `{}`", p))?;
        let (k, v) = (k.trim(), v.trim());
        if !declared.is_empty() && !declared.contains_key(k) {
            return Err(format!("`{}` declares no param `{}` (it declares {})", from, k, declared.keys().cloned().collect::<Vec<_>>().join(", ")));
        }
        // the value is written into the base's files when the space loads: refused before anything is written
        if let Some(p) = param_problem(k, v) {
            return Err(p);
        }
        filled.insert(k.to_string(), Yaml::String(v.to_string()));
    }
    let missing: Vec<String> = declared.iter().filter(|(k, d)| !filled.contains_key(*k) && d.get("default").is_none()).map(|(k, _)| k.clone()).collect();
    let manifest = Manifest { name: name.to_string(), version: "0.1.0".into(), format: Some(crate::schema::FORMAT), uses: vec![use_spec], params: filled, ..Default::default() };
    // the empty description and areas the manifest's defaults write say nothing: left out
    let value = serde_yaml::to_value(&manifest).map_err(|e| e.to_string())?;
    let body: String = crate::patch::write_yaml("", &value)?.lines().filter(|l| !matches!(l.trim(), "description: ''" | "description: \"\"" | "areas: []")).map(|l| format!("{}\n", l)).collect();
    let text = format!("# Built on {} (`uses:`): its definitions load here, nothing is copied.\n{}", from, body);
    std::fs::create_dir_all(&dir).map_err(|e| format!("could not make {}: {}", dir.display(), e))?;
    std::fs::write(dir.join("ontology.yaml"), &text).map_err(|e| format!("could not write {}: {}", dir.display(), e))?;
    let words = if missing.is_empty() {
        format!("Made {} on {}. Validate it with `lorefile validate --dir {}`.", dir.display(), from, dir.display())
    } else {
        format!("Made {} on {}. Still to fill in its ontology.yaml `params:`: {}.", dir.display(), from, missing.join(", "))
    };
    Ok(serde_json::json!({ "space": name, "dir": dir.display().to_string(), "uses": from, "missing_params": missing, "words": words }))
}
