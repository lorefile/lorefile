//! Compile-time checks. The compiler is the maintainer: every reference must
//! resolve, every rule must parse, every object should explain itself.

use crate::iri::{self, Key};
use crate::ontology::{snake, Kind, Ontology};
use crate::rules;
use crate::schema::Severity;
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Error,
    Warning,
}

#[derive(Debug, Clone, Serialize)]
pub struct Diag {
    pub level: Level,
    pub code: &'static str,
    pub message: String,
    pub file: String,
    /// The one item the diagnostic is about, when it names one: what the home page's lights,
    /// the card and the list attach it to. A field's subject is its entity, a link's its `from`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subject: Option<Subject>,
    /// For "said twice" (W115–W117): the two sides, as `trust.yaml`'s `distinct:` names them
    /// (`metric:x`, `entity:X`, `term:word=Entity`), so a person can say they differ on purpose.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pair: Option<[String; 2]>,
}

/// An item of the space: kind is entity, link, metric, function, guardrail, action, source or term.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Subject {
    pub kind: &'static str,
    pub name: String,
}

#[derive(Debug, Default, Serialize)]
pub struct Report {
    pub diags: Vec<Diag>,
}

impl Report {
    fn err(&mut self, code: &'static str, file: &str, msg: impl Into<String>) {
        self.diags.push(Diag { level: Level::Error, code, message: msg.into(), file: file.to_string(), subject: None, pair: None });
    }
    fn warn(&mut self, code: &'static str, file: &str, msg: impl Into<String>) {
        self.diags.push(Diag { level: Level::Warning, code, message: msg.into(), file: file.to_string(), subject: None, pair: None });
    }
    fn err_on(&mut self, code: &'static str, file: &str, on: (&'static str, &str), msg: impl Into<String>) {
        self.diags.push(Diag { level: Level::Error, code, message: msg.into(), file: file.to_string(), subject: Some(Subject { kind: on.0, name: on.1.to_string() }), pair: None });
    }
    fn warn_on(&mut self, code: &'static str, file: &str, on: (&'static str, &str), msg: impl Into<String>) {
        self.diags.push(Diag { level: Level::Warning, code, message: msg.into(), file: file.to_string(), subject: Some(Subject { kind: on.0, name: on.1.to_string() }), pair: None });
    }
    pub fn errors(&self) -> Vec<&Diag> {
        self.diags.iter().filter(|d| d.level == Level::Error).collect()
    }
    pub fn warnings(&self) -> Vec<&Diag> {
        self.diags.iter().filter(|d| d.level == Level::Warning).collect()
    }
    pub fn ok(&self) -> bool {
        self.errors().is_empty()
    }
}

/// Where a row file was looked for, as W106 says it: its path on this computer; for a space kept in
/// a store that names no folder for rows (#72), its path inside the space, and why.
fn at_words(ont: &Ontology, path: &std::path::Path) -> String {
    match (&ont.rows, path.strip_prefix(&ont.root)) {
        (Some(rows), Ok(inner)) if rows == &ont.root => format!("{} (this space is kept in a store that names no folder for its rows)", inner.to_string_lossy().replace('\\', "/")),
        _ => path.display().to_string(),
    }
}

/// The local file a csv / parquet / duckdb binding reads, if the kind is file-based.
fn local_file(ont: &Ontology, src: &crate::schema::SourceDef, table: &str) -> Option<std::path::PathBuf> {
    let kind = src.kind.to_ascii_lowercase();
    match kind.as_str() {
        "csv" | "parquet" => {
            let folder = src.path.clone().unwrap_or_else(|| "data".into());
            let has_ext = std::path::Path::new(table).extension().is_some() || table.contains('*');
            let file = if has_ext { table.to_string() } else { format!("{}.{}", table, kind) };
            Some(ont.rows_root().join(folder).join(file))
        }
        "duckdb" => src.path.as_ref().map(|p| ont.rows_root().join(p)),
        // a folder of notes (#70): the folder its glob reads
        "markdown" => crate::data::notes_at(src, &crate::schema::TypeSource { table: table.to_string(), ..Default::default() }).ok().map(|(dir, _)| ont.rows_root().join(dir)),
        _ => None,
    }
}

/// W167: the notes a markdown source passed over for an entity by mistake (front matter that
/// can't be read or isn't `key: value` lines, no key, a key another note has, not UTF-8, over 1
/// MB, a link to a file outside, past the first 5,000), each of the first three with its reason,
/// and what to do. A note with no front matter (a README, a person's own note) and one Lorefile
/// wrote are not rows and not mistakes: `instances` and `where_is` count them, W167 doesn't. The
/// folder is read as `instances` reads it.
fn skipped_notes(ont: &Ontology, layer: &crate::data::DataLayer, t: &crate::schema::TypeDef, r: &mut Report) {
    let Some(sk) = layer.skipped_notes(&t.name).map(|s| s.mistakes()).filter(|s| s.total() > 0) else { return };
    let b = t.rows_binding();
    let at = b.and_then(|b| ont.sources.get(&b.connection).map(|s| crate::data::notes_words(s, b))).unwrap_or_default();
    let named = sk.first(3);
    let list = match sk.total().saturating_sub(named.len()) {
        _ if named.is_empty() => String::new(),
        0 => format!(" ({})", named.join("; ")),
        more => format!(" ({}; and {} more)", named.join("; "), more),
    };
    let split = if sk.by.contains_key(crate::data::PAST_MAX_NOTES) { " A folder is read up to its first 5,000 notes: narrow the binding's `table` to read fewer." } else { "" };
    r.warn_on(
        "W167",
        &t.file,
        ("entity", &t.name),
        format!(
            "type `{}`: {} in {}, so none of them is a row{}. Fix each one's front matter (a `---` line, `key: value` lines, a `---` line, with a key no other note has, in a UTF-8 file under 1 MB inside the space), or move it out of the folder; a note with no front matter is never a row and needs nothing.{}",
            t.name,
            sk.words(),
            at,
            list,
            split
        ),
    );
}

/// What there is to say of the file a binding names: why it is never read (W132: outside the space's folder and
/// every `--data-dir`, or under a name that starts with a dot), in words, and whether it is there at all (W106, not
/// said as well). A pattern or a folder DuckDB reads is there when it finds a file, and what it passes over is said.
fn file_said(ont: &Ontology, src: &crate::schema::SourceDef, path: &std::path::Path) -> (Option<String>, bool) {
    let f = match crate::sources::fence(ont.rows_root(), path) {
        Ok(f) => f,
        Err(why) => return (crate::sources::unfenced_words(&src.connection, &why), path.exists()),
    };
    #[cfg(feature = "duckdb")]
    if let Some(ext) = ["csv", "parquet"].into_iter().find(|k| src.kind.eq_ignore_ascii_case(k)).filter(|_| f.pattern.is_some() || f.path.is_dir()) {
        if let Ok(found) = crate::sources::found(ont.rows_root(), &f, ext) {
            let written = path.strip_prefix(ont.rows_root()).unwrap_or(path).display().to_string();
            return (found.passed_words(&src.connection, &written), !found.files.is_empty());
        }
    }
    (None, f.pattern.is_none())
}

/// W133: the fields an entity declares that the file or table its rows are read from here has no
/// column for (csv, parquet or duckdb in the space). They read as null in every row, on purpose
/// (one area adding a field to another's entity breaks no rule), so a rule on one never sees a
/// value and passes or fails on null alone: said once here, and in a check that reads one.
/// DuckDB opens only for a space whose rows come from a parquet or duckdb file.
fn missing_columns(ont: &Ontology, r: &mut Report) {
    let reads_a_file = |t: &crate::schema::TypeDef| {
        let t = if t.is_where_kind() { t.rows_of.as_ref().and_then(|b| ont.types.get(b)).unwrap_or(t) } else { t };
        t.rows_binding().and_then(|b| ont.sources.get(&b.connection)).map(|s| matches!(s.kind.to_ascii_lowercase().as_str(), "csv" | "parquet" | "duckdb")).unwrap_or(false)
    };
    if !ont.types.values().any(reads_a_file) {
        return;
    }
    let data = crate::data::DataLayer::new(ont);
    for t in ont.types.values().filter(|t| reads_a_file(t)) {
        let Some((file, missing)) = data.missing_columns(t) else { continue };
        if missing.is_empty() {
            continue;
        }
        let cols: Vec<String> = missing.iter().map(|m| if m.column == m.field { m.column.clone() } else { format!("{} (for {})", m.column, m.field) }).collect();
        let msg = if missing.len() == 1 {
            format!("type `{}`: {} has no column {}, so `{}` reads as null in every row and a rule on it never sees a value: add the column, or name the column it is with `columns:`", t.name, file, cols[0], missing[0].field)
        } else {
            format!("type `{}`: {} has no columns {}, so they read as null in every row and a rule on them never sees a value: add the columns, or name the columns they are with `columns:`", t.name, file, cols.join(", "))
        };
        r.warn_on("W133", &t.file, ("entity", &t.name), msg);
    }
}

/// A binding's `key:` that is neither one of its entity's fields nor a column its `columns:` reads
/// a field from (E029): it names where the key is, and the copied query puts it there as a name.
fn key_not_a_field(t: &crate::schema::TypeDef, b: &crate::schema::TypeSource) -> bool {
    // each column of a composite key too (format 4); as the readers match a column: case aside
    // (`ORDER_ID` is the column of `order_id`)
    b.key_columns().iter().any(|k| !t.properties.keys().any(|p| p.eq_ignore_ascii_case(k)) && !b.columns.values().any(|c| c.trim().eq_ignore_ascii_case(k)))
}

/// What a name in a rule stands for: a row of a type, or a link (`edge`).
enum Owner {
    Type(String),
    Link(String),
}

/// A type's fields with its kinds' (a kind's row has its parent's fields and more), and a link's,
/// each worked out once.
#[derive(Default)]
struct FieldsOf {
    cache: HashMap<String, HashSet<String>>,
}

impl FieldsOf {
    fn get(&mut self, ont: &Ontology, o: &Owner) -> &HashSet<String> {
        let key = match o {
            Owner::Type(t) => format!("type:{}", t),
            Owner::Link(l) => format!("link:{}", l),
        };
        self.cache.entry(key).or_insert_with(|| match o {
            Owner::Type(t) => {
                let mut all = HashSet::new();
                for n in std::iter::once(t.clone()).chain(ont.all_kinds_of(t)) {
                    if let Some(x) = ont.type_(&n) {
                        all.extend(x.properties.keys().cloned());
                    }
                }
                all
            }
            Owner::Link(l) => ont.relationships.iter().find(|r| r.qualified() == *l).map(|r| r.properties.keys().cloned().collect()).unwrap_or_default(),
        })
    }
}

/// W194 (0.4.24): each description longer than `patch::MAX_DESCRIPTION` (2,000 characters), which every op
/// refuses: written by hand, it is kept and read, and every `describe` of it carries it whole. A warning
/// only, so a space that validates today still does (format 5 is frozen). The words that say what a
/// definition is: a description, a guardrail's rationale, a known question's answer; those of the space, an
/// area, an entity and its own fields, a link and its fields, a field set and its fields, a guardrail, an
/// action, a source, a word, a metric and its variants, a function and a known question.
fn long_descriptions(ont: &Ontology, r: &mut Report) {
    let mut check = |file: &str, on: Option<(&'static str, &str)>, what: String, text: &str| {
        let n = text.trim().chars().count();
        if n > crate::patch::MAX_DESCRIPTION {
            let message = crate::patch::description_words(&what, n);
            match on {
                Some(on) => r.warn_on("W194", file, on, message),
                None => r.warn("W194", file, message),
            }
        }
    };
    fn field(p: &crate::schema::PropertySpec) -> &str {
        match p {
            crate::schema::PropertySpec::Full(p) => p.description.as_str(),
            _ => "",
        }
    }
    check("ontology.yaml", None, "the space's description".into(), &ont.manifest.description);
    for d in &ont.manifest.domains {
        check("ontology.yaml", Some(("area", &d.name)), format!("the area {}'s description", d.name), &d.description);
        for s in &d.areas {
            let path = crate::ontology::area_path(&d.name, &s.name);
            check("ontology.yaml", Some(("area", &path)), format!("the area {}'s description", path), &s.description);
        }
    }
    for t in ont.types.values() {
        let on = Some(("entity", t.name.as_str()));
        check(&t.file, on, format!("{}'s description", t.name), &t.description);
        for (n, p) in t.own_properties() {
            check(&t.file, on, format!("{}.{}'s description", t.name, n), field(p));
        }
    }
    for l in &ont.relationships {
        let on = Some(("entity", l.from.as_str()));
        // said as other warnings about a link are ("link `Order.refunds` …"), so a private link's is held back whole
        check(&l.file, on, format!("link `{}.{}`'s description", l.from, l.name), &l.description);
        for (n, p) in &l.properties {
            check(&l.file, on, format!("link `{}.{}`'s field {}'s description", l.from, l.name, n), &p.description);
        }
    }
    for s in ont.field_sets.values() {
        check(&s.file, None, format!("the field set {}'s description", s.name), &s.description);
        for (n, p) in &s.properties {
            check(&s.file, None, format!("{}.{}'s description", s.name, n), field(p));
        }
    }
    for c in ont.constraints.values() {
        let on = Some(("guardrail", c.id.as_str()));
        check(&c.file, on, format!("the guardrail {}'s description", c.id), &c.description);
        check(&c.file, on, format!("the guardrail {}'s rationale", c.id), &c.rationale);
    }
    for a in ont.actions.values() {
        check(&a.file, Some(("action", a.name.as_str())), format!("the action {}'s description", a.name), &a.description);
    }
    for s in ont.sources.values() {
        check(&s.file, Some(("source", s.connection.as_str())), format!("the source {}'s description", s.connection), &s.description);
    }
    for g in &ont.glossary {
        check(g.file_or_default(), Some(("term", g.term.as_str())), format!("the word {}'s description", g.term), &g.description);
    }
    for m in ont.metrics.values() {
        let on = Some(("metric", m.name.as_str()));
        check(&m.file, on, format!("the metric {}'s description", m.name), &m.description);
        for v in &m.variants {
            check(&m.file, on, format!("the variant {} of {}'s description", v.when, m.name), &v.description);
        }
    }
    for f in ont.functions.values() {
        check(&f.file, Some(("function", f.name.as_str())), format!("the function {}'s description", f.name), &f.description);
    }
    for q in ont.questions.values() {
        check(&q.file, Some((crate::questions::KIND, q.name.as_str())), format!("the known question {}'s answer", q.name), &q.answer);
    }
}

/// The marks on a field an entity has from its parent or a field set and writes again. W129: a `sensitivity:` that is
/// none of the four words, which was never an error there. W200: a kind marks it and its parent doesn't, so the parent's
/// rows, the kind's among them, show as little of it (`data::masked_in`, `private::hidden_columns`).
fn repeated_marks(ont: &Ontology, r: &mut Report) {
    for (entity, field, word) in &ont.odd_marks {
        let Some(t) = ont.types.get(entity) else { continue };
        let read = crate::migrate::SENSITIVITY.iter().find(|w| w.eq_ignore_ascii_case(word.trim()));
        let what = read.map_or_else(|| format!("is not one of {}, so it does nothing", crate::migrate::SENSITIVITY.join(", ")), |w| format!("is read as `{}`: write it so", w));
        r.warn_on("W129", &t.file, ("entity", entity), format!("`{}.{}`: `sensitivity: {}` {}", entity, field, word, what));
    }
    for t in ont.types.values().filter(|t| !t.file.starts_with("uses/")) {
        for (f, p) in t.properties.iter().filter(|(f, _)| !t.inherited.contains_key(*f)).map(|(f, p)| (f, p.normalize())) {
            let (mut mark, mut open) = ("", Vec::new());
            for a in ont.ancestors(&t.name).iter().filter_map(|a| ont.types.get(a)) {
                let Some(above) = a.properties.get(f).map(|x| x.normalize()) else { break };
                // (as closed already: it was said of that one, where it says more than what is above it)
                let now = if p.private && !above.private { "private: true" } else if p.masked() && !above.masked() { "sensitivity" } else { break };
                if a.rows_are_kinds() || a.is_where_kind() || !a.instances.is_empty() || crate::data::read_by(a).next().is_some() {
                    mark = now;
                    open.push(a.name.as_str());
                }
            }
            let Some(parent) = open.first() else { continue };
            let all = and_words(&open);
            let (said, so) = match mark {
                "sensitivity" => (format!("sensitivity: {}", p.sensitivity.as_deref().unwrap_or("personal").trim()), format!("`{}` is masked in the rows of {} too", f, all)),
                _ => (mark.to_string(), format!("the rows of {} leave `{}` out too, for whoever may not see what is private", all, f)),
            };
            r.warn_on("W200", &t.file, ("entity", &t.name), format!("`{}.{}` is `{}`, and {}'s `{}` isn't. {} is a kind of {}, so {}", t.name, f, said, parent, f, t.name, parent, so));
        }
    }
}

/// E042: in a format 5 space a link's `cardinality` is one of four words (or nothing) and a field's
/// `sensitivity` one of four, exactly as written: a typo is an error, never a silent "no mask".
fn closed_words(ont: &Ontology, r: &mut Report) {
    let cards = crate::migrate::CARDINALITY;
    for l in &ont.relationships {
        let c = l.cardinality.trim();
        if !c.is_empty() && !cards.contains(&c) {
            r.err_on("E042", &l.file, ("entity", &l.from), format!("`cardinality: {}` on {} is not one of {}.", c, l.qualified(), cards.join(", ")));
        }
    }
    let words = crate::migrate::SENSITIVITY;
    let mut field = |file: &str, owner: (&'static str, &str), at: String, p: &crate::schema::Property| {
        if let Some(sv) = p.sensitivity.as_deref().filter(|s| !s.trim().is_empty()) {
            if !words.contains(&sv) {
                r.err_on("E042", file, owner, format!("`sensitivity: {}` on {} is not one of {}.", sv, at, words.join(", ")));
            }
        }
    };
    for t in ont.types.values() {
        for (n, p) in t.own_properties() {
            field(&t.file, ("entity", &t.name), format!("{}.{}", t.name, n), &p.normalize());
        }
    }
    for l in &ont.relationships {
        for (n, p) in &l.properties {
            field(&l.file, ("entity", &l.from), format!("{}.{}", l.qualified(), n), p);
        }
    }
    for s in ont.field_sets.values() {
        for (n, p) in &s.properties {
            field(&s.file, ("entity", &s.name), format!("field set {}'s {}", s.name, n), &p.normalize());
        }
    }
}

/// E041, W161 and W162 (format 5 spec, B2 and B3). The second compile without `private/` runs
/// only for a space with files there, and asks git for a remote only when a `private: true`
/// definition sits in a file Share pushes or the space has a `private/` folder; with a remote and
/// that folder, git is asked once more which files in it it tracks or doesn't ignore (#34).
fn private_checks(ont: &Ontology, r: &mut Report) {
    if let Ok(d) = crate::private::needs_from_private(ont, &ont.applied, &r.diags) {
        r.diags.extend(d);
    }
    let set = crate::private::PrivateSet::of(ont);
    let has_folder = crate::store::is_dir(&ont.root, crate::private::FOLDER.trim_end_matches('/'));
    let leaving = crate::private::leaving_with(ont, &set);
    // asked once, for both W161s
    let remote = (has_folder || !leaving.is_empty()) && crate::edit::has_remote(&ont.root);
    if has_folder && remote {
        r.diags.extend(crate::private::carried_private(&crate::edit::private_carried(&ont.root)));
    }
    if set.is_empty() {
        return;
    }
    r.diags.extend(crate::private::pushed_private(&leaving, remote));
    r.diags.extend(crate::private::leaning_on_private(ont, &set));
}

pub fn validate(ont: &Ontology) -> Report {
    validate_with(ont, true)
}

/// `validate` without E041, W161 and W162: the second compile `needs_from_private` makes of the
/// space without `private/` only needs its errors, and its private checks would ask git the same
/// questions again, so each validate asks them once.
pub(crate) fn validate_shared(ont: &Ontology) -> Report {
    validate_with(ont, false)
}

fn validate_with(ont: &Ontology, private_checks_too: bool) -> Report {
    let mut r = Report::default();

    if let Some(sentence) = ont.newer_refusal() {
        r.err("E019", "ontology.yaml", sentence);
    }
    for p in &ont.load_problems {
        r.err("E001", "", p.clone());
    }
    // E039: a format 4 spelling in a format 5 file, in one sentence naming the new word
    for (code, file, msg) in &ont.coded {
        r.err(code, file, msg.clone());
    }
    // E036 and E037 (a preview this copy lacks; a preview key while the preview is off), then W153
    // and W154 (a preview is on; on and unused)
    r.diags.extend(ont.preview_diags.iter().cloned());
    // a known question's `run.steps` came to `known-questions@1` in 0.4.37: older copies can't read a file that has them
    let steps = ont.questions.values().any(|q| q.run.as_ref().is_some_and(|r| !r.steps.is_empty()));
    let later: &[(&str, &str)] = if steps { &[(crate::preview::KNOWN_QUESTIONS.name, crate::questions::STEPS_SINCE)] } else { &[] };
    r.diags.extend(crate::preview::w153(&ont.previews_on, later));
    r.diags.extend(crate::preview::w154(&ont.previews_on, &ont.preview_uses));
    // W166: a review date that is past, or is no date (preview `review-by@1`, #77; a known question's
    // re-check date is part of `known-questions@1`)
    if crate::review_dates::is_on(ont) || crate::questions::is_on(ont) {
        r.diags.extend(crate::review_dates::w166(ont));
    }
    // E045 to E047 and W187 to W193: what is wrong with a known question (preview `known-questions@1`)
    r.diags.extend(crate::questions::checks(ont));
    // W169: a policy entry that can't do what it says (preview `origin-policy@1`, #76)
    if crate::policy::is_on(ont) {
        r.diags.extend(crate::policy::w169(ont));
    }
    // W157: an older format, read as it would be in format 5 and never saved to until migrated
    if let Some(sentence) = ont.older_refusal() {
        r.warn("W157", "ontology.yaml", sentence);
    }
    // E042: a word outside a closed list (format 5): a link's `cardinality`, a field's `sensitivity`
    if ont.older_format.is_none() && ont.newer_refusal().is_none() {
        closed_words(ont, &mut r);
    }
    for k in &ont.kind_problems {
        r.err_on(k.code, &k.file, ("entity", &k.entity), k.message.clone());
    }
    // W147: a used definition this space writes again overrides it (format 4); recorded in
    // `overrides:` with the base's fingerprint it is said once, and W151 says when the base moves
    for o in &ont.overrides {
        let on: (&'static str, &str) = match o.kind { "metric" => ("metric", &o.name), "guardrail" => ("guardrail", &o.name), "action" => ("action", &o.name), "function" => ("function", &o.name), "source" => ("source", &o.name), _ => ("entity", &o.name) };
        let base = o.from.split(' ').next().unwrap_or("base");
        // a word is recorded as `term=means`; it is said by its term
        let shown = if o.kind == "word" { o.name.split('=').next().unwrap_or(&o.name) } else { o.name.as_str() };
        let recorded = ont.manifest.overrides.iter().find(|n| n.kind.eq_ignore_ascii_case(o.kind) && n.name == o.name);
        // W168 (#75): this space's copy says what the base's says, word for word, so it only stops a
        // later change to the base's from reaching it (after a promote, say). A copy recorded in
        // `overrides:` is kept on purpose (to pin it), and stays as silent as in 0.4.3 (the 0.4.4
        // review, ontology 3)
        if o.same && recorded.is_none() {
            r.warn_on("W168", &o.file, on, format!("{} {} is the same as {}'s; remove this copy, and the {}'s is read here (a later change to it then reaches this space)", o.kind, shown, o.from, base));
            continue;
        }
        // two bases define it (#75): the first listed in `uses:` wins, which is the order, not an override of this space's
        let winner = ont.layer_of(&o.file).unwrap_or_else(|| "an earlier base".into());
        if o.between_bases && recorded.is_none() {
            // the listed base that brought each: a base brings its own bases with it (the 0.4.4 review, ontology 2)
            let (wl, fl) = (ont.listed_base(&winner), ont.listed_base(&o.from));
            let used = match ont.through_words(&winner) {
                Some(t) => format!("{}'s ({})", winner, t),
                None => format!("{}'s", winner),
            };
            let because = if wl != winner { format!("{} is listed before {} in `uses:`, and a base brings its own bases with it", wl, fl) } else { format!("{} is listed before {} in `uses:`", wl, fl) };
            r.warn_on("W147", &o.file, on, format!("{} {} is in two bases: {} is used and {}'s is shadowed, because {}. If that is meant, record it in ontology.yaml, `overrides: [{{ kind: {}, name: {}, base: {} }}]`, and `validate` will say when {}'s changes; to use {}'s, list {} first or write the definition here", o.kind, shown, used, o.from, because, o.kind, o.name, o.base, o.from, o.from, fl));
            continue;
        }
        match recorded {
            None => r.warn_on("W147", &o.file, on, format!("{} {} overrides the one from {}: this space's is the one that counts, and a change to the {}'s won't reach it. If that is meant, record it in ontology.yaml, `overrides: [{{ kind: {}, name: {}, base: {} }}]`, and `validate` will say when the {}'s changes", o.kind, o.name, o.from, base, o.kind, o.name, o.base, base)),
            Some(n) if n.base.trim() == o.base => {}
            // two bases, one shadowing the other: this space wrote nothing (the 0.4.4 review, ontology 6)
            Some(n) if o.between_bases => r.warn_on("W151", "ontology.yaml", on, format!("{} {} from {} (shadowed by {}'s) changed since this space recorded it (it recorded base {}, it is now {}): read what changed in {}'s, then record `base: {}`", o.kind, shown, o.from, winner, n.base.trim(), o.base, o.from, o.base)),
            Some(n) => r.warn_on("W151", "ontology.yaml", on, format!("{} {} from {} changed since this space overrode it (it recorded base {}, it is now {}): read what changed in the {}'s, then bring this space's up to date and record `base: {}`", o.kind, o.name, o.from, n.base.trim(), o.base, base, o.base)),
        }
    }
    for n in &ont.manifest.overrides {
        if !ont.overrides.iter().any(|o| o.kind.eq_ignore_ascii_case(&n.kind) && o.name == n.name) {
            r.warn_on("W151", "ontology.yaml", ("entity", &n.name), format!("ontology.yaml records an override of {} {}, which this space no longer overrides: remove the record", n.kind, n.name));
        }
    }
    // E038 and W155: what an `extra:` holds that it can't, and a key there spelled like a real key
    // of its definition (which no check reads)
    for o in crate::extra::every_extra(ont) {
        let subject = o.subject.clone().map(|(kind, name)| Subject { kind, name });
        for m in crate::extra::e038(&o.words(), o.extra) {
            r.diags.push(Diag { level: Level::Error, code: "E038", message: m, file: o.file.clone(), subject: subject.clone(), pair: None });
        }
        for m in crate::extra::w155(o.kind, &o.name, o.extra, &crate::extra::keys_of(o.kind)) {
            r.diags.push(Diag { level: Level::Warning, code: "W155", message: m, file: o.file.clone(), subject: subject.clone(), pair: None });
        }
    }
    // W194 (0.4.24): a description written by hand longer than any op takes (2,000 characters)
    long_descriptions(ont, &mut r);
    // W164: a rule that compares a field with "" where a missing value (null) passes; format 5's
    // `filled()` says what was meant. Not for an older space, which can't use `filled()` until moved
    if ont.older_format.is_none() {
        for c in ont.constraints.values() {
            let t = ont.type_(&c.applies_to);
            let required = |path: &str| {
                let field = path.rsplit('.').next().unwrap_or(path);
                t.and_then(|t| t.properties.get(field)).map(|p| p.normalize().required).unwrap_or(false)
            };
            for (_, words) in crate::rules::empty_text_compares(&c.id, &c.rule, required) {
                r.warn_on("W164", &c.file, ("guardrail", &c.id), words);
            }
        }
    }
    // W163: `retired:` that doesn't add up, or something not retired pointing at a retired definition
    for w in crate::retired::w163(ont) {
        r.warn_on("W163", &w.file, (w.kind, &w.name), w.message);
    }
    // W156: an announced change to what a check answers, newer than the version a person said
    // they have seen (`checked_with:`, F4). It never changes a verdict
    for w in crate::changes::w156(ont, ont.manifest.checked_with.as_deref(), env!("CARGO_PKG_VERSION")) {
        r.warn_on("W156", &w.file, (w.kind, &w.name), w.message);
    }
    // W165: a key Lorefile doesn't read where it can't refuse one (a conversion's `divide_by`)
    for (file, entity, words) in &ont.unread {
        r.warn_on("W165", file, ("entity", entity), words.clone());
    }
    // W150: a reference to another space's definition in a rule that names no space or no
    // definition on this server (format 4)
    ref_checks(ont, &mut r);
    // W170: `app("name", …)` naming a function this copy of Lorefile wasn't given (#114)
    app_checks(ont, &rules::app_function_names(), &mut r);
    // W148: params used and not filled, or filled outside what the base allows (format 4)
    param_checks(ont, &mut r);
    // W142: the space's time zone is an IANA name today() can read
    if let Some(z) = ont.manifest.time_zone.as_deref() {
        if z.trim().parse::<chrono_tz::Tz>().is_err() {
            r.warn("W142", "ontology.yaml", format!("`time_zone: {}` is not a time zone name like America/New_York or Europe/London; today() reads UTC until it is", z));
        }
    }
    // W118: the space uses what a newer format brought and says an older one (one answer:
    // `format_needed`). In 0.4.x an older space gets W157 instead, which says to migrate.
    let (need, why) = ont.format_needed();
    if need > ont.format && ont.newer_refusal().is_none() && ont.older_format.is_none() {
        let older = match need {
            4 => "Lorefile 0.3.3 and earlier",
            3 => "Lorefile 0.2.0",
            _ => "Lorefile 0.1.0",
        };
        // a key an older copy doesn't know stops it loading the file; a rule function, a shorthand
        // or a template it doesn't know leaves the space loading and that rule answering `unknown`
        let does = if why.iter().all(|w| crate::ontology::is_rule_language(w)) { "loads it but answers `unknown` for those rules" } else { "will not load it" };
        let why: Vec<&str> = why.iter().map(|w| w.as_str()).collect();
        r.warn("W118", "ontology.yaml", format!("this space uses {}; add `format: {}` to ontology.yaml so older Lorefile says to upgrade ({} {}, and the next save through Lorefile writes it)", and_words(&why), need, older, does));
    }
    for k in &ont.set_problems {
        if k.entity.is_empty() {
            r.err(k.code, &k.file, k.message.clone());
        } else {
            r.err_on(k.code, &k.file, ("entity", &k.entity), k.message.clone());
        }
    }
    repeated_marks(ont, &mut r);
    // people: owners written as another spelling (W119), and people.yaml contradicting itself (W121)
    for (kind, item, written, main, file) in crate::people::other_spellings(ont) {
        let on: (&'static str, &str) = match kind { "entity" => ("entity", &item), "guardrail" => ("guardrail", &item), "function" => ("function", &item), crate::people::AREA_OWNER | crate::people::AREA_REVIEWER => ("area", &item), _ => ("metric", &item) };
        let (noun, role) = match kind { crate::people::AREA_OWNER => ("area", "owner"), crate::people::AREA_REVIEWER => ("area", "reviewer"), k => (k, "owner") };
        r.warn_on("W119", &file, on, format!("{} {}: {} `{}` is another spelling of {} (people.yaml)", noun, item, role, written, main));
    }
    // W131: an area's owner or reviewer is a person's or a team's name, never an address or an agent
    for (area, owner, reviewer) in crate::areas::written(ont) {
        for (role, name) in [("owner", owner), ("reviewer", reviewer)] {
            if let Some(n) = name {
                if let Err(why) = crate::people::owner_ok(&n) {
                    r.warn_on("W131", "ontology.yaml", ("area", &area), format!("area {}: {} `{}`: {}", area, role, n, why));
                }
            }
        }
    }
    if let Some(f) = &ont.people {
        for m in crate::people::problems(f) {
            r.warn("W121", crate::people::FILE, m);
        }
    }
    for (kind, name, where_) in &ont.duplicates {
        r.err("E002", "", format!("duplicate {:?} `{}` {}", kind, name, where_));
    }
    if ont.types.is_empty() {
        r.err("E000", "", "no types found; add at least one `types/*.yaml` file");
    }

    // manifest domains
    for d in &ont.manifest.domains {
        for t in &d.types {
            if !ont.types.contains_key(t) {
                r.err("E010", "ontology.yaml", format!("domain `{}` lists unknown type `{}`", d.name, t));
            }
        }
    }
    // E025: two levels of areas, no more (readiness spec, decision 6)
    let sep = crate::schema::AREA_SEP;
    let mut seen_sub: HashSet<String> = HashSet::new();
    for d in &ont.manifest.domains {
        if !d.areas.is_empty() && d.name.contains(sep) {
            r.err_on("E025", "ontology.yaml", ("area", &d.name), format!("area `{}` has sub-areas, so its own name can't hold ` / `: an area has two levels at most", d.name));
        }
        for a in &d.areas {
            let path = crate::ontology::area_path(&d.name, &a.name);
            if a.name.contains(sep) || a.name.trim().is_empty() {
                r.err_on("E025", "ontology.yaml", ("area", &path), format!("sub-area `{}` of {}: a sub-area's name is not empty and holds no ` / `; an area has two levels at most", a.name, d.name));
            } else if !seen_sub.insert(path.to_lowercase()) {
                r.err_on("E025", "ontology.yaml", ("area", &path), format!("{} has the sub-area {} twice", d.name, a.name));
            }
        }
    }
    for t in ont.types.values().filter(|t| !t.domain_follows) {
        if let Some(says) = t.domain.as_deref() {
            if says.matches(sep).count() > 1 {
                r.err_on("E025", &t.file, ("entity", &t.name), format!("{} says area `{}`: an area has two levels at most (`Area / Sub-area`)", t.name, says));
            }
        }
    }
    // W120: areas that don't add up (a typo in `domain:` used to make a new area silently)
    let known: HashSet<String> = ont.area_names().into_iter().collect();
    for t in ont.types.values().filter(|t| !t.domain_follows) {
        let Some(says) = t.domain.as_deref() else { continue };
        let listed = ont.manifest.domains.iter().find(|d| d.types.iter().any(|x| x == &t.name));
        // listed under an area and saying one of its sub-areas is the same place, said more precisely
        if let Some(l) = listed.filter(|l| l.name != says && !crate::ontology::in_area(says, &l.name)) {
            r.warn_on("W120", &t.file, ("entity", &t.name), format!("{} is listed under {} but says {}", t.name, l.name, says));
        } else if !ont.manifest.domains.is_empty() && !known.contains(says) {
            let (top, sub) = crate::ontology::split_area(says);
            let msg = match (sub, ont.manifest.domains.iter().find(|d| d.name == top)) {
                (Some(sub), Some(d)) if !d.areas.is_empty() || ont.manifest.domains.iter().any(|x| !x.areas.is_empty()) => format!("{} says area `{}`: {} has no sub-area called {}", t.name, says, d.name, sub),
                _ => format!("{} says area `{}`, which ontology.yaml doesn't list", t.name, says),
            };
            r.warn_on("W120", &t.file, ("entity", &t.name), msg);
        }
    }
    for d in &ont.manifest.domains {
        if let Some(c) = &d.color {
            if !crate::schema::AREA_COLORS.iter().any(|(n, _)| n == c) {
                r.warn_on("W120", "ontology.yaml", ("area", &d.name), format!("area {}: colour `{}` isn't one of {}", d.name, c, crate::schema::AREA_COLORS.iter().map(|(n, _)| *n).collect::<Vec<_>>().join(", ")));
            }
        }
    }

    // types; rows read from notes are read once, for W167 (#70)
    let mut notes_layer: Option<crate::data::DataLayer> = None;
    for t in ont.types.values() {
        if t.description.trim().is_empty() {
            r.warn_on("W101", &t.file, ("entity", &t.name), format!("type `{}` has no description (agents rely on it)", t.name));
        }
        // a field a kind gets from its parent is the parent's to fix
        let from_parent = |f: &str| t.parent.as_ref().and_then(|p| ont.types.get(p)).map(|p| p.properties.contains_key(f)).unwrap_or(false);
        for (pn, p) in t.properties.iter().filter(|(n, _)| !from_parent(n)) {
            let p = p.normalize();
            if p.kind == "enum" && p.values.is_empty() {
                r.warn_on("W105", &t.file, ("entity", &t.name), format!("`{}.{}` is an enum with no `values`", t.name, pn));
            }
            // W129: a field's sensitivity is one of the four words (format 4, item 10); format 5
            // closes the list (E042, `closed_words`), and an older space read in memory has had an
            // unknown word written as `restricted`
            if let Some(sv) = p.sensitivity.as_deref().map(str::trim).filter(|x| !x.is_empty()) {
                if crate::sources::sensitivity_of(sv).is_none() && ont.older_format.is_some() {
                    r.warn_on("W129", &t.file, ("entity", &t.name), format!("`{}.{}`: sensitivity `{}` is not one of public, internal, restricted, personal", t.name, pn, sv));
                }
            }
            // E034: a field the entity says it must never carry
            if t.forbidden.iter().any(|f| f.eq_ignore_ascii_case(pn)) {
                r.err_on("E034", &t.file, ("entity", &t.name), format!("`{}.{}` is in {}'s `forbidden:` list: it must never be one of its fields", t.name, pn, t.name));
            }
            // W137: a field named by a word CEL keeps for itself can't be read by its bare name (B3d)
            if rules::RESERVED.contains(&pn.as_str()) {
                r.warn_on("W137", &t.file, ("entity", &t.name), format!("`{}.{}`: `{}` is a word the rule language keeps for itself, so a rule can't read it by its bare name; write `self.{}` (or `{}.{}`), or rename the field", t.name, pn, pn, pn, crate::ontology::snake(&t.name), pn));
            }
        }
        if let Some(s) = &t.source {
            match ont.sources.get(&s.connection) {
                None => r.err_on("E008", &t.file, ("entity", &t.name), format!("type `{}` uses unknown connection `{}`", t.name, s.connection)),
                Some(src) => {
                    if t.key_property().is_none() {
                        r.warn_on("W103", &t.file, ("entity", &t.name), format!("type `{}` is bound to data but no property has `key: true`", t.name));
                    }
                    if src.kind.eq_ignore_ascii_case("mcp") {
                        if s.tool.trim().is_empty() {
                            r.err_on("E012", &t.file, ("entity", &t.name), format!("type `{}` binds to MCP source `{}` but names no `tool`", t.name, s.connection));
                        }
                    } else if s.table.trim().is_empty() {
                        // a binding to notes names its glob too (#70): an older copy gives E012 without it
                        r.err_on("E012", &t.file, ("entity", &t.name), format!("type `{}` binds to `{}` but names no `table`", t.name, s.connection));
                    }
                    if key_not_a_field(t, s) {
                        r.err_on("E029", &t.file, ("entity", &t.name), format!("type `{}`'s binding names `key: {}`, which is neither one of its fields nor a column its `columns:` reads one from: name the key field, or its column", t.name, s.key.trim()));
                    }
                    if let Some(path) = local_file(ont, src, &s.table) {
                        let (unread, there) = file_said(ont, src, &path);
                        if let Some(why) = unread {
                            r.warn_on("W132", &t.file, ("entity", &t.name), format!("type `{}`: {}", t.name, why));
                        } else if !there {
                            let what = if crate::data::is_markdown(src) { "folder" } else { "file" };
                            r.warn_on("W106", &t.file, ("entity", &t.name), format!("type `{}`: {} {} not found at {}", t.name, src.kind, what, at_words(ont, &path)));
                        } else if crate::data::is_markdown(src) && t.sample.is_none() {
                            skipped_notes(ont, notes_layer.get_or_insert_with(|| crate::data::DataLayer::new(ont)), t, &mut r);
                        }
                    } else if crate::data::is_markdown(src) {
                        // a glob this release doesn't read (`**`, a wildcard in a folder), or no folder:
                        // `instances` and `where_is` say the same
                        if let Err(why) = crate::data::notes_at(src, s) {
                            r.warn_on("W167", &t.file, ("entity", &t.name), format!("type `{}`: {}", t.name, why));
                        }
                    }
                }
            }
        }
        // `sample:` beside `source:` (format 3): rows read here, never the truth
        if let Some(s) = &t.sample {
            if t.is_where_kind() {
                r.err_on("E024", &t.file, ("entity", &t.name), format!("{} picks its parent's rows with where, so it has no sample of its own: put the sample on {}", t.name, t.rows_of.clone().unwrap_or_default()));
            }
            match ont.sources.get(&s.connection) {
                None => r.err_on("E008", &t.file, ("entity", &t.name), format!("type `{}`'s sample uses unknown connection `{}`", t.name, s.connection)),
                Some(src) => {
                    if src.kind.eq_ignore_ascii_case("mcp") {
                        if s.tool.trim().is_empty() {
                            r.err_on("E012", &t.file, ("entity", &t.name), format!("type `{}`'s sample uses MCP source `{}` but names no `tool`", t.name, s.connection));
                        }
                    } else if s.table.trim().is_empty() {
                        r.err_on("E012", &t.file, ("entity", &t.name), format!("type `{}`'s sample uses `{}` but names no `table`", t.name, s.connection));
                    }
                    if key_not_a_field(t, s) {
                        r.err_on("E029", &t.file, ("entity", &t.name), format!("type `{}`'s sample names `key: {}`, which is neither one of its fields nor a column its `columns:` reads one from: name the key field, or its column", t.name, s.key.trim()));
                    }
                    if let Some(path) = local_file(ont, src, &s.table) {
                        let (unread, there) = file_said(ont, src, &path);
                        if let Some(why) = unread {
                            r.warn_on("W132", &t.file, ("entity", &t.name), format!("type `{}`'s sample: {}", t.name, why));
                        } else if !there {
                            r.warn_on("W106", &t.file, ("entity", &t.name), format!("type `{}`: sample {} file not found at {}", t.name, src.kind, at_words(ont, &path)));
                        }
                    }
                }
            }
        }
    }

    missing_columns(ont, &mut r);

    // field sets: one name, one kind (describe and the page find a set by its name), and words
    for fs in ont.field_sets.values() {
        let lower = fs.name.to_lowercase();
        let taken = ont.types.keys().chain(ont.actions.keys()).chain(ont.metrics.keys()).chain(ont.functions.keys()).find(|n| n.to_lowercase() == lower);
        if let Some(t) = taken {
            r.err("E026", &fs.file, format!("field set `{}` has the name of `{}`, which is already something else; one name, one kind", fs.name, t));
        }
    }
    for fs in ont.field_sets.values() {
        if fs.description.trim().is_empty() {
            r.warn("W101", &fs.file, format!("field set `{}` has no description (agents rely on it)", fs.name));
        }
        for (pn, p) in &fs.properties {
            let p = p.normalize();
            if p.kind == "enum" && p.values.is_empty() {
                r.warn("W105", &fs.file, format!("`{}.{}` (a field set) is an enum with no `values`", fs.name, pn));
            }
        }
    }

    // sources
    for s in ont.sources.values() {
        if s.kind.eq_ignore_ascii_case("mcp") && s.server.as_deref().map(str::trim).unwrap_or("").is_empty() {
            r.err_on("E011", &s.file, ("source", &s.connection), format!("source `{}` is `kind: mcp` but has no `server` (the MCP server name agents call)", s.connection));
        }
        // a folder of notes whose `key_from` is not read (#70)
        if crate::data::is_markdown(s) {
            if let Some(why) = crate::data::key_from_problem(s) {
                r.warn_on("W167", &s.file, ("source", &s.connection), why);
            }
        }
    }
    // its authority, sensitivity and owner as the format knows them (W129), and no setting that
    // could be a secret (W130)
    for (code, file, conn, msg) in crate::sources::warnings(ont) {
        r.warn_on(code, &file, ("source", &conn), msg);
    }
    // a website source (0.3.6, #10): not shaped right (W158), or a setting or note that could hold a session (W130)
    for (file, conn, msg) in crate::site::problems(ont) {
        r.warn_on("W158", &file, ("source", &conn), msg);
    }
    for (file, conn, msg) in crate::site::secret_problems(ont) {
        r.warn_on("W130", &file, ("source", &conn), msg);
    }
    // an MCP source (0.4.37): a shared sign-in (W198), a setting not shaped right (W158), or one that could hold a
    // login, a key or a token (W130)
    for (code, file, conn, msg) in crate::mcp_source::problems(ont) {
        r.warn_on(code, &file, ("source", &conn), msg);
    }
    for (file, conn, msg) in crate::mcp_source::secret_problems(ont) {
        r.warn_on("W130", &file, ("source", &conn), msg);
    }
    // W174 (0.4.17): a place for files (`holds: references`) that is not shaped right
    for (file, (kind, name), msg) in crate::references::problems(ont) {
        r.warn_on("W174", &file, (kind, &name), msg);
    }
    // W138: unknown source kinds and placeholder names: declared only (B3f, item 12)
    for (file, (kind, name), msg) in crate::sources::placeholders(ont) {
        r.warn_on("W138", &file, (kind, &name), msg);
    }

    // relationships
    for rel in &ont.relationships {
        if !ont.types.contains_key(&rel.from) {
            r.err_on("E003", &rel.file, ("entity", &rel.from), format!("relationship `{}` has unknown `from` type `{}`", rel.name, rel.from));
        }
        if !ont.types.contains_key(&rel.to) {
            r.err_on("E003", &rel.file, ("entity", &rel.from), format!("relationship `{}.{}` points to unknown type `{}`", rel.from, rel.name, rel.to));
        }
        if let Some(s) = &rel.source {
            match ont.sources.get(&s.connection) {
                None => r.err_on("E008", &rel.file, ("entity", &rel.from), format!("relationship `{}` uses unknown connection `{}`", rel.name, s.connection)),
                Some(src) => {
                    if let Some(path) = local_file(ont, src, &s.table) {
                        let (unread, there) = file_said(ont, src, &path);
                        if let Some(why) = unread {
                            r.warn_on("W132", &rel.file, ("entity", &rel.from), format!("relationship `{}`: {}", rel.name, why));
                        } else if !there {
                            r.warn_on("W106", &rel.file, ("entity", &rel.from), format!("relationship `{}`: {} file not found at {}", rel.name, src.kind, at_words(ont, &path)));
                        }
                    }
                }
            }
        }
        // `via:` names the field holding the other end's key: a field of one of its two ends
        if let Some(via) = rel.via.as_deref() {
            if via.trim().is_empty() || (ont.types.contains_key(&rel.from) && ont.types.contains_key(&rel.to) && rules::via_holder(ont, rel, via.trim()).is_none()) {
                let v = via.trim();
                let own_key_of = |ty: &str| ont.type_(ty).map(|t| !t.composite_key() && t.key_property().map(|k| k.eq_ignore_ascii_case(v)).unwrap_or(false)).unwrap_or(false);
                let words = match (own_key_of(&rel.from), own_key_of(&rel.to)) {
                    (true, _) => format!("link `{}` says `via: {}`, but `{}` is {}'s own key and {} has no field `{}`: name the field of one end that holds the other end's key", rel.qualified(), via, v, rel.from, rel.to, v),
                    (_, true) => format!("link `{}` says `via: {}`, but `{}` is {}'s own key and {} has no field `{}`: name the field of one end that holds the other end's key", rel.qualified(), via, v, rel.to, rel.from, v),
                    _ => format!("link `{}` says `via: {}`, but neither {} nor {} has a field `{}`: name the field that holds the other end's key", rel.qualified(), via, rel.from, rel.to, v),
                };
                r.err_on("E030", &rel.file, ("entity", &rel.from), words);
            }
        }
        // W135: a guarded link whose two ends are keyed by one name, with no `via:` and no table of
        // its own, so a check can't tell two rows apart (a row's own key is never its link)
        if let Some(a) = guarded_same_keys(ont, rel) {
            r.warn_on("W135", &rel.file, ("entity", &rel.from), format!("link `{}` has guardrails, and {} and {} are both keyed `{}`, so a check can't tell whether two rows are linked and runs its rules as \"treated as linked\": say which field holds the {}'s key, `via: <field>`", rel.qualified(), rel.from, rel.to, a, rel.to));
        }
    }
    // W171, W172, W173 (0.4.14): how rows are told apart, how a link's rows meet, and where data lives
    modelling_checks(ont, &mut r);

    // constraints
    let mut fields_of = FieldsOf::default();
    // a hint lists what a caller who may not see private definitions reads too: a private field
    // is never offered as "did you mean" nor listed (B2); the set is worked out once, when needed
    let private = std::cell::OnceCell::new();
    let shown = |owner: &str, field: &str| {
        let set: &crate::private::PrivateSet = private.get_or_init(|| crate::private::PrivateSet::of(ont));
        set.is_empty() || !set.is_private(crate::private::Kind::Field, &format!("{}.{}", owner, field))
    };
    for c in ont.constraints.values() {
        let kind = ont.kind_of(&c.applies_to);
        if kind.is_none() {
            r.err_on("E004", &c.file, ("guardrail", &c.id), format!("rule {} applies_to `{}`, which is not a type, relationship, action or field set", c.id, c.applies_to));
        }
        // W136: one rule for a guardrail's name, here and in `add_constraint` (B3c)
        if let Err(why) = crate::patch::guardrail_name_ok(c.name.trim()) {
            r.warn_on("W136", &c.file, ("guardrail", &c.id), format!("guardrail {}: {}", c.id, why));
        }
        if c.severity == Severity::Block && c.rationale.trim().is_empty() {
            r.warn_on("W102", &c.file, ("guardrail", &c.id), format!("blocking rule {} has no rationale", c.id));
        }
        // W125: a link name two entities declare, written without the entity: an action's check
        // finds it through the link the action makes, but describe, its area and W104 can't
        if kind == Some(Kind::Relationship) && !c.applies_to.contains('.') {
            let rels = ont.relationship(&c.applies_to);
            if rels.len() > 1 {
                let names: Vec<String> = rels.iter().map(|x| format!("`{}`", x.qualified())).collect();
                r.warn_on("W125", &c.file, ("guardrail", &c.id), format!("rule {} applies to `{}`, which is a link of {}{}, so it can't tell which one it guards: write the one it means, {}", c.id, c.applies_to, if rels.len() == 2 { "both " } else { "" }, crate::ontology::Ontology::link_owners_words(&rels), names.join(" or ")));
            }
        }
        match rules::compile(&c.rule) {
            Err(e) => r.err_on("E009", &c.file, ("guardrail", &c.id), format!("rule {} does not parse: {}{}", c.id, e, rules::reserved_hint(&e))),
            Ok(program) => {
                // which names may the rule use?
                let allowed = rule_names(ont, c);
                // a function the rule language doesn't have fails at check time: said here (B3e)
                for f in rules::unknown_functions(&program) {
                    r.warn_on("W104", &c.file, ("guardrail", &c.id), format!("rule {} calls `{}()`, which the rule language doesn't have, so a check can't evaluate it", c.id, f));
                }
                // rows(x, "Link"): x is a row the rule names, and the link has x's entity at one end
                for (name, link) in rules::rows_calls(&program) {
                    if name.is_empty() {
                        r.warn_on("W104", &c.file, ("guardrail", &c.id), format!("rule {} calls rows() with something other than a row's name and a link in quotes: rows(order, \"Refund.for_order\")", c.id));
                        continue;
                    }
                    let ty: Option<String> = match kind {
                        Some(Kind::Type) => ont.type_(&c.applies_to).filter(|t| name == "self" || ont.self_and_ancestors(&t.name).iter().any(|n| snake(n) == name)).map(|t| t.name.clone()),
                        Some(Kind::Action) => ont.action(&c.applies_to).and_then(|a| a.input(&name)).and_then(|sp| sp.entities.first().cloned()).and_then(|t| ont.type_(&t)).map(|t| t.name.clone()),
                        Some(Kind::Relationship) => ont.relationship(&c.applies_to).first().and_then(|rel| if name == "from" || name == snake(&rel.from) { Some(rel.from.clone()) } else if name == "to" || name == snake(&rel.to) { Some(rel.to.clone()) } else { None }),
                        _ => None,
                    };
                    let Some(ty) = ty else {
                        r.warn_on("W104", &c.file, ("guardrail", &c.id), format!("rule {} calls rows({}, …), and `{}` is not a row it reads (an input, `self`, or a link's end)", c.id, name, name));
                        continue;
                    };
                    let rels = ont.relationship(&link);
                    if rels.is_empty() {
                        r.warn_on("W104", &c.file, ("guardrail", &c.id), format!("rule {} calls rows({}, \"{}\"), and there is no link `{}`", c.id, name, link, link));
                    } else if !rels.iter().any(|rel| ont.is_a(&ty, &rel.from) || ont.is_a(&ty, &rel.to)) {
                        r.warn_on("W104", &c.file, ("guardrail", &c.id), format!("rule {} calls rows({}, \"{}\"), and `{}` is {}, at neither end of that link ({} → {})", c.id, name, link, name, crate::ontology::a_an(&ty), rels[0].from, rels[0].to));
                    }
                }
                if !allowed.is_empty() {
                    let on = ont.type_(&c.applies_to).map(|t| t.name.clone()).unwrap_or_default();
                    for var in rules::variables_of(&program) {
                        if !allowed.iter().any(|a| a == &var) {
                            let allowed: Vec<&String> = allowed.iter().filter(|a| on.is_empty() || shown(&on, a)).collect();
                            let allowed: Vec<&str> = allowed.iter().map(|a| a.as_str()).collect();
                            r.warn_on(
                                "W104",
                                &c.file,
                                ("guardrail", &c.id),
                                format!("rule {} references `{}`, which is not available on `{}` (available: {})", c.id, var, c.applies_to, allowed.join(", ")),
                            );
                        }
                    }
                }
                // a field read off a name (`bag_drop_unit.max_weight_kg`, across a link) must be a
                // field of the thing that name stands for: its own, its parents' and field sets', or
                // one of its kinds'; a link's `edge` has the link's fields
                let mut heads: Vec<(String, Owner)> = Vec::new();
                match kind {
                    Some(Kind::Type) => {
                        let t = ont.type_(&c.applies_to).unwrap();
                        heads.push(("self".into(), Owner::Type(t.name.clone())));
                        for n in ont.self_and_ancestors(&t.name) {
                            heads.push((snake(&n), Owner::Type(t.name.clone())));
                        }
                    }
                    Some(Kind::Relationship) => {
                        for rel in ont.relationship(&c.applies_to) {
                            for (h, ty) in [("from".to_string(), &rel.from), ("to".to_string(), &rel.to), (snake(&rel.from), &rel.from), (snake(&rel.to), &rel.to)] {
                                heads.push((h, Owner::Type(ty.clone())));
                            }
                            heads.push(("edge".into(), Owner::Link(rel.qualified())));
                        }
                    }
                    Some(Kind::Action) => {
                        for (input, ty) in ont.action(&c.applies_to).unwrap().input_entities() {
                            heads.push((input, Owner::Type(ty)));
                        }
                    }
                    _ => {}
                }
                for (head, field) in rules::field_reads(&program) {
                    let owners: Vec<&Owner> = heads.iter().filter(|(h, _)| *h == head).map(|(_, o)| o).collect();
                    let Some(first) = owners.first() else { continue };
                    if owners.iter().any(|o| fields_of.get(ont, o).contains(&field)) {
                        continue;
                    }
                    let have = fields_of.get(ont, first);
                    let owner = match first {
                        Owner::Type(t) => t.clone(),
                        Owner::Link(l) => l.clone(),
                    };
                    let mut names: Vec<&str> = have.iter().map(|s| s.as_str()).filter(|f| shown(&owner, f)).collect();
                    names.sort();
                    let close = crate::ontology::nearest(&field, names.iter().copied(), 1).into_iter().find(|n| crate::ontology::edit_distance(&n.to_lowercase(), &field.to_lowercase()) <= 2);
                    let what = match first {
                        Owner::Type(t) => format!("`{}`", t),
                        Owner::Link(l) => format!("the link `{}`", l),
                    };
                    let hint = match close {
                        Some(n) => format!("did you mean `{}.{}`?", head, n),
                        None if names.is_empty() => "it has no fields".to_string(),
                        None if names.len() > 20 => format!("fields: {}, …", names[..20].join(", ")),
                        None => format!("fields: {}", names.join(", ")),
                    };
                    r.warn_on("W104", &c.file, ("guardrail", &c.id), format!("rule {} references `{}.{}`, which is not a field of {} ({})", c.id, head, field, what, hint));
                }
            }
        }
    }

    // actions
    for a in ont.actions.values() {
        let plan = ont.check_plan(a);
        if a.description.trim().is_empty() {
            r.warn_on("W101", &a.file, ("action", &a.name), format!("action `{}` has no description", a.name));
        }
        // a skip needs its reason (E028); one that skips nothing is said (W128)
        let mut skipped_ids: Vec<String> = Vec::new();
        for s in &a.skips {
            if s.id.trim().is_empty() {
                r.err_on("E028", &a.file, ("action", &a.name), format!("action `{}` has a skip with no guardrail id: write `skips: [{{ id: <guardrail>, reason: \"…\" }}]`", a.name));
                continue;
            }
            if s.reason.trim().is_empty() {
                r.err_on("E028", &a.file, ("action", &a.name), format!("action `{}` skips {} without a reason, so its check still runs it: say why it leaves it out, `{{ id: {}, reason: \"…\" }}`", a.name, s.id, s.id));
                continue;
            }
            if skipped_ids.iter().any(|x| x.eq_ignore_ascii_case(&s.id)) {
                r.warn_on("W128", &a.file, ("action", &a.name), format!("action `{}` skips {} twice", a.name, s.id));
                continue;
            }
            skipped_ids.push(s.id.clone());
            match ont.constraint(&s.id) {
                None => r.warn_on("W128", &a.file, ("action", &a.name), format!("action `{}` skips {}, which is no guardrail here, so the skip does nothing", a.name, s.id)),
                Some(c) => {
                    if a.checks.iter().any(|x| x.eq_ignore_ascii_case(&c.id)) {
                        r.warn_on("W128", &a.file, ("action", &a.name), format!("action `{}` skips {} and lists it in `checks` too, so it still runs: take it out of one", a.name, c.id));
                    } else if !plan.skipped.iter().any(|(p, _)| p.rule.id == c.id) {
                        let why = plan.not_run.iter().find(|(x, _)| x.id == c.id).map(|(_, w)| w.clone()).unwrap_or_else(|| format!("it is on {}, which is not one of its inputs' entities, their parents or their links", c.applies_to));
                        r.warn_on("W128", &a.file, ("action", &a.name), format!("action `{}` skips {}, which its check would not run anyway ({}), so the skip does nothing", a.name, c.id, why));
                    }
                }
            }
        }
        for (input, written) in &a.inputs {
            let spec = crate::schema::InputSpec::parse(written);
            if spec.value.as_deref() == Some("enum") && spec.values.is_empty() {
                r.err_on("E005", &a.file, ("action", &a.name), format!("action `{}` input `{}` is an enum with no values: list them, `enum[open, won, lost]`", a.name, input));
            }
            for ty in &spec.entities {
                if ont.types.contains_key(ty) {
                    continue;
                }
                let value = crate::schema::INPUT_VALUES.iter().any(|v| v.eq_ignore_ascii_case(ty)) || ty.to_ascii_lowercase().starts_with("enum");
                let msg = if value && spec.is_either() {
                    format!("action `{}` input `{}` takes {}, and `{}` is a value: an input that takes one of several takes entities only", a.name, input, written.trim(), ty)
                } else if ty.eq_ignore_ascii_case("enum") || ty.to_ascii_lowercase().starts_with("enum") {
                    format!("action `{}` input `{}` is `{}`: write an enum's values in brackets, `enum[open, won, lost]`", a.name, input, written.trim())
                } else if ["text", "str", "int", "float", "bool", "timestamp", "json"].contains(&ty.to_ascii_lowercase().as_str()) {
                    format!("action `{}` input `{}` has unknown type `{}`: a value input takes string, integer, number, boolean, date, datetime or enum[…]", a.name, input, ty)
                } else {
                    format!("action `{}` input `{}` has unknown type `{}`", a.name, input, ty)
                };
                r.err_on("E005", &a.file, ("action", &a.name), msg);
            }
        }
        for id in &a.checks {
            let Some(c) = ont.constraint(id) else {
                r.err_on("E006", &a.file, ("action", &a.name), format!("action `{}` checks unknown rule `{}`", a.name, id));
                continue;
            };
            // W134: a rule on another action, borrowed through `checks`, reads that action's input
            // names; a name this action has no input for can't be evaluated here (0.3.0 review, O2)
            if let Some(owner) = ont.action(&c.applies_to).filter(|o| o.name != a.name && ont.kind_of(&c.applies_to) == Some(Kind::Action)) {
                let missing: Vec<String> = rules::compile(&c.rule)
                    .map(|p| rules::variables_of(&p))
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|v| owner.inputs.contains_key(v) && !a.inputs.contains_key(v))
                    .collect();
                if !missing.is_empty() {
                    let names = missing.iter().map(|m| format!("`{}`", m)).collect::<Vec<_>>().join(", ");
                    r.warn_on("W134", &a.file, ("action", &a.name), format!("action `{}` borrows {} through `checks`, a guardrail on the action `{}`, and it reads {}, which `{}` has no input for, so its check can't evaluate it: write the rule on the entity it is about, so every action that takes one runs it, or on `{}` in its own input names", a.name, c.id, owner.name, names, a.name, a.name));
                }
            }
            // W126: a kind's guardrail is checked on an input whose rows can be of that kind (the
            // input takes the kind, its parent, or a kind of it); for no input it never applies
            if ont.kind_of(&c.applies_to) == Some(Kind::Type) {
                if let Some(t) = ont.type_(&c.applies_to).filter(|t| t.parent.is_some()) {
                    let can = a.input_entities().iter().any(|(_, ty)| ont.is_a(&t.name, ty) || ont.is_a(ty, &t.name));
                    if !can && !a.inputs.is_empty() {
                        let ins: Vec<String> = a.inputs.iter().map(|(n, ty)| format!("{}: {}", n, ty)).collect();
                        let parent = t.parent.clone().unwrap_or_default();
                        r.warn_on("W126", &a.file, ("action", &a.name), format!("action `{}` checks {}, a guardrail on {} (a kind of {}), but none of its inputs ({}) can hold {} rows, so it never applies: give it an input of type {} or {}, or leave {} out of `checks`", a.name, c.id, t.name, parent, ins.join(", "), t.name, t.name, parent, c.id));
                    }
                }
            }
            // W123: a guardrail on a link is checked with the link's two ends, which only an
            // effect that creates that link names; without one `validate` cannot evaluate it
            if ont.kind_of(&c.applies_to) == Some(Kind::Relationship) {
                let rels = ont.relationship(&c.applies_to);
                // the link each effect makes, found through its inputs' types; an effect whose
                // link can't be told (W107 says so) counts by its name
                let creates = a.effects.iter().filter_map(|e| e.create.as_ref()).any(|edge| {
                    let ty = |input: &str| a.input(input).and_then(|sp| sp.entities.first().cloned()).unwrap_or_default();
                    match ont.link_for(&edge.relationship, &[ty(&edge.from).as_str()], &[ty(&edge.to).as_str()]) {
                        Ok(made) => rels.iter().any(|x| std::ptr::eq(*x, made)),
                        Err(_) => rels.iter().any(|x| x.name.eq_ignore_ascii_case(&edge.relationship) || x.qualified().eq_ignore_ascii_case(&edge.relationship)),
                    }
                });
                // its two ends are also known when both are inputs, one each
                if !creates && !plan.both_ends.contains_key(&c.id) {
                    // with its entity when two entities declare a link of that name
                    let link = rels.first().map(|x| if ont.relationship(&x.name).len() > 1 { x.qualified() } else { x.name.clone() }).unwrap_or_else(|| c.applies_to.clone());
                    r.warn_on("W123", &a.file, ("action", &a.name), format!("action `{}` checks {}, a guardrail on the link `{}`, but creates no `{}` link and does not take both its ends, so `validate` can't tell which inputs are its two ends and can't evaluate it: add `effects: [{{create: {{relationship: {}, from: …, to: …}}}}]`, or write the rule on the action", a.name, c.id, link, link, link));
                }
            }
        }
        for e in &a.effects {
            for (what, edge) in [("create", &e.create), ("remove", &e.remove)] {
                if let Some(edge) = edge {
                    let rels = ont.relationship(&edge.relationship);
                    if rels.is_empty() {
                        r.err_on("E007", &a.file, ("action", &a.name), format!("action `{}` {}s unknown relationship `{}`", a.name, what, edge.relationship));
                    }
                    for side in [&edge.from, &edge.to] {
                        match a.input(side) {
                            None => r.err_on("E007", &a.file, ("action", &a.name), format!("action `{}` effect refers to `{}`, which is not an input", a.name, side)),
                            Some(sp) if sp.is_value() || sp.is_either() => r.err_on("E007", &a.file, ("action", &a.name), format!("action `{}` effect refers to `{}`, which takes {}: a link's ends are inputs of one entity each", a.name, side, sp.words())),
                            _ => {}
                        }
                    }
                    let one = |input: &str| a.input(input).filter(|sp| !sp.is_either()).and_then(|sp| sp.entities.first().cloned());
                    let (Some(ft), Some(tt)) = (one(&edge.from), one(&edge.to)) else { continue };
                    let (ft, tt) = (&ft, &tt);
                    // two entities may declare a link of this name: the inputs' types say whose
                    let rel = match ont.link_for(&edge.relationship, &[ft.as_str()], &[tt.as_str()]) {
                        Ok(rel) => Some(rel),
                        Err(all) if all.len() > 1 => {
                            let fits_none = !all.iter().any(|r| ont.is_a(ft, &r.from));
                            let (both, why) = match (all.len(), fits_none) {
                                (2, true) => ("both ", "fit neither"),
                                (_, true) => ("", "fit none of them"),
                                _ => (if all.len() == 2 { "both " } else { "" }, "fit more than one"),
                            };
                            let names: Vec<String> = all.iter().map(|r| format!("`{}`", r.qualified())).collect();
                            r.warn_on("W107", &a.file, ("action", &a.name), format!("action `{}`: `{}` is a link of {}{}, and inputs `{}`/`{}` ({} → {}) {}, so it can't tell which this effect makes: write the one it means, {}", a.name, edge.relationship, both, crate::ontology::Ontology::link_owners_words(&all), edge.from, edge.to, ft, tt, why, names.join(" or ")));
                            None
                        }
                        Err(_) => None,
                    };
                    if let Some(rel) = rel {
                        // an input that is the link's end, or a kind of it, fits (producer extends)
                        let fits = |input: &str, end: &str| ont.is_a(input, end);
                        if !fits(ft, &rel.from) || !fits(tt, &rel.to) {
                            let broader = |input: &str, end: &str| ont.is_a(end, input) && input != end;
                            let msg = if broader(ft, &rel.from) {
                                format!("action `{}`: `{}` is a {}, but `{}` starts at {}; pass a {}, or start the link at {}", a.name, edge.from, ft, edge.relationship, rel.from, rel.from, ft)
                            } else if broader(tt, &rel.to) {
                                format!("action `{}`: `{}` is a {}, but `{}` ends at {}; pass a {}, or end the link at {}", a.name, edge.to, tt, edge.relationship, rel.to, rel.to, tt)
                            } else {
                                format!("action `{}`: `{}` goes {} → {}, but inputs `{}`/`{}` are {} → {}", a.name, edge.relationship, rel.from, rel.to, edge.from, edge.to, ft, tt)
                            };
                            r.warn_on("W107", &a.file, ("action", &a.name), msg);
                        }
                    }
                }
            }
        }
    }

    // W127: a guardrail no action's check runs (option B of airport decision 14): it is never
    // checked, so "agents check before they act" is not true of it. A space with no actions at all
    // (a vocabulary, an import of shapes) checks nothing yet: one line each would say only that.
    if !ont.constraints.is_empty() && !ont.actions.is_empty() {
        let by = ont.checked_by_all();
        for c in ont.constraints.values() {
            let Some(kind) = ont.kind_of(&c.applies_to) else { continue };
            let reached = by.get(&c.id).map(|v| v.as_slice()).unwrap_or(&[]);
            if reached.iter().any(|b| b.skipped.is_none()) {
                continue;
            }
            let skips: Vec<String> = reached.iter().filter_map(|b| b.skipped.as_ref().map(|w| format!("{} ({})", b.action, w))).collect();
            let why = if !skips.is_empty() {
                format!("every action that would run it skips it: {}", skips.join("; "))
            } else {
                match kind {
                    Kind::Type => {
                        let t = ont.type_(&c.applies_to).map(|t| t.name.clone()).unwrap_or_else(|| c.applies_to.clone());
                        let parent = ont.type_(&t).and_then(|x| x.parent.clone());
                        match parent {
                            Some(p) => format!("no action takes {} or {} (whose rows may be {}), and none lists it in `checks`", crate::ontology::a_an(&t), crate::ontology::a_an(&p), t),
                            None => format!("no action takes {} (or a kind of it), and none lists it in `checks`", crate::ontology::a_an(&t)),
                        }
                    }
                    Kind::Relationship => {
                        let g = ont.links_guarded(c);
                        match g.first() {
                            Some(l) => format!("no action creates the link `{}` or takes both its ends ({} and {}), and none lists it in `checks`", l.qualified(), l.from, l.to),
                            None => format!("it names `{}`, a link two entities declare, so only an action that lists it in `checks` runs it (W125), and none does", c.applies_to),
                        }
                    }
                    _ => "no action's check runs it".to_string(),
                }
            };
            r.warn_on("W127", &c.file, ("guardrail", &c.id), format!("guardrail {} is checked by no action: {}", c.id, why));
        }
    }

    // one name, one kind: `describe` and `validate` must agree on what a name is
    for m in ont.metrics.values() {
        if ont.types.contains_key(&m.name) || ont.actions.contains_key(&m.name) || ont.functions.contains_key(&m.name) {
            r.err_on("E015", &m.file, ("metric", &m.name), format!("`{}` is a metric and also an entity, action or function; one name, one kind", m.name));
        }
    }
    for f in ont.functions.values() {
        if ont.types.contains_key(&f.name) || ont.actions.contains_key(&f.name) {
            r.err_on("E015", &f.file, ("function", &f.name), format!("`{}` is a function and also an entity or action; one name, one kind", f.name));
        }
    }

    // metrics
    for m in ont.metrics.values() {
        if m.description.trim().is_empty() {
            r.warn_on("W101", &m.file, ("metric", &m.name), format!("metric `{}` has no description", m.name));
        }
        if m.owner.trim().is_empty() {
            r.warn_on("W109", &m.file, ("metric", &m.name), format!("metric `{}` has no owner (who decides what it means)", m.name));
        }
        // a variant derived from other metrics has no source of its own (format 4)
        let sources: Vec<&crate::schema::MetricSource> = m.source.iter().chain(m.variants.iter().filter(|v| !(v.derived.is_some() && v.source.is_empty())).map(|v| &v.source)).collect();
        if sources.is_empty() && m.sql.is_none() && m.derived.is_none() && !m.variants.iter().any(|v| v.derived.is_some()) {
            r.err_on("E013", &m.file, ("metric", &m.name), format!("metric `{}` says nothing about where it comes from: add source, variants, derived or sql", m.name));
        }
        for s in sources {
            match ont.sources.get(&s.connection) {
                None => r.err_on("E008", &m.file, ("metric", &m.name), format!("metric `{}` uses unknown connection `{}`", m.name, s.connection)),
                Some(src) => {
                    if src.kind.eq_ignore_ascii_case("mcp") {
                        if s.tool.is_empty() {
                            r.err_on("E012", &m.file, ("metric", &m.name), format!("metric `{}` uses MCP source `{}` but names no `tool`", m.name, s.connection));
                        }
                    } else if s.table.is_empty() {
                        r.err_on("E012", &m.file, ("metric", &m.name), format!("metric `{}` uses `{}` but names no `table`", m.name, s.connection));
                    }
                }
            }
        }
    }

    // functions
    let primitive = |t: &str| matches!(t, "string" | "integer" | "number" | "boolean" | "date" | "datetime" | "json");
    for f in ont.functions.values() {
        if f.description.trim().is_empty() {
            r.warn_on("W101", &f.file, ("function", &f.name), format!("function `{}` has no description", f.name));
        }
        for (n, t) in f.inputs.iter().chain(f.outputs.iter()) {
            if !primitive(t) && !ont.types.contains_key(t) {
                r.err_on("E005", &f.file, ("function", &f.name), format!("function `{}`: `{}` has unknown type `{}` (an entity, or string/integer/number/boolean/date/json)", f.name, n, t));
            }
        }
        match &f.runs {
            None => r.warn_on("W111", &f.file, ("function", &f.name), format!("function `{}` does not say where it runs (`runs: {{kind: mcp|http|manual}}`)", f.name)),
            // the words are a list the format guard prints (`schema::RUNS_KINDS`)
            Some(x) if !crate::schema::RUNS_KINDS.contains(&x.kind.as_str()) => r.err_on("E014", &f.file, ("function", &f.name), format!("function `{}`: runs.kind `{}` is not {}", f.name, x.kind, crate::schema::RUNS_KINDS.join(", "))),
            Some(x) => match x.kind.as_str() {
                // several calls (format 4): each a tool on the runs' server or its own
                "mcp" if !x.steps.is_empty() => {
                    for (i, st) in x.steps.iter().enumerate() {
                        let server = if st.server.is_empty() { x.server.as_str() } else { st.server.as_str() };
                        if st.tool.is_empty() || server.is_empty() {
                            r.err_on("E014", &f.file, ("function", &f.name), format!("function `{}`: step {} names no `tool` (and the step or `runs` no `server`)", f.name, i + 1));
                        } else if !ont.sources.values().any(|s| s.kind.eq_ignore_ascii_case("mcp") && (s.connection == server || s.server.as_deref() == Some(server))) {
                            r.err_on("E014", &f.file, ("function", &f.name), format!("function `{}`: step {} runs on MCP server `{}`, which no `kind: mcp` source under sources/ declares", f.name, i + 1, server));
                        }
                    }
                }
                "mcp" => {
                    if x.server.is_empty() || x.tool.is_empty() {
                        r.err_on("E014", &f.file, ("function", &f.name), format!("function `{}` runs on MCP but names no `server` and `tool`", f.name));
                    } else if !ont.sources.values().any(|s| s.kind.eq_ignore_ascii_case("mcp") && (s.connection == x.server || s.server.as_deref() == Some(x.server.as_str()))) {
                        r.err_on("E014", &f.file, ("function", &f.name), format!("function `{}` runs on MCP server `{}`, which no `kind: mcp` source under sources/ declares", f.name, x.server));
                    }
                }
                "http" if x.url.is_empty() => r.err_on("E014", &f.file, ("function", &f.name), format!("function `{}` runs over http but has no `url`", f.name)),
                // http with its url, and manual: nothing more to say
                _ => {}
            },
        }
        // W141: an argument's `{{…}}` names an input it has (and a field that input's entity has);
        // `auth:` is one of the format's words
        for (arg, v) in f.runs.iter().flat_map(|x| x.args.iter().chain(x.steps.iter().flat_map(|st| st.args.iter()))) {
            for ph in crate::rules::placeholders(v) {
                if let Some(why) = placeholder_problem(ont, &f.inputs, &ph) {
                    r.warn_on("W141", &f.file, ("function", &f.name), format!("function `{}`: argument `{}` says `{{{{{}}}}}`, {}", f.name, arg, ph, why));
                }
            }
        }
        if let Some(a) = f.auth.as_deref().map(str::trim).filter(|a| !crate::schema::FUNCTION_AUTH.contains(a)) {
            r.warn_on("W141", &f.file, ("function", &f.name), format!("function `{}`: `auth: {}` is not one of {}; it is kept as written", f.name, a, crate::schema::FUNCTION_AUTH.join(", ")));
        }
        for w in f.writes_back_all() {
            if !ont.types.contains_key(&w.entity) {
                r.err_on("E005", &f.file, ("function", &f.name), format!("function `{}` writes back `{}`, which is not an entity", f.name, w.entity));
            }
            if !w.connection.is_empty() && !ont.sources.contains_key(&w.connection) {
                r.err_on("E008", &f.file, ("function", &f.name), format!("function `{}` writes back to unknown connection `{}`", f.name, w.connection));
            }
        }
    }

    // W139: decisions (format 4): who, when, where and our own words; waivers and skips that say who
    decision_checks(ont, &mut r);
    // E031, E032, W140: an action's `does:` (format 4)
    does_checks(ont, &mut r);
    // E040, W159, W160: who approves an action and who may call it (format 5, part A). Not for an
    // older space read in memory: its one entry is its old text, which `migrate` lists for a person
    if ont.older_format.is_none() {
        approval_checks(ont, &mut r);
    }
    binding_checks(ont, &mut r);
    // E033, W144–W146: metrics as structure, derived metrics and the basis rule (format 4)
    metric_shape_checks(ont, &mut r);

    // glossary
    for g in &ont.glossary {
        // a word may mean a field, written `Entity.field` (0.4.21); a link of that name wins, as before
        if ont.word_target(&g.means).is_none() {
            let field_form = g.means.contains('.') && !g.means.trim().contains(' ');
            r.warn_on("W108", g.file_or_default(), ("term", &g.term), format!("glossary term `{}` means `{}`, which does not exist{}", g.term, g.means, if field_form { ": a word means an entity, a link, a metric, an action, a function, or a field written `Entity.field` (a link of that name wins over a field)" } else { "" }));
        }
    }

    // trust.yaml: nothing at all when the space has none
    if let Some(book) = &ont.trust {
        let f = crate::trust::FILE;
        for k in crate::trust::Kind::ALL {
            for (name, rec) in crate::trust::entries(book, k) {
                let what = k.name_words(name);
                if rec.of.trim().is_empty() {
                    r.err_on("E018", f, subject_of(k, name), format!("{} has a grade with no fingerprint (`of`), so nobody can tell what was graded", what));
                }
                if rec.grade == crate::schema::Grade::Checked {
                    if !k.can_be_checked() {
                        r.err_on("E018", f, subject_of(k, name), format!("{} is marked checked, but a word has no rows to check against; a word tops out at accepted", what));
                    }
                    let missing: Vec<&str> = [("against", rec.against.as_deref().unwrap_or("")), ("by", rec.by.as_str()), ("at", rec.at.as_str())].iter().filter(|(_, v)| v.trim().is_empty()).map(|(k, _)| *k).collect();
                    if !missing.is_empty() {
                        r.err_on("E018", f, subject_of(k, name), format!("{} is marked checked without {}: a check says who, when and against which source", what, missing.join(", ")));
                    }
                }
                if let Some(a) = rec.against.as_deref().filter(|a| !a.trim().is_empty()) {
                    if !ont.sources.contains_key(a) {
                        r.err_on("E018", f, subject_of(k, name), format!("{} names `{}` as what it was checked against, which is no source under sources/", what, a));
                    }
                }
            }
        }
        for (k, name) in ont.graded.every() {
            let st = ont.graded.get(*k, name);
            if let (true, Some(rec)) = (st.changed, &st.record) {
                // a known question's check lapses when what it uses changes: it says what changed (0.4.22)
                if *k == crate::trust::Kind::Question {
                    let cause = ont.questions.get(name.as_str()).and_then(|q| crate::questions::lapse_cause(ont, q)).map(|(_, c)| c).unwrap_or_else(|| "its recipe or something it uses changed".into());
                    let then = if rec.grade == crate::schema::Grade::Checked { format!("was checked by {} on {}", crate::trust::who_said(&rec.by), rec.at) } else { format!("was {} ({}, {})", rec.grade.word(), crate::trust::who_said(&rec.by), rec.at) };
                    r.warn_on("W113", f, subject_of(*k, name), format!("known question {} {}; {}, so it no longer stands. Run it again and report the check (record_check)", name, then, cause));
                    continue;
                }
                // a kind that picks its parent's rows was graded together with that parent's source
                let via = (*k == crate::trust::Kind::Binding).then(|| ont.types.get(name.as_str())).flatten().filter(|t| t.is_where_kind()).and_then(|t| t.rows_of.clone());
                let why = via.map(|b| format!(", perhaps because {}'s source changed (its rows are {}'s)", b, b)).unwrap_or_default();
                r.warn_on("W113", f, subject_of(*k, name), format!("{} changed since it was {} ({}, {}){}; a person has to accept it again", k.name_words(name), rec.grade.word(), crate::trust::who_said(&rec.by), rec.at, why));
            }
        }
        for (k, name, rec) in &ont.graded.orphans {
            r.warn_on("W114", f, subject_of(*k, name), format!("{} is {} in trust.yaml but no longer exists; the line can go", k.name_words(name), rec.grade.word()));
        }
    }

    // IRIs: each resolves, and no two things share one
    for (file, msg) in &ont.iris.problems {
        r.err("E017", file, msg.clone());
    }
    let terms = ont.term_words();
    for c in iri::clashes(&ont.iris) {
        let what: Vec<String> = c.keys.iter().map(|k| k.describe(&terms)).collect();
        let what = what.join(" and ");
        if c.declared {
            let first = c.keys.iter().find(|k| ont.iris.declared.contains_key(*k)).unwrap_or(&c.keys[0]);
            match subject_of_key(ont, first) {
                Some(on) => r.err_on("E016", &file_of(ont, first), on, format!("IRI <{}> names {}; each thing needs its own IRI", c.iri, what)),
                None => r.err("E016", &file_of(ont, first), format!("IRI <{}> names {}; each thing needs its own IRI", c.iri, what)),
            }
        } else {
            // every file the clashing things are written in, when they are in more than one (B3g)
            let mut files: Vec<String> = Vec::new();
            for k in &c.keys {
                let f = file_of(ont, k);
                if !f.is_empty() && !files.contains(&f) {
                    files.push(f);
                }
            }
            let in_files = if files.len() > 1 { format!(" (in {})", files.join(" and ")) } else { String::new() };
            r.warn("W112", &file_of(ont, &c.keys[0]), format!("{} get the same derived IRI <{}>{}; set `iri:` on one of them so other tools can tell them apart", what, c.iri, in_files));
        }
    }

    said_twice(ont, &mut r);
    near_twins(ont, &mut r);
    // private definitions (format 5 spec, part B): E041 when a shared file needs one kept in
    // private/ (the space compiled a second time without it), W161 when a `private: true`
    // definition sits in a file Share pushes to a remote, W162 when something shown leans on one
    if private_checks_too && ont.older_format.is_none() && ont.newer_refusal().is_none() {
        private_checks(ont, &mut r);
    }

    // what only names a types/*.yaml file is about its entity, when the file defines exactly one
    // (a `types:` list file holds several, and then it is about none of them in particular)
    if r.diags.iter().any(|d| d.subject.is_none() && d.file.starts_with("types/")) {
        let mut in_file: HashMap<&str, (usize, &str)> = HashMap::new();
        for t in ont.types.values() {
            in_file.entry(t.file.as_str()).or_insert((0, t.name.as_str())).0 += 1;
        }
        for d in r.diags.iter_mut().filter(|d| d.subject.is_none() && d.file.starts_with("types/")) {
            if let Some((1, name)) = in_file.get(d.file.as_str()) {
                d.subject = Some(Subject { kind: "entity", name: name.to_string() });
            }
        }
    }
    r
}

// ---------------------------------------------------------------------------
// Things said twice (W115–W117), quiet where a person said they differ on purpose
// ---------------------------------------------------------------------------

/// A filter's AND-ed terms, each said one way: case, spaces and quotes ignored, `==` as `=`,
/// `NOT x` and `x != true` as `x=false`. Sorted, so their order does not matter.
/// What is wrong with a `{{name}}` or `{{name.field}}` placeholder among `inputs` (a function's, or
/// an action's): `None` when the name is one of them and the field one its entity has.
fn placeholder_problem(ont: &Ontology, inputs: &indexmap::IndexMap<String, String>, ph: &str) -> Option<String> {
    let (head, field) = match ph.split_once('.') {
        Some((h, f)) => (h.trim(), Some(f.trim())),
        None => (ph.trim(), None),
    };
    let Some(written) = inputs.get(head) else {
        return Some(format!("and there is no input `{}` (inputs: {})", head, inputs.keys().cloned().collect::<Vec<_>>().join(", ")));
    };
    let field = field?;
    let first = field.split('.').next().unwrap_or(field);
    // an input that may be one of several entities: the field must be on one of them
    let spec = crate::schema::InputSpec::parse(written);
    let types: Vec<&crate::schema::TypeDef> = spec.entities.iter().filter_map(|e| ont.type_(e)).collect();
    let has = |t: &crate::schema::TypeDef| t.properties.contains_key(first) || ont.all_kinds_of(&t.name).iter().any(|k| ont.types.get(k).map(|x| x.properties.contains_key(first)).unwrap_or(false));
    match types.as_slice() {
        [] => Some(format!("and `{}` is {}, which has no fields", head, if spec.is_value() { spec.words() } else { crate::ontology::a_an(written.trim()) })),
        ts if ts.iter().any(|t| has(t)) => None,
        [t] => Some(format!("and {} has no field `{}`", t.name, first)),
        ts => Some(format!("and none of {} has a field `{}`", ts.iter().map(|t| t.name.as_str()).collect::<Vec<_>>().join(", "), first)),
    }
}

/// E031: an action's `does:` that can't be read, names no function or has a `when` that does not
/// parse. E032: a function input that is a record (an entity) none of the action's inputs fills
/// (by `with:`, by the same name, or as the one input of that entity); a value input the action
/// doesn't fill is the agent's to supply. W140: it writes back an entity the action doesn't take,
/// or `with:` names an input the function has not or a placeholder the action can't fill.
/// Whether a diagnostic is about an area (its subject's areas, or else those of the entities in
/// its file; a sub-area counts as in its area) and in a file under a path (`validate --area`,
/// `--path`). A diagnostic about the whole space (no subject, no entity's file) is in no area.
pub fn diag_in(ont: &Ontology, d: &Diag, area: Option<&str>, path: Option<&str>) -> bool {
    use crate::ontology::Listed;
    if let Some(p) = path.map(|p| p.trim().trim_start_matches("./")).filter(|p| !p.is_empty()) {
        if !d.file.starts_with(p) {
            return false;
        }
    }
    let Some(a) = area.map(str::trim).filter(|a| !a.is_empty()) else { return true };
    let areas: Vec<String> = match &d.subject {
        Some(s) => {
            let kind = match s.kind {
                "entity" => Some(Listed::Entity),
                "link" => Some(Listed::Link),
                "guardrail" => Some(Listed::Guardrail),
                "action" => Some(Listed::Action),
                "metric" => Some(Listed::Metric),
                "function" => Some(Listed::Function),
                "source" => Some(Listed::Source),
                "word" => Some(Listed::Word),
                "area" => Some(Listed::Area),
                _ => None,
            };
            kind.map(|k| ont.areas_of(k, &s.name)).unwrap_or_default()
        }
        None => ont.types.values().filter(|t| !d.file.is_empty() && t.file == d.file).map(|t| ont.area_word(&t.name)).collect(),
    };
    areas.iter().any(|x| crate::ontology::in_area(x, a))
}

/// W150: `defined("space:kind:name")` or `accepted(…)` with a literal reference that names a
/// space not beside this one, a definition that space hasn't, or is no reference at all; and
/// `metric("name")` naming no metric here.
fn ref_checks(ont: &Ontology, r: &mut Report) {
    for c in ont.constraints.values() {
        let Ok(program) = rules::compile(&c.rule) else { continue };
        for (func, arg) in rules::literal_calls(&program, &["defined", "accepted", "metric"]) {
            if func == "metric" {
                if !ont.metrics.contains_key(&arg) {
                    r.warn_on("W150", &c.file, ("guardrail", &c.id), format!("rule {} reads metric(\"{}\"), and there is no metric `{}` here", c.id, arg, arg));
                }
                continue;
            }
            // a reference that isn't saved on `main` as it is (only on a branch, or made by a base's `params:`) is never
            // read for a warning: the warning is the same for whoever reads it, the space there or not
            if rules::parse_ref(&arg).is_some() && !rules::ref_on_main(&ont.root, &func, &arg) {
                r.warn_on("W150", &c.file, ("guardrail", &c.id), format!("rule {} calls {}(\"{}\"), which isn't saved on main yet: it is read once it is", c.id, func, arg));
                continue;
            }
            if let Err(why) = rules::resolve_ref(ont, &arg, func == "accepted") {
                r.warn_on("W150", &c.file, ("guardrail", &c.id), format!("rule {} calls {}(\"{}\"), and {}", c.id, func, arg, why));
            }
        }
    }
}

/// W170 (#114): each `app("name", …)` in a rule whose name is not one of `known`, the functions
/// the app running this copy of Lorefile gave it (none for the program), or whose first value is
/// not a name in quotes. A check answers unknown for that rule here, never pass: a warning, said
/// once per name and rule. The same for an approval entry's or a step's `when:` (ontology review):
/// a check can't work out who approves, or which function a step calls.
pub(crate) fn app_checks(ont: &Ontology, known: &[String], r: &mut Report) {
    for a in ont.actions.values() {
        let approvals = a.approvals.iter().enumerate().filter_map(|(i, e)| e.when.as_deref().map(|w| (format!("approval entry {} of {}", i + 1, a.approvals.len()), w.to_string(), "who approves it")));
        let steps = a.does_steps().unwrap_or_default().into_iter().enumerate().filter(|(_, s)| !s.when.trim().is_empty()).map(|(i, s)| (format!("step {} (`{}`)", i + 1, s.function), s.when, "which function it calls"));
        for (place, when, what) in approvals.chain(steps) {
            let Ok(program) = rules::compile(&when) else { continue };
            let mut said: Vec<Option<String>> = Vec::new();
            for name in rules::app_calls(&program) {
                if said.contains(&name) {
                    continue;
                }
                said.push(name.clone());
                match name {
                    Some(n) if known.contains(&n) => {}
                    Some(n) => r.warn_on("W170", &a.file, ("action", &a.name), format!("action {}'s {} has a `when` that calls app(\"{}\", …), a function the app running Lorefile gives, and this copy of Lorefile was given none by that name, so a check here can't work out {}", a.name, place, n, what)),
                    None => r.warn_on("W170", &a.file, ("action", &a.name), format!("action {}'s {} has a `when` that calls app() without the function's name in quotes first, so a check can't work out {}: app(\"fraud_score\", order.order_id)", a.name, place, what)),
                }
            }
        }
    }
    for c in ont.constraints.values() {
        let Ok(program) = rules::compile(&c.rule) else { continue };
        let mut said: Vec<Option<String>> = Vec::new();
        for name in rules::app_calls(&program) {
            if said.contains(&name) {
                continue;
            }
            said.push(name.clone());
            match name {
                Some(n) if known.contains(&n) => {}
                Some(n) => r.warn_on("W170", &c.file, ("guardrail", &c.id), format!("rule {} calls app(\"{}\", …), a function the app running Lorefile gives, and this copy of Lorefile was given none by that name, so a check here answers unknown for {}", c.id, n, c.id)),
                None => r.warn_on("W170", &c.file, ("guardrail", &c.id), format!("rule {} calls app() without the function's name in quotes first, so a check answers unknown for it: app(\"fraud_score\", order.order_id)", c.id)),
            }
        }
    }
}

/// `diags` without each W170 a function in `known` answers: what a `Space` given those functions
/// says, since its report was made when it was read, before they were given (#114).
pub(crate) fn without_known_app_functions(ont: &Ontology, diags: &[Diag], known: &[String]) -> Vec<Diag> {
    if known.is_empty() {
        return diags.to_vec();
    }
    let mut still = Report::default();
    app_checks(ont, known, &mut still);
    diags.iter().filter(|d| d.code != "W170" || still.diags.iter().any(|x| x.message == d.message && x.file == d.file)).cloned().collect()
}

/// E035: a binding that can't work: `convert:` on a field the entity hasn't or with a conversion
/// Lorefile doesn't know, a copy on a source that isn't declared, `rows: kinds` on an entity with
/// rows of its own. W149: one that is doubtful: a copy with no key or a lag that is no span, an
/// authority other than `copy`, `rows:` another word or with no kind that has rows, a link's
/// `resolved:` another word or beside a `via:` or a table of its own (format 4, item 7).
/// W135's case: a link with guardrails, no `via:`, no table of its own and not resolved elsewhere,
/// whose two ends are keyed by one name. That name, when it is.
fn guarded_same_keys(ont: &Ontology, rel: &crate::ontology::Relationship) -> Option<String> {
    if rel.via.is_some() || rel.source.is_some() || rel.resolved.is_some() || ont.rules_on_link(rel).is_empty() {
        return None;
    }
    let kf = |ty: &str| ont.type_(ty).and_then(|t| t.key_property());
    let (a, b) = (kf(&rel.from)?, kf(&rel.to)?);
    a.eq_ignore_ascii_case(&b).then_some(a)
}

/// Whether one end of a link has fields named as every field of the other end's key, and that is not
/// its own key: how a check finds two rows linked when the link has no `via:` and no table
/// (`rules::link_holds`), and for a key of several fields (a daily spend row naming its day and place
/// in a daily revenue table), how a person or an agent joins them.
fn named_by_key(ont: &Ontology, rel: &crate::ontology::Relationship) -> bool {
    let keys = |ty: &str| -> Vec<String> { ont.type_(ty).map(|t| t.key_properties().iter().map(|k| k.to_ascii_lowercase()).collect()).unwrap_or_default() };
    [(&rel.from, &rel.to), (&rel.to, &rel.from)].into_iter().any(|(holder, other)| {
        let theirs = keys(other);
        if theirs.is_empty() {
            return false;
        }
        let mut own = keys(holder);
        let mut same = theirs.clone();
        own.sort();
        same.sort();
        if own == same {
            return false;
        }
        ont.type_(holder).is_some_and(|h| theirs.iter().all(|k| h.properties.keys().any(|p| p.eq_ignore_ascii_case(k))))
    })
}

/// Field names that say where data lives (W173), kept narrow on purpose: only text fields of an entity
/// with no binding of its own count. One of these is enough.
const WHERE_FIELDS: [&str; 5] = ["table_name", "full_table_name", "source_table", "schema_name", "database_name"];
/// Names that say where data lives only beside another such field (W173): alone they are ordinary
/// words (a shipment's warehouse, a connecting flight, a restaurant's table, a study's dataset).
const WHERE_WORDS: [&str; 7] = ["table", "dataset", "dataset_name", "warehouse", "warehouse_name", "connection", "connection_name"];

/// `a`, `a and b`, `a, b and c`, each in backticks.
fn ticked_list(items: &[&String]) -> String {
    let t: Vec<String> = items.iter().map(|s| format!("`{}`", s)).collect();
    match t.len() {
        0 => String::new(),
        1 => t[0].clone(),
        n => format!("{} and {}", t[..n - 1].join(", "), t[n - 1]),
    }
}

/// Three ways a model looks right and isn't (0.4.14): an agent hears them in `propose_*`'s answer and
/// fixes them before a person sees the suggestion. Warnings only: nothing here changes the format.
/// - W171: an entity with fields and no key, its own or its parent's, so its rows can't be told apart.
///   An entity bound to a source already hears W103; a kind whose parent has no key either is the
///   parent's to fix; a parent whose rows are its kinds' (`rows: kinds`) has none of its own.
/// - W172: a link nothing connects: no `via:`, no table, not `resolved: elsewhere`, and no field of
///   one end named as the other's key, so no row says which row it is linked to. W135 says it for a
///   guarded link whose ends share a key's name, and this one stays quiet there.
/// - W173: an entity with no binding of its own whose text fields say where data lives: one of
///   `WHERE_FIELDS` (`table_name`, …), or two of those and `WHERE_WORDS` (`warehouse`, `dataset`, …)
///   together. That belongs in a source and a binding, where `where_is` finds it.
fn modelling_checks(ont: &Ontology, r: &mut Report) {
    // worked out only when a row is there to read (W175, W176 never quote a private field)
    let private = ont.types.values().any(|t| !t.instances.is_empty() || t.own_properties().any(|(_, p)| reads_open(&p.normalize().description))).then(|| crate::private::PrivateSet::of(ont));
    for t in ont.types.values() {
        entity_model(ont, t, r);
        text_model(ont, t, r, private.as_ref());
    }
    for rel in &ont.relationships {
        link_model(ont, rel, r);
    }
    space_layout(ont, r);
    shared_shape_names(ont, r);
    catalog_repeats(ont, r);
    // W199 (0.4.38): where data lives, saved as a note. One W173 speaks of already is said once
    let said: std::collections::HashSet<String> = r.diags.iter().filter(|d| d.code == "W173").filter_map(|d| d.subject.as_ref()).map(|s| s.name.clone()).collect();
    for n in crate::source_notes::all(ont).into_iter().filter(|n| !n.covered) {
        if !said.contains(&n.entity) {
            r.warn_on("W199", &n.file, ("entity", &n.entity), n.words(ont));
        }
    }
}

/// How many entities' tables one entity's rows must name before W196 says they repeat the bindings.
const CATALOG_TABLES: usize = 3;

/// W196 (0.4.31): an entity whose inline rows name the tables that other entities of this space are bound to (a row
/// whose value is `spend_meta_state` beside `GlobexSpendMetaState` bound to `globex_data.spend_meta_state`): a catalog of
/// where rows live, kept twice, once as rows and once as bindings, so the two can drift apart. Lorefile only says so:
/// what the rows add (grain, coverage, whether it was checked) belongs on those entities, beside their binding. Only
/// the space's own entities in use, never a private one, whether it holds the rows or is named by them. Linear in the
/// space and in the rows read (the first `NAME_ROWS` of each).
fn catalog_repeats(ont: &Ontology, r: &mut Report) {
    let set = crate::private::PrivateSet::of(ont);
    let shown = |t: &&crate::schema::TypeDef| live(t) && !t.file.starts_with("uses/") && !set.is_private(crate::private::Kind::Entity, &t.name);
    // each table a shown entity is bound to, by its whole name, and by its last part when that reads as a table's name
    // (`spend_meta_state`, `orders_2024`), never a plain word a row may hold for another reason (`orders`)
    let mut bound: HashMap<String, &str> = HashMap::new();
    for t in ont.types.values().filter(shown) {
        if let Some(s) = t.source.as_ref().filter(|s| !s.table.trim().is_empty()) {
            let whole = s.table.trim().to_lowercase();
            let last = whole.rsplit(['.', '/']).next().unwrap_or(&whole).to_string();
            if last != whole && last.chars().any(|c| c == '_' || c.is_ascii_digit()) {
                bound.insert(last, &t.name);
            }
            bound.insert(whole, &t.name);
        }
    }
    if bound.len() < CATALOG_TABLES {
        return;
    }
    for t in ont.types.values().filter(shown).filter(|t| !t.instances.is_empty()) {
        let mut named: Vec<&str> = Vec::new();
        for row in t.instances.iter().take(NAME_ROWS) {
            for v in row.values() {
                let Some(text) = v.as_str() else { continue };
                if let Some(e) = bound.get(&text.trim().to_lowercase()) {
                    if *e != t.name && !named.contains(e) {
                        named.push(e);
                    }
                }
            }
        }
        if named.len() < CATALOG_TABLES {
            continue;
        }
        let mut shown_names: Vec<String> = named.iter().take(3).map(|n| format!("`{}`", n)).collect();
        if named.len() > 3 {
            shown_names.push(format!("{} more", named.len() - 3));
        }
        let list: Vec<&str> = shown_names.iter().map(String::as_str).collect();
        r.warn_on(
            "W196",
            &t.file,
            ("entity", &t.name),
            format!("{}'s rows name the tables {} entities of this space are bound to ({}): they repeat where those entities' rows live, so the two can drift apart. Keep what the rows add (grain, coverage, whether it was checked) on those entities, beside their binding", t.name, named.len(), and_words(&list)),
        );
    }
}

/// How many of a space's own entities may start with one name before W195 asks whether they are one
/// customer's (0.4.29).
pub const ONE_NAME_ENTITIES: usize = 5;

/// How many entities with the same rest of a name one entity is compared with for W195's one shape.
const SHAPES_COMPARED: usize = 8;

/// First words that say what a thing is, or when, never whose (W195): `DailySpend`, `RawOrders`, `ClientSettings`,
/// `CampaignBudget`. Compared as `folded_name` gives them (lower case, singular).
const PLAIN_FIRST_WORDS: &[&str] = &[
    "all", "any", "base", "core", "common", "shared", "global", "local", "default", "main", "master", "primary", "secondary", "other", "misc", "general", "standard", "custom",
    "new", "old", "legacy", "current", "latest", "previous", "prior", "next", "future", "past", "historic", "historical", "archived", "active", "inactive", "open", "closed", "pending", "draft", "final", "approved",
    "daily", "weekly", "monthly", "quarterly", "yearly", "annual", "hourly", "day", "week", "month", "quarter", "year", "hour", "date", "time", "period", "season", "calendar", "fiscal",
    "raw", "stg", "staging", "stage", "int", "intermediate", "dim", "dimension", "fct", "fact", "agg", "aggregate", "summary", "report", "rpt", "mart", "view", "vw", "tmp", "temp", "test", "sample", "demo", "example", "mock", "seed", "backup", "snapshot", "log", "audit", "event", "history",
    "total", "net", "gross", "actual", "planned", "plan", "forecast", "budget", "target", "goal", "estimated", "expected", "projected", "modelled", "modeled", "measured", "observed", "reported", "attributed", "incremental", "baseline",
    "inbound", "outbound", "incoming", "outgoing", "internal", "external", "public", "private", "paid", "organic", "owned", "earned", "online", "offline", "digital", "physical", "retail", "wholesale", "domestic", "international", "regional", "national",
    "parent", "child", "sub", "pre", "post", "top", "bottom", "first", "last", "min", "max", "avg", "average",
    "customer", "client", "user", "account", "member", "person", "people", "contact", "employee", "staff", "team", "partner", "vendor", "supplier", "agency", "company", "business", "organization", "organisation", "org", "brand", "store", "shop", "location", "site", "region", "market", "country", "city", "tenant", "workspace", "project", "program", "portfolio",
    "product", "item", "sku", "variant", "catalog", "catalogue", "inventory", "stock", "warehouse", "order", "sale", "purchase", "invoice", "payment", "refund", "return", "subscription", "contract", "deal", "lead", "opportunity", "quote", "price", "pricing", "cost", "revenue", "margin", "fee", "tax", "discount", "promo", "promotion", "coupon", "offer", "shipment", "shipping", "delivery", "fulfillment", "fulfilment",
    "campaign", "ad", "ads", "creative", "media", "spend", "marketing", "channel", "web", "website", "app", "mobile", "email", "sms", "push", "social", "search", "display", "video", "tv", "ctv", "ott", "radio", "print", "affiliate", "influencer", "seo", "sem", "ppc", "cpc", "cpm", "roas", "kpi", "metric", "measurement", "attribution", "experiment", "lift", "holdout", "geo", "dma", "zip", "survey", "study", "model", "mmm", "mta",
    "growth", "finance", "ops", "operations", "engineering", "eng", "design", "support", "success", "legal", "talent", "recruiting", "procurement", "purchasing", "logistics", "accounting", "payroll", "admin", "executive", "exec", "leadership", "management", "analytics", "insight", "research", "security", "compliance", "risk", "treasury", "infra", "infrastructure", "platform", "devops", "partnership", "department", "division", "unit", "office", "hq", "headquarters",
    "emea", "apac", "amer", "americas", "latam", "nam", "nordic", "nordics", "dach", "benelux", "mena", "anz", "north", "south", "east", "west", "central", "northeast", "northwest", "southeast", "southwest", "midwest", "europe", "asia", "africa", "oceania", "pacific", "atlantic", "usa",
    "session", "visit", "pageview", "page", "click", "impression", "conversion", "signup", "login", "message", "ticket", "case", "task", "job", "run", "step", "workflow", "pipeline", "sync", "import", "export", "file", "document", "doc", "note", "comment", "review", "rating", "feedback", "question", "answer", "decision", "rule", "policy", "setting", "config", "configuration", "status", "state", "type", "kind", "category", "group", "segment", "cohort", "tag", "label", "list", "map", "mapping", "lookup", "link", "relation", "data", "dataset", "table", "source", "feed", "stream", "metadata", "schema",
];

/// Systems a business reads its data from, never one it serves (W195): `ShopifyOrder`, `MetaCampaign`,
/// `Ga4Session`. The shipped packs, the kinds of source, and the space's own sources and bases count too.
const SYSTEM_WORDS: &[&str] = &[
    "google", "meta", "facebook", "fb", "instagram", "ig", "tiktok", "snapchat", "snap", "pinterest", "linkedin", "twitter", "reddit", "youtube", "bing", "microsoft", "amazon", "amzn", "apple",
    "shopify", "stripe", "paypal", "square", "adyen", "braintree", "klaviyo", "mailchimp", "hubspot", "salesforce", "sfdc", "marketo", "pardot", "braze", "iterable", "segment", "amplitude", "mixpanel", "heap", "posthog",
    "ga", "ga4", "gads", "adwords", "dv360", "cm360", "sa360", "dcm", "criteo", "taboola", "outbrain", "applovin", "appsflyer", "adjust", "ttd", "tradedesk", "roku", "hulu", "spotify",
    "zendesk", "intercom", "gorgias", "freshdesk", "recharge", "yotpo", "okendo", "attentive", "postscript", "netsuite", "quickbooks", "qbo", "xero", "sage", "sap", "oracle", "workday",
    "airbyte", "fivetran", "stitch", "dbt", "snowflake", "bigquery", "bq", "redshift", "databricks", "postgres", "mysql", "gcp", "aws", "azure", "s3", "gcs", "vercel", "github", "gitlab", "jira", "asana", "notion", "slack", "gmail", "outlook", "sheets", "excel", "airtable",
    "looker", "tableau", "powerbi", "metabase", "hightouch", "census", "rudderstack", "northbeam", "triplewhale", "rockerbox", "ebay", "walmart", "etsy", "woocommerce", "woo", "magento", "bigcommerce", "wix", "squarespace", "twilio", "sendgrid",
    "impact", "awin", "rakuten", "cj", "partnerize", "crm", "erp", "cdp", "pos", "dsp", "ssp", "esp", "oms", "wms", "hris", "lms", "cms",
];

/// W195 (0.4.29): definitions that look like one customer's (or one brand's, store's, region's or tenant's),
/// kept beside the rest of a space. Lorefile only says so: an agent suggests a layout of spaces to the person (one
/// internal space for the business's own side, a shared base, one space per customer built on it), and
/// `split_space` or `move` does it once they agree.
/// - Five or more of the space's own entities (`ONE_NAME_ENTITIES`) whose names start with one word that names
///   nothing else: not an area's word, an entity's name, a plain word (`PLAIN_FIRST_WORDS`), a system
///   (`SYSTEM_WORDS`, a shipped pack, a kind of source, one of the space's sources or bases), nor the space's own
///   name. The space writes the word as a name (`NameUse`): with a capital in the middle of a sentence more often
///   than in lower case, or never in lower case and in the dataset those entities read or in a row (a client's row
///   `acme`), so `GateAssignment` beside "one gate assignment" stays quiet; and a word the space writes as its own
///   ("our Insights product", "Insights, our …", "Lumen's own", the name the space's own description opens with as somebody's: "Lumen's …") is the
///   business, never a customer. The space holds other entities too: a space of one customer's entities is that
///   customer's space.
/// - Two such words (each written as a name), each starting two of the space's entities or more, with an entity
///   under each that has the same rest of its name and the same fields (`AcmeOrders`, `GlobexOrders`): one shape
///   defined twice. Two that read the same table are another shape, and stay quiet.
///
/// Either message names both shapes Lorefile keeps: a space per customer on a shared base when each customer reads
/// its own, kinds of one entity in one space when the business reads them side by side (KINDS_RULE). Only the
/// space's own entities in use count: never one a base brings, a retired one or a private one, so the words never
/// name what a caller may not see.
///
/// A kind (`extends`) counts only when it reads where that customer's own tables are: its own binding, to a table no
/// other entity of the space reads (0.4.31). A space an AI made into kinds the KINDS_RULE way, each customer's table a
/// kind of one shared shape, was never counted in 0.4.29 and 0.4.30, so an AI advised one space where each customer
/// would read its own. Kinds make no answer to who reads them: the message asks the user whether that customer will
/// read its own definitions. A kind that picks its rows from its parent's table (`where:`) is one table the business
/// reads side by side, never counted, and the shapes the kinds are of are not "the rest of the space". Kinds are never
/// compared for one shape: they are one already. Linear in the space.
fn space_layout(ont: &Ontology, r: &mut Report) {
    // (its first word folded, as written, the rest of its name as written), for a name of two words or more
    let parts = |name: &str| -> Option<(String, String, String)> {
        let snaked = snake(name);
        let mut words = snaked.split('_').filter(|w| !w.is_empty());
        let first = words.next()?;
        words.next()?;
        let n = first.chars().count();
        if n < 3 || !first.chars().next().is_some_and(char::is_alphabetic) {
            return None;
        }
        let shown: String = name.chars().take(n).collect();
        let rest: String = name.chars().skip(n).collect::<String>().trim_start_matches(['_', '-', ' ']).to_string();
        (!rest.is_empty()).then(|| (folded_name(first), shown, rest))
    };
    let own: Vec<&crate::schema::TypeDef> = ont.types.values().filter(|t| live(t) && !t.file.starts_with("uses/")).collect();
    if own.len() < 4 {
        return;
    }
    // a kind (`extends`) counts when it reads a table of its own, one no other entity here reads (0.4.31); one that
    // picks its rows from its parent's table (`where:`), or shares a table, is the business reading side by side
    let is_kind = |t: &crate::schema::TypeDef| t.parent.is_some() || t.extends.is_some();
    let mut tables: HashMap<(&str, &str), usize> = HashMap::new();
    for t in &own {
        if let Some(s) = t.source.as_ref().filter(|s| !s.table.trim().is_empty()) {
            *tables.entry((s.connection.as_str(), s.table.trim())).or_default() += 1;
        }
    }
    let own_table = |t: &crate::schema::TypeDef| t.source.as_ref().is_some_and(|s| !s.table.trim().is_empty() && tables.get(&(s.connection.as_str(), s.table.trim())) == Some(&1));
    let named: Vec<Option<(String, String, String)>> = own.iter().map(|t| if is_kind(t) && !own_table(t) { None } else { parts(&t.name) }).collect();
    let mut by_word: indexmap::IndexMap<String, Vec<usize>> = indexmap::IndexMap::new();
    for (i, p) in named.iter().enumerate() {
        if let Some((w, _, _)) = p {
            by_word.entry(w.clone()).or_default().push(i);
        }
    }
    by_word.retain(|_, v| v.len() >= 2);
    if by_word.is_empty() {
        return;
    }
    let plain = plain_words(ont, true);
    by_word.retain(|w, _| !plain.contains(w));
    if by_word.is_empty() {
        return;
    }
    space_layout_named(ont, r, &own, &named, by_word, &is_kind);
}

/// A word, folded → (as written, the kinds that start with it), for one shape (W197).
type WordKinds = indexmap::IndexMap<String, (String, Vec<usize>)>;

/// W197 (0.4.33): a shared shape, an entity other entities here are kinds of, whose text (its description, or a field's)
/// names one customer: a word that starts the names of two or more of its kinds and that W195 counts as a name
/// (`plain_words`, `NameUse`). Every kind reads that text, and once the shape is in a shared base every customer does.
/// Only kinds a caller may see count, so the words never name what is hidden; a word in the shape's own name stays
/// quiet. One warning a shape. Linear in the space.
fn shared_shape_names(ont: &Ontology, r: &mut Report) {
    let own: Vec<&crate::schema::TypeDef> = ont.types.values().filter(|t| live(t) && !t.file.starts_with("uses/")).collect();
    let set = crate::private::PrivateSet::of(ont);
    let hidden: Vec<bool> = own.iter().map(|t| set.is_private(crate::private::Kind::Entity, &t.name)).collect();
    let mut kinds: indexmap::IndexMap<String, Vec<usize>> = indexmap::IndexMap::new();
    for (i, t) in own.iter().enumerate() {
        if hidden[i] {
            continue;
        }
        if let Some(p) = t.parent.clone().or_else(|| t.extends_name()) {
            kinds.entry(p).or_default().push(i);
        }
    }
    if kinds.is_empty() {
        return;
    }
    // a customer's space names its customer: `client-globex` is never Globex's own word here, nor made one by the
    // customer's own base (`globex-own`), sources or areas (W197 counts only words two kinds start with)
    // never a plain word, a system, a pack, an area or an entity's name (`client-globex` keeps "client" plain,
    // `globex-shopify` "shopify", `marketing-globex` "marketing" when an area says it); the space's own other words
    // come out only of what its bases and sources add (`globex-own`)
    let core = plain_core(ont);
    let own_words: Vec<String> = [Some(ont.manifest.name.as_str()), ont.root.file_name().and_then(|f| f.to_str())].into_iter().flatten().flat_map(|text| snake(text).split(|c: char| !c.is_alphanumeric()).filter(|w| w.chars().count() >= 3).map(folded_name).collect::<Vec<_>>()).filter(|w| !core.contains(w)).collect();
    let mut plain = plain_words(ont, false);
    for w in &own_words {
        plain.remove(w);
    }
    // a name's first word, folded and as written, when the name has two words or more
    let first = |name: &str| -> Option<(String, String)> {
        let snaked = snake(name);
        let mut words = snaked.split('_').filter(|w| !w.is_empty());
        let w = words.next()?;
        words.next()?;
        let n = w.chars().count();
        (n >= 3 && w.chars().next().is_some_and(char::is_alphabetic)).then(|| (folded_name(w), name.chars().take(n).collect()))
    };
    let mut per_shape: Vec<(String, WordKinds)> = Vec::new();
    let mut words: HashSet<String> = HashSet::new();
    for (shape, ks) in &kinds {
        let mut by: indexmap::IndexMap<String, (String, Vec<usize>)> = indexmap::IndexMap::new();
        for &i in ks {
            if let Some((w, shown)) = first(&own[i].name).filter(|(w, _)| !plain.contains(w)) {
                by.entry(w).or_insert_with(|| (shown, Vec::new())).1.push(i);
            }
        }
        by.retain(|_, (_, v)| v.len() >= 2);
        if !by.is_empty() {
            words.extend(by.keys().cloned());
            per_shape.push((shape.clone(), by));
        }
    }
    if per_shape.is_empty() {
        return;
    }
    let used = NameUse::of(ont, &set, &own, &hidden, &words);
    // the customer a customer's space is named after (`client-initech`); never the business's own space, one marked
    // internal or the only one of its workspace (`lumen`, whose kinds `LumenShopifyOrders` are the business's)
    // a word every space of the workspace is named with (`lumen-ops`, `lumen-finance`) is the business's
    let space_words: HashSet<String> = own_words.iter().filter(|w| !in_every_space_name(ont, w)).cloned().collect();
    let customer_space = customer_space(ont);
    for (shape, by) in per_shape {
        let Some(t) = ont.types.get(&shape) else { continue };
        if set.is_private(crate::private::Kind::Entity, &t.name) {
            continue;
        }
        let in_name: HashSet<String> = snake(&t.name).split('_').filter(|w| !w.is_empty()).map(folded_name).collect();
        // its description and its fields' (a private field's never: its text is never quoted to who may not see it)
        let mut texts: Vec<(Option<String>, String)> = vec![(None, t.description.clone())];
        texts.extend(t.own_properties().filter(|(f, _)| !set.is_private(crate::private::Kind::Field, &format!("{}.{}", t.name, f))).map(|(f, p)| (Some(f.clone()), p.normalize().description)));
        for (w, (shown, members)) in by {
            // the word a customer's space is named after, two or more kinds start with: that customer, however the space
            // writes it (its tables in lower case, `initech_marketing`; its description "Initech's numbers")
            let a_name = (customer_space && space_words.contains(&w) && !used.ours_said.contains(&w)) || used.names_someone(&w, members.iter().map(|&i| own[i]), ont);
            if in_name.contains(&w) || !a_name {
                continue;
            }
            let Some((field, quote)) = texts.iter().find_map(|(f, tx)| quote_naming(tx, &w).map(|q| (f.clone(), q))) else { continue };
            let what = field.map(|f| format!("Its field `{}` names", f)).unwrap_or_else(|| "Its description names".into());
            let mut names: Vec<String> = members.iter().take(3).map(|&i| own[i].name.clone()).collect();
            if members.len() > 3 {
                names.push("…".into());
            }
            let home = ont.layer_of(&t.file).map(|l| ont.listed_base(&l)).map(|l| l.strip_prefix("space ").unwrap_or(&l).to_string());
            let tail = home.map(|h| format!(" It comes from {}: fix it there.", h)).unwrap_or_default();
            r.warn_on("W197", &t.file, ("entity", &t.name), format!("{} is shared: {} kinds of it start with {} ({}). {} {}: \"{}\". A shared shape says what is true of every kind (every customer's, brand's or store's): put {}'s own on its kinds.{}", t.name, members.len(), shown, names.join(", "), what, shown, quote, shown, tail));
            break;
        }
    }
}

/// Whether the space is one customer's (W197): one of several spaces of its workspace, and not marked internal.
fn customer_space(ont: &Ontology) -> bool {
    let Some(top) = ont.root.parent() else { return false };
    let id = ont.root.file_name().and_then(|f| f.to_str()).unwrap_or_default().to_string();
    let others = std::fs::read_dir(top).map(|rd| rd.flatten().any(|e| e.file_name().to_str() != Some(id.as_str()) && crate::spaces::has_manifest(&e.path()))).unwrap_or(false);
    others && !marked_internal(top, &id)
}

/// Whether the workspace at `top` marks the space `id` internal (W197); a build without the server keeps no such list.
#[cfg(feature = "serve")]
fn marked_internal(top: &std::path::Path, id: &str) -> bool {
    crate::space_list::read(top).map(|l| l.internal().any(|i| i == id)).unwrap_or(false)
}

#[cfg(not(feature = "serve"))]
fn marked_internal(_top: &std::path::Path, _id: &str) -> bool {
    false
}

/// Whether every other space beside this one has `word` in its folder's name (W197: the business's, never a customer's).
fn in_every_space_name(ont: &Ontology, word: &str) -> bool {
    let Some(top) = ont.root.parent() else { return false };
    let id = ont.root.file_name().and_then(|f| f.to_str()).unwrap_or_default().to_string();
    let others: Vec<String> = std::fs::read_dir(top).map(|rd| rd.flatten().filter(|e| e.file_name().to_str() != Some(id.as_str()) && crate::spaces::has_manifest(&e.path())).filter_map(|e| e.file_name().to_str().map(str::to_string)).collect()).unwrap_or_default();
    !others.is_empty() && others.iter().all(|o| snake(o).split(|c: char| !c.is_alphanumeric()).any(|x| folded_name(x) == word))
}

/// A short piece of `text` around the first whole word that folds to `word` (W197), or `None`.
fn quote_naming(text: &str, word: &str) -> Option<String> {
    let mut at = None;
    let mut start = None;
    for (i, c) in text.char_indices().chain(std::iter::once((text.len(), ' '))) {
        if c.is_alphanumeric() {
            start.get_or_insert(i);
        } else if let Some(s) = start.take() {
            if folded_name(&text[s..i]) == word {
                at = Some(s);
                break;
            }
        }
    }
    let at = at?;
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let k = chars.iter().position(|(b, _)| *b == at).unwrap_or(0);
    let from = k.saturating_sub(30);
    let to = (k + 70).min(chars.len());
    let mut q: String = chars[from..to].iter().map(|(_, c)| *c).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ");
    if from > 0 {
        q = format!("…{}", q);
    }
    if to < chars.len() {
        q.push('…');
    }
    Some(q)
}

/// What `plain_words` holds whatever the space is called and builds on: plain words, systems, packs, kinds of source,
/// areas and entities' names (W197).
fn plain_core(ont: &Ontology) -> HashSet<String> {
    let add_words = |plain: &mut HashSet<String>, text: &str| {
        plain.insert(folded_name(text));
        for w in snake(text).split(|c: char| !c.is_alphanumeric()).filter(|w| w.chars().count() >= 3) {
            plain.insert(folded_name(w));
        }
    };
    let mut plain: HashSet<String> = PLAIN_FIRST_WORDS.iter().chain(SYSTEM_WORDS).map(|w| folded_name(w)).collect();
    for p in crate::spaces::pack_names() {
        add_words(&mut plain, &p);
    }
    for k in crate::sources::KNOWN_KINDS {
        plain.insert(folded_name(k));
    }
    for d in &ont.manifest.domains {
        add_words(&mut plain, &d.name);
        for s in &d.areas {
            add_words(&mut plain, &s.name);
        }
    }
    for t in ont.types.values() {
        plain.insert(folded_name(&t.name));
        if let Some(area) = &t.domain {
            add_words(&mut plain, area);
        }
    }
    plain
}

/// The words that say what a thing is, a system or an area, and this space's name when `space_name`: never a customer
/// (W195; W197 without the space's name).
fn plain_words(ont: &Ontology, space_name: bool) -> HashSet<String> {
    let add_words = |plain: &mut HashSet<String>, text: &str| {
        plain.insert(folded_name(text));
        for w in snake(text).split(|c: char| !c.is_alphanumeric()).filter(|w| w.chars().count() >= 3) {
            plain.insert(folded_name(w));
        }
    };
    let mut plain: HashSet<String> = PLAIN_FIRST_WORDS.iter().chain(SYSTEM_WORDS).map(|w| folded_name(w)).collect();
    for p in crate::spaces::pack_names() {
        add_words(&mut plain, &p);
    }
    for k in crate::sources::KNOWN_KINDS {
        plain.insert(folded_name(k));
    }
    for s in ont.sources.values() {
        plain.insert(folded_name(&s.connection));
        add_words(&mut plain, &s.kind);
        if let Some(server) = &s.server {
            add_words(&mut plain, server);
        }
    }
    for u in &ont.manifest.uses {
        for name in [&u.pack, &u.space, &u.prefix].into_iter().flatten() {
            add_words(&mut plain, name);
        }
    }
    if space_name {
        add_words(&mut plain, &ont.manifest.name);
        if let Some(folder) = ont.root.file_name().and_then(|f| f.to_str()) {
            add_words(&mut plain, folder);
        }
    }
    for d in &ont.manifest.domains {
        add_words(&mut plain, &d.name);
        for s in &d.areas {
            add_words(&mut plain, &s.name);
        }
    }
    for t in ont.types.values() {
        plain.insert(folded_name(&t.name));
        if let Some(area) = &t.domain {
            add_words(&mut plain, area);
        }
    }
    plain
}

/// The rest of W195, once its words are known.
fn space_layout_named(ont: &Ontology, r: &mut Report, own: &[&crate::schema::TypeDef], named: &[Option<(String, String, String)>], mut by_word: indexmap::IndexMap<String, Vec<usize>>, is_kind: &dyn Fn(&crate::schema::TypeDef) -> bool) {
    // a private entity is left out, so no count and no name tells what a caller may not see
    let set = crate::private::PrivateSet::of(ont);
    let hidden: Vec<bool> = own.iter().map(|t| set.is_private(crate::private::Kind::Entity, &t.name)).collect();
    for v in by_word.values_mut() {
        v.retain(|&i| !hidden[i]);
        v.sort_by(|&a, &b| own[a].name.cmp(&own[b].name));
    }
    by_word.retain(|_, v| v.len() >= 2);
    // and written as a name somewhere in the space (`GateAssignment` beside "one gate assignment" is not a customer's)
    let words: HashSet<String> = by_word.keys().cloned().collect();
    let used = NameUse::of(ont, &set, own, &hidden, &words);
    by_word.retain(|w, v| used.names_someone(w, v.iter().map(|&i| own[i]), ont));
    if by_word.is_empty() {
        return;
    }
    let shown_word = |i: usize, w: &str| named[i].as_ref().map(|p| p.1.clone()).unwrap_or_else(|| w.to_string());
    // five or more starting with one word, beside other entities: the shapes they are kinds of are not other entities
    for (word, members) in &by_word {
        if members.len() < ONE_NAME_ENTITIES {
            continue;
        }
        let mut shapes: Vec<&str> = members.iter().filter(|&&i| is_kind(own[i])).filter_map(|&i| own[i].parent.as_deref()).collect();
        shapes.sort_unstable();
        shapes.dedup();
        let in_it: HashSet<usize> = members.iter().copied().collect();
        let others = own.iter().enumerate().filter(|(i, t)| !hidden[*i] && !in_it.contains(i) && shapes.binary_search(&t.name.as_str()).is_err()).count();
        if others == 0 {
            continue;
        }
        let first = own[members[0]];
        let mut names: Vec<String> = members.iter().take(3).map(|&i| format!("`{}`", own[i].name)).collect();
        if members.len() > 3 {
            names.push(format!("{} more", members.len() - 3));
        }
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let shown = shown_word(members[0], word);
        let together = read_together(ont, &set, members.iter().map(|&i| own[i]));
        let said = if shapes.is_empty() {
            format!("{} entities start with `{}` ({}){}: they look like one customer's (or one brand's, store's or region's), beside the rest of this space. When each customer reads its own, a space for that customer, built on a shared base, keeps them apart (`split_space`); when the business reads them side by side, each can be a kind of one shared entity (`extends`)", members.len(), shown, and_words(&names), together)
        } else {
            // kinds already: which of the two shapes is right depends on who reads them, which only the user knows
            let kind_of = match shapes.as_slice() {
                [one] => format!("a kind of `{}`", one),
                many => {
                    let mut of: Vec<String> = many.iter().take(3).map(|s| format!("`{}`", s)).collect();
                    if many.len() > 3 {
                        of.push(format!("{} more", many.len() - 3));
                    }
                    let of: Vec<&str> = of.iter().map(String::as_str).collect();
                    format!("a kind of a shared entity ({})", and_words(&of))
                }
            };
            let kinds = members.iter().filter(|&&i| is_kind(own[i])).count();
            let are = if kinds == members.len() { format!("Each is {}", kind_of) } else { format!("{} of them are {}", kinds, kind_of.replacen("a kind of", "kinds of", 1)) };
            format!("{} entities start with `{}` ({}){}. {}, reading a table of its own: they look like one customer's (or one brand's, store's or region's) own tables, beside the rest of this space. If {} will read its own definitions (a customer key), they need a space of their own built on a shared base (`split_space`); if only the business reads them side by side, kinds in one space are right. Ask the user which", members.len(), shown, and_words(&names), together, are, shown)
        };
        r.warn_on("W195", &first.file, ("entity", &first.name), said);
    }
    // one shape under two words: the same rest of the name and the same fields
    let fields: HashMap<usize, Vec<String>> = by_word
        .values()
        .flatten()
        .map(|&i| {
            let mut f: Vec<String> = own[i].own_properties().map(|(n, _)| crate::learn::normalize_header(n)).collect();
            f.sort();
            f.dedup();
            (i, f)
        })
        .collect();
    let same_shape = |a: usize, b: usize| -> bool {
        let (ta, tb) = (own[a], own[b]);
        if ont.is_a(&ta.name, &tb.name) || ont.is_a(&tb.name, &ta.name) || (ta.parent.is_some() && ta.parent == tb.parent) {
            return false;
        }
        if let (Some(sa), Some(sb)) = (&ta.source, &tb.source) {
            if sa.connection == sb.connection && !sa.table.is_empty() && sa.table == sb.table {
                return false;
            }
        }
        let (fa, fb) = (&fields[&a], &fields[&b]);
        let shared = fa.iter().filter(|f| fb.binary_search(f).is_ok()).count();
        (fa.len() >= 2 && fa == fb) || (fa.len().min(fb.len()) >= 4 && shared * 5 >= fa.len().max(fb.len()) * 4)
    };
    let mut by_rest: indexmap::IndexMap<String, Vec<usize>> = indexmap::IndexMap::new();
    // kinds are one shape already: never compared
    for &i in by_word.values().flatten().filter(|&&i| !is_kind(own[i])) {
        if let Some((_, _, rest)) = &named[i] {
            by_rest.entry(folded_name(rest)).or_default().push(i);
        }
    }
    // the words one shape joins, each group of words said once: its first pair, and how many shapes they share
    let words: Vec<&String> = by_word.keys().collect();
    let at: HashMap<&str, usize> = words.iter().enumerate().map(|(k, w)| (w.as_str(), k)).collect();
    let word_of = |i: usize| -> usize { named[i].as_ref().and_then(|p| at.get(p.0.as_str()).copied()).unwrap_or(0) };
    fn top(joined: &mut [usize], mut x: usize) -> usize {
        while joined[x] != x {
            joined[x] = joined[joined[x]];
            x = joined[x];
        }
        x
    }
    let mut joined: Vec<usize> = (0..words.len()).collect();
    let mut twins: Vec<(usize, usize, String)> = Vec::new();
    // each entity is compared with the first few of its rest only (`SHAPES_COMPARED`), so a space of a thousand
    // customers with one shape stays linear: the words are joined all the same, one link at a time
    for v in by_rest.values() {
        for (y, &b) in v.iter().enumerate() {
            for &a in v[..y].iter().take(SHAPES_COMPARED) {
                let (wa, wb) = (word_of(a), word_of(b));
                if wa != wb && same_shape(a, b) {
                    let (ra, rb) = (top(&mut joined, wa), top(&mut joined, wb));
                    joined[ra.max(rb)] = ra.min(rb);
                    twins.push((a, b, named[a].as_ref().map(|p| p.2.clone()).unwrap_or_default()));
                }
            }
        }
    }
    let tops: Vec<usize> = (0..words.len()).map(|k| top(&mut joined, k)).collect();
    // each group's words and the shapes they share, gathered once (0.4.29 review: once per group, it was not linear)
    let mut group_words: HashMap<usize, Vec<String>> = HashMap::new();
    for (k, w) in words.iter().enumerate() {
        group_words.entry(tops[k]).or_default().push(format!("`{}`", shown_word(by_word[w.as_str()][0], w)));
    }
    let mut group_shapes: HashMap<usize, HashSet<String>> = HashMap::new();
    for (x, _, s) in &twins {
        group_shapes.entry(tops[word_of(*x)]).or_default().insert(folded_name(s));
    }
    let mut said: HashSet<usize> = HashSet::new();
    for &(a, b, ref rest) in &twins {
        let group = tops[word_of(a)];
        if !said.insert(group) {
            continue;
        }
        let in_group = &group_words[&group];
        let shapes = &group_shapes[&group];
        let mut listed: Vec<&str> = in_group.iter().take(4).map(String::as_str).collect();
        let rest_of = format!("{} more", in_group.len().saturating_sub(4));
        if in_group.len() > 4 {
            listed.push(&rest_of);
        }
        let more = if shapes.len() > 1 { format!(", and {} more of their entities match the same way", shapes.len() - 1) } else { String::new() };
        let (ta, tb) = (own[a], own[b]);
        r.warn_on(
            "W195",
            &ta.file,
            ("entity", &ta.name),
            format!("`{}` has the same fields as `{}`{}: {} look like {} customers (or brands, stores or regions) with one shape. Define `{}` once: when each customer reads its own, in a shared base that each builds on in a space of its own, with where its tables are as a `{{{{customer_tables}}}}` param (`split_space`, `move`); when the business reads them side by side, as one entity with each one's table a kind of it (`extends`)", ta.name, tb.name, more, and_words(&listed), if in_group.len() == 2 { "two" } else { "several" }, rest),
        );
    }
}

/// How a space writes some words (W195): as a name (with a capital in the middle of a sentence), as a plain word (in
/// lower case), and in its rows. Read from what nobody but its own people may see is left out: the descriptions of
/// the space, its areas, its own sources, and its own entities and their fields, and the rows of those entities
/// (the first `NAME_ROWS`). Words in backticks are code, never counted. A word the space writes as its own ("our
/// Insights product", "Insights, our …", "Lumen's own", or the name the space's own description opens with as somebody's: "Lumen's …") is the business's
/// (`ours`). Linear in the space.
struct NameUse {
    capital: HashMap<String, usize>,
    lower: HashMap<String, usize>,
    in_rows: HashSet<String>,
    ours: HashSet<String>,
    /// Of `ours`, what a text says is the business's own in so many words ("our Lumen", "Lumen's own"), never only
    /// the name the space's description opens with (W197: a customer's space opens "Initech's numbers").
    ours_said: HashSet<String>,
}

/// How many rows W195 reads for a customer's name (a client's row `acme`), whatever the space's size.
const NAME_ROWS: usize = 2_000;

impl NameUse {
    fn of(ont: &Ontology, set: &crate::private::PrivateSet, own: &[&crate::schema::TypeDef], hidden: &[bool], words: &HashSet<String>) -> NameUse {
        let mut u = NameUse { capital: HashMap::new(), lower: HashMap::new(), in_rows: HashSet::new(), ours: HashSet::new(), ours_said: HashSet::new() };
        use crate::private::Kind as P;
        // the space's own description names the business: a name it opens with as somebody's ("Lumen's analytics
        // workspace") is the business's. Never another name in it: "the tables Acme sends us" or "with Acme's tables
        // for now" names a customer (0.4.29 re-checks)
        u.read(&ont.manifest.description, words, true);
        for d in ont.manifest.domains.iter().filter(|d| !set.is_private(P::Area, &d.name)) {
            u.read(&d.description, words, false);
        }
        for s in ont.sources.values().filter(|s| !s.file.starts_with("uses/") && !set.is_private(P::Source, &s.connection)) {
            u.read(&s.description, words, false);
        }
        let mut rows = 0;
        for (t, _) in own.iter().zip(hidden).filter(|(_, h)| !**h) {
            u.read(&t.description, words, false);
            for (f, p) in t.own_properties().filter(|(f, _)| !set.is_private(P::Field, &format!("{}.{}", t.name, f))) {
                u.read(&p.normalize().description, words, false);
                for row in t.instances.iter().take(NAME_ROWS.saturating_sub(rows)) {
                    if let Some(v) = row.get(f).and_then(|v| v.as_str()) {
                        u.in_rows.extend(v.split(|c: char| !c.is_alphanumeric()).filter(|x| !x.is_empty()).map(folded_name).filter(|x| words.contains(x)));
                    }
                }
            }
            rows += t.instances.len();
        }
        u
    }

    /// Counts each word of `words` in `text`: with a capital, when it is not the first of a sentence; in lower case.
    /// One the text writes as the business's own goes in `ours`; with `space` (the space's own description), so does
    /// the name it opens with as somebody's (`Lumen's analytics workspace`).
    fn read(&mut self, text: &str, words: &HashSet<String>, space: bool) {
        let raws: Vec<&str> = text.split_whitespace().collect();
        let bare = |raw: &str| raw.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase();
        let mut starts = true;
        for (k, raw) in raws.iter().enumerate() {
            let tail = raw.trim_end_matches(['"', '\'', ')', ']', '”', '’', '*']);
            let ends = tail.ends_with(['.', '!', '?', ':']) || *raw == "-" || *raw == "*";
            let t = raw.trim_matches(|c: char| !c.is_alphanumeric() && c != '\'' && c != '’');
            let possessive = t.ends_with("'s") || t.ends_with("’s");
            let t = t.strip_suffix("'s").or_else(|| t.strip_suffix("’s")).unwrap_or(t).trim_matches(|c: char| !c.is_alphanumeric());
            if !raw.contains('`') && !t.is_empty() && t.chars().all(char::is_alphanumeric) {
                let f = folded_name(t);
                if words.contains(&f) {
                    let lower = t.chars().next().is_some_and(char::is_lowercase);
                    let (prev, next) = (k.checked_sub(1).map(|j| bare(raws[j])), raws.get(k + 1).map(|n| bare(n)));
                    // "our Insights product", "Insights, our analytics product", "Lumen's own"
                    let own = prev.as_deref() == Some("our") || (tail.ends_with(',') && next.as_deref() == Some("our")) || (possessive && next.as_deref() == Some("own"));
                    if own || (space && possessive && !lower && k == 0) {
                        self.ours.insert(f.clone());
                    }
                    if own {
                        self.ours_said.insert(f.clone());
                    }
                    if lower {
                        *self.lower.entry(f).or_default() += 1;
                    } else if !starts {
                        *self.capital.entry(f).or_default() += 1;
                    }
                }
            }
            starts = ends;
        }
    }

    /// Whether `word` reads as somebody's name, never the business's own: written with a capital more often than in
    /// lower case, or never in lower case and in where `members` read (a schema, dataset, catalog or database) or in a row.
    fn names_someone<'a>(&self, word: &str, members: impl Iterator<Item = &'a crate::schema::TypeDef>, ont: &Ontology) -> bool {
        if self.ours.contains(word) {
            return false;
        }
        let (capital, lower) = (self.capital.get(word).copied().unwrap_or(0), self.lower.get(word).copied().unwrap_or(0));
        if capital > lower {
            return true;
        }
        if lower > 0 {
            return false;
        }
        let has = |text: &str| text.split(|c: char| !c.is_alphanumeric()).any(|x| !x.is_empty() && folded_name(x) == word);
        self.in_rows.contains(word)
            || members.filter_map(|t| t.source.as_ref()).any(|b| {
                b.table.rsplit_once('.').is_some_and(|(d, _)| has(d))
                    || ont.sources.get(&b.connection).is_some_and(|s| PLACE_KEYS.iter().any(|k| s.config.get(*k).and_then(|v| v.as_str()).is_some_and(has)))
            })
    }
}

/// Where a source says its tables are, in any warehouse's words (W195): BigQuery's dataset and project, Snowflake's
/// and Postgres's database and schema, Databricks's catalog.
const PLACE_KEYS: [&str; 5] = ["dataset", "project", "schema", "database", "catalog"];

/// " and their tables are in one place" or " and read one source" (W195): what the bound ones of some entities read,
/// when two or more are bound and every one reads the same. A place is the part of a table's name before its last
/// dot (a schema, a dataset), or else what the source says. A binding hidden from the caller says nothing.
fn read_together<'a>(ont: &Ontology, set: &crate::private::PrivateSet, ts: impl Iterator<Item = &'a crate::schema::TypeDef>) -> &'static str {
    let mut seen: Vec<(&str, Option<String>)> = Vec::new();
    for t in ts {
        let Some(b) = t.source.as_ref().filter(|b| ont.sources.contains_key(&b.connection) && !set.binding_hidden(&t.name)) else { continue };
        let dataset = match b.table.rsplit_once('.') {
            Some((d, _)) if !d.trim().is_empty() => Some(d.trim().to_string()),
            _ => ont.sources.get(&b.connection).and_then(|s| PLACE_KEYS.iter().find_map(|k| s.config.get(*k).and_then(|d| d.as_str()))).map(|d| d.trim().to_string()).filter(|d| !d.is_empty()),
        };
        seen.push((b.connection.as_str(), dataset));
    }
    if seen.len() < 2 || seen.iter().any(|s| s.0 != seen[0].0) {
        return "";
    }
    if seen[0].1.is_some() && seen.iter().all(|s| s.1 == seen[0].1) {
        " and their tables are in one place"
    } else {
        " and read one source"
    }
}

/// An entity that is still in use (not retired).
pub(crate) fn live(t: &crate::schema::TypeDef) -> bool {
    t.retired.is_none()
}

/// Fields and no key, its own or its parent's (`rows: kinds` parents have none of their own).
fn keyless(t: &crate::schema::TypeDef) -> bool {
    t.key_property().is_none() && !t.properties.is_empty() && !t.rows_are_kinds()
}

/// W171 and W173 on one entity.
fn entity_model(ont: &Ontology, t: &crate::schema::TypeDef, r: &mut Report) {
    if !live(t) {
        return;
    }
    // a kind of a keyless parent still in use: the parent's to fix, said once there
    let parent_says = t.parent.as_deref().and_then(|p| ont.type_(p)).is_some_and(|p| keyless(p) && live(p));
    if keyless(t) && !t.source.as_ref().is_some_and(|s| ont.sources.contains_key(&s.connection)) && !parent_says {
        r.warn_on(
            "W171",
            &t.file,
            ("entity", &t.name),
            format!("entity `{}` has fields and no key, so nothing says how one row is told apart from another, and no row can be looked up: mark the field that names one row `key: true`, or the fields whose values together name one row (`date` and `location` for a daily table). Never make one up: if no field names one row, tell the user", t.name),
        );
    }
    if t.source.is_none() && t.sample.is_none() && t.rows_of.is_none() && !t.rows_are_kinds() {
        let text = |n: &String, p: &crate::schema::PropertySpec, list: &[&str]| list.contains(&n.to_ascii_lowercase().as_str()) && p.normalize().kind.eq_ignore_ascii_case("string");
        let strong = t.local_properties().any(|(n, p)| text(n, p, &WHERE_FIELDS));
        let held: Vec<&String> = t.local_properties().filter(|(n, p)| text(n, p, &WHERE_FIELDS) || text(n, p, &WHERE_WORDS)).map(|(n, _)| n).collect();
        if strong || held.len() >= 2 {
            r.warn_on(
                "W173",
                &t.file,
                ("entity", &t.name),
                format!("entity `{}` keeps {} as text. This looks like where data lives: use a source and a binding. Name the system with `add_source` (`status: proposed` until someone confirms it) and bind each entity whose rows those are with `set_source` (one table per brand or region: a kind of the shared entity, `extends`, with its own source); then drop these fields, or the entity if that was all it held. Leave out any table nobody has named: `where_is` never finds a table written in a field", t.name, ticked_list(&held)),
            );
        }
    }
}

/// How a text that is really an open question starts (W175): "Open: …", "TBD", "To confirm …". A bare
/// "open" or "pending" is left alone: it is often a status a row really has.
const OPEN_STARTS: [&str; 14] = ["open:", "open.", "open -", "open –", "open questions", "open question", "tbd", "tbc", "to be confirmed", "to be decided", "to confirm", "to decide", "pending:", "unconfirmed:"];

/// Whether a text starts the way an open question kept as text does (W175). "To confirm …" and "To decide …"
/// count only as a question ("To confirm: …", "To confirm whether …"), never as an instruction ("To confirm
/// your booking, reply YES", 0.4.18 review).
pub fn reads_open(text: &str) -> bool {
    let t = text.trim().trim_start_matches(['\'', '"', '“', '‘']).trim_start().to_lowercase();
    OPEN_STARTS.iter().any(|m| {
        t.strip_prefix(m).is_some_and(|rest| {
            // "To confirm …", "Open questions …": a question only with a colon, a stop or "whether" after
            // "Open. Meta is a candidate, not a selection." (0.4.19): a stop, then words; a bare "Open." is a
            // status word, and "Open.ai" a name
            if *m == "open." {
                return rest.starts_with(char::is_whitespace) && !rest.trim().is_empty();
            }
            // "open: true", "Open: 9am to 5pm", "Open: Mon–Fri": a flag or opening hours, not a question (0.4.19)
            if m.starts_with("open") {
                let r = rest.trim_start().trim_start_matches([':', '-', '–']).trim_start();
                if ["true", "false", "yes", "no"].contains(&r.trim_end_matches('.')) || opening_hours(r) {
                    return false;
                }
            }
            if m.starts_with("to ") || m.starts_with("open question") {
                let r = rest.trim_start();
                rest.is_empty() || r.starts_with(':') || r.starts_with('.') || r.starts_with('-') || r.starts_with('–') || [" whether", " if ", " which", " who ", " what ", " when "].iter().any(|w| rest.starts_with(w))
            } else {
                rest.is_empty() || m.ends_with(':') || !rest.starts_with(|c: char| c.is_alphanumeric())
            }
        })
    })
}

/// Opening hours after "Open:" (0.4.19): a time ("9am", "09:00", "9–5"), 24/7, or a day ("Mon–Fri", "daily").
fn opening_hours(t: &str) -> bool {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    let re = RE.get_or_init(|| regex::Regex::new(r"(?i)^(\d{1,2}(:\d{2})?\s*(am|pm|h)\b|\d{1,2}:\d{2}|\d{1,2}\s*[-–]\s*\d{1,2}\b|24/7|24 hours|(mon|tues?|wed(nes)?|thu(rs?)?|fri|sat(ur)?|sun)(day)?\b\s*([-–,/]|\d|to\b|and\b|$)|(daily|weekdays|weekends)\s*(\d|from\b))").unwrap());
    re.is_match(t)
}

/// Column types a warehouse writes in capitals (W176): `reach INT64`, `frequency as FLOAT64`.
const COLUMN_TYPES: &str = "INT64|FLOAT64|NUMERIC|BIGNUMERIC|BOOL|BOOLEAN|STRING|BYTES|DATE|DATETIME|TIMESTAMP|INTEGER|BIGINT|SMALLINT|VARCHAR|DOUBLE|DECIMAL|FLOAT|JSON";

/// The columns a text names with their types (W176), each once, in the order written: ("reach", "INT64").
pub fn columns_in_text(text: &str) -> Vec<(String, String)> {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    let re = RE.get_or_init(|| regex::Regex::new(&format!(r"\b([a-z][a-z0-9_]*)\s+(?:as\s+|:\s*)?({})\b", COLUMN_TYPES)).unwrap());
    let mut out: Vec<(String, String)> = Vec::new();
    for c in re.captures_iter(text) {
        let name = c[1].to_string();
        // "a STRING", "the DATE": a word before a type is a column only when it is not an ordinary small word
        if matches!(name.as_str(), "a" | "an" | "the" | "as" | "and" | "or" | "of" | "is" | "are" | "be" | "in" | "to" | "per") {
            continue;
        }
        if !out.iter().any(|(n, _)| *n == name) {
            out.push((name, c[2].to_string()));
        }
    }
    out
}

/// W175 and W176 on one entity's inline rows (0.4.18).
/// - W175: a row keeps an open question as text ("Open: …", "TBD"). Text never reaches To settle, so
///   nobody is asked; an open question is a `decided:` entry with `status: open`.
/// - W176: a row (or the entity's description) lists columns with their types as text ("reach as
///   INT64"), and no entity has a field by that name. A column a table may have is a field of the
///   entity whose rows have it, optional unless `required: true`.
fn text_model(ont: &Ontology, t: &crate::schema::TypeDef, r: &mut Report, private: Option<&crate::private::PrivateSet>) {
    if !live(t) {
        return;
    }
    let kp = t.key_property();
    // a personal or restricted field's value is masked where rows are listed, so no warning quotes it (0.4.19 review),
    // nor names a row by it
    let masked: Vec<String> = crate::data::masked_in(ont, &t.name).iter().map(|f| f.to_lowercase()).collect();
    let is_masked = |f: &str| masked.contains(&f.to_lowercase());
    let row_name = |inst: &indexmap::IndexMap<String, serde_yaml::Value>| {
        let named = kp.as_ref().and_then(|k| inst.get(k).map(|v| (k.as_str(), v))).or_else(|| inst.get("id").map(|v| ("id", v))).or_else(|| inst.get("name").map(|v| ("name", v)));
        match named {
            Some((f, _)) if is_masked(f) => format!("#{}", t.instances.iter().position(|x| std::ptr::eq(x, inst)).map(|i| i + 1).unwrap_or(0)),
            Some((_, v)) => crate::ontology::yaml_words(v),
            None => "?".into(),
        }
    };
    let is_field = |name: &str| ont.types.values().any(|x| x.properties.keys().any(|k| k.eq_ignore_ascii_case(name)));
    let mut said_columns: Vec<String> = Vec::new();
    let columns = |text: &str, said: &mut Vec<String>| -> Vec<(String, String)> {
        // a text that types two columns or more lists columns; one typed word is prose ("sent as JSON", 0.4.18 review)
        let typed = columns_in_text(text);
        if typed.len() < 2 {
            return Vec::new();
        }
        let found: Vec<(String, String)> = typed.into_iter().filter(|(n, _)| !is_field(n) && !said.contains(n)).collect();
        said.extend(found.iter().map(|(n, _)| n.clone()));
        found
    };
    let shown = |text: &str| -> String {
        let one: String = text.trim().chars().take(60).collect();
        if text.trim().chars().count() > 60 { format!("{}…", one.trim_end()) } else { one }
    };
    let typed = |cols: &[(String, String)]| -> String {
        let t: Vec<String> = cols.iter().take(6).map(|(n, ty)| format!("`{}` ({})", n, ty)).collect();
        let more = if cols.len() > 6 { format!(" and {} more", cols.len() - 6) } else { String::new() };
        format!("{}{}", t.join(", "), more)
    };
    // the entities a text names, never a private one (a hint to a caller who may not see it would give it away)
    let hidden = std::cell::OnceCell::new();
    let named_entities = |text: &str| -> Vec<String> {
        let names: Vec<&String> = ont.types.keys().filter(|n| *n != &t.name && text.contains(n.as_str())).collect();
        if names.is_empty() {
            return Vec::new();
        }
        let set: &crate::private::PrivateSet = match private {
            Some(set) => set,
            None => hidden.get_or_init(|| crate::private::PrivateSet::of(ont)),
        };
        names.into_iter().filter(|n| !set.is_private(crate::private::Kind::Entity, n)).cloned().collect()
    };
    let in_words = |names: &[String]| if names.is_empty() { String::new() } else { format!(" (this text names {})", names.join(" and ")) };
    // an open question kept in a description (0.4.18): the entity's own, and each of its own fields' (never a
    // private field's), said once for the entity. "Pending:" and "Unconfirmed:" are left to rows: a field named
    // for them describes itself that way
    // a description that starts with its own name's word ("open": "Open: true while…") describes itself
    let open_desc = |text: &str, name: &str| {
        let t = text.trim().trim_start_matches(['\'', '"', '“', '‘']).trim_start().to_lowercase();
        let first: String = t.chars().take_while(|c| c.is_alphanumeric()).collect();
        let own = crate::ontology::snake(name).split('_').any(|w| !first.is_empty() && w == first);
        reads_open(text) && !own && !t.starts_with("pending") && !t.starts_with("unconfirmed")
    };
    let mut said_open: Vec<String> = Vec::new();
    if open_desc(&t.description, &t.name) {
        said_open.push(format!("its description (\"{}\")", shown(&t.description)));
    }
    for (k, spec) in t.own_properties() {
        let d = spec.normalize().description;
        if open_desc(&d, k) && !private.is_some_and(|set| set.is_private(crate::private::Kind::Field, &format!("{}.{}", t.name, k))) {
            said_open.push(format!("`{}`'s description (\"{}\")", k, shown(&d)));
        }
    }
    if !said_open.is_empty() {
        let more = if said_open.len() > 6 { format!(" and {} more", said_open.len() - 6) } else { String::new() };
        r.warn_on("W175", &t.file, ("entity", &t.name), format!("entity `{}` keeps {} as text in {}{}. Text never reaches To settle, so nobody is asked: say in a description only what is known, and ask the question as a `decided:` entry, `status: open`, on the entity or the field", t.name, if said_open.len() == 1 { "an open question" } else { "open questions" }, said_open.iter().take(6).cloned().collect::<Vec<_>>().join(", "), more));
    }
    let desc_cols = columns(&t.description, &mut said_columns);
    if !desc_cols.is_empty() {
        r.warn_on("W176", &t.file, ("entity", &t.name), format!("entity `{}`'s description lists columns with their types as text: {}. A column a table may have is a field of the entity whose rows have it{}, even when only some tables have it: a field is optional unless `required: true`", t.name, typed(&desc_cols), in_words(&named_entities(&t.description))));
    }
    // worked out once for the rows (0.4.19 review): the fields typed as one of a few values, and the text fields
    // whose rows repeat a few short values, a category whatever its name ("Done", "Out of scope", "Out of scope"):
    // W182 asks about neither, whose words are their own
    let enum_fields: Vec<&String> = t.properties.iter().filter(|(_, p)| p.normalize().kind == "enum").map(|(k, _)| k).collect();
    let categorical: Vec<String> = t.properties.keys().filter(|k| few_repeated(t.instances.iter().filter_map(|i| match i.get(*k) { Some(serde_yaml::Value::String(v)) if !v.trim().is_empty() => Some(v.trim()), _ => None }).collect())).cloned().collect();
    for inst in &t.instances {
        let mut filler: Vec<(String, String)> = Vec::new();
        let mut open: Vec<(String, String)> = Vec::new();
        let mut cols: Vec<(String, String)> = Vec::new();
        let mut names: Vec<String> = Vec::new();
        // a row of statuses whose key is itself one of the words ("pending": "Pending: payment authorised")
        // or a row of a status table keyed otherwise, whose name is the bare word (`stage_id: 1, name: Open`, 0.4.19);
        // a bare word in any other field (`status: open`) is a value, never a reason to pass the row's notes
        let is_word = |w: &str| OPEN_STARTS.iter().any(|m| m.trim_end_matches([':', '.']) == w.trim().trim_end_matches('.').to_lowercase());
        let row_is_a_word = kp.as_ref().and_then(|k| inst.get(k)).map(crate::ontology::yaml_words).is_some_and(|w| reads_open(&w.replace(['_', '-'], " ")) || is_word(&w))
            || ["name", "label", "id", "title"].iter().any(|k| matches!(inst.get(*k), Some(serde_yaml::Value::String(t)) if is_word(t)));
        // a row of a table of reasons, keyed or named "n/a", "out of scope": its fields say what it is (W182)
        let row_is_filler = kp.as_ref().and_then(|k| inst.get(k)).into_iter().chain(["name", "label", "title"].iter().filter_map(|k| inst.get(*k))).any(|v| matches!(v, serde_yaml::Value::String(t) if says_not_applicable(t) || matches!(t.trim().to_lowercase().as_str(), "na" | "n/a" | "oos")));
        for (k, v) in inst {
            if k == "decided" || kp.as_deref() == Some(k.as_str()) {
                continue;
            }
            // a private field's value is never quoted in a warning anyone may read (0.4.18 review)
            if private.is_some_and(|set| set.is_private(crate::private::Kind::Field, &format!("{}.{}", t.name, k))) {
                continue;
            }
            let serde_yaml::Value::String(s) = v else { continue };
            if reads_open(s) && !row_is_a_word {
                open.push((k.clone(), shown(s)));
            }
            // W182 (0.4.19): a text field filled with "this doesn't apply" instead of left empty; never a field typed
            // as one of a few values, whose words are its own ("Not started"), and never a masked one (0.4.19 review)
            // nor a row's own name (a reference table of reasons: `label: Not applicable`), a note whose words are the
            // fact itself ("Out of scope for the 2026 audit; Finance covers it"), or a field that must be filled
            let typed_as_words = enum_fields.contains(&k) || categorical.contains(k);
            let own_words = matches!(k.to_lowercase().as_str(), "name" | "label" | "title" | "notes" | "note" | "comment" | "comments" | "remarks" | "description" | "reason" | "rationale" | "explanation");
            let required = t.properties.get(k).is_some_and(|p| p.normalize().required);
            if !typed_as_words && !own_words && !required && !row_is_filler && !is_masked(k) && says_not_applicable(s) {
                filler.push((k.clone(), shown(s)));
            }
            let found = columns(s, &mut said_columns);
            if !found.is_empty() {
                for n in named_entities(s) {
                    if !names.contains(&n) {
                        names.push(n);
                    }
                }
                cols.extend(found);
            }
        }
        let row = row_name(inst);
        if !open.is_empty() {
            let list: Vec<String> = open.iter().take(6).map(|(k, s)| format!("`{}` (\"{}\")", k, s)).collect();
            let more = if open.len() > 6 { format!(" and {} more", open.len() - 6) } else { String::new() };
            r.warn_on("W175", &t.file, ("entity", &t.name), format!("row `{}` of `{}` keeps {} as text: {}{}. Text never reaches To settle, so nobody is asked: make each an open question on the row (a `decided:` entry, `status: open`), and keep in the field only what is known", row, t.name, if open.len() == 1 { "an open question" } else { "open questions" }, list.join(", "), more));
        }
        if !cols.is_empty() {
            r.warn_on("W176", &t.file, ("entity", &t.name), format!("row `{}` of `{}` lists columns with their types as text: {}. A column a table may have is a field of the entity whose rows have it{}, even when only some tables have it: a field is optional unless `required: true`", row, t.name, typed(&cols), in_words(&names)));
        }
        if !filler.is_empty() {
            let list: Vec<String> = filler.iter().take(6).map(|(k, s)| format!("`{}` (\"{}\")", k, s)).collect();
            let more = if filler.len() > 6 { format!(" and {} more", filler.len() - 6) } else { String::new() };
            r.warn_on("W182", &t.file, ("entity", &t.name), format!("row `{}` of `{}` fills {} with text saying {} apply: {}{}. A field that doesn't apply is left empty (it is optional unless `required: true`); if why matters, say it once in a decision on the row", row, t.name, if filler.len() == 1 { "a field" } else { "fields" }, if filler.len() == 1 { "it doesn't" } else { "they don't" }, list.join(", "), more));
        }
    }
    // W183 (0.4.19): a typed value declared as plain text, read from the rows themselves: a field named for a date
    // whose every value is a date, or a status, priority, stage or kind field whose rows repeat a few short values
    let mut typed_as_text: Vec<String> = Vec::new();
    for (k, spec) in t.own_properties() {
        let p = spec.normalize();
        if p.kind != "string" || p.key || private.is_some_and(|set| set.is_private(crate::private::Kind::Field, &format!("{}.{}", t.name, k))) {
            continue;
        }
        // a masked field's values are never listed (0.4.19 review): a fix would copy them into its definition
        let hidden = is_masked(k);
        // a field someone said is text on purpose (a decision on it), or that waits on a real question, is left alone;
        // an AI's own rule saved as an open entry ("Keep status as open text because …", W184) says nobody chose
        // anything, so it quiets nothing (0.4.21)
        if p.decided.iter().any(|d| !(d.status_word() == "open" && !d.private && crate::decisions::reads_as_rule(&d.statement))) {
            continue;
        }
        // filler ("N/A") and open questions ("TBD") are no values: W182 and W175 ask about them, and an enum would
        // make them for good (0.4.19 review)
        let values: Vec<&str> = t.instances.iter().filter_map(|i| match i.get(k) { Some(serde_yaml::Value::String(v)) if !v.trim().is_empty() && !says_not_applicable(v) && !reads_open(v) => Some(v.trim()), _ => None }).collect();
        if values.is_empty() {
            continue;
        }
        let low = k.to_lowercase();
        let dated = low == "date" || low.ends_with("_date") || low.ends_with("_on");
        if dated && values.iter().all(|v| chrono::NaiveDate::parse_from_str(v, "%Y-%m-%d").is_ok()) {
            typed_as_text.push(format!("`{}` (dates: `type: date`)", k));
            continue;
        }
        let few = ["status", "priority", "stage", "kind"].iter().any(|w| low == *w || low.ends_with(&format!("_{}", w)));
        if !few || hidden || !few_repeated(values.clone()) {
            continue;
        }
        // each value as the rows write it ("High" and "high" are two), in a fixed order, so a new row with a value
        // already there doesn't make it read as a new warning
        let mut distinct: Vec<&str> = Vec::new();
        for v in &values {
            if !distinct.contains(v) {
                distinct.push(v);
            }
        }
        distinct.sort_by_key(|v| (v.to_lowercase(), v.to_string()));
        let yaml: Vec<String> = distinct.iter().map(|v| crate::people::yaml_scalar(v)).collect();
        typed_as_text.push(format!("`{}` ({}: `type: enum`, `values: [{}]`)", k, distinct.join(", "), yaml.join(", ")));
    }
    if !typed_as_text.is_empty() {
        r.warn_on("W183", &t.file, ("entity", &t.name), format!("entity `{}` declares as plain text what its rows hold as typed values: {}. A typed field lets a check and an agent read it as what it is", t.name, typed_as_text.join(", ")));
    }
}

/// Whether a column's values are a few short ones that repeat (W182, W183): four values or more, each four words and
/// thirty characters at most, eight distinct at most, and each twice on average ("open, open, closed" is not yet a
/// list). Stops counting past eight distinct, so a long column costs one pass.
fn few_repeated(values: Vec<&str>) -> bool {
    if values.len() < 4 || !values.iter().all(|v| v.chars().count() <= 30 && v.split_whitespace().count() <= 4) {
        return false;
    }
    let mut distinct: Vec<&str> = Vec::new();
    for v in &values {
        if !distinct.contains(v) {
            distinct.push(v);
            if distinct.len() > 8 {
                return false;
            }
        }
    }
    distinct.len() * 2 <= values.len()
}

/// Whether a text says the field doesn't apply (W182): "Not in scope for this record", "Not applicable", "N/A",
/// "Does not apply", "No partner feed established". A text that says what something is never does.
pub fn says_not_applicable(text: &str) -> bool {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    let re = RE.get_or_init(|| regex::Regex::new(r"(?i)^(not in scope|out of scope|not applicable|not relevant|does not apply|doesn['’]?t apply|n/a\b|no\s+\w[^.;:,]{0,80}\bestablished\b)").unwrap());
    let t = text.trim().trim_start_matches(['\'', '"', '“', '‘']).trim_start();
    // "No outages since the feed was established": a fact about time, not a field left unanswered
    if t.to_lowercase().starts_with("no ") && [" since ", " after ", " when ", " before "].iter().any(|w| t.to_lowercase().contains(w)) {
        return false;
    }
    re.is_match(t)
}

/// W172 on one link.
fn link_model(ont: &Ontology, rel: &crate::ontology::Relationship, r: &mut Report) {
    if rel.retired.is_some() {
        return;
    }
    let (Some(from), Some(to)) = (ont.type_(&rel.from), ont.type_(&rel.to)) else { return };
    if rel.via.is_some() || rel.source.is_some() || rel.resolved.is_some() || !live(from) || !live(to) {
        return;
    }
    if guarded_same_keys(ont, rel).is_some() || named_by_key(ont, rel) {
        return;
    }
    r.warn_on(
        "W172",
        &rel.file,
        ("entity", &rel.from),
        format!("link `{}` joins {} to {}, but no field says which rows go together (a row's own key doesn't count). If no row of one names a row of the other, drop the link. Otherwise say which field, on either end, holds the other end's key (`via: <field>`), give the link its own table (`source:` with `from_key` and `to_key`), or write `resolved: elsewhere` and say in its description where the pairs are kept", rel.qualified(), rel.from, rel.to),
    );
}

/// The warnings still open on one entity, as `describe` and `where_is` say them (0.4.15): no key (W103 on
/// a bound one, W171), where data lives held as text (W173), and each of its links nothing connects
/// (W172). Worked out for this entity alone, so it costs nothing on a large space.
pub fn open_on_entity(ont: &Ontology, name: &str) -> Vec<Diag> {
    let mut r = Report::default();
    let Some(t) = ont.type_(name) else { return r.diags };
    if live(t) && t.key_property().is_none() && t.source.as_ref().is_some_and(|s| ont.sources.contains_key(&s.connection)) {
        r.warn_on("W103", &t.file, ("entity", &t.name), format!("type `{}` is bound to data but no property has `key: true`", t.name));
    }
    entity_model(ont, t, &mut r);
    let private = (!t.instances.is_empty() || t.own_properties().any(|(_, p)| reads_open(&p.normalize().description))).then(|| crate::private::PrivateSet::of(ont));
    text_model(ont, t, &mut r, private.as_ref());
    for rel in ont.relationships.iter().filter(|rel| rel.from == t.name) {
        link_model(ont, rel, &mut r);
    }
    r.diags
}

/// The warning still open on one link (W172), as `describe` says it.
pub fn open_on_link(ont: &Ontology, rel: &crate::ontology::Relationship) -> Vec<Diag> {
    let mut r = Report::default();
    link_model(ont, rel, &mut r);
    r.diags
}

/// W103 (a bound entity with no key) and W171 to W173 across the whole space: what `summary` counts and
/// what a propose answer names as still there elsewhere (0.4.15). Linear in the space.
pub fn open_in_model(ont: &Ontology) -> Vec<Diag> {
    let mut r = Report::default();
    for t in ont.types.values().filter(|t| live(t) && t.key_property().is_none() && t.source.as_ref().is_some_and(|s| ont.sources.contains_key(&s.connection))) {
        r.warn_on("W103", &t.file, ("entity", &t.name), format!("type `{}` is bound to data but no property has `key: true`", t.name));
    }
    modelling_checks(ont, &mut r);
    r.diags
}

/// Whether a warning is one an agent can fix from what it was told, so a propose answer names it as
/// still there in what it touched (0.4.15): no key, a link that doesn't say how its rows meet, where data
/// lives in text fields, an entity with no description. Not one only a person acts on (a review date,
/// a preview, a grade to give again).
/// What a warning is, to tell whether a change fixed it (0.4.19): its code and the one item it is about, or its
/// words when it names none. A partly fixed warning on the same item is still there ("Open:" twice, one fixed).
pub fn warning_key(d: &Diag) -> String {
    match &d.subject {
        Some(s) => format!("{}|{}|{}", d.code, s.kind, s.name),
        None => format!("{}|{}", d.code, d.message),
    }
}

/// Whether two checks say the same thing. W199's words count the space's sources, so adding one changes them: it goes by
/// what it is about (0.4.38).
pub fn same(a: &Diag, b: &Diag) -> bool {
    a.code == b.code && (a.message == b.message || (a.code == "W199" && a.subject.is_some() && warning_key(a) == warning_key(b)))
}

/// Per warning key, how many `before` has that `after` doesn't (fixed) and how many both have (left).
pub fn warnings_fixed_and_left(before: &Report, after: &Report) -> (Vec<&'static str>, usize) {
    let mut a: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for d in after.diags.iter().filter(|d| d.level == Level::Warning) {
        *a.entry(warning_key(d)).or_default() += 1;
    }
    let (mut fixed, mut left) = (Vec::new(), 0);
    for d in before.diags.iter().filter(|d| d.level == Level::Warning) {
        match a.get_mut(&warning_key(d)) {
            Some(n) if *n > 0 => {
                *n -= 1;
                left += 1;
            }
            _ => fixed.push(d.code),
        }
    }
    (fixed, left)
}

pub fn agent_fixes(d: &Diag) -> bool {
    matches!(d.code, "W103" | "W171" | "W172" | "W173" | "W175" | "W176" | "W181" | "W182" | "W183" | "W184" | "W187" | "W188" | "W189" | "W190" | "W192" | "W193" | "W194" | "W199") || (d.code == "W101" && d.subject.as_ref().is_some_and(|s| s.kind == "entity"))
}

/// How to fix a warning, in plain words for an agent (0.4.15): the change in the file first, then the
/// op that makes it, and never by making up what nobody said.
pub fn fix_for(d: &Diag) -> Option<String> {
    if let Some(fix) = crate::questions::fix_for(d) {
        return Some(fix);
    }
    let name = d.subject.as_ref().map(|s| s.name.as_str()).unwrap_or("the entity");
    Some(match d.code {
        "W182" => format!("Leave those fields empty: send {}'s file without them in that row, or propose_patch `set_row {{type: {}, key, set: {{field: null}}}}`; a field that is not a key may be empty unless `required: true`. If the text means not known rather than doesn't apply, ask it as an open question on the row (a `decided:` entry, `status: open`) instead. If someone decided it doesn't apply, keep that as a decision on the row, already made (`status: decided`), with the `by` and `source` you were told; if nobody said it, just leave the field empty.", name, name),
        "W183" => format!("For a date: give the field `type: date` in {}'s file. For a few values: `type: enum` says these are all its values, so declare it only if you were told the list is complete, with `values:` written exactly as the warning lists them (each row's value as it is). If you were not told, ask the user now. If they say it stays text, keep `string`, say why in the field's description, and record their choice as a decision on the field that is already made: no `status` (or `status: decided`), `by` the person who said it, `at` today. Never `status: open` for a reason or a choice: open is only for a question a person still has to answer. If you can't ask now, leave the field as it is and ask one real question on it (\"Are these all the values it can have?\", `status: open`). Send the file with propose_change.", name),
        "W184" => "If it is a rule for how to record or read something, add it to the description of the entity or field it is about (propose_patch `set_type_description` or `set_property_description`) and take the entry out of `decided:` (send the file without it). If a person chose it, keep it and make it `status: decided`, with `by` the person and `at` the day: propose_patch `set_decision_status {kind, name, field | link | row, decision (its `id`, or the day it was made, with `statement` when several were made that day), status: decided, by, at}`. If you do need an answer, write it as the question, ending in \"?\". Never name a person who didn't choose it. Send the fix with `replaces` when it is your own suggestion.".to_string(),
        "W181" => "In that decision, set `by` to the person or team who said or decided it. When nobody is named: for a fact you were told, the user you work for; for a rule or a choice nobody made, there is no decision: say it in the description and take the entry out (W184). Keep the document, form or company in `source` (send the file again with propose_change). Only who you were told: if you don't know, leave it and tell the user.".to_string(),
        "W171" | "W103" => format!("Mark the field, or the fields together, that name one row `key: true`: in {}'s file, or propose_patch `set_key {{type: {}, key: [fields]}}`. Only fields you were told; if none names one row, leave it and tell the user.", name, name),
        "W172" => "If no row of one names a row of the other (one only follows the other's rules), drop the link: send the entity's file without it, and say what it follows in the description. If a field on either end holds the other end's key, name it: `via: <field>` (or propose_patch `set_relationship_via {type, relationship, via}`). Write `resolved: elsewhere` only when the pairs are kept somewhere a check can't read, and say where in the description. Never add a field to make a link fit.".to_string(),
        "W173" => "Name the system as a source (propose_patch `add_source`, `status: proposed` until someone confirms it). Bind an entity with `set_source` only where someone named the table; otherwise leave the binding out and ask with a `decided:` entry, `status: open`. Then send the entity's file without those fields; if nothing is left in it, tell the user it can go.".to_string(),
        "W175" if d.message.starts_with("entity ") => format!("Say in the description only what is known (propose_patch `set_type_description` or `set_property_description`), and ask the question as an open decision: propose_patch `add_decision {{kind: entity, name: {}, field (when it is about one), decided: {{by, at, source, statement: the question, status: open}}}}`. It waits in To settle until someone answers it. Only what you were told: if you don't know who asked it or where, leave it and tell the user.", name),
        "W175" => format!("Write each as an open question on the row: propose_patch `set_row {{type: {}, key, set: {{field: what is known, or empty}}, decided: {{by, at, source, statement: the question, status: open}}}}`. It waits in To settle until someone answers it; the decision that answers it says `supersedes` (the question's `id`, or the date it was asked).", name),
        "W176" => "Add each column the text types, those written together too (\"impressions and reach as INT64\" is two), to the entity whose rows have it: propose_patch `add_property {type, property, datatype, description}` (INT64 is integer, FLOAT64 and NUMERIC are number). A field that is not a key may be empty unless `required: true`, so a column only some tables have is still a field: say in its description when it is empty (\"only when the platform reports it; empty otherwise\") and anything a reader must not do with it. Then take the column list out of the text. Only columns you were told about; if no entity here has those rows, ask with an open decision.".to_string(),
        "W186" => "Say how the join is known. If the warehouse declares it, or you counted it with your own login, say so in the link's description (propose_patch `set_relationship_description`: \"Declared in BigQuery as a foreign key\", or \"Counted on 2026-12-16: 48,210 rows, 0 unmatched\"). If nobody knows yet, ask it as an open question on the link (`add_decision {kind: entity, name, link, decided: {by: the user, at, status: open, statement: the question, source: {kind: schema}}}`: `kind: schema` shows it as not checked until someone answers it). Better: send the tables with `learn_schema`, which drafts the joins and says how each is known.".to_string(),
        "W185" => "A question you raise is `by` the person you work for: send it again with that `by` (and `replaces`). If a person or team by that name asked it, leave it as it is and tell the user why.".to_string(),
        "W177" => "If your decision answers the open question, add `supersedes` to it (the question's `id`, or the date it was asked, as this warning says): the question then leaves To settle. If only part is answered, also add a new open question with what is left. If it answers nothing, leave the question as it is.".to_string(),
        "W178" => "If what the source says is no longer true, change it in the same suggestion: propose_patch `set_source_info {connection, status, description}` (status `planned`: agreed but not set up yet; `live`: in use). If it is still true, leave it.".to_string(),
        "W180" if d.message.starts_with("link ") => "Use the link already there, or change it (`set_relationship_via`, `set_relationship_description`). Add a second one only when its rows meet through another field (its own `via:`), and say each one's role in its description.".to_string(),
        "W180" => "Read the one already there (`describe`). If it is the same thing, add to it instead: fields with `add_property`, rows with `set_row`, a link with `add_relationship`, and leave the new one out. If it is a kind of it, say `extends`. If it is different, say how in its description.".to_string(),
        "W179" => "Check each fact is in what the link shows. A fact you learned in an email, a call or a chat cites that (`source: {kind: gmail, ref}`), or both (`source: [{…}, {…}]`): never a link that doesn't say it. If you can't open the link, ask the user where each fact came from; never guess.".to_string(),
        "W194" => "If you wrote this description in this suggestion, shorten it. If a person wrote it, leave it as it is unless you were asked to change it, and tell the user it is long. Either way, when you change it: say what it is in a paragraph (propose_patch `set_type_description`, `set_property_description` or `set_relationship_description`, 2,000 characters at most), keep the thread or the document behind a link in it, and save what was decided as a decision (`add_decision`). Never cut a person's words short to make it fit.".to_string(),
        "W197" => "If you wrote it in this save, fix it now; if a person wrote it, tell the user first. Take the name out of the shared shape (set_type_description, or set_property_description on the shape's own field) with words true of every kind, and put what is that customer's (or brand's) own in its kinds' own descriptions (set_type_description on a kind) or a decision on them (add_decision). When the shape comes from a base, send the change with `space: <that base>`. If the word is the business's own, a brand's or a product's, leave it.".to_string(),
        "W200" => "Nothing is shown that shouldn't be; ask the user whose values are to be closed. Every one of the parent's: mark the field there too (propose_patch `set_private {kind: field, name: <the parent>, field, on: true}`, or the parent's file with the same `sensitivity:` on it), and this warning goes. Only the kind's: leave it as it is.".to_string(),
        "W198" => "Ask the user whether each person can sign in to it as themselves. If so, set `sign_in: each_person` in the source's file, or propose_patch `set_source_info {connection, sign_in: each_person}`. If not, leave it: it is a warning, and it stays.".to_string(),
        // its own rows' table, in its description: the entity stays
        "W199" if d.message.contains("'s description says its rows are in") => format!("Connect it: propose_patch `set_source {{type: {}, connection, table}}` with the table its description names, and the source that table is on; when the source is not here yet, `add_source` first (`status: proposed` until someone confirms it). If its rows are not there, say so in the description (`set_type_description`). Only a table somebody named: if you are not sure it is that one, ask the user.", name),
        "W199" => format!("Send propose_patch with `ops`: one `add_source` for each system the note names (`connection`: a short name for it, `kind`, `description`; a sheet or a file has a source too; `status: proposed` until someone confirms it), then one `set_source {{type, connection, table}}` for each entity whose table the user or the note named, making the entity first if it is not here. Ask the user which table holds what when nobody said, in one question; never invent a table. Leave {} as it is in this change: whether it goes, once the sources say all of it, is for the user to say.", name),
        "W196" => "Ask the user first. Put what each row adds on the entity whose table it names (set_type_description, add_decision, record_check for a check that was run); then, when nothing else reads it, retire the catalog entity (set_retired) or take it out. Never delete the rows before what they add is kept somewhere".to_string(),
        "W195" => "Tell the user what you saw and suggest a layout; change nothing unless they agree. When each customer reads its own data (or must never see another's): one internal space for the business's own side; a shared base for what every customer has in common, its entities named for what they are (`Orders`, not `AcmeOrders`), with where a customer's tables are (its schema, dataset, catalog or database) written `{{customer_tables}}` in each binding's table, and declared once in the base's `ontology.yaml` with a `default:` that names no customer, as every pack does (`params: { customer_tables: { description: …, default: \"<customer_tables>\" } }`), so the base still validates alone; and one space per customer that builds on the base (`uses: [{ space: <base> }]` and its own `params: { customer_tables: … }` in its `ontology.yaml`), holding only that customer's bindings and specifics. Once they agree, send propose_patch `split_space {new_space, names: [{kind, name}]}` for a new space, or `move {names, to}` to one already there; each waits for a person. Never an add in one space and a delete in another. When the business reads them side by side and no customer reads its own: keep one space, and make each customer's table a kind of one shared entity (`extends`, each with its own source). When they are kinds already, ask the user whether that customer will read its own definitions: if so, `split_space` with `as_base: true` moves the shared entities into a new base that customer's space builds on, in one change, once what moves (with its guardrails, words, sources and tables) names no customer; if not, leave them. If they say these belong where they are (the business's own, a product, a team, or one space on purpose), leave them, and don't ask again in this conversation.".to_string(),
        "W101" if d.subject.as_ref().is_some_and(|s| s.kind == "entity") => format!("Say what one {} is: a `description:` in its file, or propose_patch `set_type_description {{type: {}, text}}`.", name, name),
        "W101" => "Say what it is: a `description:` in its file.".to_string(),
        _ => return None,
    })
}

fn binding_checks(ont: &Ontology, r: &mut Report) {
    use crate::schema::{Convert, CONVERT_WORDS};
    let span_re = regex::Regex::new(r"^\d+(\.\d+)?(d|h|m|s)$").unwrap();
    for t in ont.types.values() {
        let mut converts: Vec<(&str, &indexmap::IndexMap<String, Convert>)> = Vec::new();
        if let Some(b) = &t.source {
            converts.push(("its binding", &b.convert));
        }
        if let Some(b) = &t.sample {
            converts.push(("its sample", &b.convert));
        }
        for (i, c) in t.copies.iter().enumerate() {
            let which = format!("copy {} (`{}`)", i + 1, c.connection);
            if !ont.sources.contains_key(&c.connection) {
                r.err_on("E035", &t.file, ("entity", &t.name), format!("{}: {} names no source here; declare it under sources/", t.name, which));
            }
            if c.key.trim().is_empty() && t.key_property().is_some() && c.tool.is_empty() {
                r.warn_on("W149", &t.file, ("entity", &t.name), format!("{}: {} says no `key`, so its rows can't be matched to the record's", t.name, which));
            }
            if let Some(l) = c.lag.as_deref().filter(|l| !span_re.is_match(l.trim())) {
                r.warn_on("W149", &t.file, ("entity", &t.name), format!("{}: {}'s `lag: {}` is not a span like 1h or 1d", t.name, which, l));
            }
            if let Some(a) = c.authority.as_deref().filter(|a| !a.trim().eq_ignore_ascii_case("copy")) {
                r.warn_on("W149", &t.file, ("entity", &t.name), format!("{}: {} says `authority: {}`; a copy is `copy`, and `source:` stays the record", t.name, which, a));
            }
        }
        let copy_converts: Vec<(String, &indexmap::IndexMap<String, Convert>)> = t.copies.iter().enumerate().map(|(i, c)| (format!("copy {}", i + 1), &c.convert)).collect();
        for (which, conv) in converts.iter().map(|(w, c)| (w.to_string(), *c)).chain(copy_converts) {
            for (f, c) in conv {
                if !t.properties.keys().any(|p| p.eq_ignore_ascii_case(f)) {
                    r.err_on("E035", &t.file, ("entity", &t.name), format!("{}: {} converts `{}`, which is not one of its fields", t.name, which, f));
                }
                match c {
                    Convert::Word(w) if !CONVERT_WORDS.contains(&w.as_str()) => r.err_on("E035", &t.file, ("entity", &t.name), format!("{}: {} converts `{}` by `{}`; Lorefile knows {} and `{{ divide_by: n }}`", t.name, which, f, w, CONVERT_WORDS.join(", "))),
                    Convert::Divide { divide_by } if !Convert::divisor_ok(*divide_by) => r.err_on("E035", &t.file, ("entity", &t.name), format!("{}: {} divides `{}` by {}; a divisor is a finite number above 0, and until it is, `{}` reads as null, and every rule that names it, and every `sql:` that reads it or {}'s rows, answers unknown", t.name, which, f, divide_by, f, t.name)),
                    _ => {}
                }
            }
        }
        // a composite key: the binding names one column per key field
        if let Some(b) = t.source.as_ref().filter(|b| b.key.contains(',')) {
            let (cols, fields) = (b.key_columns(), t.key_properties());
            if cols.len() != fields.len() {
                r.warn_on("W149", &t.file, ("entity", &t.name), format!("{}: its binding's key names {} columns ({}) and it has {} key fields ({}): mark one field `key: true` per column", t.name, cols.len(), cols.join(", "), fields.len(), if fields.is_empty() { "none".to_string() } else { fields.join(", ") }));
            }
        }
        // W152: an inline row holding a personal or restricted value: everyone who opens the space
        // reads it, and exports leave it out
        let masked = if t.instances.is_empty() { Vec::new() } else { crate::data::masked_in(ont, &t.name) };
        if !masked.is_empty() {
            let held: Vec<&String> = masked.iter().filter(|f| t.instances.iter().any(|row| row.iter().any(|(k, v)| k.eq_ignore_ascii_case(f) && !v.is_null()))).collect();
            if !held.is_empty() {
                r.warn_on("W152", &t.file, ("entity", &t.name), format!("{}'s inline rows hold values of {}, marked personal or restricted: everyone who opens the space reads them, and exports leave them out; keep such rows in a source", t.name, held.iter().map(|f| format!("`{}`", f)).collect::<Vec<_>>().join(", ")));
            }
        }
        if let Some(rows) = &t.rows {
            if !t.rows_are_kinds() {
                r.warn_on("W149", &t.file, ("entity", &t.name), format!("{}: `rows: {}` is not a word Lorefile knows; `rows: kinds` says its rows are its kinds'", t.name, rows));
            } else if t.source.is_some() || t.sample.is_some() {
                r.err_on("E035", &t.file, ("entity", &t.name), format!("{} says `rows: kinds` and has rows of its own (`source:` or `sample:`); keep one", t.name));
            } else if !ont.types.values().any(|k| k.parent.as_deref() == Some(t.name.as_str()) && !k.is_where_kind() && (k.rows_binding().is_some() || !k.instances.is_empty())) {
                r.warn_on("W149", &t.file, ("entity", &t.name), format!("{} says `rows: kinds`, and none of its kinds has rows yet", t.name));
            }
        }
    }
    for rel in &ont.relationships {
        let Some(res) = rel.resolved.as_deref() else { continue };
        if !crate::schema::RESOLVED_WORDS.iter().any(|w| res.trim().eq_ignore_ascii_case(w)) {
            r.warn_on("W149", &rel.file, ("entity", &rel.from), format!("link `{}` says `resolved: {}`; the word is `elsewhere`", rel.qualified(), res));
        } else if rel.via.is_some() || rel.source.is_some() {
            r.warn_on("W149", &rel.file, ("entity", &rel.from), format!("link `{}` is resolved elsewhere and also says how it is resolved here (`via:` or a table of its own); keep one", rel.qualified()));
        }
    }
}

/// The names a rule reads, as E040 says them: `order.total` where a field is read off a name, the
/// bare name otherwise; why it doesn't parse when it doesn't.
pub fn rule_reads(rule: &str) -> Result<Vec<String>, String> {
    let p = rules::compile(rule)?;
    let fields = rules::field_reads(&p);
    Ok(rules::variables_of(&p)
        .into_iter()
        .flat_map(|v| {
            let off: Vec<String> = fields.iter().filter(|(n, _)| *n == v).map(|(n, f)| format!("{}.{}", n, f)).collect();
            if off.is_empty() { vec![v] } else { off }
        })
        .collect())
}

/// E040, W159, W160 (format 5, part A): an action's `approvals:` (a `when` that doesn't parse or
/// reads something other than its inputs, an entry with no `by`, `nobody` beside a name, more than
/// 20 entries; no "otherwise"; a `by` that reads as a sentence, an address or an agent) and its
/// `may_be_called_by:`, and a function's own `may_be_called_by:`.
fn approval_checks(ont: &Ontology, r: &mut Report) {
    for a in ont.actions.values() {
        let inputs: Vec<String> = a.inputs.keys().cloned().collect();
        for (code, msg) in crate::approvals::problems(a, &inputs, rule_reads) {
            if code.starts_with('E') {
                r.err_on(code, &a.file, ("action", &a.name), msg);
            } else {
                r.warn_on(code, &a.file, ("action", &a.name), msg);
            }
        }
    }
    for f in ont.functions.values() {
        for (code, msg) in crate::approvals::caller_list_problems(&f.name, &f.may_be_called_by) {
            if code.starts_with('E') {
                r.err_on(code, &f.file, ("function", &f.name), msg);
            } else {
                r.warn_on(code, &f.file, ("function", &f.name), msg);
            }
        }
    }
}

fn does_checks(ont: &Ontology, r: &mut Report) {
    for a in ont.actions.values() {
        let steps = match a.does_steps() {
            Ok(s) => s,
            Err(e) => {
                r.err_on("E031", &a.file, ("action", &a.name), format!("action `{}`: {}", a.name, e));
                continue;
            }
        };
        let takes = |ty: &str| {
            let mut names: Vec<String> = a.input_entities().into_iter().filter(|(_, t)| ont.type_(t).map(|x| ont.is_a(&x.name, ty) || ont.is_a(ty, &x.name)).unwrap_or(false)).map(|(n, _)| n).collect();
            names.dedup();
            names
        };
        for st in &steps {
            let Some(f) = ont.functions.get(&st.function) else {
                let near = crate::ontology::nearest(&st.function, ont.functions.keys().map(|k| k.as_str()), 3);
                r.err_on("E031", &a.file, ("action", &a.name), format!("action `{}` does `{}`, and there is no function `{}`{}", a.name, st.function, st.function, if near.is_empty() { String::new() } else { format!(" (did you mean {}?)", near.join(", ")) }));
                continue;
            };
            if !st.when.is_empty() {
                match rules::compile(&st.when) {
                    Err(e) => r.err_on("E031", &a.file, ("action", &a.name), format!("action `{}`: the `when` of `does: {}` does not parse: {}", a.name, st.function, e)),
                    Ok(p) => {
                        for v in rules::variables_of(&p) {
                            if !a.inputs.contains_key(&v) {
                                r.err_on("E031", &a.file, ("action", &a.name), format!("action `{}`: the `when` of `does: {}` reads `{}`, which is not one of its inputs ({})", a.name, st.function, v, a.inputs.keys().cloned().collect::<Vec<_>>().join(", ")));
                            }
                        }
                    }
                }
            }
            for (name, v) in &st.with {
                if !f.inputs.contains_key(name) {
                    r.warn_on("W140", &a.file, ("action", &a.name), format!("action `{}` fills `{}` of {}, which takes no input of that name ({})", a.name, name, f.name, f.inputs.keys().cloned().collect::<Vec<_>>().join(", ")));
                }
                for ph in rules::placeholders(v) {
                    if let Some(why) = placeholder_problem(ont, &a.inputs, &ph) {
                        r.warn_on("W140", &a.file, ("action", &a.name), format!("action `{}` fills {}'s `{}` with `{{{{{}}}}}`, {}", a.name, f.name, name, ph, why));
                    }
                }
            }
            for (input, ty) in &f.inputs {
                if st.with.contains_key(input) {
                    continue;
                }
                if let Some(at) = a.input(input) {
                    // every entity the action's input may be must be the one the function takes
                    let fits = match ont.type_(ty) {
                        Some(want) => !at.entities.is_empty() && at.entities.iter().all(|e| ont.type_(e).map(|have| ont.is_a(&have.name, &want.name)).unwrap_or(true)),
                        None => true,
                    };
                    if fits {
                        continue;
                    }
                    r.err_on("E032", &a.file, ("action", &a.name), format!("action `{}` does {}, whose input `{}` is {}, and the action's `{}` is {}: fill it with `with: {{ {}: \"{{{{…}}}}\" }}`", a.name, f.name, input, crate::ontology::a_an(ty), input, at.words(), input));
                    continue;
                }
                // a value (a subject, a body, a count) the agent supplies itself; a record must come
                // from what the action took, or its guardrails never saw it
                if ont.type_(ty).is_none() || takes(ty).len() == 1 {
                    continue;
                }
                let hint = if takes(ty).len() > 1 { format!("{} of its inputs are {}s, so say which", takes(ty).len(), ty) } else { format!("none of its inputs ({}) is one", a.inputs.keys().cloned().collect::<Vec<_>>().join(", ")) };
                r.err_on("E032", &a.file, ("action", &a.name), format!("action `{}` does {}, whose input `{}` ({}) its inputs can't fill: {}; add `with: {{ {}: \"{{{{input.field}}}}\" }}`", a.name, f.name, input, ty, hint, input));
            }
            for w in f.writes_back_all() {
                if ont.types.contains_key(&w.entity) && takes(&w.entity).is_empty() {
                    r.warn_on("W140", &a.file, ("action", &a.name), format!("action `{}` does {}, which writes back {}, and the action takes no {}: its guardrails never see the row it changes", a.name, f.name, w.entity, w.entity));
                }
            }
        }
    }
}

/// Whether a recipe's filter pins a column to one value: it says `column =`, `column ==` or
/// `column in (…)` with one value, or fills it from a parameter (`{{column}}`, `{{param}}`).
fn pins(filter: &str, params: &indexmap::IndexMap<String, serde_yaml::Value>, col: &str) -> bool {
    let f = filter.to_lowercase();
    let c = col.to_lowercase();
    let re = regex::Regex::new(&format!(r"(^|[^a-z0-9_.]){}\s*(==|=|\bin\b|\bis\b)", regex::escape(&c))).unwrap();
    re.is_match(&f) || params.keys().any(|k| k.eq_ignore_ascii_case(col)) || f.contains(&format!("{{{{{}}}}}", c))
}

/// One recipe of a metric, as (metric, what it is called in words, source, its own must_fix and
/// window param), for the checks below.
type Recipe<'a> = (&'a crate::schema::MetricDef, String, &'a crate::schema::MetricSource, Vec<String>, Option<String>);

/// E033: a derived metric that names a metric (or a `metric[variant]`) there is not, or an op
/// that is not add, subtract, multiply, divide or ratio. W144: a recipe that sums a table a metric
/// declares `must_fix` for without pinning each of those columns. W145: `time`, `window` or
/// `cohort` that can't be right (a field its entity lacks, a default outside the values, a zone
/// that is no zone). W146: a derived metric that adds or subtracts numbers of different basis or
/// unit without `combines:` those bases, or a `combines:` with no decision behind it.
fn metric_shape_checks(ont: &Ontology, r: &mut Report) {
    use crate::schema::{Basis, MetricDef};
    let recipes: Vec<Recipe> = ont
        .metrics
        .values()
        .flat_map(|m| {
            let own: Vec<Recipe> = m.source.iter().map(|s| (m, m.name.clone(), s, m.must_fix.clone(), m.window.as_ref().map(|w| w.param.clone()))).collect();
            let vars: Vec<Recipe> = m.variants.iter().filter(|v| !v.source.is_empty()).map(|v| {
                let mf = if v.must_fix.is_empty() { m.must_fix.clone() } else { v.must_fix.clone() };
                let win = v.window.as_ref().or(m.window.as_ref()).map(|w| w.param.clone());
                (m, format!("{} [{}]", m.name, v.name.clone().unwrap_or_else(|| v.when.clone())), &v.source, mf, win)
            }).collect();
            own.into_iter().chain(vars)
        })
        .collect();
    // W144: the columns a sum of each table must pin, from every metric that declares them
    let mut pinned_for: HashMap<(String, String), (Vec<String>, String)> = HashMap::new();
    for (m, _, s, mf, _) in &recipes {
        if !mf.is_empty() && !s.table.is_empty() {
            let e = pinned_for.entry((s.connection.clone(), s.table.to_lowercase())).or_insert_with(|| (Vec::new(), m.name.clone()));
            for c in mf {
                if !e.0.iter().any(|x| x.eq_ignore_ascii_case(c)) {
                    e.0.push(c.clone());
                }
            }
        }
    }
    for (m, what, s, _, window) in &recipes {
        let Some((cols, declared_by)) = pinned_for.get(&(s.connection.clone(), s.table.to_lowercase())) else { continue };
        let measure = s.measure.to_lowercase();
        if !(measure.contains("sum") || measure.contains("count") || measure.contains("avg")) {
            continue;
        }
        let loose: Vec<&String> = cols.iter().filter(|c| !pins(&s.filter, &s.params, c) && !window.as_deref().map(|w| w.eq_ignore_ascii_case(c)).unwrap_or(false)).collect();
        if !loose.is_empty() {
            let names: Vec<String> = loose.iter().map(|c| format!("`{}`", c)).collect();
            r.warn_on("W144", &m.file, ("metric", &m.name), format!("metric {} sums `{}` without pinning {} ({} says a sum must: one row per {} each), so it adds the same rows several times: filter each to one value, or make it the metric's `window` parameter", what, s.table, and_words(&names.iter().map(|x| x.as_str()).collect::<Vec<_>>()), declared_by, cols.join(" × ")));
        }
    }
    // W145: time, window, cohort
    let span_re = regex::Regex::new(r"^\d+(\.\d+)?(d|h|m|s)$").unwrap();
    let has_field = |entity: &str, f: &str| ont.type_(entity).map(|t| t.properties.keys().any(|k| k.eq_ignore_ascii_case(f))).unwrap_or(true);
    for m in ont.metrics.values() {
        let times = m.time.iter().map(|t| (m.name.clone(), t)).chain(m.variants.iter().filter_map(|v| v.time.as_ref().map(|t| (format!("{} [{}]", m.name, v.name.clone().unwrap_or_else(|| v.when.clone())), t))));
        for (what, t) in times {
            if let Some(of) = &t.of {
                if ont.type_(of).is_none() {
                    r.warn_on("W145", &m.file, ("metric", &m.name), format!("metric {}: `time.of: {}` is no entity here", what, of));
                } else if !has_field(of, &t.field) {
                    r.warn_on("W145", &m.file, ("metric", &m.name), format!("metric {}: `time.field: {}` is not a field of {}", what, t.field, of));
                }
            }
            if let Some(z) = t.zone.as_deref().map(str::trim).filter(|z| !z.is_empty()) {
                let ok = z.eq_ignore_ascii_case("utc") || z.parse::<chrono_tz::Tz>().is_ok() || (z.starts_with("{{") && z.ends_with("}}")) || z.split_once('.').map(|(e, f)| ont.type_(e).is_some() && has_field(e, f)).unwrap_or(false);
                if !ok {
                    r.warn_on("W145", &m.file, ("metric", &m.name), format!("metric {}: `time.zone: {}` is not UTC, a time zone name, `{{{{time_zone}}}}` or `Entity.field`", what, z));
                }
            }
        }
        let windows = m.window.iter().map(|w| (m.name.clone(), w)).chain(m.variants.iter().filter_map(|v| v.window.as_ref().map(|w| (format!("{} [{}]", m.name, v.when), w))));
        for (what, w) in windows {
            if let (Some(d), false) = (&w.default, w.values.is_empty()) {
                if !w.values.contains(d) {
                    r.warn_on("W145", &m.file, ("metric", &m.name), format!("metric {}: the window's default `{}` is not one of its values", what, crate::ontology::yaml_words(d)));
                }
            }
            if let Some(dir) = w.direction.as_deref().filter(|d| !matches!(*d, "before" | "after")) {
                r.warn_on("W145", &m.file, ("metric", &m.name), format!("metric {}: the window's `direction: {}` is not before or after", what, dir));
            }
        }
        if let Some(c) = &m.cohort {
            if let Some(w) = c.outcome_within.as_deref() {
                if crate::rules::compile(&format!("duration(\"{}\") > duration(\"0s\")", w.trim())).is_err() || !span_re.is_match(w.trim()) {
                    r.warn_on("W145", &m.file, ("metric", &m.name), format!("metric {}: `cohort.outcome_within: {}` is not a span like 30d", m.name, w));
                }
            }
        }
    }
    // E033, W146: derived metrics and the basis rule
    let basis_of = |name: &str| -> Result<(Vec<Basis>, Vec<String>), String> {
        let (mname, var) = match name.split_once('[') {
            Some((a, b)) => (a.trim(), Some(b.trim_end_matches(']').trim())),
            None => (name.trim(), None),
        };
        let m: &MetricDef = ont.metrics.get(mname).ok_or_else(|| format!("there is no metric `{}`", mname))?;
        let unit = |u: &Option<crate::schema::UnitSpec>| u.as_ref().map(|x| x.words()).into_iter().collect::<Vec<_>>();
        match var {
            Some(v) => {
                let x = m.variants.iter().find(|x| x.name.as_deref().map(|n| n.eq_ignore_ascii_case(v)).unwrap_or(false) || x.when.trim() == v).ok_or_else(|| format!("metric `{}` has no variant named `{}` (give it `name: {}`)", mname, v, v))?;
                Ok((x.basis.or(m.basis).into_iter().collect(), if x.unit.is_some() { unit(&x.unit) } else { unit(&m.unit) }))
            }
            None => {
                let mut b: Vec<Basis> = m.basis.into_iter().collect();
                for x in &m.variants {
                    if let Some(vb) = x.basis {
                        if !b.contains(&vb) {
                            b.push(vb);
                        }
                    }
                }
                Ok((b, unit(&m.unit)))
            }
        }
    };
    for m in ont.metrics.values() {
        let deriveds = m.derived.iter().map(|d| (m.name.clone(), d, m.basis, m.unit.as_ref())).chain(m.variants.iter().filter_map(|v| v.derived.as_ref().map(|d| (format!("{} [{}]", m.name, v.name.clone().unwrap_or_else(|| v.when.clone())), d, v.basis.or(m.basis), v.unit.as_ref().or(m.unit.as_ref())))));
        for (what, d, _own_basis, _own_unit) in deriveds {
            let op = d.op.trim().to_ascii_lowercase();
            if !crate::schema::DERIVED_OPS.contains(&op.as_str()) {
                r.err_on("E033", &m.file, ("metric", &m.name), format!("metric {}: `derived.op: {}` is not {}", what, d.op, crate::schema::DERIVED_OPS.join(", ")));
            }
            if d.from.len() < 2 {
                r.err_on("E033", &m.file, ("metric", &m.name), format!("metric {}: a derived metric is made from two or more metrics (`from:`)", what));
            }
            let mut bases: Vec<Basis> = Vec::new();
            let mut units: Vec<String> = Vec::new();
            for f in &d.from {
                match basis_of(f) {
                    Err(e) => r.err_on("E033", &m.file, ("metric", &m.name), format!("metric {}: derived from `{}`, and {}", what, f, e)),
                    Ok((bs, us)) => {
                        for b in bs {
                            if !bases.contains(&b) {
                                bases.push(b);
                            }
                        }
                        for u in us {
                            if !units.contains(&u) {
                                units.push(u);
                            }
                        }
                    }
                }
            }
            if matches!(op.as_str(), "add" | "subtract") {
                let declared = |b: &Basis| m.combines.contains(b);
                if bases.len() > 1 && !bases.iter().all(declared) {
                    let words: Vec<&str> = bases.iter().map(|b| b.word()).collect();
                    r.warn_on("W146", &m.file, ("metric", &m.name), format!("metric {} {}s numbers of different basis ({}): they are never added, unless the metric says `combines: [{}]` with the decision behind it in `decided:`", what, op, words.join(", "), words.join(", ")));
                }
                if units.len() > 1 {
                    r.warn_on("W146", &m.file, ("metric", &m.name), format!("metric {} {}s numbers in different units ({}): convert one first, or keep them side by side", what, op, units.join(", ")));
                }
            }
        }
        if !m.combines.is_empty() && m.decided.is_empty() {
            r.warn_on("W146", &m.file, ("metric", &m.name), format!("metric {} says `combines: [{}]`: adding numbers of different basis is a decision, so say who made it, when and where (`decided:`)", m.name, m.combines.iter().map(|b| b.word()).collect::<Vec<_>>().join(", ")));
        }
    }
}

/// A text cut to at most `n` characters, with "…" when it was longer (a warning that quotes a statement).
fn cut(text: &str, n: usize) -> String {
    let t = text.trim();
    if t.chars().count() <= n {
        return t.to_string();
    }
    format!("{}…", t.chars().take(n).collect::<String>().trim_end())
}

/// W139: every decision checked (`decisions::problems`), an id named twice on one definition or a
/// `supersedes` naming none, and each waiver's rule and row.
fn decision_checks(ont: &Ontology, r: &mut Report) {
    use std::collections::HashMap;
    let rows = crate::decisions::all(ont);
    let mut ids: HashMap<(String, String), usize> = HashMap::new();
    for row in &rows {
        if let Some(id) = &row.id {
            *ids.entry((row.open.clone(), id.trim().to_string())).or_default() += 1;
        }
    }
    let subject = |row: &crate::decisions::Row| -> (&'static str, String) {
        match row.on {
            "metric" | "variant" => ("metric", row.open.clone()),
            "guardrail" => ("guardrail", row.open.clone()),
            "word" => ("term", row.open.clone()),
            "action" | "skip" => ("action", row.open.clone()),
            "function" => ("function", row.open.clone()),
            "source" => ("source", row.open.clone()),
            "question" => ("question", row.open.clone()),
            "link" => ("entity", row.open.split('.').next().unwrap_or("").to_string()),
            _ => ("entity", row.open.clone()),
        }
    };
    let named = crate::decisions::Named::of(&rows);
    // the open entries a later decision answers (`supersedes:`): W184 leaves them be
    let gone = crate::decisions::replaced(&rows);
    // the space's own name and its sources' names, to tell a `by` that names a system (W181, 0.4.21)
    let squash = |s: &str| -> String { crate::people::fold(s).chars().filter(|c| c.is_alphanumeric()).collect() };
    let space_name = squash(&ont.manifest.name);
    let source_names: std::collections::HashSet<String> = ont.sources.keys().map(|k| squash(k)).filter(|k| !k.is_empty()).collect();
    for (i, row) in rows.iter().enumerate() {
        let on = subject(row);
        let what = format!("{} {}", row.on, row.name);
        let mut probs: Vec<String> = Vec::new();
        if matches!(row.on, "skip" | "waiver") {
            if row.on == "waiver" && row.by.is_empty() {
                probs.push("says no `by` (who approved the exception)".into());
            }
            if !row.at.is_empty() && chrono::NaiveDate::parse_from_str(&row.at, "%Y-%m-%d").is_err() {
                probs.push(format!("`at: {}` is not a date like 2026-11-20", row.at));
            }
            if row.statement.is_empty() {
                probs.push("says no reason".into());
            }
        } else {
            let d = crate::schema::Decision { id: row.id.clone(), by: row.by.clone(), at: row.at.clone(), source: if row.sources.is_empty() { None } else { Some(crate::schema::OneOrMany::Many(row.sources.clone())) }, statement: row.statement.clone(), status: Some(row.status.clone()), supersedes: row.supersedes.clone(), ..Default::default() };
            probs.extend(crate::decisions::problems(&d));
            if let Some(id) = &row.id {
                if ids.get(&(row.open.clone(), id.trim().to_string())).copied().unwrap_or(0) > 1 {
                    probs.push(format!("the id `{}` is used by two decisions on it", id));
                }
            }
            if let Some(sup) = &row.supersedes {
                // an id on the same definition, or the day the only decision with no id on the same item was made (0.4.18)
                if named.which(&rows, i).is_none() {
                    if crate::decisions::is_day(sup) {
                        probs.push(format!("`supersedes: {}` names no decision on it: none without an `id` was made that day on the same item, or more than one was (give the earlier one an `id` and name that)", sup.trim()));
                    } else {
                        probs.push(format!("`supersedes: {}` names no decision on it (give the earlier one `id: {}`, or name the day it was made when it has no id)", sup, sup));
                    }
                }
            }
        }
        for p in probs {
            r.warn_on("W139", &row.file, (on.0, &on.1), format!("the decision on {}: {}", what, p));
        }
        // W181 (0.4.19): `by` names where it was said, not who, with no guessing about what a company is: the
        // decision's own source (`by: Harbor intake form`, `ref: Harbor intake form`), or a name a person marked
        // "Not a person" on People. Never on a private decision
        if !row.private && !matches!(row.on, "skip" | "waiver") && !row.by.trim().is_empty() {
            let by = crate::people::fold(&row.by);
            // a document, a page, a file or a contract named as who said it; never a call, a meeting or a message,
            // whose `ref` may be a person's name (a direct message from Priya Shah), and never a name People has
            let thing = |k: &str| matches!(k.trim().to_ascii_lowercase().as_str(), "document" | "url" | "file" | "contract" | "");
            // an owner, a reviewer or a person in people.yaml: looked up, not read through for each decision (0.4.24)
            let known = crate::people::knows(ont, &by);
            let as_source = !known && row.sources.iter().filter(|s| thing(&s.kind)).filter_map(|s| s.reference.as_deref()).any(|r| !r.trim().is_empty() && crate::people::fold(r) == by);
            let not_person = crate::people::marked_not_person(ont, &by);
            // a space and a source are never people (0.4.21): `by: Acme` in the space `acme`, `by: globex_weekly`
            let squashed = squash(&row.by);
            let as_space = !known && !squashed.is_empty() && squashed == space_name;
            let as_system = !known && !as_space && source_names.contains(&squashed);
            if as_source || not_person || as_space || as_system {
                let why = if as_source {
                    "which is where it was said (its source), not who said it"
                } else if not_person {
                    "which a person marked Not a person on People"
                } else if as_space {
                    "which is this space's name"
                } else {
                    "which is a source here"
                };
                r.warn_on("W181", &row.file, (on.0, &on.1), format!("the decision on {} says `by: {}`, {}: `by` is the person who said or decided it, or the person who recorded it when nobody is named; keep the document, form or company in `source`", what, row.by.trim(), why));
            }
        }
        // W184 (0.4.21): an open entry that reads as a rule for how to record things, not a question a person answers.
        // Never a conflict, a skip or a waiver, one a later decision answers, or a private one
        if row.status == "open" && !row.private && !matches!(row.on, "skip" | "waiver") && !gone.contains(&i) && crate::decisions::reads_as_rule(&row.statement) {
            r.warn_on("W184", &row.file, (on.0, &on.1), format!("the open entry on {} is not a question: \"{}\". It reads as a rule for how to record things. Needs you is for questions a person answers", what, cut(row.statement.trim().trim_end_matches('.'), 120)));
        }
    }
    // a waiver names a rule that exists, and on an action an input it has
    for t in ont.types.values() {
        for w in &t.waivers {
            if ont.constraint(&w.rule).is_none() {
                r.warn_on("W139", &t.file, ("entity", &t.name), format!("{} waives {} for {}, and there is no guardrail {}", t.name, w.rule, w.row, w.rule));
            }
        }
    }
    for a in ont.actions.values() {
        for w in &a.waivers {
            if ont.constraint(&w.rule).is_none() {
                r.warn_on("W139", &a.file, ("action", &a.name), format!("{} waives {} for {}, and there is no guardrail {}", a.name, w.rule, w.row, w.rule));
            }
            if let Some(i) = w.input.as_deref().filter(|i| !a.inputs.contains_key(*i)) {
                r.warn_on("W139", &a.file, ("action", &a.name), format!("{} waives {} for {}'s row {}, and it has no input `{}`", a.name, w.rule, i, w.row, i));
            }
        }
    }
}

/// W148: a `{{param}}` still in a binding, a metric's recipe or a variant's `when` after the
/// params were filled (nobody gave it a value), and a value a base's declared param doesn't allow.
fn param_checks(ont: &Ontology, r: &mut Report) {
    let left = |s: &str| -> Vec<String> {
        let mut out = Vec::new();
        let mut rest = s;
        while let Some(i) = rest.find("{{") {
            let after = &rest[i + 2..];
            let Some(j) = after.find("}}") else { break };
            let n = after[..j].trim().to_string();
            if !n.is_empty() && !n.contains('.') && !out.contains(&n) {
                out.push(n);
            }
            rest = &after[j + 2..];
        }
        out
    };
    let params: Vec<String> = ont.declared_params.keys().chain(ont.manifest.params.keys()).cloned().collect();
    let say = |r: &mut Report, file: &str, on: (&'static str, &str), what: String, names: Vec<String>| {
        for n in names {
            let why = if params.contains(&n) { format!("the param `{}` has no value: fill it in `params:` in ontology.yaml", n) } else { format!("`{{{{{}}}}}` names no param (`params:` in ontology.yaml) and nothing else fills it here", n) };
            r.warn_on("W148", file, on, format!("{} says `{{{{{}}}}}`: {}", what, n, why));
        }
    };
    for t in ont.types.values() {
        for (what, b) in [("binding", t.source.as_ref()), ("sample", t.sample.as_ref())] {
            if let Some(b) = b {
                let mut names = left(&b.table);
                names.extend(left(&b.tool));
                say(r, &t.file, ("entity", &t.name), format!("{}'s {}", t.name, what), names);
            }
        }
    }
    for m in ont.metrics.values() {
        for (what, src) in m.source.iter().map(|x| (m.name.clone(), x)).chain(m.variants.iter().map(|v| (format!("{} [{}]", m.name, v.when), &v.source))) {
            // a metric's own parameters (a window, a filter the caller fills) are the caller's
            let own: Vec<String> = m.window.iter().map(|w| w.param.clone()).chain(m.must_fix.iter().cloned()).collect();
            let names: Vec<String> = left(&src.table).into_iter().chain(left(&src.tool)).filter(|n| params.contains(n) && !own.contains(n)).collect();
            say(r, &m.file, ("metric", &m.name), format!("metric {}", what), names);
        }
    }
    // W165: a key a param declaration (or a filled `{ value: … }`) holds that Lorefile doesn't read:
    // `vlaues:` would leave the param with no allowed list, and nothing said (format 5 refuses it)
    let read = crate::compose::PARAM_KEYS;
    for (whose, list) in [("this space's", &ont.manifest.params), ("a base's", &ont.declared_params)] {
        for (k, decl) in list {
            let Some(m) = decl.as_mapping() else { continue };
            let mut extra: Vec<&str> = m.keys().filter_map(|x| x.as_str()).filter(|x| !read.contains(x)).collect();
            extra.sort();
            for x in extra {
                let near = crate::ontology::nearest(x, read, 1);
                let hint = near.first().map(|n| format!(" (did you mean `{}`?)", n)).unwrap_or_default();
                if ont.older_format.is_some() {
                    r.warn("W165", "ontology.yaml", format!("{} param `{}` says `{}:`, which Lorefile doesn't read{}: a param takes `description`, `values`, `default` or `value`, and this key does nothing", whose, k, x, hint));
                } else {
                    // format 5 refuses it as any unknown key
                    r.err("E001", "ontology.yaml", format!("{} param `{}`: unknown field `{}`{}: a param takes `description`, `values`, `default` or `value`", whose, k, x, hint));
                }
            }
        }
    }
    // a value a declared param doesn't allow, filled as a value, `{ value: … }` or `{ default: … }`:
    // whatever `compose::param_value` fills the files with
    for (k, decl) in &ont.declared_params {
        let Some(values) = decl.get("values").and_then(|v| v.as_sequence()) else { continue };
        let filled = ont.manifest.params.get(k).and_then(|v| if v.is_mapping() { v.get("value").or_else(|| v.get("default")) } else { Some(v) });
        if let Some(v) = filled {
            if !values.contains(v) {
                r.warn("W148", "ontology.yaml", format!("`params: {{{}: {}}}` is not one of the values the base allows ({})", k, crate::ontology::yaml_words(v), values.iter().map(crate::ontology::yaml_words).collect::<Vec<_>>().join(", ")));
            }
        }
    }
}

/// `validate --rows` (0.3.4): each guardrail's `sql:` that names no `{{…}}`, run over the rows
/// read here, unmasked, so a guardrail about a personal field compares the value itself; W143 for
/// each that returns rows (they break it), with how many and the first few, a personal or
/// restricted field's value masked in those. A query that can't run here (its tables are not
/// readable) is said once, as W143 too.
pub fn rows_report(ont: &Ontology, data: &crate::data::DataLayer) -> Vec<Diag> {
    let mut r = Report::default();
    // E044: a row an extension adds whose key the base already has through its binding (#71): left
    // out of every answer, said here, where the bound rows are read
    for t in ont.types.values().filter(|t| !t.row_from.is_empty()) {
        for (key, file) in data.row_clashes(&t.name) {
            let base = ont.layer_of(&t.file).unwrap_or_else(|| "its base".into());
            r.err_on("E044", &file, ("entity", &t.name), format!("{}'s row `{}` in {} is left out: {}'s {} already has a row with that key, read through its binding; an extension adds rows, so a change to one of {}'s needs a copy of the entity (an override)", t.name, key, file, base, t.name, base));
        }
    }
    let masked: Vec<String> = ont.types.values().flat_map(|t| t.masked_fields()).collect();
    let shown = |k: &str, v: &serde_json::Value| -> String {
        if !v.is_null() && masked.iter().any(|f| f.eq_ignore_ascii_case(k)) { crate::data::MASKED.to_string() } else { crate::ontology::yaml_words_json(v) }
    };
    for c in ont.constraints.values() {
        let Some(q) = c.sql.as_deref().map(str::trim).filter(|q| !q.is_empty() && !q.contains("{{")) else { continue };
        match data.query_raw(q, 6) {
            Ok(res) if res.rows.is_empty() => {}
            Ok(res) => {
                let first: Vec<String> = res.rows.iter().take(3).map(|row| row.iter().take(3).map(|(k, v)| shown(k, v)).collect::<Vec<_>>().join(" · ")).collect();
                let n = if res.truncated { format!("more than {}", res.rows.len()) } else { res.row_count.to_string() };
                r.warn_on("W143", &c.file, ("guardrail", &c.id), format!("guardrail {}: its sql finds {} row{} that break it, such as {}", c.id, n, if res.row_count == 1 { "" } else { "s" }, first.join("; ")));
            }
            Err(e) => r.warn_on("W143", &c.file, ("guardrail", &c.id), format!("guardrail {}: its sql could not run here ({}); its tables must be readable here", c.id, e.to_string().lines().next().unwrap_or(""))),
        }
    }
    r.diags
}

/// The names a guardrail's rule can read, by what it applies to: an entity's fields, its own and
/// its parents' snake_case names and `self`; a link's two ends by their snake_case names, `from`,
/// `to` and `edge`; an action's inputs and `action`. Empty when it applies to nothing known.
pub fn rule_names(ont: &Ontology, c: &crate::schema::Constraint) -> Vec<String> {
    match ont.kind_of(&c.applies_to) {
        Some(Kind::Type) => {
            let t = ont.type_(&c.applies_to).unwrap();
            let mut v: Vec<String> = t.properties.keys().cloned().collect();
            // a rule on a kind may name its parents too (`sale.` as well as `promo_sale.`)
            for n in ont.self_and_ancestors(&t.name) {
                v.push(snake(&n));
            }
            v.push("self".into());
            v
        }
        Some(Kind::Relationship) => {
            let mut v = vec!["from".to_string(), "to".to_string(), "edge".to_string()];
            for rel in ont.relationship(&c.applies_to) {
                v.push(snake(&rel.from));
                v.push(snake(&rel.to));
            }
            v
        }
        Some(Kind::Action) => {
            let a = ont.action(&c.applies_to).unwrap();
            let mut v: Vec<String> = a.inputs.keys().cloned().collect();
            v.push("action".into());
            v
        }
        // a field set: its own fields, by the names the set gives them, `self` and the set's name
        Some(Kind::FieldSet) => {
            let f = ont.field_set(&c.applies_to).unwrap();
            let mut v: Vec<String> = f.properties.keys().cloned().collect();
            v.push(snake(&f.name));
            v.push("self".into());
            v
        }
        _ => vec![],
    }
}

fn filter_terms(f: &str) -> Vec<String> {
    static AND: OnceLock<Option<regex::Regex>> = OnceLock::new();
    let lower = f.to_lowercase().replace(['\'', '"', '(', ')'], "");
    let parts: Vec<String> = AND.get_or_init(|| regex::Regex::new(r"\s+and\s+").ok()).as_ref().map(|r| r.split(&lower).map(|x| x.to_string()).collect()).unwrap_or_default();
    let mut out: Vec<String> = parts
        .into_iter()
        .map(|t| {
            let t = t.trim().to_string();
            let t = if let Some(x) = t.strip_prefix("not ") { format!("{}=false", x.trim()) } else { t };
            let t = t.replace("==", "=").replace(" is ", "=").replace("!=true", "=false").replace("!= true", "=false");
            t.chars().filter(|c| !c.is_whitespace()).collect::<String>()
        })
        .filter(|t| !t.is_empty())
        .collect();
    out.sort();
    out
}

/// One recipe said one way: the rows (connection and table, or tool and params), the measure and the filter.
fn recipe_key(s: &crate::schema::MetricSource) -> String {
    let rows = if s.tool.is_empty() { format!("{}.{}", s.connection, s.table) } else { format!("{} tool {} {}", s.connection, s.tool, serde_json::to_string(&s.params).unwrap_or_default()) };
    format!("{}|{}|{}", rows, s.measure.to_lowercase().chars().filter(|c| !c.is_whitespace()).collect::<String>(), filter_terms(&s.filter).join("&"))
}

/// What a person said about a pair: quiet while both sides are as they were; a sentence when either changed.
fn said_distinct(ont: &Ontology, a: &str, b: &str) -> Option<Result<(), String>> {
    let d = crate::trust::distinct_of(ont.trust.as_ref()?, a, b)?;
    let (fa, fb) = (crate::trust::pair_fingerprint(ont, &d.a), crate::trust::pair_fingerprint(ont, &d.b));
    if fa.as_deref() == Some(d.of_a.as_str()) && fb.as_deref() == Some(d.of_b.as_str()) {
        Some(Ok(()))
    } else {
        Some(Err(format!(" (changed since {} said these were different, {})", crate::trust::who_said(&d.by), crate::trust::short_date(&d.at))))
    }
}

/// A pair a person said is different on purpose, and neither side changed since: W115–W117 stay
/// quiet about it, and so does the Words list's flag.
pub fn quiet_pair(ont: &Ontology, a: &str, b: &str) -> bool {
    matches!(said_distinct(ont, a, b), Some(Ok(())))
}

fn twice(r: &mut Report, ont: &Ontology, code: &'static str, file: &str, on: (&'static str, &str), pair: [String; 2], msg: String) {
    let msg = match said_distinct(ont, &pair[0], &pair[1]) {
        Some(Ok(())) => return,
        Some(Err(since)) => format!("{}{}", msg, since),
        None => msg,
    };
    r.warn_on(code, file, on, msg);
    if let Some(d) = r.diags.last_mut() {
        d.pair = Some(pair);
    }
}

/// Things said twice, found by grouping (recipes, tables, `where` parents, field names, words)
/// rather than by comparing every pair: only the pairs a group puts together are looked at, in
/// the order the pairwise loops visited them, so the warnings and their order are the same.
fn said_twice(ont: &Ontology, r: &mut Report) {
    // W115: two metrics with the same recipe
    let ms: Vec<&crate::schema::MetricDef> = ont.metrics.values().collect();
    let key_of = |m: &crate::schema::MetricDef| -> Option<String> {
        let mut keys: Vec<String> = m.source.iter().chain(m.variants.iter().map(|v| &v.source)).map(recipe_key).collect();
        if keys.is_empty() {
            return None;
        }
        keys.sort();
        Some(keys.join(" ; "))
    };
    let keys: Vec<Option<String>> = ms.iter().map(|m| key_of(m)).collect();
    let mut same_recipe: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, k) in keys.iter().enumerate() {
        if let Some(k) = k {
            same_recipe.entry(k.as_str()).or_default().push(i);
        }
    }
    for (i, a) in ms.iter().enumerate() {
        let Some(ka) = keys[i].as_deref() else { continue };
        for &j in same_recipe[ka].iter().filter(|&&j| j > i) {
            let b = ms[j];
            let how = a.source.as_ref().map(|s| if s.measure.to_lowercase().starts_with("count") { "count" } else if s.measure.to_lowercase().starts_with("avg") { "average" } else { "sum" }).unwrap_or("recipe");
            twice(r, ont, "W115", &b.file, ("metric", &b.name), [format!("metric:{}", b.name), format!("metric:{}", a.name)],
                format!("{} looks the same as {}: same rows, same filter, same {}. Agents would have two names for one number.", label(&b.name), label(&a.name), how));
        }
    }
    // W116: two entities that read the same rows, share most fields, or pick overlapping rows
    let ts: Vec<&crate::schema::TypeDef> = ont.types.values().collect();
    let related = |x: &str, y: &str| ont.is_a(x, y) || ont.is_a(y, x);
    // each entity's own fields as a file's headers read, worked out once
    let own_fields: Vec<Vec<String>> = ts.iter().map(|t| t.own_properties().map(|(n, _)| crate::learn::normalize_header(n)).collect()).collect();
    let mut pairs: Vec<(usize, usize)> = Vec::new();
    // (a) the same rows: entities bound to one table, or to one tool (its params are compared below)
    let mut by_table: HashMap<(&str, &str), Vec<usize>> = HashMap::new();
    let mut by_tool: HashMap<(&str, &str), Vec<usize>> = HashMap::new();
    for (i, t) in ts.iter().enumerate() {
        if let Some(s) = &t.source {
            if !s.table.is_empty() {
                by_table.entry((s.connection.as_str(), s.table.as_str())).or_default().push(i);
            }
            if !s.tool.is_empty() {
                by_tool.entry((s.connection.as_str(), s.tool.as_str())).or_default().push(i);
            }
        }
    }
    for (i, t) in ts.iter().enumerate() {
        let Some(s) = &t.source else { continue };
        let same = if !s.table.is_empty() { by_table.get(&(s.connection.as_str(), s.table.as_str())) } else if !s.tool.is_empty() { by_tool.get(&(s.connection.as_str(), s.tool.as_str())) } else { None };
        pairs.extend(same.into_iter().flatten().filter(|&&j| j > i).map(|&j| (i, j)));
    }
    // (c) `where` kinds of the same rows
    let mut siblings: HashMap<Option<&str>, Vec<usize>> = HashMap::new();
    for (i, t) in ts.iter().enumerate().filter(|(_, t)| t.is_where_kind()) {
        siblings.entry(t.rows_of.as_deref()).or_default().push(i);
    }
    for v in siblings.values() {
        for (x, &i) in v.iter().enumerate() {
            pairs.extend(v[x + 1..].iter().map(|&j| (i, j)));
        }
    }
    // (b) most of their own fields: count, through who has which field, the fields each later
    // entity shares with this one (repeats counted as the comparison below counts them)
    let mut has: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, f) in own_fields.iter().enumerate().filter(|(_, f)| f.len() >= 4) {
        let mut seen: HashSet<&str> = HashSet::new();
        for x in f {
            if seen.insert(x.as_str()) {
                has.entry(x.as_str()).or_default().push(i);
            }
        }
    }
    let mut shared_with = vec![0usize; ts.len()];
    let mut touched: Vec<usize> = Vec::new();
    for (i, fa) in own_fields.iter().enumerate().filter(|(_, f)| f.len() >= 4) {
        for x in fa {
            let Some(v) = has.get(x.as_str()) else { continue };
            for &j in &v[v.partition_point(|&j| j <= i)..] {
                if shared_with[j] == 0 {
                    touched.push(j);
                }
                shared_with[j] += 1;
            }
        }
        for &j in &touched {
            if shared_with[j] * 5 >= fa.len().max(own_fields[j].len()) * 4 {
                pairs.push((i, j));
            }
            shared_with[j] = 0;
        }
        touched.clear();
    }
    pairs.sort_unstable();
    pairs.dedup();
    for (i, j) in pairs {
        let (a, b) = (ts[i], ts[j]);
        if related(&a.name, &b.name) {
            continue;
        }
        let pair = [format!("entity:{}", b.name), format!("entity:{}", a.name)];
        // (a) the same rows
        if let (Some(sa), Some(sb)) = (&a.source, &b.source) {
            let same = sa.connection == sb.connection && ((!sa.table.is_empty() && sa.table == sb.table) || (sa.table.is_empty() && !sa.tool.is_empty() && sa.tool == sb.tool && sa.params == sb.params));
            if same {
                twice(r, ont, "W116", &b.file, ("entity", &b.name), pair, format!("{} and {} read the same rows ({}.{}): probably one entity.", b.name, a.name, sa.connection, if sa.table.is_empty() { &sa.tool } else { &sa.table }));
                continue;
            }
        }
        // (c) sibling kinds whose `where`s can match the same row; quiet when the two choose their
        // rows by different fields (a bag is a transfer bag and out of gauge: two axes, on purpose;
        // the airport example's decision 10)
        if a.is_where_kind() && b.is_where_kind() && a.rows_of == b.rows_of {
            let overlap = a.where_all.iter().all(|(f, va)| b.where_all.get(f).map(|vb| va.iter().any(|x| vb.contains(x))).unwrap_or(true));
            if overlap && different_axes(ont, a, b) {
                continue;
            }
            if overlap {
                let base = a.rows_of.clone().unwrap_or_default();
                let (wa, wb) = (ont.where_said(a), ont.where_said(b));
                let w = if wa == wb { wa } else { format!("{} or {}", wa, wb) };
                twice(r, ont, "W116", &b.file, ("entity", &b.name), pair, format!("{} and {} both pick {}'s rows where {}: a row can be both.", b.name, a.name, base, w));
                continue;
            }
        }
        // two kinds of one parent, each on a table of its own (Meta's ads and Google's, both an AdDay): told apart on
        // purpose, and what they share by meaning is the parent's (0.4.38)
        let table = |t: &crate::schema::TypeDef| t.source.as_ref().map(|s| (s.connection.clone(), s.table.trim().to_lowercase())).filter(|(_, t)| !t.is_empty());
        if a.parent.is_some() && a.parent == b.parent && matches!((table(a), table(b)), (Some(x), Some(y)) if x != y) {
            continue;
        }
        // (b) most of their own fields
        let (fa, fb) = (&own_fields[i], &own_fields[j]);
        if fa.len() >= 4 && fb.len() >= 4 {
            let shared = fa.iter().filter(|f| fb.contains(f)).count();
            let larger = fa.len().max(fb.len());
            if shared * 5 >= larger * 4 {
                twice(r, ont, "W116", &b.file, ("entity", &b.name), pair, format!("{} and {} share {} of {} fields: probably one entity.", b.name, a.name, shared, larger));
            }
        }
    }
    // W117: one word meaning two things, or a word that is another entity's own name
    // (words and entity names grouped as `eq_ignore_ascii_case` compares them)
    let mut same_word: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, g) in ont.glossary.iter().enumerate() {
        same_word.entry(g.term.to_ascii_lowercase()).or_default().push(i);
    }
    let mut named: HashMap<String, Vec<&crate::schema::TypeDef>> = HashMap::new();
    for t in ont.types.values() {
        named.entry(t.name.to_ascii_lowercase()).or_default().push(t);
    }
    for (i, g) in ont.glossary.iter().enumerate() {
        let folded = g.term.to_ascii_lowercase();
        for h in same_word[&folded].iter().filter(|&&j| j > i).map(|&j| &ont.glossary[j]) {
            // one meaning per area or pack (format 4, item 11): `in:` keeps them apart
            if g.scope.is_some() && h.scope.is_some() && g.scope != h.scope {
                continue;
            }
            if g.means != h.means {
                // both files, when the two meanings are written in two (B3g)
                let (fg, fh) = (g.file_or_default(), h.file_or_default());
                let files = if fg == fh { String::new() } else { format!(" ({} says {}; {} says {})", fg, g.means, fh, h.means) };
                twice(r, ont, "W117", fh, ("term", &h.term), [format!("term:{}={}", h.term, h.means), format!("term:{}={}", g.term, g.means)],
                    format!("\"{}\" means both {} and {}: agents will pick one at random.{}", h.term, g.means, h.means, files));
            }
        }
        if let Some(t) = named.get(&folded).and_then(|v| v.iter().find(|t| t.name != g.means)) {
            twice(r, ont, "W117", g.file_or_default(), ("term", &g.term), [format!("term:{}={}", g.term, g.means), format!("entity:{}", t.name)],
                format!("\"{}\" is an entity, and also a word for {}.", t.name, g.means));
        }
    }
}

// ---------------------------------------------------------------------------
// The rule of three, as advice: never a diagnostic, never a light
// ---------------------------------------------------------------------------

/// Three or more entities that share a core of fields could be kinds of one parent.
#[derive(Debug, Clone, Serialize)]
pub struct Advice {
    pub entities: Vec<String>,
    pub fields: Vec<String>,
    pub text: String,
}

/// The shared core of fields (same name, same type) of entities, in the first one's order.
pub fn shared_core(ont: &Ontology, names: &[String]) -> Vec<String> {
    let Some(first) = names.first().and_then(|n| ont.types.get(n)) else { return vec![] };
    first
        .own_properties()
        .filter(|(f, p)| {
            let k = p.normalize().kind;
            names.iter().skip(1).all(|n| ont.types.get(n).and_then(|t| t.properties.get(*f)).map(|q| !t_inherits(ont, n, f) && q.normalize().kind == k).unwrap_or(false))
        })
        .map(|(f, _)| f.clone())
        .collect()
}

fn t_inherits(ont: &Ontology, entity: &str, field: &str) -> bool {
    ont.types.get(entity).map(|t| t.inherited.contains_key(field)).unwrap_or(false)
}

/// Groups of three or more entities (not already kinds of one parent) sharing at least four
/// fields with the same names and types, the core being at least half of each one's own fields.
pub fn advise(ont: &Ontology) -> Vec<Advice> {
    let ents: Vec<&crate::schema::TypeDef> = ont.types.values().filter(|t| t.own_properties().count() >= 4).collect();
    if ents.len() < 3 || ents.len() > 400 {
        return vec![];
    }
    let mut out: Vec<Advice> = Vec::new();
    let mut seen: Vec<Vec<String>> = Vec::new();
    for a in &ents {
        let fa: Vec<(String, String)> = a.own_properties().map(|(f, p)| (f.clone(), p.normalize().kind)).collect();
        let mut group: Vec<String> = vec![a.name.clone()];
        for b in &ents {
            if b.name == a.name || (a.parent.is_some() && a.parent == b.parent) {
                continue;
            }
            let fb: Vec<(String, String)> = b.own_properties().map(|(f, p)| (f.clone(), p.normalize().kind)).collect();
            let shared = fa.iter().filter(|x| fb.contains(x)).count();
            if shared >= 4 && shared * 2 >= fa.len() && shared * 2 >= fb.len() {
                group.push(b.name.clone());
            }
        }
        if group.len() < 3 {
            continue;
        }
        // shrink until the core holds for every member
        loop {
            let core = shared_core(ont, &group);
            let ok = core.len() >= 4 && group.iter().all(|n| ont.types.get(n).map(|t| core.len() * 2 >= t.own_properties().count()).unwrap_or(false));
            if ok || group.len() < 3 {
                break;
            }
            group.pop();
        }
        if group.len() < 3 {
            continue;
        }
        let mut key = group.clone();
        key.sort();
        if seen.contains(&key) {
            continue;
        }
        seen.push(key);
        let core = shared_core(ont, &group);
        let names = match group.len() {
            n if n > 1 => format!("{} and {}", group[..n - 1].join(", "), group[n - 1]),
            _ => group[0].clone(),
        };
        // kinds share their parent's key (E022), so entities that each have their own key outside
        // the shared fields are separate things with fields in common: a field set, not a parent
        let own_keys = group.iter().all(|n| ont.types.get(n).and_then(|t| t.key_property()).map(|k| !core.contains(&k) && !t_inherits(ont, n, &k)).unwrap_or(false));
        let text = if own_keys {
            format!("{} share {} fields ({}). Each has its own key, so they are not kinds of one thing: a field set (fields/<name>.yaml, then `includes:` on each) could hold the shared fields.", names, core.len(), core.join(", "))
        } else {
            format!("{} share {} fields ({}). They could be kinds of one parent.", names, core.len(), core.join(", "))
        };
        out.push(Advice { text, entities: group, fields: core });
    }
    out
}

/// Two `where` kinds of the same rows choose them by different fields: below the nearest ancestor
/// they share, the fields one's `where` adds and the fields the other's adds have none in common.
fn different_axes(ont: &Ontology, a: &crate::schema::TypeDef, b: &crate::schema::TypeDef) -> bool {
    let common = ont.self_and_ancestors(&a.name).into_iter().find(|x| ont.is_a(&b.name, x));
    let shared: HashSet<&String> = common.as_ref().and_then(|c| ont.types.get(c)).filter(|c| c.is_where_kind()).map(|c| c.where_all.keys().collect()).unwrap_or_default();
    let fa: HashSet<&String> = a.where_all.keys().filter(|f| !shared.contains(f)).collect();
    let fb: HashSet<&String> = b.where_all.keys().filter(|f| !shared.contains(f)).collect();
    !fa.is_empty() && !fb.is_empty() && fa.is_disjoint(&fb)
}

/// A name folded the way two names that "say the same" compare: case, `_`, `-` and spaces
/// dropped, and a plural ending taken off (`Bags`, `bag`, `BAG` and `Bag_` are one name).
pub fn folded_name(name: &str) -> String {
    let l: String = name.chars().filter(|c| c.is_alphanumeric()).flat_map(|c| c.to_lowercase()).collect();
    let n = l.chars().count();
    if n > 4 && l.ends_with("ies") {
        format!("{}y", &l[..l.len() - 3])
    } else if n > 4 && ["sses", "shes", "ches", "xes", "zes", "uses"].iter().any(|e| l.ends_with(e)) {
        l[..l.len() - 2].to_string()
    } else if n > 3 && l.ends_with('s') && !l.ends_with("ss") && !l.ends_with("us") && !l.ends_with("is") {
        l[..l.len() - 1].to_string()
    } else {
        l
    }
}

/// W122: two names of one kind that differ only by case, plural or underscore (readiness spec,
/// decision 8). Names stay one flat list; this catches `Bag` beside `Bags` before an agent
/// calls the wrong one. Exact twins are E002, and stay so.
fn near_twins(ont: &Ontology, r: &mut Report) {
    let each = |kind: &'static str, names: Vec<(&str, &str)>, r: &mut Report| {
        let mut by: HashMap<String, Vec<(&str, &str)>> = HashMap::new();
        let mut order: Vec<String> = Vec::new();
        for (n, file) in names {
            let k = folded_name(n);
            if k.is_empty() {
                continue;
            }
            let v = by.entry(k.clone()).or_default();
            if v.is_empty() {
                order.push(k);
            }
            if !v.iter().any(|(x, _)| *x == n) {
                v.push((n, file));
            }
        }
        for k in order {
            let v = &by[&k];
            for (n, file) in v.iter().skip(1) {
                r.warn_on("W122", file, (kind, n), format!("{} `{}` and `{}` differ only by case, plural or underscore: agents call things by name, so one will be called by mistake. Keep one, or rename one so the difference is in the words", kind, v[0].0, n));
            }
        }
    };
    each("entity", ont.types.values().map(|t| (t.name.as_str(), t.file.as_str())).collect(), r);
    each("action", ont.actions.values().map(|a| (a.name.as_str(), a.file.as_str())).collect(), r);
    each("metric", ont.metrics.values().map(|m| (m.name.as_str(), m.file.as_str())).collect(), r);
    each("function", ont.functions.values().map(|f| (f.name.as_str(), f.file.as_str())).collect(), r);
}

/// "a, b and c".
pub(crate) fn and_words(xs: &[&str]) -> String {
    match xs.len() {
        0 => String::new(),
        1 => xs[0].to_string(),
        n => format!("{} and {}", xs[..n - 1].join(", "), xs[n - 1]),
    }
}

/// Lower-case letters and digits only: how a folder name and an area's name are compared
/// (`flight-operations`, `flight_operations` and `Flight operations` are the same).
fn folder_word(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(|c| c.to_lowercase()).collect()
}

/// The most guardrails one file holds under the layout convention.
pub const LAYOUT_GUARDRAILS_PER_FILE: usize = 50;

/// `lorefile validate --layout` (readiness spec, decision 9): where the files stray from the
/// convention for a large space. Warnings only (W124), never on by default, never an error:
/// files are classified by what they hold, so nothing here changes what loads.
///
/// ```text
/// ontology.yaml                     areas and sub-areas, no types: lists
/// types/<area>/<sub-area>/<entity>.yaml
/// fields/<set>.yaml
/// constraints/<area>/<sub-area>.yaml        at most 50 guardrails a file
/// ```
pub fn layout(ont: &Ontology) -> Vec<Diag> {
    let mut r = Report::default();
    // areas named in each entity's `domain:`, not in long lists in ontology.yaml
    for d in &ont.manifest.domains {
        if !d.types.is_empty() {
            r.warn_on("W124", "ontology.yaml", ("area", &d.name), format!("area {} lists {} in ontology.yaml: say the area in each entity's own `area:` instead, so two changes don't collide in one list", d.name, if d.types.len() == 1 { "1 entity".to_string() } else { format!("{} entities", d.types.len()) }));
        }
    }
    // one entity per file, under types/<area>/<sub-area>/
    let mut per_file: HashMap<&str, usize> = HashMap::new();
    for t in ont.types.values() {
        *per_file.entry(t.file.as_str()).or_insert(0) += 1;
    }
    let mut listed_files: Vec<&str> = per_file.iter().filter(|(_, n)| **n > 1).map(|(f, _)| *f).collect();
    listed_files.sort();
    for f in listed_files {
        r.warn("W124", f, format!("{} holds {} entities: one entity per file under types/<area>/ keeps each change to one file", f, per_file[f]));
    }
    for t in ont.types.values().filter(|t| per_file.get(t.file.as_str()) == Some(&1)) {
        let area = ont.domain_of(&t.name);
        let parts: Vec<&str> = t.file.split('/').collect();
        let folders: Vec<String> = parts[..parts.len().saturating_sub(1)].iter().map(|p| folder_word(p)).collect();
        let want: Vec<String> = match &area {
            Some(a) => {
                let (top, sub) = crate::ontology::split_area(a);
                let mut v = vec!["types".to_string(), folder_word(top)];
                if let Some(s) = sub {
                    v.push(folder_word(s));
                }
                v
            }
            None => vec!["types".to_string()],
        };
        if folders != want {
            let shown = match &area {
                Some(a) => {
                    let (top, sub) = crate::ontology::split_area(a);
                    format!("types/{}/{}", folder_hint(top), sub.map(|s| format!("{}/", folder_hint(s))).unwrap_or_default())
                }
                None => "types/".to_string(),
            };
            r.warn_on("W124", &t.file, ("entity", &t.name), format!("{} is in {}; the convention puts it at {}{}.yaml{}", t.name, t.file, shown, snake(&t.name), if area.is_none() { " (it says no area)" } else { "" }));
        }
    }
    // field sets under fields/
    for fs in ont.field_sets.values() {
        if !fs.file.starts_with("fields/") {
            r.warn("W124", &fs.file, format!("field set {} is in {}; the convention puts it at fields/{}.yaml", fs.name, fs.file, fs.name));
        }
    }
    // guardrails: at most 50 a file
    let mut rules_in: HashMap<&str, usize> = HashMap::new();
    for c in ont.constraints.values() {
        *rules_in.entry(c.file.as_str()).or_insert(0) += 1;
    }
    let mut big: Vec<(&str, usize)> = rules_in.into_iter().filter(|(_, n)| *n > LAYOUT_GUARDRAILS_PER_FILE).collect();
    big.sort();
    for (f, n) in big {
        r.warn("W124", f, format!("{} holds {} guardrails, over {} a file: split it by area or sub-area (constraints/<area>/<sub-area>.yaml)", f, n, LAYOUT_GUARDRAILS_PER_FILE));
    }
    r.diags
}

/// `Flight operations` → `flight-operations`, as a folder name.
fn folder_hint(s: &str) -> String {
    let mut out = String::new();
    for c in s.to_lowercase().chars() {
        if c.is_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    out.trim_end_matches('-').to_string()
}

/// "promo_sale_revenue" → "Promo sale revenue" for a sentence.
fn label(name: &str) -> String {
    crate::review::words::label(name)
}

/// What a trust.yaml line is about: a binding's subject is its entity (`trust::Kind::subject`).
fn subject_of(k: crate::trust::Kind, name: &str) -> (&'static str, &str) {
    k.subject(name)
}

/// The item an IRI belongs to; the space itself and a domain have none.
fn subject_of_key<'a>(ont: &'a Ontology, key: &'a Key) -> Option<(&'static str, &'a str)> {
    Some(match key {
        Key::Space | Key::Domain(_) => return None,
        Key::Entity(t) | Key::Field(t, _) | Key::Link(t, _) => ("entity", t.as_str()),
        Key::Term(i) => ("term", ont.glossary.get(*i).map(|g| g.term.as_str())?),
        Key::Guardrail(id) => ("guardrail", id.as_str()),
        Key::Action(n) => ("action", n.as_str()),
        Key::Metric(n) => ("metric", n.as_str()),
        Key::Function(n) => ("function", n.as_str()),
        Key::Source(n) => ("source", n.as_str()),
    })
}

/// The file an IRI's owner was written in.
fn file_of(ont: &Ontology, key: &Key) -> String {
    match key {
        Key::Space | Key::Domain(_) => "ontology.yaml".into(),
        Key::Entity(t) | Key::Field(t, _) => ont.types.get(t).map(|t| t.file.clone()).unwrap_or_default(),
        Key::Link(from, name) => ont.relationships.iter().find(|r| &r.from == from && &r.name == name).map(|r| r.file.clone()).unwrap_or_default(),
        Key::Term(i) => ont.glossary.get(*i).map(|g| g.file_or_default().to_string()).unwrap_or_else(|| "glossary.yaml".into()),
        Key::Guardrail(id) => ont.constraints.get(id).map(|c| c.file.clone()).unwrap_or_default(),
        Key::Action(n) => ont.actions.get(n).map(|a| a.file.clone()).unwrap_or_default(),
        Key::Metric(n) => ont.metrics.get(n).map(|m| m.file.clone()).unwrap_or_default(),
        Key::Function(n) => ont.functions.get(n).map(|f| f.file.clone()).unwrap_or_default(),
        Key::Source(n) => ont.sources.get(n).map(|s| s.file.clone()).unwrap_or_default(),
    }
}

/// A space of these files, compiled (tests).
#[cfg(test)]
pub(crate) fn ontology_of(files: &[(&str, &str)]) -> Ontology {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let d = std::env::temp_dir().join(format!("lorefile-of-{}-{}", std::process::id(), NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&d);
    for (rel, text) in files {
        let p = d.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
    let ont = Ontology::from_raw(crate::loader::load(&d).unwrap());
    let _ = std::fs::remove_dir_all(&d);
    ont
}

#[cfg(test)]
mod tests {
    use crate::{loader, ontology::Ontology};
    use std::path::PathBuf;

    /// A kind may close a field its parent leaves open: the parent's rows then show as little of it, and that is said
    /// once, for every parent that reads rows and doesn't say so itself. Never an error: the mark was there before it held.
    #[test]
    fn a_kinds_mark_on_a_field_its_parent_leaves_open_is_said() {
        const TOP: (&str, &str) = ("ontology.yaml", "name: acme\nformat: 5\nversion: 0.1.0\n");
        const FROM: (&str, &str) = ("sources/files.yaml", "connection: files\nkind: csv\npath: data\ndescription: Ours.\n");
        let client = |mark: &str, rows: &str| format!("entity: Client\ndescription: Who buys.\nproperties:\n  id: {{ type: string, key: true, description: The id. }}\n  plan: {{ type: string, description: What they pay for. }}\n  email: {{ type: string, {}description: Where to write. }}\n{}", mark, rows);
        let kind = |name: &str, of: &str, mark: &str| format!("entity: {}\ndescription: Some of them.\nextends: {}\nwhere: {{ plan: {} }}\nproperties:\n  email: {{ type: string, {}description: Theirs. }}\n", name, of, name.to_lowercase(), mark);
        const ROWS: &str = "source: { connection: files, table: clients, key: id }\n";
        let said = |files: &[(&str, &str)]| {
            let ont = super::ontology_of(files);
            let rep = super::validate(&ont);
            assert!(rep.errors().is_empty(), "{:?}", rep.errors());
            rep.diags.into_iter().filter(|d| matches!(d.code, "W200" | "W129" | "E042")).map(|d| format!("{} {}", d.code, d.message)).collect::<Vec<_>>()
        };
        let two = |up: &str, mark: &str| said(&[TOP, FROM, ("types/client.yaml", &client(up, ROWS)), ("types/pro.yaml", &kind("Pro", "Client", mark))]);
        assert_eq!(two("", "sensitivity: personal, "), ["W200 `Pro.email` is `sensitivity: personal`, and Client's `email` isn't. Pro is a kind of Client, so `email` is masked in the rows of Client too"]);
        assert_eq!(two("", "private: true, "), ["W200 `Pro.email` is `private: true`, and Client's `email` isn't. Pro is a kind of Client, so the rows of Client leave `email` out too, for whoever may not see what is private"]);
        // both say it, neither does, or the parent is the stricter: nothing to say
        for (up, mark) in [("sensitivity: personal, ", "sensitivity: restricted, "), ("private: true, ", "private: true, "), ("", ""), ("", "sensitivity: internal, "), ("sensitivity: personal, ", "")] {
            assert_eq!(two(up, mark), [""; 0], "{} {}", up, mark);
        }
        // once for the kind that says it, with every parent above it; not for one that reads no rows
        let deep = |rows: &str| said(&[TOP, FROM, ("types/client.yaml", &client("", rows)), ("types/pro.yaml", &kind("Pro", "Client", "")), ("types/max.yaml", &kind("Max", "Pro", "sensitivity: personal, ")), ("types/top.yaml", &kind("Top", "Max", ""))]);
        assert_eq!(deep(ROWS), ["W200 `Max.email` is `sensitivity: personal`, and Pro's `email` isn't. Max is a kind of Pro, so `email` is masked in the rows of Pro and Client too"]);
        let none = said(&[TOP, ("types/client.yaml", &client("", "")), ("types/pro.yaml", "entity: Pro\ndescription: Some of them.\nextends: Client\nproperties:\n  email: { type: string, private: true, description: Theirs. }\n")]);
        assert_eq!(none, [""; 0]);
        // a word that is none of the four was never an error here, and isn't now
        assert_eq!(two("", "sensitivity: persnal, "), ["W129 `Pro.email`: `sensitivity: persnal` is not one of public, internal, restricted, personal, so it does nothing"]);
        let other = two("", "sensitivity: Personal, ");
        assert!(other.len() == 2 && other[0] == "W129 `Pro.email`: `sensitivity: Personal` is read as `personal`: write it so" && other[1].starts_with("W200 `Pro.email` is `sensitivity: personal`"), "{:?}", other);
        let lead = said(&[TOP, ("fields/contact.yaml", "field_set: contact\ndescription: How to reach somebody.\nproperties:\n  email: { type: string, description: Where to write. }\n"), ("types/lead.yaml", "entity: Lead\ndescription: Who may buy.\nincludes: [contact]\nproperties:\n  id: { type: string, key: true, description: The id. }\n  email: { type: string, sensitivity: persnal, description: Theirs. }\n")]);
        assert_eq!(lead, ["W129 `Lead.email`: `sensitivity: persnal` is not one of public, internal, restricted, personal, so it does nothing"]);
    }

    /// Who may not see a private field is not told which one a warning is about.
    #[test]
    fn a_warning_about_a_private_fields_mark_is_held_back() {
        let ont = super::ontology_of(&[
            ("ontology.yaml", "name: acme\nformat: 5\nversion: 0.1.0\n"),
            ("sources/files.yaml", "connection: files\nkind: csv\npath: data\ndescription: Ours.\n"),
            ("types/client.yaml", "entity: Client\ndescription: Who buys.\nproperties:\n  id: { type: string, key: true, description: The id. }\n  plan: { type: string, description: What they pay for. }\n  worth: { type: string, description: What they are worth. }\nsource: { connection: files, table: clients, key: id }\n"),
            ("types/pro.yaml", "entity: Pro\ndescription: Some of them.\nextends: Client\nwhere: { plan: pro }\nproperties:\n  worth: { type: string, private: true, sensitivity: persnal, description: Theirs. }\n"),
        ]);
        let set = crate::private::PrivateSet::of(&ont);
        let scrub = crate::private::Scrub::new(&ont, &set);
        let list: Vec<_> = super::validate(&ont).diags.into_iter().filter(|d| matches!(d.code, "W200" | "W129")).collect();
        let mut j = serde_json::json!({ "diagnostics": list });
        assert_eq!(j["diagnostics"].as_array().unwrap().len(), 2);
        crate::private::hold_back_diags(&mut j, &set, &scrub);
        let text = j.to_string();
        assert!(!text.contains("worth") && !text.contains("Client") && text.matches("A private definition has a warning").count() == 2, "{}", text);
        // and read as they may read it, the space has neither warning
        let public = crate::private::public_view(&ont, &set);
        assert!(super::validate(&public).diags.iter().all(|d| !matches!(d.code, "W200" | "W129")));
    }

    /// Nor which private kind marks a field of its parent's, though the mark holds for everybody.
    #[test]
    fn a_warning_about_a_private_kinds_mark_is_held_back() {
        let ont = super::ontology_of(&[
            ("ontology.yaml", "name: acme\nformat: 5\nversion: 0.1.0\n"),
            ("sources/files.yaml", "connection: files\nkind: csv\npath: data\ndescription: Ours.\n"),
            ("types/client.yaml", "entity: Client\ndescription: Who buys.\nproperties:\n  id: { type: string, key: true, description: The id. }\n  plan: { type: string, description: What they pay for. }\n  email: { type: string, description: Where to write. }\nsource: { connection: files, table: clients, key: id }\n"),
            ("private/pro.yaml", "entity: Pro\ndescription: Some of them.\nextends: Client\nwhere: { plan: pro }\nproperties:\n  email: { type: string, sensitivity: personal, description: Theirs. }\n"),
        ]);
        let set = crate::private::PrivateSet::of(&ont);
        let list: Vec<_> = super::validate(&ont).diags.into_iter().filter(|d| d.code == "W200").collect();
        let mut j = serde_json::json!({ "diagnostics": list });
        assert!(j["diagnostics"].as_array().unwrap().len() == 1 && j.to_string().contains("Pro"), "{}", j);
        crate::private::hold_back_diags(&mut j, &set, &crate::private::Scrub::new(&ont, &set));
        let text = j.to_string();
        assert!(!text.contains("Pro") && !text.contains("pro.yaml") && !text.contains("email") && text.contains("A private definition has a warning"), "{}", text);
        let public = crate::private::public_view(&ont, &set);
        assert!(super::validate(&public).diags.iter().all(|d| d.code != "W200"));
        assert_eq!((crate::data::masked_in(&public, "Client"), crate::data::masked_in(&ont, "Client")), (vec!["email".to_string()], vec!["email".to_string()]));
    }

    #[test]
    fn filler_text_and_typed_values_as_plain_text_are_w182_and_w183() {
        // 0.4.19, every name made up: a partner row filled "doesn't apply" text into fields it could leave empty,
        // and dates and a few repeated values were declared plain text
        let partner = "entity: Partner
properties:
  partner_id: { type: string, key: true }
  name: string
  warehouse_status: string
  media_sources_status: string
  onboarding_stage: { type: enum, values: [Not started, Started, Done, Not applicable] }
  status: string
  priority: string
  version_date: string
  notes: string
instances:
  - { partner_id: acme, name: Acme, warehouse_status: \"Not in scope for this partnership record; no warehouse handoff verified.\", media_sources_status: \"No measured-brand feed inventory established.\", onboarding_stage: Not started, status: open, priority: High, version_date: \"2026-12-01\", notes: Signed in November. }
  - { partner_id: globex, name: Globex, warehouse_status: BigQuery export each night., media_sources_status: N/A, onboarding_stage: Started, status: disputed, priority: Critical, version_date: \"2026-12-14\", notes: Applies to the pilot budget only. }
  - { partner_id: initech, name: Initech, warehouse_status: Snowflake share., media_sources_status: Meta and search feeds., onboarding_stage: Not applicable, status: open, priority: High, version_date: \"2026-12-15\", notes: Kick-off on 3 Dec. }
  - { partner_id: hooli, name: Hooli, warehouse_status: CSV drop., media_sources_status: Meta feeds., onboarding_stage: Done, status: disputed, priority: Critical, version_date: \"2026-12-16\", notes: \"Out of scope for the 2026 audit; Finance covers it.\" }
  - { partner_id: n/a, name: Not applicable, warehouse_status: Not applicable, media_sources_status: Not applicable, onboarding_stage: Done, status: open, priority: High, version_date: \"2026-12-16\", notes: A row for partners that have none. }
";
        // a category column whatever its name: "Not applicable" is one of its values, never filler
        let control = "entity: Control\nproperties:\n  control_id: { type: string, key: true }\n  applicability: string\ninstances:\n  - { control_id: c1, applicability: Applies }\n  - { control_id: c2, applicability: Not applicable }\n  - { control_id: c3, applicability: Applies }\n  - { control_id: c4, applicability: Not applicable }\n";
        let d = space(&[("ontology.yaml", "name: partners\n"), ("types/partner.yaml", partner), ("types/control.yaml", control)]);
        let ont = crate::load_ontology(&d).unwrap().0;
        let diags = super::validate(&ont).diags;
        let w182: Vec<&String> = diags.iter().filter(|x| x.code == "W182").map(|x| &x.message).collect();
        assert_eq!(w182.len(), 2, "acme's two fields and globex's N/A: {:?}", w182);
        assert!(w182.iter().any(|m| m.contains("row `acme`") && m.contains("`warehouse_status`") && m.contains("`media_sources_status`")), "{:?}", w182);
        assert!(w182.iter().all(|m| !m.contains("onboarding_stage") && !m.contains("`notes`") && !m.contains("initech")), "an enum's own words and ordinary text never: {:?}", w182);
        let w183: Vec<&String> = diags.iter().filter(|x| x.code == "W183").map(|x| &x.message).collect();
        assert_eq!(w183.len(), 1, "{:?}", w183);
        assert!(w183[0].contains("`version_date` (dates: `type: date`)") && w183[0].contains("`status` (disputed, open: `type: enum`, `values: [disputed, open]`)") && w183[0].contains("`priority` (Critical, High"), "{}", w183[0]);
        assert!(!diags.iter().any(|x| x.code == "W182" && (x.message.contains("row `n/a`") || x.message.contains("row `hooli`") || x.message.contains("Control"))), "a row of a table of reasons, a note whose words are the fact, a category column: {:?}", diags);
        // three rows "open, open, closed" are not yet a list; filler is never a value; a field decided as text is left alone
        let few = partner.replace("  - { partner_id: hooli", "  - { partner_id: hooliX").lines().filter(|l| !l.contains("hooliX") && !l.contains("partner_id: n/a")).collect::<Vec<_>>().join("\n");
        std::fs::write(d.join("types/partner.yaml"), &few).unwrap();
        let w = super::validate(&crate::load_ontology(&d).unwrap().0).diags.into_iter().filter(|x| x.code == "W183").map(|x| x.message).collect::<Vec<_>>();
        assert!(w.iter().all(|m| !m.contains("`status`") && !m.contains("`priority`")), "{:?}", w);
        std::fs::write(d.join("types/partner.yaml"), partner.replace("  status: string\n", "  status: { type: string, decided: [{ by: Priya Shah, at: 2026-12-15, statement: Status stays free text while the list settles. }] }\n")).unwrap();
        let w = super::validate(&crate::load_ontology(&d).unwrap().0).diags.into_iter().filter(|x| x.code == "W183").map(|x| x.message).collect::<Vec<_>>();
        assert!(w.iter().all(|m| !m.contains("`status`")) && w.iter().any(|m| m.contains("`priority`")), "{:?}", w);
        assert!(!w183[0].contains("warehouse_status") && !w183[0].contains("`name`"), "sentences and names are text: {}", w183[0]);
        // a personal field is never quoted by W182 or listed by W183, nor a row named by it
        let masked = partner.replace("  status: string\n", "  status: { type: string, sensitivity: personal }\n").replace("  warehouse_status: string\n", "  warehouse_status: { type: string, sensitivity: personal }\n").replace("  partner_id: { type: string, key: true }\n", "  partner_id: { type: string, key: true, sensitivity: personal }\n");
        std::fs::write(d.join("types/partner.yaml"), &masked).unwrap();
        let diags = super::validate(&crate::load_ontology(&d).unwrap().0).diags;
        let said: Vec<&String> = diags.iter().filter(|x| x.code == "W182" || x.code == "W183").map(|x| &x.message).collect();
        assert!(said.iter().all(|m| !m.contains("warehouse_status") && !m.contains("`status`") && !m.contains("disputed") && !m.contains("`acme`") && !m.contains("`globex`")), "{:?}", said);
        assert!(said.iter().any(|m| m.contains("row `#2`") && m.contains("media_sources_status")), "named by its place: {:?}", said);
        for t in ["Not in scope for this record", "N/A", "n/a: no feed", "Does not apply", "Doesn't apply here", "Doesn’t apply", "No client feed established yet", "Not applicable"] {
            assert!(super::says_not_applicable(t), "{:?}", t);
        }
        for t in ["Not started", "None of the above were signed", "No; the client said no", "Nightly export", "Notably large", "No owner yet", "No, established in 2019", "No outages since the feed was established"] {
            assert!(!super::says_not_applicable(t), "{:?}", t);
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_by_that_names_its_own_source_or_a_marked_name_is_w181() {
        // 0.4.19: decisions said `by: Harbor intake form` with `ref: Harbor intake form`; no guessing about companies
        let client = "entity: Client\nproperties:\n  client_id: { type: string, key: true }\ninstances:\n  - client_id: harbor-pine\n    decided:\n      - { by: Harbor intake form, at: 2026-12-14, source: { kind: document, ref: Harbor intake form }, statement: Which markets does the pilot cover?, status: open }\n      - { by: Coastline Partners, at: 2026-12-14, source: { kind: document, ref: Partner deck }, statement: Coastline supplies the spend exports., status: decided }\n      - { by: Priya Shah, at: 2026-12-14, source: { kind: call, ref: Kick-off call }, statement: Priya owns the data access., status: decided }\n";
        let d = space(&[("ontology.yaml", "name: harbor\n"), ("types/client.yaml", client)]);
        let w181 = |d: &PathBuf| -> Vec<String> { let ont = crate::load_ontology(d).unwrap().0; super::validate(&ont).diags.into_iter().filter(|x| x.code == "W181").map(|x| x.message).collect() };
        let got = w181(&d);
        assert_eq!(got.len(), 1, "{:?}", got);
        // a direct message named for the person who sent it is no W181
        std::fs::write(d.join("types/client.yaml"), client.replace("source: { kind: call, ref: Kick-off call }", "source: { kind: slack, ref: Priya Shah }")).unwrap();
        assert_eq!(w181(&d).len(), 1);
        assert!(got[0].contains("`by: Harbor intake form`") && got[0].contains("its source"), "{}", got[0]);
        // a name a person marked Not a person on People
        std::fs::write(d.join("people.yaml"), "people:\n  - name: Not a person\n    also: [Coastline Partners]\n").unwrap();
        let got = w181(&d);
        assert_eq!(got.len(), 2, "{:?}", got);
        assert!(got.iter().any(|m| m.contains("`by: Coastline Partners`") && m.contains("marked Not a person")), "{:?}", got);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn an_open_entry_that_reads_as_a_rule_is_w184_and_a_question_is_not() {
        // 0.4.21: ChatGPT filed its own working rules as open questions, `by` the company
        let term = "entity: AgreementTerm\ndescription: One term of an agreement.\nproperties:\n  term_id: { type: string, key: true }\n  status:\n    type: string\n    decided:\n      - { by: Acme, at: 2026-12-14, statement: Keep status as open text because new agreements can add states., status: open }\ninstances:\n  - { term_id: t1, status: draft }\n  - { term_id: t2, status: sent }\n  - { term_id: t3, status: signed }\n  - { term_id: t4, status: sent }\n  - { term_id: t5, status: draft }\n  - { term_id: t6, status: signed }\ndecided:\n  - { by: Acme, at: 2026-12-14, source: { kind: gmail, ref: globex-fee-thread }, statement: Record the counterproposal on implementation fee without inferring acceptance., status: open }\n  - { by: Priya Shah, at: 2026-12-12, statement: Which tables hold each brand's spend?, status: open }\n  - { by: Priya Shah, at: 2026-12-12, statement: Record whether Globex accepted the fee, status: open }\n  - { by: Priya Shah, at: 2026-12-13, statement: Keep or drop the old status?, status: open }\n  - { by: Priya Shah, at: 2026-12-13, statement: Track the fee in USD., status: conflict, source: [{ kind: gmail, ref: a }, { kind: call, ref: b }] }\n  - { id: q9, by: Priya Shah, at: 2026-12-10, statement: Treat Globex as the payer., status: open }\n  - { by: Priya Shah, at: 2026-12-15, statement: Globex pays., supersedes: q9 }\n  - { by: Priya Shah, at: 2026-12-11, statement: Use the old rate card for 2026., status: open, private: true }\n";
        let d = space(&[("ontology.yaml", "name: acme\n"), ("types/agreement_term.yaml", term)]);
        let diags = super::validate(&crate::load_ontology(&d).unwrap().0).diags;
        let w184: Vec<&String> = diags.iter().filter(|x| x.code == "W184").map(|x| &x.message).collect();
        assert_eq!(w184.len(), 2, "the two rules, not a question, not a conflict, not one answered, not a private one: {:?}", w184);
        assert!(w184.iter().any(|m| m.contains("entity AgreementTerm is not a question: \"Record the counterproposal on implementation fee without inferring acceptance\". It reads as a rule")), "{:?}", w184);
        assert!(w184.iter().any(|m| m.contains("field AgreementTerm.status") && m.contains("Keep status as open text")), "{:?}", w184);
        assert!(!w184.iter().any(|m| m.contains("rate card")), "a private decision is never quoted: {:?}", w184);
        // W184 has its fix, and is one an agent fixes
        let one = diags.iter().find(|x| x.code == "W184").unwrap();
        let fix = super::fix_for(one).unwrap();
        assert!(fix.contains("description") && fix.contains("set_decision_status") && fix.contains("ending in \"?\""), "{}", fix);
        assert!(super::agent_fixes(one));
        // the space's own name as `by` is W181 (0.4.21), and an AI's rule on the field quiets nothing: W183 still asks
        let w181: Vec<&String> = diags.iter().filter(|x| x.code == "W181").map(|x| &x.message).collect();
        assert_eq!(w181.len(), 2, "{:?}", w181);
        assert!(w181.iter().all(|m| m.contains("`by: Acme`") && m.contains("this space's name")), "{:?}", w181);
        assert!(diags.iter().any(|x| x.code == "W183" && x.message.contains("`status`")), "{:?}", diags);
        // a real question on the field quiets W183 while it waits; a choice someone made does too
        for (decided, quiet) in [("{ by: Priya Shah, at: 2026-12-16, statement: Are draft, sent and signed all the values status can have?, status: open }", true), ("{ by: Priya Shah, at: 2026-12-16, statement: Status stays free text; new agreements can add states. }", true)] {
            std::fs::write(d.join("types/agreement_term.yaml"), term.replace("{ by: Acme, at: 2026-12-14, statement: Keep status as open text because new agreements can add states., status: open }", decided)).unwrap();
            let diags = super::validate(&crate::load_ontology(&d).unwrap().0).diags;
            assert_eq!(!diags.iter().any(|x| x.code == "W183"), quiet, "{} {:?}", decided, diags);
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_by_that_names_a_source_here_is_w181_and_a_person_of_that_name_is_not() {
        let client = "entity: Client\nproperties:\n  client_id: { type: string, key: true }\ndecided:\n  - { by: Globex weekly, at: 2026-12-14, statement: Spend arrives every Monday. }\n  - { by: Sam Lee, at: 2026-12-14, statement: Sam keeps the rate card. }\n";
        let src = "sources:\n  - connection: globex_weekly\n    kind: csv\n    path: data/x.csv\n";
        let d = space(&[("ontology.yaml", "name: Sam Lee\n"), ("types/client.yaml", client), ("sources/globex.yaml", src)]);
        let w181 = |d: &PathBuf| -> Vec<String> { super::validate(&crate::load_ontology(d).unwrap().0).diags.into_iter().filter(|x| x.code == "W181").map(|x| x.message).collect() };
        let got = w181(&d);
        assert!(got.iter().any(|m| m.contains("`by: Globex weekly`") && m.contains("a source here")), "{:?}", got);
        assert!(got.iter().any(|m| m.contains("`by: Sam Lee`") && m.contains("this space's name")), "{:?}", got);
        // a name People has (an owner) is a person, whatever the space is called
        std::fs::write(d.join("types/client.yaml"), client.replace("entity: Client\n", "entity: Client\nowner: Sam Lee\n")).unwrap();
        let got = w181(&d);
        assert!(!got.iter().any(|m| m.contains("Sam Lee")), "{:?}", got);
        assert_eq!(got.len(), 1, "{:?}", got);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_word_may_mean_a_field_and_a_link_of_that_name_wins() {
        // 0.4.21: `means: Client.onboarding_contact`, no new key
        let client = "entity: Client\nproperties:\n  client_id: { type: string, key: true }\n  onboarding_contact: { type: string, description: The person at the client who runs onboarding. }\n  partner: string\nrelationships:\n  partner: { to: Client, cardinality: many-to-one, via: partner }\n";
        let glossary = "terms:\n  - { term: POC, means: Client.onboarding_contact }\n  - { term: point of contact, means: Client.onboarding_contact }\n  - { term: nope, means: Client.no_such_field }\n  - { term: ally, means: Client.partner }\n";
        let d = space(&[("ontology.yaml", "name: acme\n"), ("types/client.yaml", client), ("glossary.yaml", glossary)]);
        let ont = crate::load_ontology(&d).unwrap().0;
        let w108: Vec<String> = super::validate(&ont).diags.into_iter().filter(|x| x.code == "W108").map(|x| x.message).collect();
        assert_eq!(w108.len(), 1, "{:?}", w108);
        assert!(w108[0].contains("Client.no_such_field") && w108[0].contains("`Entity.field`"), "{:?}", w108);
        assert_eq!(ont.word_field("Client.onboarding_contact"), Some(("Client".into(), "onboarding_contact".into())));
        assert_eq!(ont.word_field("Client.partner"), None, "the link wins");
        assert_eq!(ont.word_target("Client.partner"), Some(crate::ontology::WordTarget::Thing(crate::ontology::Kind::Relationship)));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn open_with_a_full_stop_reads_open_and_status_words_do_not() {
        // 0.4.19: "Open. Meta is a candidate, not a selection." was never flagged
        for open in ["Open. Meta is a candidate, not a selection.", "open. which market comes first", "Open: who approves", "Open - the pilot channel", "Open – the KPI", "TBD", "To confirm: the budget", "\"Open. Quoted too\"", "Open: 2027 budget owner?", "Open: Monitoring vendor not chosen", "Open: Month-end close owner?", "Open: Sunset date for the legacy feed?", "Open: Satisfaction survey owner?", "Open: daily budget cap: who sets it?"] {
            assert!(super::reads_open(open), "{:?} reads as an open question", open);
        }
        // a status word, a name, an hours line and a flag never do
        for not in ["Open.", "open", "Open", "open.", "Open.ai is the vendor", "Opening hours are 9 to 5", "open: true", "Opened on 3 March", "Open-ended survey", "Openly shared", "OpenAI", "Open data portal", "Open source licence", "Open: 9am to 5pm", "Open: Mon–Fri 9–5", "Open: Monday to Friday", "Open: Sat, Sun", "Open: daily 8 to 6", "Open: 09:00 to 17:00", "Open 24/7", "open: false", "To confirm your booking, reply YES"] {
            assert!(!super::reads_open(not), "{:?} is not an open question", not);
        }
    }

    fn space(files: &[(&str, &str)]) -> PathBuf {
        // one folder per call: tests run in parallel, and two with the same number of files
        // used to share (and delete) one folder
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let d = std::env::temp_dir().join(format!("lorefile-strict-{}-{}", std::process::id(), n));
        let _ = std::fs::remove_dir_all(&d);
        for (rel, text) in files {
            let p = d.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
        d
    }

    #[test]
    fn a_hand_written_description_past_2000_characters_is_a_warning_only() {
        // W194 (0.4.24): every op refuses one; written by hand it is kept, said once per description
        let long = "Globex asked about the November invoices again. ".repeat(50);
        let n = crate::ontology::grouped(long.trim().chars().count());
        let at = "y".repeat(2000);
        let d = space(&[
            ("ontology.yaml", "name: acme\nformat: 5\nareas:\n  - name: Partners\n    description: Who we work with.\n"),
            ("types/partner.yaml", &format!("entity: Partner\ndescription: {long}\nproperties:\n  code: {{ type: string, key: true, description: {at} }}\n  terms: {{ type: string, description: {long} }}\nrelationships:\n  billed_by: {{ to: Partner, cardinality: many-to-one, description: {long} }}\n")),
            ("glossary.yaml", &format!("terms:\n  - term: supplier\n    means: Partner\n    description: {long}\n")),
            ("constraints/partners.yaml", &format!("constraints:\n  - {{ id: P-1, name: coded, applies_to: Partner, rule: 'self.code != \"\"', severity: warn, rationale: {long} }}\n")),
        ]);
        let ont = crate::load_ontology(&d).unwrap().0;
        let diags = super::validate(&ont).diags;
        let w194: Vec<(&str, Option<&super::Subject>, &str)> = diags.iter().filter(|x| x.code == "W194").map(|x| (x.file.as_str(), x.subject.as_ref(), x.message.as_str())).collect();
        assert!(w194.iter().all(|(_, _, m)| m.contains(&format!(" is {n} characters; a description says what it is in a paragraph (2,000 characters at most)"))), "{:?}", w194);
        let said: Vec<&str> = w194.iter().map(|(_, _, m)| m.split(" is ").next().unwrap()).collect();
        assert_eq!(said, ["Partner's description", "Partner.terms's description", "link `Partner.billed_by`'s description", "the guardrail P-1's rationale", "the word supplier's description"]);
        assert!(w194.iter().all(|(_, s, _)| s.is_some()), "each on what it is about");
        assert!(diags.iter().filter(|x| x.code == "W194").all(|x| x.level == super::Level::Warning));
        assert!(!diags.iter().any(|x| x.level == super::Level::Error), "a warning only (format 5 is frozen): {:?}", diags.iter().filter(|x| x.level == super::Level::Error).collect::<Vec<_>>());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_field_reached_across_a_link_is_checked_on_the_linked_entity() {
        let d = space(&[
            ("ontology.yaml", "name: bags\nformat: 5\n"),
            ("fields/limits.yaml", "field_set: limits\ndescription: Limits.\nproperties: { capacity_kg: { type: number, description: c } }\n"),
            ("types/equipment.yaml", "entity: Equipment\ndescription: e\nproperties: { serial: { type: string, key: true, description: s } }\n"),
            ("types/unit.yaml", "entity: BagDropUnit\ndescription: u\nextends: Equipment\nincludes: [limits]\nproperties: { max_weight_kg: { type: number, description: m } }\n"),
            ("types/bag.yaml", "entity: Bag\ndescription: b\nproperties: { tag: { type: string, key: true, description: t }, weight_kg: { type: number, description: w }, labels: { type: json, description: l } }\nrelationships:\n  dropped_at: { to: BagDropUnit, cardinality: many-to-one, description: d, properties: { fee: number } }\n"),
            ("actions/drop_bag.yaml", "action: drop_bag\ndescription: Drop a bag.\ninputs: { bag: Bag, unit: BagDropUnit }\n"),
            ("constraints/bags.yaml", "constraints:\n  - { id: B-1, name: misspelt across the link, applies_to: Bag.dropped_at, rule: 'bag.weight_kg <= bag_drop_unit.max_weigth_kg', severity: warn }\n  - { id: B-2, name: right across the link, applies_to: Bag.dropped_at, rule: 'bag.weight_kg <= bag_drop_unit.max_weight_kg && to.capacity_kg > 0 && to.serial != \"\" && edge.fee >= 0', severity: warn }\n  - { id: B-3, name: the link's own field, applies_to: Bag.dropped_at, rule: 'edge.fees >= 0', severity: warn }\n  - { id: B-4, name: on the action, applies_to: drop_bag, rule: 'unit.max_wieght_kg >= bag.weight_kg && unit.serial != \"\"', severity: warn }\n  - { id: B-5, name: on the entity, applies_to: Bag, rule: 'self.weight_kgs > 0 && bag.weight_kg > 0 && bag.labels.exists(l, l.code == \"X\")', severity: warn }\n"),
        ]);
        let ont = Ontology::from_raw(loader::load(&d).unwrap());
        let report = super::validate(&ont);
        let w104: Vec<String> = report.diags.iter().filter(|x| x.code == "W104").map(|x| x.message.clone()).collect();
        assert!(w104.iter().any(|m| m == "rule B-1 references `bag_drop_unit.max_weigth_kg`, which is not a field of `BagDropUnit` (did you mean `bag_drop_unit.max_weight_kg`?)"), "{:?}", w104);
        assert!(!w104.iter().any(|m| m.contains("B-2")), "its own field, a parent's and a field set's, and the link's: {:?}", w104);
        assert!(w104.iter().any(|m| m.starts_with("rule B-3 references `edge.fees`, which is not a field of the link `Bag.dropped_at`")), "{:?}", w104);
        assert!(w104.iter().any(|m| m.starts_with("rule B-4 references `unit.max_wieght_kg`, which is not a field of `BagDropUnit`")), "{:?}", w104);
        assert!(!w104.iter().any(|m| m.contains("unit.serial")), "{:?}", w104);
        assert!(w104.iter().any(|m| m.starts_with("rule B-5 references `self.weight_kgs`, which is not a field of `Bag`")), "{:?}", w104);
        assert!(!w104.iter().any(|m| m.contains("l.code") || m.contains("bag.labels") || m.contains("bag.weight_kg")), "a name the rule binds itself is not a field read: {:?}", w104);
        assert_eq!(w104.len(), 4, "{:?}", w104);
        assert!(report.diags.iter().filter(|x| x.code == "W104").all(|x| x.subject.as_ref().map(|s| s.kind) == Some("guardrail")));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// The codes `validate` gives a space, each with what it is about.
    fn coded(files: &[(&str, &str)], code: &str) -> Vec<String> {
        let d = space(files);
        let ont = Ontology::from_raw(loader::load(&d).unwrap());
        let report = super::validate(&ont);
        let _ = std::fs::remove_dir_all(&d);
        report.diags.iter().filter(|x| x.code == code).map(|x| x.subject.as_ref().map(|s| s.name.clone()).unwrap_or_default() + ": " + &x.message).collect()
    }

    /// W171 (0.4.14): an entity with fields and no key, its own or its parent's; never twice with W103,
    /// on a kind whose parent has none either, or on a parent whose rows are its kinds'.
    #[test]
    fn w171_an_entity_with_fields_and_no_key() {
        let base = ("ontology.yaml", "name: keys\nformat: 5\n");
        let src = ("sources/wh.yaml", "connection: wh\nkind: bigquery\n");
        let w = coded(&[base, ("types/spend.yaml", "entity: Spend\ndescription: s\nproperties: { date: date, location: string, spend: number }\n")], "W171");
        assert_eq!(w.len(), 1, "{:?}", w);
        assert!(w[0].starts_with("Spend: entity `Spend` has fields and no key, so nothing says how one row is told apart from another"), "{:?}", w);
        // a key of several fields, and a kind that inherits it: nothing
        assert!(coded(&[base, ("types/spend.yaml", "entity: Spend\ndescription: s\nproperties: { date: { type: date, key: true }, location: { type: string, key: true }, spend: number }\n"), ("types/acme.yaml", "entity: AcmeSpend\ndescription: a\nextends: Spend\n")], "W171").is_empty());
        // no fields: nothing to tell apart
        assert!(coded(&[base, ("types/x.yaml", "entity: X\ndescription: x\n")], "W171").is_empty());
        // bound to a source: W103 says it, W171 doesn't
        let files = [base, src, ("types/spend.yaml", "entity: Spend\ndescription: s\nproperties: { date: date, spend: number }\nsource: { connection: wh, table: spend }\n")];
        assert!(coded(&files, "W171").is_empty() && coded(&files, "W103").len() == 1);
        // a kind of a keyless parent: the parent's to fix, said once
        let w = coded(&[base, ("types/spend.yaml", "entity: Spend\ndescription: s\nproperties: { date: date, spend: number }\n"), ("types/acme.yaml", "entity: AcmeSpend\ndescription: a\nextends: Spend\n")], "W171");
        assert_eq!(w.len(), 1, "{:?}", w);
        assert!(w[0].starts_with("Spend:"), "{:?}", w);
        // a parent whose rows are its kinds': each kind needs its own key, and says so
        let w = coded(&[base, src, ("types/spend.yaml", "entity: Spend\ndescription: s\nrows: kinds\nproperties: { date: date, spend: number }\n"), ("types/acme.yaml", "entity: AcmeSpend\ndescription: a\nextends: Spend\nsource: { connection: wh, table: acme }\n")], "W171");
        assert!(w.is_empty(), "the bound kind hears W103 instead: {:?}", w);
    }

    /// W172 (0.4.14): a link no field connects. Quiet with `via:`, a table, `resolved: elsewhere`, a field
    /// named as the other end's key (either way round), and where W135 already speaks.
    #[test]
    fn w172_a_link_nothing_connects() {
        let base = ("ontology.yaml", "name: links\nformat: 5\n");
        let contract = ("types/contract.yaml", "entity: Contract\ndescription: c\nproperties: { contract_id: { type: string, key: true } }\n");
        let spend = |link: &str| format!("entity: Spend\ndescription: s\nproperties: {{ spend_id: {{ type: string, key: true }}, contract_ref: string }}\nrelationships:\n  defined_by: {{ to: Contract, cardinality: many-to-one{} }}\n", link);
        let w = coded(&[base, contract, ("types/spend.yaml", &spend(""))], "W172");
        assert_eq!(w.len(), 1, "{:?}", w);
        assert!(w[0].starts_with("Spend: link `Spend.defined_by` joins Spend to Contract, but no field says which rows go together"), "{:?}", w);
        for fixed in [", via: contract_ref", ", resolved: elsewhere", ", source: { connection: wh, table: pairs, from_key: spend_id, to_key: contract_id }"] {
            let files = [base, contract, ("sources/wh.yaml", "connection: wh\nkind: bigquery\n"), ("types/spend.yaml", &spend(fixed))];
            assert!(coded(&files, "W172").is_empty(), "{}", fixed);
        }
        // a field named as the other end's key, on either end
        let named = "entity: Spend\ndescription: s\nproperties: { spend_id: { type: string, key: true }, contract_id: string }\nrelationships:\n  defined_by: { to: Contract, cardinality: many-to-one }\n";
        assert!(coded(&[base, contract, ("types/spend.yaml", named)], "W172").is_empty());
        let reverse = "entity: Contract\ndescription: c\nproperties: { contract_id: { type: string, key: true } }\nrelationships:\n  covers: { to: Spend, cardinality: one-to-many }\n";
        assert!(coded(&[base, ("types/contract.yaml", reverse), ("types/spend.yaml", named)], "W172").is_empty());
        // both keyed `id` with a guardrail: W135 says it, W172 doesn't
        let files = [
            base,
            ("types/a.yaml", "entity: A\ndescription: a\nproperties: { id: { type: string, key: true } }\nrelationships:\n  to_b: { to: B, cardinality: many-to-one }\n"),
            ("types/b.yaml", "entity: B\ndescription: b\nproperties: { id: { type: string, key: true } }\n"),
            ("constraints/c.yaml", "constraints:\n  - { id: C-1, name: guarded, applies_to: A.to_b, rule: 'true', severity: warn }\n"),
        ];
        assert_eq!((coded(&files, "W135").len(), coded(&files, "W172").len()), (1, 0));
        // a key of several fields: a daily spend row names its day and place in the daily revenue table
        let spend = "entity: Spend\ndescription: s\nproperties: { date: { type: date, key: true }, location: { type: string, key: true }, campaign_id: { type: string, key: true } }\nrelationships:\n  same_day: { to: Revenue, cardinality: many-to-one }\n";
        let revenue = |link: &str| format!("entity: Revenue\ndescription: r\nproperties: {{ date: {{ type: date, key: true }}, location: {{ type: string, key: true }} }}\n{}", link);
        assert!(coded(&[base, ("types/spend.yaml", spend), ("types/revenue.yaml", &revenue(""))], "W172").is_empty());
        // the other way round too: each spend row names the revenue day it falls on
        let back = revenue("relationships:\n  spends: { to: Spend, cardinality: one-to-many }\n");
        assert!(coded(&[base, ("types/spend.yaml", spend), ("types/revenue.yaml", &back)], "W172").is_empty());
        // a key field the holder lacks: nothing connects
        let thin = "entity: Plan\ndescription: p\nproperties: { plan_id: { type: string, key: true }, date: date }\nrelationships:\n  for_day: { to: Revenue, cardinality: many-to-one }\n";
        assert!(coded(&[base, ("types/plan.yaml", thin), ("types/revenue.yaml", &revenue(""))], "W172").iter().any(|w| w.contains("`Plan.for_day`")));
        // two tables keyed alike are not linked by their own keys
        let twin = "entity: Orders\ndescription: o\nproperties: { date: { type: date, key: true }, location: { type: string, key: true } }\nrelationships:\n  same_day: { to: Revenue, cardinality: one-to-one }\n";
        assert_eq!(coded(&[base, ("types/orders.yaml", twin), ("types/revenue.yaml", &revenue(""))], "W172").len(), 1);
        // a link to a retired entity: nobody fixes it
        let old = "entity: Contract\ndescription: c\nretired: { since: 2026-11-01, use: Spend }\nproperties: { contract_id: { type: string, key: true } }\n";
        assert!(coded(&[base, ("types/contract.yaml", old), ("types/spend.yaml", &spend_link(""))], "W172").is_empty());
    }

    fn spend_link(link: &str) -> String {
        format!("entity: Spend\ndescription: s\nproperties: {{ spend_id: {{ type: string, key: true }}, contract_ref: string }}\nrelationships:\n  defined_by: {{ to: Contract, cardinality: many-to-one{} }}\n", link)
    }

    /// W173 (0.4.14): text fields that say where data lives, on an entity with no binding of its own.
    /// Narrow: only the listed names, only text, never on a bound entity, never an inherited field.
    #[test]
    fn w173_where_data_lives_held_as_text() {
        let base = ("ontology.yaml", "name: where\nformat: 5\n");
        let w = coded(&[base, ("types/m.yaml", "entity: TableMapping\ndescription: m\nproperties: { mapping_id: { type: string, key: true }, warehouse: string, schema_name: string, table_name: { type: string, description: t }, geo_level: string }\n")], "W173");
        assert_eq!(w.len(), 1, "{:?}", w);
        assert!(w[0].starts_with("TableMapping: entity `TableMapping` keeps `warehouse`, `schema_name` and `table_name` as text. This looks like where data lives: use a source and a binding. Name the system with `add_source`"), "{:?}", w);
        assert!(w[0].ends_with("Leave out any table nobody has named: `where_is` never finds a table written in a field"), "{:?}", w);
        // an ordinary word alone is not where data lives (a shipment's warehouse, a connecting flight); two together are
        assert!(coded(&[base, ("types/s.yaml", "entity: Shipment\ndescription: s\nproperties: { shipment_id: { type: string, key: true }, warehouse: string }\n")], "W173").is_empty());
        assert!(coded(&[base, ("types/f.yaml", "entity: Flight\ndescription: f\nproperties: { flight_id: { type: string, key: true }, connection: string, table: string }\n")], "W173").len() == 1);
        // bound to a source: a row of a table about tables (a sync log), not where this entity lives
        assert!(coded(&[base, ("sources/wh.yaml", "connection: wh\nkind: bigquery\n"), ("types/m.yaml", "entity: SyncedTable\ndescription: m\nproperties: { row_id: { type: string, key: true }, table_name: string }\nsource: { connection: wh, table: synced }\n")], "W173").is_empty());
        // not text, or not one of the names
        assert!(coded(&[base, ("types/m.yaml", "entity: Booking\ndescription: b\nproperties: { booking_id: { type: string, key: true }, table: integer, project_id: string, warehouse_status: string }\n")], "W173").is_empty());
        // a kind's inherited field is its parent's to fix
        let w = coded(&[base, ("types/m.yaml", "entity: Mapping\ndescription: m\nproperties: { mapping_id: { type: string, key: true }, table_name: string }\n"), ("types/k.yaml", "entity: AcmeMapping\ndescription: k\nextends: Mapping\n")], "W173");
        assert_eq!(w.len(), 1, "{:?}", w);
        assert!(w[0].starts_with("Mapping:"), "{:?}", w);
    }

    #[test]
    fn a_misspelled_key_is_an_error_not_a_silent_downgrade() {
        let d = space(&[
            ("ontology.yaml", "name: strict\nformat: 5\n"),
            ("types/order.yaml", "entity: Order\nproperties: { order_id: { type: string, key: true }, status: string }\n"),
            ("constraints/o.yaml", "constraints:\n  - { id: O-1, name: x, applies_to: Order, rule: status == 'paid', severty: block, rationale: r }\n"),
        ]);
        let ont = Ontology::from_raw(loader::load(&d).unwrap());
        let report = super::validate(&ont);
        assert!(!report.ok(), "{:?}", report.diags);
        assert!(report.errors().iter().any(|e| e.message.contains("severty")), "the message names the key: {:?}", report.diags);
        assert!(ont.constraints.is_empty(), "the rule was not loaded with a guessed severity");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_file_only_error_names_the_entity_only_when_its_file_holds_one() {
        let d = space(&[
            ("ontology.yaml", "name: subj\nformat: 5\n"),
            ("types/one.yaml", "entity: One\ndescription: o\niri: \"nope:One\"\nproperties: { id: { type: string, key: true, description: id } }\n"),
            ("types/two.yaml", "entities:\n  - entity: Two\n    description: t\n    iri: \"nope:Two\"\n    properties: { id: { type: string, key: true, description: id } }\n  - entity: Three\n    description: t\n    properties: { id: { type: string, key: true, description: id } }\n"),
        ]);
        let report = super::validate(&Ontology::from_raw(loader::load(&d).unwrap()));
        let e17 = |file: &str| report.diags.iter().find(|x| x.code == "E017" && x.file == file).unwrap_or_else(|| panic!("{:?}", report.diags)).subject.clone();
        assert_eq!(e17("types/one.yaml").map(|s| s.name), Some("One".to_string()));
        assert_eq!(e17("types/two.yaml"), None, "a list file holds two entities: the error is about the file, so the space");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_from_user_binding_compiles_clean() {
        let d = space(&[
            ("ontology.yaml", "name: t\nformat: 5\n"),
            ("glossary.yaml", "terms: []\n"),
            ("sources/user_files.yaml", "connection: user_files\nkind: from_user\ndescription: Files people hand to an agent.\n"),
            ("types/promo_sale.yaml", "entity: PromoSale\ndescription: One order line.\nproperties: { line_id: { type: string, key: true, description: One line. }, revenue: { type: number, description: Paid. } }\nsource: { connection: user_files, table: promo_sales, key: line_id }\n"),
        ]);
        let report = super::validate(&Ontology::from_raw(loader::load(&d).unwrap()));
        assert!(report.diags.is_empty(), "no E012, no W106 for a file nobody keeps here: {:?}", report.diags);
        let _ = std::fs::remove_dir_all(&d);
    }
}

// W195 (0.4.29): one customer's definitions beside the rest of a space
#[cfg(test)]
#[path = "validate_layout_tests.rs"]
mod layout_tests;
