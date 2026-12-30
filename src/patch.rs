//! Friendly edits. The page sends a small operation (describe a field, add a
//! link, add a guardrail, create a thing); this turns it into the full text of
//! one YAML file, which then goes through `edit::apply` like any other write,
//! so it is compiled and checked before anything touches disk.
//!
//! Type files are rewritten through serde_yaml, which keeps key order but
//! drops comments in that one file. Guardrails are appended as text and keep
//! the file as it was.

use crate::edit;
use crate::loader::Overrides;
use crate::ontology::{snake, Ontology};
use crate::schema::{Decision, Domain, SubArea};
use serde_json::{json, Value as Json};
use serde_yaml::{Mapping, Value as Yaml};
use std::collections::HashMap;

/// What an operation plans against: the compiled ontology plus the files a
/// batch has already changed but not written. A second op on the same file
/// reads the first op's text, not the disk. An empty text is a file that isn't there any more.
pub struct Workspace<'a> {
    pub ont: &'a Ontology,
    pub pending: &'a HashMap<String, String>,
}

impl Workspace<'_> {
    fn exists(&self, rel: &str) -> bool {
        self.pending.get(rel).map(|t| !t.is_empty()).unwrap_or_else(|| crate::store::is_file(&self.ont.root, rel))
    }

    /// A path made up here, as the space spells it (`onename::there`).
    pub(crate) fn made(&self, rel: &str) -> String {
        crate::onename::there(&self.ont.root, self.pending.keys(), rel)
    }

    fn read(&self, rel: &str) -> Result<String, String> {
        if let Some(t) = self.pending.get(rel) {
            return Ok(t.clone());
        }
        crate::store::read(&self.ont.root, rel).map_err(|e| format!("reading {}: {}", rel, e))
    }
}

/// Several ops as one change. Each op is planned against the ontology as it
/// would be after the ones before it, so "add the source, then the entity,
/// then bind it, then the metric" works in one sitting. Returns the final text
/// of every touched file plus one sentence per op.
pub struct BatchPlan {
    pub files: Vec<(String, String)>,
    pub summaries: Vec<String>,
    pub kinds: Vec<(String, String)>,
    /// The file each op wrote, in op order: `summaries[i]` belongs to `op_files[i]`.
    pub op_files: Vec<String>,
}

impl BatchPlan {
    /// The sentences of the ops that wrote `file`, joined: a file's own heading.
    pub fn summary_for(&self, file: &str) -> String {
        self.summaries.iter().zip(self.op_files.iter()).filter(|(s, f)| f.as_str() == file && !s.is_empty()).map(|(s, _)| s.as_str()).collect::<Vec<_>>().join("; ")
    }

    /// Every op's sentence, in order, without the empty ones a multi-file op leaves on its other files.
    pub fn sentences(&self) -> Vec<String> {
        self.summaries.iter().filter(|s| !s.is_empty()).cloned().collect()
    }
}

/// Ops that write more than one file, so they go through `plan_many` and are saved as one change.
pub const MULTI_FILE_OPS: [&str; 4] = ["make_parent", "rename_area", "move_to_area", "add_template"];

/// Does this one op write several files?
pub fn multi_file(op: &Json) -> bool {
    MULTI_FILE_OPS.contains(&field(op, "op"))
}

pub fn plan_many(ont: &Ontology, ops: &[Json]) -> Result<BatchPlan, String> {
    plan_many_over(ont, &[], ops)
}

/// A source's name as an op may carry it, `globex-bigquery`: written as the file's `globex_bigquery`, in `add_source` and in
/// every op of the same call (or a later one) that names it, so a name a person would type isn't refused for its hyphen
/// (0.4.38). A name some source already has stays as it is.
pub fn plain_connections(ont: &Ontology, body: &mut Json) {
    let plain = |n: &str| n.trim().replace(['-', ' '], "_");
    let may = |n: &str| n.trim().contains(['-', ' ']) && n.trim().chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | ' '));
    let mut made: Vec<String> = ont.sources.keys().cloned().collect();
    let ops: &mut [Json] = match body {
        Json::Object(o) if o.get("ops").is_some_and(|x| x.is_array()) => o.get_mut("ops").and_then(|x| x.as_array_mut()).map(Vec::as_mut_slice).unwrap_or_default(),
        one => std::slice::from_mut(one),
    };
    for op in ops {
        let Some(name) = op["connection"].as_str().map(str::to_string) else { continue };
        let adds = field(op, "op") == "add_source";
        if may(&name) && !ont.sources.contains_key(name.trim()) && (adds || made.contains(&plain(&name))) {
            op["connection"] = Json::String(plain(&name));
        }
        if adds {
            made.push(field(op, "connection").to_string());
        }
    }
}

/// An AI's new entity in an area nobody listed yet (0.4.38): the area is added with it, before it, so the space's list of
/// areas holds it. Only where the space keeps such a list, and never for a name that reads like a listed one written
/// wrong: W120 asks about that one.
pub fn list_areas(ont: &Ontology, body: &mut Json) {
    if ont.manifest.domains.is_empty() {
        return;
    }
    let batch = body.get("ops").is_some_and(|o| o.is_array());
    let ops: Vec<Json> = if batch { body["ops"].as_array().cloned().unwrap_or_default() } else { vec![body.clone()] };
    let mut known: Vec<String> = ont.area_names();
    let mut out: Vec<Json> = Vec::new();
    let had = ops.len();
    for op in ops {
        match field(&op, "op") {
            "add_area" => known.push(field(&op, "name").to_string()),
            "add_type" => {
                let area = [field(&op, "domain"), field(&op, "area")].into_iter().find(|a| !a.is_empty()).unwrap_or("").to_string();
                let same = known.iter().any(|k| k.eq_ignore_ascii_case(&area));
                let like = known.iter().any(|k| area.len() > 3 && crate::ontology::edit_distance(&k.to_lowercase(), &area.to_lowercase()) <= 2);
                if !area.is_empty() && !same && !like && area_path_ok(&area).is_ok() {
                    out.push(json!({ "op": "add_area", "name": area }));
                    known.push(area);
                }
            }
            _ => {}
        }
        out.push(op);
    }
    if out.len() == had || out.len() > 40 {
        return;
    }
    if batch {
        body["ops"] = Json::Array(out);
    } else if let (Some(mut op), Some(o)) = (out.pop(), body.as_object_mut()) {
        // what is said of the save stays beside the ops
        const BESIDE: [&str; 6] = ["space", "title", "reason", "replaces", "whole", "release"];
        if let Some(op) = op.as_object_mut() {
            BESIDE.iter().for_each(|k| {
                op.remove(*k);
            });
        }
        o.retain(|k, _| BESIDE.contains(&k.as_str()));
        out.push(op);
        o.insert("ops".into(), Json::Array(out));
    }
}

/// A correction that asks the same question, or records the same decision, again (0.4.38: with the name it is `by` put
/// right, say): the file with the first one taken out, so it is there once. Only an entry nobody published: `main` is the
/// space as everyone else reads it. `None` when there is nothing to take out.
pub fn without_same_entry(ws: &Workspace, main: &Ontology, op: &Json) -> Option<(String, String)> {
    let plain = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ").trim_end_matches(['.', '?', '!']).to_lowercase();
    let said = |d: &Mapping| d.get(key("statement")).map(crate::ontology::yaml_words).map(|s| plain(&s)).unwrap_or_default();
    if field(op, "op") != "add_decision" {
        return None;
    }
    let one = match op.get("decided")? {
        Json::Array(a) if a.len() == 1 => a[0].clone(),
        d @ Json::Object(_) => d.clone(),
        _ => return None,
    };
    let statement = plain(one["statement"].as_str()?);
    if statement.is_empty() || crate::decisions::all(main).iter().any(|r| plain(&r.statement) == statement) {
        return None;
    }
    let target = target_canon(ws, decision_target(op, "add_decision").ok()?);
    let file = target_file(ws, &target).ok()?;
    let text = ws.read(&file).ok()?;
    let mut gone = false;
    let out = edit_holder(&text, &file, &target, &mut |m| {
        match m.get_mut(key("decided")) {
            Some(Yaml::Sequence(list)) => {
                let had = list.len();
                list.retain(|d| d.as_mapping().is_none_or(|d| said(d) != statement));
                gone = list.len() < had;
            }
            Some(Yaml::Mapping(d)) if said(d) == statement => gone = true,
            _ => {}
        }
        if gone && m.get(key("decided")).is_some_and(|d| d.is_mapping() || d.as_sequence().is_some_and(|l| l.is_empty())) {
            m.remove(key("decided"));
        }
        Ok(())
    })
    .ok()?;
    gone.then_some((file, out))
}

/// `plan_many` on top of files not written yet (a proposal being accepted with a person's
/// fixes): the ops read those texts, and the result holds them plus whatever the ops changed.
pub fn plan_many_over(ont: &Ontology, start: &[(String, String)], ops: &[Json]) -> Result<BatchPlan, String> {
    if ops.len() > 40 {
        return Err("at most 40 ops in one batch".into());
    }
    plan_many_unbounded(ont, start, ops)
}

/// `plan_many_over` without the 40-op limit, which is the agent's: a tool's own plan (`learn_schema`,
/// 0.4.22) goes through the same planner however many ops it makes. Never reached from the MCP `ops`.
pub(crate) fn plan_many_unbounded(ont: &Ontology, start: &[(String, String)], ops: &[Json]) -> Result<BatchPlan, String> {
    if ops.is_empty() {
        return Err("`ops` is empty".into());
    }
    let mut pending: HashMap<String, String> = start.iter().cloned().collect();
    let mut order: Vec<String> = start.iter().map(|(f, _)| f.clone()).collect();
    let mut summaries = Vec::new();
    let mut kinds = Vec::new();
    let mut op_files = Vec::new();
    // an empty text is a file that isn't there any more
    let laid = |pending: &HashMap<String, String>| -> Overrides { pending.iter().map(|(k, v)| (k.clone(), Some(v.clone()).filter(|v| !v.is_empty()))).collect() };
    let mut current: Option<Ontology> = if start.is_empty() { None } else { Some(edit::compile_many(&ont.root, &laid(&pending)).map_err(|e| format!("{:#}", e))?) };
    // `make_parent` stands for several ops, planned one after another; an area op may write
    // several files at once. Both are worked out when their turn comes, against what came before.
    let mut queue: std::collections::VecDeque<(usize, Json)> = ops.iter().cloned().enumerate().collect();
    while let Some((i, op)) = queue.pop_front() {
        if field(&op, "op").starts_with('_') {
            return Err(format!("op {}: unknown op `{}`", i + 1, field(&op, "op")));
        }
        let ws = Workspace { ont: current.as_ref().unwrap_or(ont), pending: &pending };
        let patches: Vec<Patch> = if field(&op, "op") == "make_parent" {
            let ex = expand_make_parent(&ws, &op).map_err(|e| format!("op {} (make_parent): {}", i + 1, e))?;
            for e in ex.into_iter().rev() {
                queue.push_front((i, e));
            }
            continue;
        } else if field(&op, "op") == "add_template" {
            // the templates' files at once: entities, guardrails, links, words, and the manifest's areas and `started_from`
            check_fields(&op).map_err(|e| format!("op {} (add_template): {}", i + 1, e))?;
            crate::templates::plan_add(&ws, &op).map_err(|e| format!("op {} (add_template): {}", i + 1, e))?
        } else if AREA_OPS.contains(&field(&op, "op")) {
            plan_area(&ws, &op).map_err(|e| format!("op {} ({}): {}", i + 1, field(&op, "op"), e))?
        } else {
            vec![plan_in(&ws, &op).map_err(|e| format!("op {} ({}): {}", i + 1, field(&op, "op"), e))?]
        };
        for p in patches {
            if !pending.contains_key(&p.file) {
                order.push(p.file.clone());
            }
            pending.insert(p.file.clone(), p.text.clone());
            summaries.push(p.summary.clone());
            kinds.push((p.kind.clone(), p.name.clone()));
            op_files.push(p.file.clone());
        }
        // the next op sees the ontology with everything so far in place
        current = Some(edit::compile_many(&ont.root, &laid(&pending)).map_err(|e| format!("op {}: {:#}", i + 1, e))?);
    }
    let files = order.into_iter().map(|f| { let t = pending.remove(&f).unwrap_or_default(); (f, t) }).collect();
    Ok(BatchPlan { files, summaries, kinds, op_files })
}

/// Append one item to the top-level list `list_key` of `rel` as text, matching
/// the indentation the file already uses so comments and order survive: the item's dash where the
/// list's items have theirs, and lists inside the item where the file puts lists (#63). A
/// missing file is created with just that list, in the house style.
pub(crate) fn append_list_item(ws: &Workspace, rel: &str, list_key: &str, item: Yaml) -> Result<(String, String), String> {
    let rel = edit::safe_rel_path(rel)?;
    edit::resolve_in_root(&ws.ont.root, &rel)?;
    if !ws.exists(&rel) {
        let mut m = Mapping::new();
        m.insert(key(list_key), Yaml::Sequence(vec![item]));
        return Ok((rel, write_yaml("", &Yaml::Mapping(m))?));
    }
    let existing = ws.read(&rel)?;
    let doc: Yaml = serde_yaml::from_str(&existing).map_err(|e| format!("{} does not parse: {}", rel, e))?;
    let has_list = doc.as_mapping().map(|m| m.contains_key(key(list_key))).unwrap_or(false);
    if !has_list {
        return Err(format!("{} has no top-level `{}:` list to add to", rel, list_key));
    }
    let style = YamlStyle::of(&existing);
    // `terms: []` (a blank space) or `terms: [a, b]`: turn the flow list into a block list first
    let flow_line = existing.lines().enumerate().find(|(_, l)| l.starts_with(&format!("{}:", list_key)) && l.trim_end().ends_with(']')).map(|(i, l)| (i, l.to_string()));
    let (existing, indent) = match flow_line {
        Some((i, line)) => {
            let is_empty = line[list_key.len() + 1..].trim() == "[]";
            if !is_empty {
                return Err(format!("{} keeps `{}:` on one line; put it on several lines first", rel, list_key));
            }
            let mut lines: Vec<String> = existing.lines().map(|l| l.to_string()).collect();
            lines[i] = format!("{}:", list_key);
            (lines.join("\n") + "\n", style.dash)
        }
        None => {
            // the column of the list's own first item; the file's list style when it has none yet
            let head = format!("{}:", list_key);
            let indent = existing
                .lines()
                .skip_while(|l| !l.starts_with(&head))
                .skip(1)
                .find(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#'))
                .filter(|l| l.trim_start().starts_with("- ") || l.trim() == "-")
                .map(|l| l.len() - l.trim_start().len())
                .unwrap_or(style.dash);
            (existing, indent)
        }
    };
    let lines = style.lines(&Yaml::Sequence(vec![item]), indent).ok_or("the item has a key this writer cannot place")?;
    let mut out = existing;
    if !out.ends_with('\n') {
        out.push('\n');
    }
    for l in lines {
        out.push_str(&l);
        out.push('\n');
    }
    Ok((rel, out))
}

// ---------------------------------------------------------------------------
// A file written again in its own style (#63)
// ---------------------------------------------------------------------------

/// The widest step (a nested mapping's, or a block list's from its key) a file's own style may keep;
/// a wider one is written in the house style (a release review of #63).
pub(crate) const MAX_KEPT_INDENT: usize = 8;

/// How a YAML file is laid out, read from its text (#63): how far a nested mapping sits in from its
/// key (`unit`), how far a block list sits in from its key (`dash`, 0 when it is flush with it), the
/// line end, and whether the text ends in one. Lorefile writes a file again in the style it found,
/// so accepting "add a note" changes one line, not the whole list. A step wider than
/// `MAX_KEPT_INDENT` is not kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct YamlStyle {
    pub unit: usize,
    pub dash: usize,
    pub crlf: bool,
    pub final_newline: bool,
}

impl YamlStyle {
    /// The house style, as the shipped files and `sheets::to_yaml` write: two spaces, lists in under their key.
    pub(crate) const HOUSE: YamlStyle = YamlStyle { unit: 2, dash: 2, crlf: false, final_newline: true };

    /// The style of `text`. The first block list under a top-level key decides how lists sit (a
    /// file that mixes styles comes out in that one); without one, the first nested list; without
    /// any list, lists sit in by the indent unit. The unit is the first nested mapping's step (two
    /// when there is none). Lines inside a value (a block scalar, a string over several lines) are
    /// never read as structure.
    pub(crate) fn of(text: &str) -> YamlStyle {
        if text.is_empty() {
            return YamlStyle::HOUSE;
        }
        let crlf = text.find('\n').is_some_and(|i| text[..i].ends_with('\r'));
        let final_newline = text.ends_with('\n');
        let (mut unit, mut top, mut nested) = (None, None, None);
        // lines indented past this column belong to the value of the line that set it
        let mut inside: Option<usize> = None;
        // the column of a key whose value starts on the next line
        let mut open: Option<usize> = None;
        for l in text.lines() {
            let t = l.trim_start_matches(' ');
            if t.is_empty() || t.starts_with('#') {
                continue;
            }
            let ind = l.len() - t.len();
            match inside {
                Some(c) if ind > c => continue,
                _ => inside = None,
            }
            let dash = t.starts_with("- ") || t == "-";
            if let Some(k) = open.take() {
                if dash && ind >= k && k == 0 {
                    top = top.or(Some(ind));
                } else if dash && ind >= k {
                    nested = nested.or(Some(ind - k));
                } else if !dash && ind > k {
                    unit = unit.or(Some(ind - k));
                }
            }
            // the node this line holds: past its `- ` heads
            let (mut col, mut rest) = (ind, t);
            while let Some(r) = rest.strip_prefix("- ") {
                let r2 = r.trim_start_matches(' ');
                col += rest.len() - r2.len();
                rest = r2;
            }
            if rest.is_empty() || rest == "-" {
                continue; // an item whose node starts on the next line
            }
            match value_after_key(rest) {
                Some(v) if v.is_empty() || v.starts_with('#') => open = Some(col),
                Some(_) => inside = Some(col),
                // a list item that is a value (`- text`): its own further lines sit past its dash
                None => inside = Some(if col > ind { col - 1 } else { col }),
            }
        }
        // an indent past MAX_KEPT_INDENT is not kept: every nested line written again steps in by it,
        // so one line indented 20,000 spaces would turn a 30 KB file into 20 MB; the house step instead
        let unit = unit.or(top.or(nested).filter(|d| *d > 0)).filter(|u| *u <= MAX_KEPT_INDENT).unwrap_or(YamlStyle::HOUSE.unit);
        let dash = top.or(nested).filter(|d| *d <= MAX_KEPT_INDENT).unwrap_or(unit);
        YamlStyle { unit, dash, crlf, final_newline }
    }

    /// `value`'s lines (no line ends) written at column `col` in this style: mappings step in by
    /// `unit`, block lists by `dash` from their key, an item's mapping two past its dash. Every
    /// scalar, and every key, is written by serde exactly as it writes them in a whole file (its
    /// quoting, its block scalars), and a scalar's lines move together. `None` for a key serde
    /// writes as a complex key (`? …`), which this layout does not take.
    pub(crate) fn lines(&self, value: &Yaml, col: usize) -> Option<Vec<String>> {
        let mut out = Vec::new();
        match value {
            Yaml::Mapping(m) if !m.is_empty() => self.map_lines(m, col, &mut out)?,
            Yaml::Sequence(s) if !s.is_empty() => self.seq_lines(s, col, &mut out)?,
            other => out.extend(self.scalar_lines(&serde_yaml::to_string(other).ok()?, col)),
        }
        Some(out)
    }

    /// One mapping written as an item of a block list whose dash is at column `dash`.
    pub(crate) fn item_lines(&self, item: &Mapping, dash: usize) -> Option<Vec<String>> {
        let mut out = Vec::new();
        self.seq_lines(&[Yaml::Mapping(item.clone())], dash, &mut out)?;
        Some(out)
    }

    fn map_lines(&self, m: &Mapping, col: usize, out: &mut Vec<String>) -> Option<()> {
        for (k, v) in m {
            match v {
                Yaml::Mapping(c) if !c.is_empty() => {
                    out.push(format!("{}{}:", " ".repeat(col), key_text(k)?));
                    self.map_lines(c, col + self.unit, out)?;
                }
                Yaml::Sequence(s) if !s.is_empty() => {
                    out.push(format!("{}{}:", " ".repeat(col), key_text(k)?));
                    self.seq_lines(s, col + self.dash, out)?;
                }
                _ => {
                    let mut one = Mapping::new();
                    one.insert(k.clone(), v.clone());
                    let text = serde_yaml::to_string(&Yaml::Mapping(one)).ok()?;
                    if text.starts_with('?') {
                        return None;
                    }
                    out.extend(self.scalar_lines(&text, col));
                }
            }
        }
        Some(())
    }

    fn seq_lines(&self, s: &[Yaml], col: usize, out: &mut Vec<String>) -> Option<()> {
        for item in s {
            let at = out.len();
            match item {
                Yaml::Mapping(m) if !m.is_empty() => self.map_lines(m, col + 2, out)?,
                Yaml::Sequence(x) if !x.is_empty() => self.seq_lines(x, col + 2, out)?,
                _ => {
                    out.extend(self.scalar_lines(&serde_yaml::to_string(&Yaml::Sequence(vec![item.clone()])).ok()?, col));
                    continue;
                }
            }
            // the first line of the item's own block takes the dash: `- key: value`
            let first = &out[at];
            out[at] = format!("{}- {}", " ".repeat(col), &first[col + 2..]);
        }
        Some(())
    }

    /// serde's text for one entry (`key: value`, `- value`) or one scalar, moved to column `col`:
    /// its further lines (a block scalar's) move with it, never split. A block scalar without an
    /// indentation digit steps in by the unit, as the file writes one; with a digit it keeps
    /// serde's step, which the digit counts.
    fn scalar_lines(&self, text: &str, col: usize) -> Vec<String> {
        let mut ls = text.lines();
        let first = ls.next().unwrap_or("");
        let head = first.trim_end().trim_end_matches(['-', '+']);
        let extra = if head.ends_with('|') || head.ends_with('>') { self.unit.saturating_sub(2) } else { 0 };
        let mut out = vec![format!("{}{}", " ".repeat(col), first)];
        out.extend(ls.map(|l| if l.is_empty() { String::new() } else { format!("{}{}", " ".repeat(col + extra), l) }));
        out
    }

    /// Lines joined with this style's line end, and the final one when the file had it.
    pub(crate) fn join(&self, lines: &[String]) -> String {
        let nl = if self.crlf { "\r\n" } else { "\n" };
        let mut out = lines.join(nl);
        if self.final_newline && !lines.is_empty() {
            out.push_str(nl);
        }
        out
    }
}

/// A mapping key as serde writes it before its `:`; `None` for a complex key.
fn key_text(k: &Yaml) -> Option<String> {
    let mut one = Mapping::new();
    one.insert(k.clone(), Yaml::Null);
    let text = serde_yaml::to_string(&Yaml::Mapping(one)).ok()?;
    let line = text.strip_suffix('\n').unwrap_or(&text);
    let k = line.strip_suffix(": null")?;
    (!k.contains('\n') && !k.starts_with('?')).then(|| k.to_string())
}

/// What follows the key on a line that starts with one (`key: value`, `"a key": value`, `key:`),
/// trimmed; `None` when the line is not a key (a list value, a flow collection, a scalar's text).
pub(crate) fn value_after_key(rest: &str) -> Option<&str> {
    let after = match rest.chars().next()? {
        q @ ('"' | '\'') => {
            let body = &rest[1..];
            let mut end = None;
            let mut chars = body.char_indices().peekable();
            while let Some((i, c)) = chars.next() {
                if q == '"' && c == '\\' {
                    chars.next();
                } else if c == q {
                    if q == '\'' && chars.peek().map(|(_, n)| *n) == Some('\'') {
                        chars.next();
                    } else {
                        end = Some(i);
                        break;
                    }
                }
            }
            &body[end? + 1..]
        }
        '[' | '{' | '|' | '>' | '&' | '*' | '!' | '?' | '%' | '@' | '`' => return None,
        _ => {
            let i = rest.find(": ").or_else(|| rest.strip_suffix(':').map(str::len))?;
            if rest[..i].contains(" #") {
                return None;
            }
            &rest[i..]
        }
    };
    let v = after.strip_prefix(':')?;
    (v.is_empty() || v.starts_with(' ')).then(|| v.trim())
}

/// The full text of a YAML file holding `value`, written in the style `before` uses (#63): the
/// one writer for every whole-file rewrite (a patch's fallback, a migration, the manifest, Undo's
/// merge, people.yaml). `before` is the file's text as it is, or "" for a new file, which gets the
/// house style. Comments are dropped (that is still a whole-file write; `review::comments_lost`
/// counts them). The text always reads back as `value`: if the styled text ever would not, serde's
/// own layout is written instead.
pub(crate) fn write_yaml(before: &str, value: &Yaml) -> Result<String, String> {
    let st = YamlStyle::of(before);
    let styled = st.lines(value, 0).map(|ls| st.join(&ls));
    let back = |t: &str| serde_yaml::from_str::<Yaml>(t).ok();
    match styled {
        Some(t) if back(&t).as_ref() == Some(value) => Ok(t),
        _ => {
            let plain = serde_yaml::to_string(value).map_err(|e| e.to_string())?;
            Ok(edit::keep_line_ends(Some(before).filter(|b| !b.is_empty()), &plain))
        }
    }
}

// ---------------------------------------------------------------------------
// JSON sent as a YAML file's text (0.4.34)
// ---------------------------------------------------------------------------

/// The key a file of each kind starts with, as Lorefile's own create ops write it: the first one a file has.
const KIND_FIRST: [&str; 18] = ["entity", "entities", "relationship", "relationships", "action", "actions", "constraints", "connection", "sources", "metric", "metrics", "function", "functions", "field_set", "terms", "questions", "question", "name"];

/// The kinds of file that hold a list of definitions: nothing but the list is put first.
const LIST_FILES: [&str; 9] = ["entities", "relationships", "actions", "constraints", "sources", "metrics", "functions", "terms", "questions"];

/// What follows the kind in a file of one definition Lorefile creates, when the file has it (`add_type`,
/// `add_source`, `add_action`).
const KIND_THEN: [&str; 6] = ["kind", "server", "extends", "where", "area", "description"];

/// The key an item of each top-level list starts with.
const ITEM_KEY: [(&str, &str); 8] = [("constraints", "id"), ("terms", "term"), ("entities", "entity"), ("actions", "action"), ("metrics", "metric"), ("functions", "function"), ("sources", "connection"), ("questions", "question")];

/// The keys an item of a list is told apart by: a guardrail's id, a word's term.
const ITEM_IDS: [&str; 11] = ["id", "term", "entity", "action", "metric", "function", "connection", "relationship", "question", "field_set", "name"];

/// The deepest JSON `json_as_yaml` writes as YAML: a definition, its fields, a field's decisions and their source are
/// six levels; deeper is no file Lorefile reads, and is kept as sent.
const MAX_YAML_DEPTH: usize = 16;

/// How many values a JSON value holds, keys and items included, and how deep it goes.
fn json_shape(v: &Json) -> (usize, usize) {
    let (mut values, mut depth) = (0usize, 0usize);
    let mut todo: Vec<(&Json, usize)> = vec![(v, 1)];
    while let Some((x, d)) = todo.pop() {
        values += 1;
        depth = depth.max(d);
        match x {
            Json::Object(m) => {
                values += m.len();
                todo.extend(m.values().map(|c| (c, d + 1)));
            }
            Json::Array(a) => todo.extend(a.iter().map(|c| (c, d + 1))),
            _ => {}
        }
    }
    (values, depth)
}

/// JSON an AI sent as a YAML file's whole text (`propose_change`, `propose_bundle`), written as YAML: `None` for
/// anything else, which is kept exactly as sent. YAML text, its comments and layout with it, is never rewritten, and
/// YAML's own flow style (`{entity: Supplier}`) is YAML, not JSON. An existing file keeps the order its keys had, at
/// the top and inside each one it had (an item of a list matched by its id), with new keys after, in the order sent,
/// and is written in its own style (`YamlStyle::of`). A new file is written in the house style, the kind first.
/// trust.yaml and people.yaml are never touched: only Lorefile writes them, and they are refused as before.
pub(crate) fn json_as_yaml(path: &str, content: &str, old: Option<&str>) -> Option<String> {
    let p = path.trim().replace('\\', "/").to_ascii_lowercase();
    let name = p.rsplit('/').next().unwrap_or("");
    if !(p.ends_with(".yaml") || p.ends_with(".yml")) || edit::is_trust_file(name) || name.starts_with("people.") {
        return None;
    }
    let t = content.trim_start();
    if !(t.starts_with('{') || t.starts_with('[')) {
        return None;
    }
    // JSON, and read as YAML for its value: the keys in the order they were sent
    let json = serde_json::from_str::<Json>(content).ok()?;
    // what writing it as YAML costs stays in step with what was sent (0.4.34 review): nested deeper than any
    // definition is, or with so many values that their indents would make the text grow several times over, it is
    // kept as sent, and read as JSON as before
    let (values, depth) = json_shape(&json);
    if depth > MAX_YAML_DEPTH || values.saturating_mul(2 * depth + 4) > content.len().saturating_mul(3) + 64 * 1024 {
        return None;
    }
    let sent: Yaml = serde_yaml::from_str(content).ok()?;
    let had = old.filter(|o| !o.trim().is_empty());
    let value = match had.and_then(|o| serde_yaml::from_str::<Yaml>(o).ok()).filter(|v| v.is_mapping() || v.is_sequence()) {
        Some(was) => ordered_like(&was, sent),
        None => kind_first(sent),
    };
    write_yaml(had.unwrap_or(""), &value).ok()
}

/// `now` with its keys in the order `was` has them, at every depth: what `was` has first, in its order, then what
/// is new, in the order sent. An item of a list goes by the item of `was` it is the same as (`same_item`). Each key
/// and each item is looked up once (0.4.34 review): matched one by one, a long list cost the square of its length.
fn ordered_like(was: &Yaml, now: Yaml) -> Yaml {
    match (was, now) {
        (Yaml::Mapping(w), Yaml::Mapping(n)) => {
            let mut slots: Vec<Option<(Yaml, Yaml)>> = n.into_iter().map(Some).collect();
            let at: HashMap<Yaml, usize> = slots.iter().enumerate().filter_map(|(i, s)| s.as_ref().map(|(k, _)| (k.clone(), i))).collect();
            let mut out = Mapping::new();
            for (k, wv) in w {
                if let Some((k, v)) = at.get(k).and_then(|&i| slots[i].take()) {
                    out.insert(k, ordered_like(wv, v));
                }
            }
            for (k, v) in slots.into_iter().flatten() {
                out.insert(k, v);
            }
            Yaml::Mapping(out)
        }
        (Yaml::Sequence(w), Yaml::Sequence(n)) => {
            // the first item of `was` with each id, by the id's key and value
            let mut by_id: HashMap<(&str, &Yaml), usize> = HashMap::new();
            for (i, m) in w.iter().enumerate().filter_map(|(i, x)| x.as_mapping().map(|m| (i, m))) {
                for k in ITEM_IDS {
                    if let Some(v) = m.get(k) {
                        by_id.entry((k, v)).or_insert(i);
                    }
                }
            }
            Yaml::Sequence(
                n.into_iter()
                    .map(|item| {
                        let found = item.as_mapping().and_then(|m| ITEM_IDS.iter().filter_map(|k| m.get(*k).and_then(|v| by_id.get(&(*k, v)))).copied().filter(|&i| same_item(&w[i], &item)).min());
                        match found {
                            Some(i) => ordered_like(&w[i], item),
                            None => item,
                        }
                    })
                    .collect(),
            )
        }
        (_, n) => n,
    }
}

/// Two items of a list that are one definition: the first of `ITEM_IDS` both have, with the same value.
fn same_item(a: &Yaml, b: &Yaml) -> bool {
    let (Some(a), Some(b)) = (a.as_mapping(), b.as_mapping()) else { return false };
    ITEM_IDS.iter().find_map(|k| Some((a.get(*k)?, b.get(*k)?))).is_some_and(|(x, y)| x == y)
}

/// A new file's value with its kind first, then what Lorefile's own create ops write after it (`KIND_THEN`), then
/// the rest in the order sent; each item of a top-level list with its own key first (a guardrail's `id`).
fn kind_first(v: Yaml) -> Yaml {
    let Yaml::Mapping(mut m) = v else { return v };
    let Some(kind) = KIND_FIRST.iter().find(|k| m.contains_key(**k)).copied() else { return Yaml::Mapping(m) };
    let then: &[&str] = if LIST_FILES.contains(&kind) { &[] } else { &KIND_THEN };
    let mut out = Mapping::new();
    for k in std::iter::once(kind).chain(then.iter().copied()) {
        if let Some(x) = m.shift_remove(k) {
            out.insert(key(k), x);
        }
    }
    for (k, x) in m {
        out.insert(k, x);
    }
    for (list, first) in ITEM_KEY {
        if let Some(Yaml::Sequence(items)) = out.get_mut(list) {
            for item in items.iter_mut() {
                if let Yaml::Mapping(im) = item {
                    if let Some(x) = im.shift_remove(first) {
                        let mut o = Mapping::new();
                        o.insert(key(first), x);
                        for (k, v) in std::mem::take(im) {
                            o.insert(k, v);
                        }
                        *im = o;
                    }
                }
            }
        }
    }
    Yaml::Mapping(out)
}

/// A metric source from the flat fields of a request: connection + table or tool, params, filter, measure.
fn metric_source(ont: &Ontology, body: &Json, what: &str) -> Result<Mapping, String> {
    let connection = field(body, "connection");
    if connection.is_empty() {
        return Err(format!("{} needs a connection (a source under sources/)", what));
    }
    let src = ont.sources.get(connection).ok_or_else(|| format!("no connection named `{}`; add it under sources/ first", connection))?;
    let is_mcp = src.kind.eq_ignore_ascii_case("mcp");
    let table = field(body, "table");
    let tool = field(body, "tool");
    if is_mcp && tool.is_empty() {
        return Err(format!("`{}` is an MCP source, so {} needs the tool to call", connection, what));
    }
    if !is_mcp && table.is_empty() {
        return Err(format!("{} needs the table in `{}`", what, connection));
    }
    let mut m = Mapping::new();
    m.insert(key("connection"), Yaml::String(connection.to_string()));
    if !table.is_empty() {
        m.insert(key("table"), Yaml::String(table.to_string()));
    }
    if !tool.is_empty() {
        m.insert(key("tool"), Yaml::String(tool.to_string()));
    }
    if let Some(p) = body.get("params").filter(|p| p.as_object().map(|o| !o.is_empty()).unwrap_or(false)) {
        m.insert(key("params"), serde_yaml::to_value(p).map_err(|e| e.to_string())?);
    }
    for k in ["filter", "measure"] {
        let v = field(body, k);
        if !v.is_empty() {
            m.insert(key(k), Yaml::String(v.to_string()));
        }
    }
    Ok(m)
}

/// `basis` from a request: one of `Basis::ALL` (format 4 added five words to the first four).
fn basis(body: &Json) -> Result<Option<String>, String> {
    match field(body, "basis") {
        "" => Ok(None),
        "modeled" => Ok(Some("modelled".into())),
        b => crate::schema::Basis::parse(b).map(|x| Some(x.word().to_string())).ok_or_else(|| format!("basis must be one of {}, not `{}`", crate::schema::Basis::words(), b)),
    }
}

/// `record_check`: an agent reports that a definition gave the right number
/// against real rows. Planned here (the thing exists, the source exists, a
/// person has accepted it), returned as a claim for a person to confirm.
pub fn plan_check(ont: &Ontology, body: &Json) -> Result<crate::proposals::CheckClaim, String> {
    check_fields(body)?;
    let kind = match field(body, "kind") {
        "" => None,
        k => Some(crate::trust::Kind::parse(k).ok_or_else(|| format!("kind `{}` cannot be checked; one of metric, binding, guardrail", k))?),
    };
    let name = { let n = field(body, "name"); if n.is_empty() { field(body, "metric") } else { n } };
    let (kind, name) = edit::find_graded(ont, kind, name)?;
    if !kind.can_be_checked() {
        return Err("a word has no rows to check against".into());
    }
    let against = field(body, "against");
    if against.is_empty() || !ont.sources.contains_key(against) {
        return Err(format!("`against` must name the source whose rows were used (one of {})", ont.sources.keys().cloned().collect::<Vec<_>>().join(", ")));
    }
    let note = crate::trust::clean_note(field(body, "note"));
    if note.is_empty() {
        return Err("`note` says what was compared with what, e.g. \"412 paid orders for 16–22 Nov, the same as Shopify's own report\"".into());
    }
    let st = ont.grade_of(kind, &name);
    if (st.grade.is_none() || st.grade == Some(crate::schema::Grade::Proposed)) && !st.lapsed_question(kind) {
        return Err(format!("{} is {}; a person has to accept it first, then a check can be recorded", kind.name_words(&name), if st.changed { "changed since it was graded".to_string() } else { st.word().to_string() }));
    }
    Ok(crate::proposals::CheckClaim { kind: kind.id().into(), of: crate::trust::things(ont, kind).get(&name).map(crate::trust::fingerprint).unwrap_or_default(), name, against: against.to_string(), note })
}

pub struct Patch {
    pub file: String,
    pub text: String,
    pub kind: String,
    pub name: String,
    pub summary: String,
}

/// Names go into file names, URLs and the page: letters, digits, spaces and `_ . -`, starting with a letter.
/// Whether `s` can be an entity's name as `add_type` takes it (`learn_schema`, 0.4.22).
pub(crate) fn plain_entity_name(s: &str) -> bool {
    plain_name(s, "an entity name").is_ok()
}

fn plain_name(s: &str, what: &str) -> Result<(), String> {
    let ok = s.chars().next().map(|c| c.is_ascii_alphabetic()).unwrap_or(false)
        && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.' || c == ' ')
        && s.len() <= 80;
    if ok { Ok(()) } else { Err(format!("{} must start with a letter and use only letters, digits, spaces, `_`, `-` and `.` (got `{}`)", what, s)) }
}

/// The one rule for a guardrail's name, for `add_constraint` and `validate` alike (B3c; W136): one
/// line of words, starting with a letter or a digit, at most 160 characters, with commas,
/// apostrophes, quotes, `$`, `%` and brackets allowed, and no `<`, `>`, backtick or control
/// character (the page shows names as text, never as markup).
pub(crate) fn guardrail_name_ok(s: &str) -> Result<(), String> {
    let n = s.chars().count();
    let starts = s.chars().next().map(|c| c.is_alphanumeric()).unwrap_or(false);
    let bad = s.chars().find(|c| c.is_control() || matches!(c, '<' | '>' | '`'));
    if !starts {
        return Err(format!("a guardrail name starts with a letter or a digit (got `{}`)", s));
    }
    if n > 160 {
        return Err(format!("a guardrail name is at most 160 characters; this one is {}: say the rest in its rationale", n));
    }
    if let Some(c) = bad {
        return Err(format!("a guardrail name is one line of words, without `<`, `>`, a backtick or a control character (got {:?})", c));
    }
    Ok(())
}

/// The most characters one description holds (0.4.24): what a definition is, in a paragraph. The same as
/// `extra:`, a source's description and `learn_run`'s text (an area's is 600). Every op refuses a longer one,
/// for the page and agents alike; `validate` warns of a hand-written one (W194).
pub const MAX_DESCRIPTION: usize = 2000;

/// What a description over `MAX_DESCRIPTION` is told, `what` naming it ("Partner's description"): in words an
/// AI can act on, since the long ones are an email thread or a document pasted whole.
pub fn description_words(what: &str, chars: usize) -> String {
    format!(
        "{} is {} characters; a description says what it is in a paragraph (2,000 characters at most). Keep the thread or the document behind a link, and save what was decided as a decision (`add_decision`)",
        what,
        crate::ontology::grouped(chars)
    )
}

/// Every description an op writes, refused over `MAX_DESCRIPTION` before anything is planned (0.4.24): the
/// words that say what a definition is (`description`; the `text` of the three set_*_description ops; a
/// guardrail's `rationale`; a known question's `answer`), and those of the fields and the variants it writes.
/// Not read here: a row's values (`set_row`), a tool's `params`, and a source's description, which its ops
/// refuse in their own words at the same length.
fn check_descriptions(body: &Json) -> Result<(), String> {
    let op = field(body, "op");
    let long = |v: Option<&Json>, what: String| -> Result<(), String> {
        let n = v.and_then(|v| v.as_str()).map(|s| s.trim().chars().count()).unwrap_or(0);
        if n > MAX_DESCRIPTION {
            Err(description_words(&what, n))
        } else {
            Ok(())
        }
    };
    let named = |k: &str| field(body, k).to_string();
    match op {
        "set_type_description" => long(body.get("text"), format!("{}'s description", named("type")))?,
        "describe_space" => long(body.get("text"), "the space's description".to_string())?,
        "set_property_description" => long(body.get("text"), format!("{}.{}'s description", named("type"), named("property")))?,
        "set_relationship_description" => long(body.get("text"), format!("link `{}.{}`'s description", named("type"), named("relationship")))?,
        "add_constraint" => long(body.get("rationale"), format!("the guardrail {}'s rationale", named("name")))?,
        "add_question" | "set_question" => long(body.get("answer"), format!("the known question {}'s answer", named("question")))?,
        "add_type" | "make_parent" | "add_field_set" => long(body.get("description"), format!("{}'s description", named("name")))?,
        "add_property" => long(body.get("description"), format!("{}.{}'s description", named("type"), named("property")))?,
        "add_relationship" => long(body.get("description"), format!("link `{}.{}`'s description", named("type"), named("name")))?,
        "add_action" => long(body.get("description"), format!("the action {}'s description", if named("action").is_empty() { named("name") } else { named("action") }))?,
        "add_term" => long(body.get("description"), format!("the word {}'s description", named("term")))?,
        "add_metric" | "set_metric" => long(body.get("description"), format!("the metric {}'s description", named("metric")))?,
        "add_variant" => long(body.get("description"), format!("the variant {} of {}'s description", named("when"), named("metric")))?,
        "add_function" => long(body.get("description"), format!("the function {}'s description", named("function")))?,
        _ => {}
    }
    // the fields an op writes with their own words (`add_type`, `add_field_set`), and a metric's variants
    if matches!(op, "add_type" | "add_field_set") {
        for (f, spec) in body.get("properties").and_then(|p| p.as_object()).into_iter().flatten() {
            long(spec.get("description"), format!("{}.{}'s description", named("name"), f))?;
        }
    }
    if op == "add_metric" {
        for v in body.get("variants").and_then(|v| v.as_array()).into_iter().flatten() {
            long(v.get("description"), format!("the variant {} of {}'s description", field(v, "when"), named("metric")))?;
        }
    }
    Ok(())
}

/// A value that is still the blank a next step left for somebody to fill in (0.4.38 reviews): the whole of it is
/// `<the connection you use>`. An address in angle brackets (`<https://…>`, `<dana@acme.example>`) is one.
pub(crate) fn left_blank(s: &str) -> bool {
    let Some(inner) = s.trim().strip_prefix('<').and_then(|s| s.strip_suffix('>')) else { return false };
    let address = !inner.contains(char::is_whitespace) && (inner.contains("://") || inner.contains('@'));
    !inner.trim().is_empty() && !inner.contains(['<', '>']) && !address
}

/// The first blank in what an op was sent, with where it is: `key`, `set.role`, a name in a list. Not read where a value
/// is a pattern, or what a tool is called with, which may hold `<` and `>`.
pub(crate) fn blank_in(v: &Json) -> Option<(String, String)> {
    const OWN_LANGUAGE: [&str; 3] = ["pattern", "params", "args"];
    fn walk(v: &Json, at: &str) -> Option<(String, String)> {
        let under = |k: &str| if at.is_empty() { k.to_string() } else { format!("{}.{}", at, k) };
        match v {
            Json::String(s) => left_blank(s).then(|| (at.to_string(), s.trim().to_string())),
            Json::Array(l) => l.iter().find_map(|x| walk(x, at)),
            Json::Object(o) => o.iter().filter(|(k, _)| !OWN_LANGUAGE.contains(&k.as_str())).find_map(|(k, x)| if left_blank(k) { Some((if at.is_empty() { "a field".to_string() } else { at.to_string() }, k.trim().to_string())) } else { walk(x, &under(k)) }),
            _ => None,
        }
    }
    walk(v, "")
}

/// What a blank sent as it was is told: nothing is saved of a thing nobody named.
pub(crate) fn blank_words(what: &str, at: &str, value: &str) -> String {
    format!("{}'s `{}` is still the blank `{}`: ask the user what goes there, or leave the field out when nobody knows. Never send a blank as it is", what, at, value)
}

/// `blank_in` for one op, refused.
fn check_blanks(body: &Json) -> Result<(), String> {
    blank_in(body).map_or(Ok(()), |(at, value)| Err(blank_words(field(body, "op"), &at, &value)))
}

fn field<'a>(body: &'a Json, k: &str) -> &'a str {
    body.get(k).and_then(|v| v.as_str()).unwrap_or("").trim()
}

/// Fields any op may carry: who sent it, why, and which space (an MCP call's own arguments).
const ANY_OP: [&str; 10] = ["op", "reason", "title", "space", "by", "decided", "include_private", "replaces", "whole", "answers_flag"];

/// What each op reads: the fields it needs, then the ones it may take. A needed field marked `?`
/// must be there but may be empty (an empty owner removes it, an empty area text clears it).
fn op_fields(op: &str) -> Option<(&'static [&'static str], &'static [&'static str])> {
    Some(match op {
        "set_type_description" => (&["type", "text"], &[]),
        // 0.4.15 (W171, W103): which of an entity's own fields name one row, together
        "set_key" => (&["type", "key"], &[]),
        "set_property_description" => (&["type", "property", "text"], &[]),
        "set_relationship_description" => (&["type", "relationship", "text"], &[]),
        "add_relationship" => (&["type", "name", "to"], &["cardinality", "description", "via", "resolved"]),
        // 0.4.14 (W172): how a link's rows meet, on a link that exists: `via` or `resolved`, an empty one removes it
        "set_relationship_via" => (&["type", "relationship"], &["via", "resolved"]),
        "add_constraint" => (&["applies_to", "name", "rule"], &["id", "severity", "rationale", "owner", "file"]),
        "add_action" => (&["action"], &["description", "inputs", "effects", "checks", "requires_approval_from", "approvals", "side_effects", "tags", "file", "does"]),
        "set_source" => (&["type", "connection"], &["table", "tool", "params", "key", "columns"]),
        // 0.4.37: an MCP source's `url`, `sign_in` and `connect` (how a person connects it), in its open settings
        "add_source" => (&["connection", "kind"], &["server", "description", "path", "project", "dataset", "database", "schema", "account", "warehouse", "env", "url", "owner", "authority", "sensitivity", "retention", "status", "pages", "notes", "holds", "save_to", "default", "sign_in", "connect"]),
        "set_source_info" => (&["connection"], &["owner", "authority", "sensitivity", "retention", "status", "description", "url", "sign_in", "connect"]),
        "add_term" => (&["term", "means"], &["description", "file"]),
        "add_metric" => (&["metric"], &["description", "connection", "table", "tool", "params", "filter", "measure", "grain", "sql", "owner", "caveats", "basis", "variants", "file"]),
        "set_metric" => (&["metric"], &["owner", "description", "caveats", "grain", "basis"]),
        // preview known-questions@1 (0.4.22): a question people ask, with its recipe; the words or the recipe changed
        "add_question" => (&["question", "asks", "answer", "uses"], &["also_asked", "params", "run", "owner", "caveats", "tags", "review_by", "file"]),
        "set_question" => (&["question"], &["asks", "also_asked", "answer", "uses", "params", "run", "caveats", "tags"]),
        "add_field_set" => (&["name", "properties"], &["description"]),
        "include_field_set" => (&["type", "set"], &["prefix"]),
        "add_type" => (&["name"], &["domain", "description", "properties", "key", "extends", "where"]),
        "set_kind_of" => (&["type", "extends"], &["where"]),
        "make_parent" => (&["name", "children"], &["description", "fields"]),
        // business templates (experimental): added as one change, what the space has kept
        "add_template" => (&["templates"], &[]),
        "add_property" => (&["type", "property"], &["datatype", "description", "unit", "key", "column", "values", "sensitivity"]),
        "add_function" => (&["function", "kind"], &["description", "inputs", "outputs", "server", "tool", "args", "url", "method", "owner", "caveats", "may_be_called_by", "file", "steps", "auth", "writes_back"]),
        "set_does" => (&["action", "?does"], &[]),
        "set_owner" => (&["kind", "name", "?owner"], &[]),
        "add_area" => (&["name"], &["description"]),
        "rename_area" => (&["area", "to"], &[]),
        "describe_area" => (&["area", "?text"], &[]),
        "set_area_steward" => (&["area"], &["owner", "reviewer"]),
        "move_to_area" => (&["type", "area"], &[]),
        "order_areas" => (&["order"], &[]),
        "delete_area" => (&["area"], &[]),
        "record_check" => (&["name", "against", "note"], &["kind"]),
        "add_skip" => (&["action", "id", "reason"], &[]),
        "remove_skip" => (&["action", "id"], &[]),
        // 0.3.6: who approves an existing action, one claim a run may teach (#11)
        "set_approval" => (&["action", "?requires_approval_from"], &[]),
        // format 5 (#14): who approves an action by its inputs, and who may call it; a change to
        // either on an existing definition always waits for a person (`edit::person_only`)
        "set_approvals" => (&["action", "approvals"], &[]),
        "set_callers" => (&["may_be_called_by"], &["action", "function"]),
        // 0.3.6: a website source's page map and notes (#10); they always wait for a person
        "add_site_page" => (&["connection", "page", "pattern"], &[]),
        "add_site_note" => (&["connection", "note"], &[]),
        // format 4: decisions, and the ops a decision needs (0.3.4 item 1)
        "add_decision" => (&["kind", "name", "decided"], &["when", "field", "link", "row", "binding"]),
        // 0.4.21: one entry that is there made `status: decided` (a rule saved as a question someone chose, W184)
        "set_decision_status" => (&["kind", "name", "decision", "status"], &["when", "field", "link", "row", "binding", "decided_by", "at", "statement"]),
        "add_variant" => (&["metric", "when"], &["description", "connection", "table", "tool", "params", "filter", "measure", "basis"]),
        "set_filter" => (&["metric", "?filter"], &["when"]),
        "set_row" => (&["type", "key", "set"], &[]),
        // format 5 (D6): a definition replaced, kept so what was built on it doesn't break
        "set_retired" => (&["kind", "name", "?since"], &["field", "link", "use", "why"]),
        // format 5 (phase 1, 3a): a person turns a preview on; an agent's always waits
        "set_preview" => (&["name", "on"], &[]),
        // format 5 (phase 1, 3b): a plain value no check reads; an empty value takes the key out
        "set_extra" => (&["kind", "name", "key", "?value"], &["field", "link"]),
        // format 5 (B7): hidden from agents and exports unless they ask; "off" always waits for a person
        "set_private" => (&["kind", "name", "on"], &["field", "link"]),
        // preview review-by@1 (#77): when a person should look at it again; empty takes it out
        "set_review_by" => (&["kind", "name", "?review_by"], &["decision", "field", "link"]),
        // 0.4.4 (#75): a definition (or one decided fact) moved up into a space this one builds on,
        // queued in that space's inbox (`promote::promote`, called by the MCP hub)
        "promote" => (&["kind", "name", "to"], &["decision", "include_private"]),
        // changing a workspace's spaces on a branch (experimental): kept for a person, who accepts it onto their
        // own branch (`structure`, called by the MCP hub)
        "move" => (&["names", "to"], &[]),
        "merge_space" => (&["into"], &[]),
        "split_space" => (&["new_space", "names"], &["description", "as_base"]),
        // 0.4.31: what an AI tidying a space could not do. A source nothing reads taken out, an open question asked
        // elsewhere now taken out (never a decided one), and the space's own description
        "remove_source" => (&["connection"], &[]),
        "remove_question" => (&["kind", "name", "decision"], &["when", "field", "link", "row", "binding", "statement"]),
        "describe_space" => (&["text"], &[]),
        // 0.4.34: a house rule an AI suggests, kept for the workspace's owner (`house_rules`, called by the MCP hub)
        "suggest_house_rule" => (&["rule"], &[]),
        // 0.4.38: what a person said a space is for, and a next step they set aside (`advice`, kept by the MCP hub)
        "setup_answers" => (&["answers"], &[]),
        "not_now" => (&["id"], &["back"]),
        _ => return None,
    })
}

/// Every `propose_patch` op, in the order the tool lists them.
pub const OPS: [&str; 60] = [
    "add_type", "set_kind_of", "make_parent", "set_owner", "add_area", "rename_area", "describe_area", "set_area_steward", "move_to_area", "order_areas", "delete_area", "add_field_set", "include_field_set", "add_property", "set_key", "set_type_description", "set_property_description", "add_relationship", "set_relationship_description", "set_relationship_via", "add_constraint", "add_action", "set_source", "add_source", "add_term", "add_metric", "add_function", "record_check", "add_skip", "remove_skip", "set_source_info", "add_decision", "set_decision_status", "add_variant", "set_filter", "set_row", "set_does", "add_site_page", "add_site_note", "set_approval", "set_approvals", "set_callers", "set_retired", "set_preview", "set_extra", "set_private", "promote", "set_review_by", "add_question", "set_question", "add_template", "move", "merge_space", "split_space", "remove_source", "remove_question", "describe_space", "suggest_house_rule", "setup_answers", "not_now",
];

/// The experimental ops: none at 0.4.0. The three 0.3.6 added (add_site_page, add_site_note,
/// set_approval) are stable from 0.4.0 (format 5 spec, amendment M8). An op added in a later 0.4.x
/// starts here until the promise lists it: `promote` (0.4.4, #75) and `set_review_by` (preview
/// review-by@1, #77).
#[cfg_attr(not(test), allow(dead_code))] // read by the stability list (surface.rs)
pub const EXPERIMENTAL_OPS: [&str; 15] = ["promote", "set_review_by", "set_decision_status", "add_question", "set_question", "add_template", "move", "merge_space", "split_space", "remove_source", "remove_question", "describe_space", "suggest_house_rule", "setup_answers", "not_now"];

/// The fields of a stable op that are experimental (0.4.37, `specs/2026-12-24-mcp-sources.md`): an MCP source's
/// settings, which `stability/mcp.txt` marks so they may change within 0.4.x.
#[cfg_attr(not(test), allow(dead_code))] // read by the stability list (surface.rs)
pub const EXPERIMENTAL_FIELDS: [(&str, &str); 5] = [("add_source", "sign_in"), ("add_source", "connect"), ("set_source_info", "url"), ("set_source_info", "sign_in"), ("set_source_info", "connect")];

/// The fields of the ops whose fields aren't checked one by one (`op_fields` has none for them: a
/// source keeps any setting, a metric and an action take many shapes), listed for the op table.
#[cfg_attr(not(test), allow(dead_code))] // read by the stability list (surface.rs)
fn listed_fields(op: &str) -> Option<(&'static [&'static str], &'static [&'static str])> {
    Some(match op {
        "add_action" => (&["action"], &["description", "inputs", "effects", "checks", "requires_approval_from", "approvals", "side_effects", "tags", "does"]),
        "add_term" => (&["term", "means"], &["description"]),
        "add_metric" => (&["metric"], &["description", "connection", "table", "tool", "params", "filter", "measure", "grain", "owner", "caveats", "basis", "variants", "sql"]),
        "add_source" => (&["connection", "kind"], &["server", "description", "project", "dataset", "path", "owner", "authority", "sensitivity", "retention", "status", "url", "account", "pages", "notes", "holds", "save_to", "default", "sign_in", "connect"]),
        "add_field_set" => (&["name"], &["description", "properties"]),
        "include_field_set" => (&["type", "set"], &["prefix"]),
        _ => return None,
    })
}

/// The op table (format freeze spec 4c, decision 18): each op, the fields it needs (`?`: present,
/// may be empty) and takes, and its level. `stability/mcp.txt` lists it, and within 0.4.x no stable op
/// or field goes and no op gains a needed field. Every op also takes `decided` and `reason`.
#[cfg_attr(not(test), allow(dead_code))] // read by the stability list (surface.rs)
pub fn op_table() -> Vec<(&'static str, &'static [&'static str], &'static [&'static str], &'static str)> {
    OPS.iter()
        .map(|op| {
            let (needs, takes) = op_fields(op).or_else(|| listed_fields(op)).unwrap_or((&[], &[]));
            (*op, needs, takes, if EXPERIMENTAL_OPS.contains(op) { "experimental" } else { "stable" })
        })
        .collect()
}

/// The other spellings an op has always accepted, as (spelling, the field it stands for).
fn op_aliases(op: &str) -> &'static [(&'static str, &'static str)] {
    match op {
        "add_action" => &[("name", "action"), ("approval", "requires_approval_from")],
        "describe_area" | "describe_space" => &[("description", "text")],
        "record_check" => &[("metric", "name")],
        "add_skip" | "remove_skip" => &[("guardrail", "id")],
        "set_approval" => &[("approval", "requires_approval_from")],
        _ => &[],
    }
}

/// An op with a field it does not read, or without one it needs, is refused in words that name
/// the field it expected, before anything is planned: a misspelt field (`description` for
/// `text`) must never write an empty value in silence.
fn check_fields(body: &Json) -> Result<(), String> {
    let op = field(body, "op");
    let Some((needs, takes)) = op_fields(op) else { return Ok(()) };
    let Some(obj) = body.as_object() else { return Err(format!("{} is an object of fields", op)) };
    let aliases = op_aliases(op);
    let known: Vec<&str> = needs.iter().map(|n| n.trim_start_matches('?')).chain(takes.iter().copied()).collect();
    let is_known = |k: &str| ANY_OP.contains(&k) || known.contains(&k) || aliases.iter().any(|(a, _)| *a == k);
    // set_metric names the fields that change the number in its own words
    let unknown: Vec<&str> = if op == "set_metric" { vec![] } else { obj.keys().map(|k| k.as_str()).filter(|k| !is_known(k)).collect() };
    let missing: Vec<&str> = needs
        .iter()
        .filter(|n| {
            let may_be_empty = n.starts_with('?');
            let n = n.trim_start_matches('?');
            let given = obj.get(n).or_else(|| aliases.iter().filter(|(_, c)| *c == n).find_map(|(a, _)| obj.get(*a)));
            match given {
                None | Some(Json::Null) => true,
                Some(Json::String(s)) => !may_be_empty && s.trim().is_empty(),
                _ => false,
            }
        })
        .map(|n| n.trim_start_matches('?'))
        .collect();
    let quoted = |v: &[&str]| v.iter().map(|f| format!("`{}`", f)).collect::<Vec<_>>().join(" and ");
    let takes_words = known
        .iter()
        .map(|f| {
            let also: Vec<String> = aliases.iter().filter(|(_, c)| c == f).map(|(a, _)| format!("`{}`", a)).collect();
            if also.is_empty() { format!("`{}`", f) } else { format!("`{}` (or {})", f, also.join(", ")) }
        })
        .collect::<Vec<_>>()
        .join(", ");
    match (missing.is_empty(), unknown.is_empty()) {
        (true, true) => Ok(()),
        (false, false) => Err(format!("{} needs {}, not {}; it takes {}", op, quoted(&missing), quoted(&unknown), takes_words)),
        (false, true) => Err(format!("{} needs {}; it takes {}", op, quoted(&missing), takes_words)),
        (true, false) => Err(format!("{} does not take {}; it takes {}", op, quoted(&unknown), takes_words)),
    }
}

/// A metric variant's fields, checked as an op's are.
fn check_variant(v: &Json, when: &str) -> Result<(), String> {
    const TAKES: [&str; 9] = ["when", "description", "connection", "table", "tool", "params", "filter", "measure", "basis"];
    let unknown: Vec<String> = v.as_object().map(|o| o.keys().filter(|k| !TAKES.contains(&k.as_str())).map(|k| format!("`{}`", k)).collect()).unwrap_or_default();
    if unknown.is_empty() {
        Ok(())
    } else {
        Err(format!("the variant `{}` does not take {}; a variant takes {}", when, unknown.join(" and "), TAKES.iter().map(|f| format!("`{}`", f)).collect::<Vec<_>>().join(", ")))
    }
}

/// `where` as the op sent it, `{"kind": "promo"}` or `{"channel": ["email", "sms"]}`, as YAML.
fn where_yaml(body: &Json) -> Result<Option<Yaml>, String> {
    match body.get("where") {
        None | Some(Json::Null) => Ok(None),
        Some(Json::Object(o)) if o.is_empty() => Ok(None),
        Some(Json::Object(o)) => {
            let mut w = Mapping::new();
            for (f, v) in o {
                prop_name_ok(f)?;
                let y: Yaml = serde_yaml::to_value(v).map_err(|e| e.to_string())?;
                match &y {
                    Yaml::String(_) | Yaml::Number(_) | Yaml::Bool(_) => {}
                    Yaml::Sequence(vs) if !vs.is_empty() && vs.iter().all(|x| matches!(x, Yaml::String(_) | Yaml::Number(_) | Yaml::Bool(_))) => {}
                    _ => return Err(format!("`where.{}` is one value or a list of values, e.g. {{\"kind\": \"promo\"}}", f)),
                }
                w.insert(key(f), y);
            }
            Ok(Some(Yaml::Mapping(w)))
        }
        Some(_) => Err("`where` maps a parent's field to a value, e.g. {\"kind\": \"promo\"}: no SQL".into()),
    }
}

/// `make_parent {name, description, children, fields}` as the ops it stands for: `add_type` for the
/// parent with the shared fields (the most common words among the children, ties to the first),
/// then `set_kind_of` for each child. Refused in words on a type or unit clash, a taken name, or
/// a child that already extends something else.
fn expand_make_parent(ws: &Workspace, op: &Json) -> Result<Vec<Json>, String> {
    check_fields(op)?;
    let ont = ws.ont;
    let name = field(op, "name").to_string();
    plain_name(&name, "an entity name")?;
    if ont.type_(&name).is_some() {
        return Err(format!("make_parent: the name {} is taken", name));
    }
    let children: Vec<String> = op.get("children").and_then(|c| c.as_array()).map(|a| a.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect()).unwrap_or_default();
    if children.len() < 2 {
        return Err("make_parent needs `children`: the entities that become kinds of the new parent".into());
    }
    let mut kids: Vec<crate::schema::TypeDef> = Vec::new();
    for c in &children {
        let t = ont.type_(c).ok_or_else(|| format!("make_parent: there is no entity called {}", c))?;
        if let Some(p) = &t.parent {
            return Err(format!("make_parent: {} is already a kind of {}", t.name, p));
        }
        kids.push(t.clone());
    }
    let names: Vec<String> = kids.iter().map(|k| k.name.clone()).collect();
    let fields: Vec<String> = match op.get("fields").and_then(|f| f.as_array()) {
        Some(list) if !list.is_empty() => list.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect(),
        _ => crate::validate::shared_core(ont, &names),
    };
    if fields.is_empty() {
        return Err(format!("make_parent: {} share no field of the same name and type", names.join(", ")));
    }
    let mut props = serde_json::Map::new();
    for f in &fields {
        let specs: Vec<crate::schema::Property> = kids.iter().map(|k| k.properties.get(f).map(|p| p.normalize()).ok_or_else(|| format!("make_parent: {} has no field `{}`", k.name, f))).collect::<Result<_, _>>()?;
        if specs.iter().any(|p| p.kind != specs[0].kind) {
            return Err(format!("make_parent: `{}` is {} in {} but {} in {}; a shared field needs one type", f, specs[0].kind, kids[0].name, specs.iter().find(|p| p.kind != specs[0].kind).map(|p| p.kind.clone()).unwrap_or_default(), kids[specs.iter().position(|p| p.kind != specs[0].kind).unwrap_or(0)].name));
        }
        if specs.iter().any(|p| p.unit != specs[0].unit) {
            return Err(format!("make_parent: `{}` has different units in {}; a shared field needs one unit", f, names.join(", ")));
        }
        // the most common words, ties going to the first child
        let mut counts: Vec<(String, usize)> = Vec::new();
        for p in &specs {
            let d = p.description.trim().to_string();
            if d.is_empty() {
                continue;
            }
            match counts.iter_mut().find(|(x, _)| *x == d) {
                Some(e) => e.1 += 1,
                None => counts.push((d, 1)),
            }
        }
        let best = counts.iter().fold(None::<&(String, usize)>, |acc, x| match acc { Some(a) if a.1 >= x.1 => Some(a), _ => Some(x) }).map(|x| x.0.clone()).unwrap_or_default();
        let mut spec = serde_json::Map::new();
        spec.insert("type".into(), json!(specs[0].kind));
        if let Some(u) = &specs[0].unit {
            spec.insert("unit".into(), json!(u));
        }
        if !best.is_empty() {
            spec.insert("description".into(), json!(best));
        }
        props.insert(f.clone(), Json::Object(spec));
    }
    let keys: Vec<Option<String>> = kids.iter().map(|k| k.key_property()).collect();
    let mut add = json!({ "op": "add_type", "name": name, "description": field(op, "description"), "properties": props });
    if let Some(Some(k)) = keys.first() {
        if keys.iter().all(|x| x.as_deref() == Some(k.as_str())) && fields.contains(k) {
            add["key"] = json!(k);
        }
    }
    let mut out = vec![add];
    for c in &names {
        out.push(json!({ "op": "set_kind_of", "type": c, "extends": name }));
    }
    Ok(out)
}

fn key(s: &str) -> Yaml {
    Yaml::String(s.to_string())
}

/// Insert `k: v` right after `after` (or at the end), replacing an existing `k` in place.
fn insert_after(m: &mut Mapping, after: &str, k: &str, v: Yaml) {
    if m.contains_key(key(k)) {
        m.insert(key(k), v);
        return;
    }
    let mut out = Mapping::new();
    let mut placed = false;
    for (kk, vv) in m.iter() {
        out.insert(kk.clone(), vv.clone());
        if kk.as_str() == Some(after) {
            out.insert(key(k), v.clone());
            placed = true;
        }
    }
    if !placed {
        out.insert(key(k), v);
    }
    *m = out;
}

/// Read a type's file, find its mapping (single `type:` file or an item of a
/// `types:` list), let `f` change it, and return (file, new text). Only the type's own lines are
/// written again: the file's other items and comments stay as they are.
fn edit_type_file(ws: &Workspace, type_name: &str, f: impl FnOnce(&mut Mapping) -> Result<(), String>) -> Result<(String, String), String> {
    let ont = ws.ont;
    let t = ont.type_(type_name).ok_or_else(|| format!("no type named `{}`", type_name))?;
    // a used entity's file is the base's (`uses/<base>/…`), never this space's to write
    if let Some(base) = ont.layer_of(&t.file) {
        // what is true here: with the preview on, an extension already adds fields and rows (the 0.4.4
        // review, engineer 4)
        let tail = if extend_on(ont) { "; an extension (`extend: true`) only adds fields and rows, and a field it added is described in its own file by hand" } else { "; to add fields or rows, turn on the `extend` preview" };
        return Err(format!("{} comes from {}, so this space can't change it: a change to a used entity needs a copy of it in this space (an override, W147){}", t.name, base, tail));
    }
    let text = ws.read(&t.file)?;
    let out = edit_item(&text, &t.file, "entities", "entity", &t.name, f)?;
    Ok((t.file.clone(), out))
}

/// Is preview `extend` (#71) on in this space?
fn extend_on(ont: &Ontology) -> bool {
    ont.previews_on.iter().any(|n| n.name == crate::preview::EXTEND.name)
}

/// Change what this space adds to a used entity (`extend: true`, preview `extend@1`, #71): its own
/// extension file when it has one, else a new `types/<entity>.yaml` holding `entity`, `extend:
/// true` and what `f` writes. Refused in words while the preview is off. `None` for an entity of
/// this space's own, which its own file holds.
fn edit_extension(ws: &Workspace, type_name: &str, f: impl FnOnce(&mut Mapping) -> Result<(), String>) -> Option<Result<(String, String), String>> {
    let ont = ws.ont;
    let t = ont.type_(type_name)?;
    let base = ont.layer_of(&t.file)?;
    if let Some(file) = t.extension.as_ref().filter(|f| ont.layer_of(f).is_none()) {
        let text = match ws.read(file) {
            Ok(t) => t,
            Err(e) => return Some(Err(e)),
        };
        return Some(edit_item(&text, file, "entities", "entity", &t.name, f).map(|out| (file.clone(), out)));
    }
    if !extend_on(ont) {
        return Some(Err(format!("{} comes from {}; turn on the `extend` preview (`lorefile preview on extend`) to add to it here, or copy the entity", t.name, base)));
    }
    let slug = snake(&t.name).replace('_', "-");
    let file = std::iter::once(format!("types/{}.yaml", slug)).chain((2..100).map(|n| format!("types/{}-{}.yaml", slug, n))).map(|f| ws.made(&f)).find(|f| !ws.exists(f))?;
    let mut m = Mapping::new();
    m.insert(key("entity"), Yaml::String(t.name.clone()));
    m.insert(key("extend"), Yaml::Bool(true));
    if let Err(e) = f(&mut m) {
        return Some(Err(e));
    }
    // a new file in the house style (#63)
    let body = match write_yaml("", &Yaml::Mapping(m)) {
        Ok(b) => b,
        Err(e) => return Some(Err(e)),
    };
    Some(Ok((file, format!("# Adds to {}'s {} (`extend: true`): nothing here replaces it.\n{}", base, t.name, body))))
}

/// Change one action where its file has it: a file of one action, or one item of an `actions:` list.
fn edit_action_file(ws: &Workspace, name: &str, f: impl FnOnce(&mut Mapping) -> Result<(), String>) -> Result<(String, String), String> {
    let a = ws.ont.action(name).ok_or_else(|| format!("no action named `{}`", name))?;
    let text = ws.read(&a.file)?;
    let out = edit_item(&text, &a.file, "actions", "action", &a.name, f)?;
    Ok((a.file.clone(), out))
}

/// Change one item of a file (a single-item file, or the `list:` entry whose `id_key` is `id`):
/// `f` changes its mapping, and only that item's lines are written again, so every other item's
/// lines and comments stay as written (0.3.4, B3b: `set_metric` used to drop the comments of every
/// other metric in the file). When the item can't be found as text, or the spliced text would not
/// read back as the change, the whole file is written from the mapping, as before.
pub(crate) fn edit_item(text: &str, file: &str, list: &str, id_key: &str, id: &str, f: impl FnOnce(&mut Mapping) -> Result<(), String>) -> Result<String, String> {
    let mut doc: Yaml = serde_yaml::from_str(text).map_err(|e| format!("{} does not parse: {}", file, e))?;
    let m = find_item(&mut doc, list, id_key, id).ok_or_else(|| format!("could not find `{}` inside {}", id, file))?;
    f(m)?;
    let after = m.clone();
    if let Some(spliced) = splice_item(text, list, id_key, id, &after) {
        if serde_yaml::from_str::<Yaml>(&spliced).map(|d| d == doc).unwrap_or(false) {
            return Ok(spliced);
        }
    }
    write_yaml(text, &doc)
}

/// `text` with one item's lines replaced by `item` written as block YAML at the item's indent, in
/// the file's own style (#63: its lists, nested ones too, sit where the file puts lists). Comment
/// and blank lines at the end of the item's lines (which belong to what follows), and a
/// single-item file's leading comments, are kept. A flow item on one line (`- { id: X, … }`) is
/// replaced whole.
fn splice_item(text: &str, list: &str, id_key: &str, id: &str, item: &Mapping) -> Option<String> {
    let lines: Vec<&str> = text.lines().collect();
    let (first, end, key_ind) = item_block(text, list, id_key, id).or_else(|| flow_item_line(text, list, id_key, id))?;
    let style = YamlStyle::of(text);
    let mut out: Vec<String> = lines[..first].iter().map(|l| l.to_string()).collect();
    let mut last = end;
    while last > first + 1 && (lines[last - 1].trim().is_empty() || lines[last - 1].trim_start().starts_with('#')) {
        last -= 1;
    }
    if key_ind == 0 {
        // a single-item file: its leading comments stay
        out.extend(lines.iter().take_while(|l| l.trim().is_empty() || l.trim_start().starts_with('#')).map(|l| l.to_string()));
        out.extend(style.lines(&Yaml::Mapping(item.clone()), 0)?);
    } else {
        out.extend(style.item_lines(item, key_ind.saturating_sub(2))?);
    }
    out.extend(lines[last..].iter().map(|l| l.to_string()));
    let mut s = out.join("\n");
    s.push('\n');
    Some(s)
}

/// A flow item on one line of a list: `- { id: X, … }` (braces balanced on the line), as
/// `item_block` gives an item: `(line, line + 1, key indent)`.
fn flow_item_line(text: &str, list: &str, id_key: &str, id: &str) -> Option<(usize, usize, usize)> {
    let lines: Vec<&str> = text.lines().collect();
    let start = lines.iter().position(|l| l.trim_end() == format!("{}:", list))?;
    for (i, l) in lines.iter().enumerate().skip(start + 1) {
        let t = l.trim_start();
        let ind = l.len() - t.len();
        if !t.is_empty() && !t.starts_with('#') && ind == 0 && !t.starts_with("- ") {
            break;
        }
        let Some(rest) = t.strip_prefix("- ") else { continue };
        let rest = rest.trim();
        if !rest.starts_with('{') || rest.matches('{').count() != rest.matches('}').count() {
            continue;
        }
        let Ok(v) = serde_yaml::from_str::<Yaml>(rest) else { continue };
        if v.get(id_key).map(|x| match x { Yaml::String(s) => s == id, Yaml::Number(n) => n.to_string() == id, _ => false }).unwrap_or(false) {
            return Some((i, i + 1, ind + 2));
        }
    }
    None
}

fn severity_ok(s: &str) -> Result<String, String> {
    match s {
        "" => Ok("warn".into()),
        "block" | "warn" | "info" => Ok(s.into()),
        other => Err(format!("severity must be block, warn or info, not `{}`", other)),
    }
}

/// A rule id like `OR-003`: initials of the thing it applies to, then the next free number.
fn next_rule_id(ont: &Ontology, applies_to: &str) -> String {
    let parts: Vec<String> = snake(applies_to).split('_').filter(|p| !p.is_empty()).map(|p| p.to_string()).collect();
    let mut prefix: String = parts.iter().filter_map(|p| p.chars().next()).take(3).collect::<String>().to_uppercase();
    if prefix.len() < 2 {
        prefix = applies_to.chars().filter(|c| c.is_ascii_alphabetic()).take(2).collect::<String>().to_uppercase();
    }
    // the next number after the highest taken, never a count: ids need not run without gaps, and a
    // third rule in one call must not land on the second's (0.3.6 review, S9)
    let head = format!("{}-", prefix);
    let top = ont.constraints.keys().filter_map(|k| k.strip_prefix(&head).and_then(|n| n.parse::<usize>().ok())).max().unwrap_or(0);
    let mut n = top + 1;
    while ont.constraint(&format!("{}{:03}", head, n)).is_some() {
        n += 1;
    }
    format!("{}{:03}", head, n)
}

/// A field name goes into YAML keys, SQL and the page: letters, digits and `_`, starting with a letter.
fn prop_name_ok(s: &str) -> Result<(), String> {
    let ok = s.chars().next().map(|c| c.is_ascii_alphabetic()).unwrap_or(false) && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') && s.len() <= 80;
    if ok { Ok(()) } else { Err(format!("a field name starts with a letter and uses only letters, digits and `_` (got `{}`); map a header like `Unit Price ($)` with `columns`", s)) }
}

/// One property as given (`"integer"` or `{type, key, unit, description}`), checked the way a
/// file is: an unknown key such as `descripton` is an error. Written as given, in its order.
fn property_yaml(name: &str, spec: &Json) -> Result<Yaml, String> {
    match spec {
        Json::String(kind) if !kind.trim().is_empty() => Ok(Yaml::String(kind.trim().to_string())),
        Json::Object(_) => {
            serde_json::from_value::<crate::schema::Property>(spec.clone()).map_err(|e| format!("property `{}`: {}", name, e))?;
            serde_yaml::to_value(spec).map_err(|e| e.to_string())
        }
        _ => Err(format!("property `{}` is a type name (`integer`) or a mapping ({{type, key, unit, description}})", name)),
    }
}

/// Mark a property as the key, turning the shorthand `id: string` into a mapping.
fn set_key(entry: &mut Yaml) {
    match entry {
        Yaml::String(kind) => {
            let mut mm = Mapping::new();
            mm.insert(key("type"), Yaml::String(kind.clone()));
            mm.insert(key("key"), Yaml::Bool(true));
            *entry = Yaml::Mapping(mm);
        }
        Yaml::Mapping(mm) => {
            if !mm.contains_key(key("key")) {
                let mut out = Mapping::new();
                for (k, v) in mm.iter() {
                    out.insert(k.clone(), v.clone());
                    if k.as_str() == Some("type") {
                        out.insert(key("key"), Yaml::Bool(true));
                    }
                }
                if !out.contains_key(key("key")) {
                    out.insert(key("key"), Yaml::Bool(true));
                }
                *mm = out;
            } else {
                mm.insert(key("key"), Yaml::Bool(true));
            }
        }
        _ => {}
    }
}

/// The lines of one item in a file's text: `(first, end, key indent)`, `end` exclusive. A file of
/// one item (`type: X` at the top) is the whole file; a list item is `- ` at the list's indent up
/// to the next item or top-level key. `None` for a flow-style item (`- { … }`) or none found.
fn item_block(text: &str, list: &str, id_key: &str, id: &str) -> Option<(usize, usize, usize)> {
    let lines: Vec<&str> = text.lines().collect();
    let value_is = |rest: &str| -> bool {
        let v = rest.split(" #").next().unwrap_or("").trim().trim_matches('"').trim_matches('\'');
        v == id
    };
    // a single-item file
    if lines.iter().any(|l| l.strip_prefix(&format!("{}:", id_key)).map(value_is).unwrap_or(false)) && !lines.iter().any(|l| l.starts_with(&format!("{}:", list))) {
        return Some((0, lines.len(), 0));
    }
    let start = lines.iter().position(|l| l.trim_end() == format!("{}:", list))?;
    let mut i = start + 1;
    let dash = lines.iter().skip(start + 1).find(|l| l.trim_start().starts_with("- ") || l.trim_start() == "-").map(|l| l.len() - l.trim_start().len())?;
    while i < lines.len() {
        let l = lines[i];
        let ind = l.len() - l.trim_start().len();
        let content = !l.trim().is_empty() && !l.trim_start().starts_with('#');
        if content && ind < dash.max(1) && !(dash == 0 && l.starts_with("- ")) {
            break; // the list ended
        }
        if ind == dash && l.trim_start().starts_with("- ") {
            let first = i;
            let mut j = i + 1;
            while j < lines.len() {
                let m = lines[j];
                let mi = m.len() - m.trim_start().len();
                if !m.trim().is_empty() && !m.trim_start().starts_with('#') && (mi < dash || (mi == dash && m.trim_start().starts_with("- ")) || (dash == 0 && mi == 0 && !m.starts_with("- "))) {
                    break;
                }
                j += 1;
            }
            let key = dash + 2;
            let head = l.trim_start()[2..].trim_start();
            if head.starts_with('{') {
                if head.contains(&format!("{}: {}", id_key, id)) {
                    return None;
                }
            } else {
                let mine = head.strip_prefix(&format!("{}:", id_key)).map(value_is).unwrap_or(false)
                    || lines[first + 1..j].iter().any(|m| m.len() - m.trim_start().len() == key && m.trim_start().strip_prefix(&format!("{}:", id_key)).map(value_is).unwrap_or(false));
                if mine {
                    return Some((first, j, key));
                }
            }
            i = j;
            continue;
        }
        i += 1;
    }
    None
}

/// The item's text with the lines that continue its `field:` value (a block scalar's, or a plain
/// value written over several lines) taken out, so `set_line` can write it as one line. Unchanged
/// when the field is on one line or can't be found as text.
fn without_continuation(text: &str, list: &str, id_key: &str, id: &str, fld: &str) -> String {
    let Some((first, end, key)) = item_block(text, list, id_key, id) else { return text.to_string() };
    let lines: Vec<&str> = text.lines().collect();
    let head = format!("{}:", fld);
    let Some(at) = (first..end).find(|i| {
        let t = lines[*i].trim_start();
        (lines[*i].len() - t.len() == key && t.starts_with(&head)) || (*i == first && key >= 2 && t.strip_prefix("- ").is_some_and(|r| r.starts_with(&head)))
    }) else {
        return text.to_string();
    };
    // the value's own lines: more indented than the key, up to the next line of content that isn't
    let mut stop = at + 1;
    while stop < end {
        let l = lines[stop];
        if !l.trim().is_empty() && l.len() - l.trim_start().len() <= key {
            break;
        }
        stop += 1;
    }
    // trailing blank lines belong to what follows
    while stop > at + 1 && lines[stop - 1].trim().is_empty() {
        stop -= 1;
    }
    if stop == at + 1 {
        return text.to_string();
    }
    let mut out: Vec<&str> = lines[..at + 1].to_vec();
    out.extend_from_slice(&lines[stop..]);
    let mut t = out.join("\n");
    if text.ends_with('\n') {
        t.push('\n');
    }
    t
}

/// The item's text with its `field:` line set to `value` (or removed when empty), keeping every
/// other line and comment. A new line goes after the item's id line when `after_id`, else after
/// its last line of content. `None` when the item can't be found as block text.
fn set_line(text: &str, list: &str, id_key: &str, id: &str, fld: &str, value: &str, after_id: bool) -> Option<String> {
    let raw = if value.is_empty() { String::new() } else { crate::people::yaml_scalar(value) };
    set_line_raw(text, list, id_key, id, fld, &raw, after_id)
}

/// `set_line` with the value already written as YAML (a flow list, say), not quoted again.
fn set_line_raw(text: &str, list: &str, id_key: &str, id: &str, fld: &str, value: &str, after_id: bool) -> Option<String> {
    let (first, end, key) = item_block(text, list, id_key, id)?;
    let mut lines: Vec<String> = text.lines().map(|l| l.to_string()).collect();
    let head_key = format!("{}:", fld);
    let is_line = |idx: usize, l: &str| -> bool {
        let ind = l.len() - l.trim_start().len();
        let t = l.trim_start();
        (ind == key && t.starts_with(&head_key)) || (idx == first && key >= 2 && t.strip_prefix("- ").map(|r| r.starts_with(&head_key)).unwrap_or(false))
    };
    let at = (first..end).find(|i| is_line(*i, &lines[*i]));
    match (at, value.is_empty()) {
        (Some(i), true) => {
            if i == first && key >= 2 {
                return None; // `- field: X` heads the item: leave that to the mapping
            }
            lines.remove(i);
        }
        (Some(i), false) => {
            let l = lines[i].clone();
            let head = l.find(&head_key).map(|p| p + head_key.len())?;
            let comment = l.find(" #").filter(|p| *p > head).map(|p| l[l[..p].trim_end().len()..].to_string()).unwrap_or_default();
            lines[i] = format!("{} {}{}", &l[..head], value, comment);
        }
        (None, true) => {}
        (None, false) => {
            let id_line = (first..end).find(|i| {
                let t = lines[*i].trim_start();
                let t = t.strip_prefix("- ").unwrap_or(t);
                t.starts_with(&format!("{}:", id_key))
            });
            let last = (first..end).rev().find(|i| !lines[*i].trim().is_empty() && !lines[*i].trim_start().starts_with('#')).unwrap_or(first);
            let at = if after_id { id_line.unwrap_or(last) } else { last };
            lines.insert(at + 1, format!("{}{}: {}", " ".repeat(key), fld, value));
        }
    }
    let mut out = lines.join("\n");
    if text.ends_with('\n') || !out.ends_with('\n') {
        out.push('\n');
    }
    Some(out)
}

/// An action's `approvals:` as YAML, each entry `{ when, by }` (no `when` when it has none).
pub(crate) fn approvals_yaml(list: &[crate::schema::Approval]) -> Yaml {
    serde_yaml::to_value(list).unwrap_or(Yaml::Sequence(Vec::new()))
}

/// A value written inside a flow collection (`[{ by: Store manager }]`): plain when it reads back as
/// itself there, else a JSON string (a valid YAML double-quoted scalar).
fn flow_scalar(s: &str) -> String {
    let plain = crate::people::yaml_scalar(s);
    if plain == s && !s.contains([',', '[', ']', '{', '}', '#']) {
        plain
    } else {
        serde_json::to_string(s).unwrap_or(plain)
    }
}

/// `approvals: [{ when: …, by: … }, …]` in flow style, on one line.
fn approvals_flow(list: &[crate::schema::Approval]) -> String {
    let entry = |a: &crate::schema::Approval| {
        let by = match &a.by {
            crate::schema::OneOrMany::One(n) => flow_scalar(n),
            crate::schema::OneOrMany::Many(ns) => format!("[{}]", ns.iter().map(|n| flow_scalar(n)).collect::<Vec<_>>().join(", ")),
        };
        match a.when.as_deref().map(str::trim).filter(|w| !w.is_empty()) {
            Some(w) => format!("{{ when: {}, by: {} }}", flow_scalar(w), by),
            None => format!("{{ by: {} }}", by),
        }
    };
    format!("[{}]", list.iter().map(entry).collect::<Vec<_>>().join(", "))
}

/// An action's file with its `approvals:` set to `want` (none: the key goes): one line written in
/// flow style where the action is block text, every other line and comment kept; the whole item
/// written again only when the line can't be placed, or the edited text would not read back as it.
fn set_approvals_text(ws: &Workspace, a: &crate::schema::ActionDef, want: &[crate::schema::Approval]) -> Result<(String, String), String> {
    let text = without_continuation(&ws.read(&a.file)?, "actions", "action", &a.name, "approvals");
    let reads_back = |t: &String| {
        let mut doc: Yaml = match serde_yaml::from_str(t) { Ok(d) => d, Err(_) => return false };
        let got: Vec<crate::schema::Approval> = find_item(&mut doc, "actions", "action", &a.name).and_then(|m| m.get(key("approvals")).cloned()).map(|v| serde_yaml::from_value(v).unwrap_or_default()).unwrap_or_default();
        got == want
    };
    let one_line = if want.is_empty() { set_line(&text, "actions", "action", &a.name, "approvals", "", false) } else { set_line_raw(&text, "actions", "action", &a.name, "approvals", &approvals_flow(want), false) };
    match one_line.filter(reads_back) {
        Some(t) => Ok((a.file.clone(), t)),
        None => edit_action_file(ws, &a.name, |m| {
            if want.is_empty() {
                m.remove(key("approvals"));
            } else if m.contains_key(key("approvals")) {
                m.insert(key("approvals"), approvals_yaml(want));
            } else {
                insert_after(m, "checks", "approvals", approvals_yaml(want));
            }
            Ok(())
        }),
    }
}

/// The `owner`, `authority`, `sensitivity` and `retention` an op gives, checked: an owner is a
/// name, an authority and a sensitivity are one of the format's words (`System of record` is taken
/// as `system_of_record`), a retention is a short phrase. An empty value is kept (it removes one).
fn source_info(body: &Json) -> Result<Vec<(&'static str, String)>, String> {
    let mut out = Vec::new();
    for k in ["owner", "authority", "sensitivity", "retention", "status", "description"] {
        let Some(v) = body.get(k) else { continue };
        let v = v.as_str().ok_or_else(|| format!("`{}` is text", k))?.split_whitespace().collect::<Vec<_>>().join(" ");
        let v = if v.is_empty() && k == "description" {
            return Err("a source's description says what it holds; send the new words (it can't be emptied)".into());
        } else if v.is_empty() {
            v
        } else {
            match k {
                "owner" => crate::people::owner_ok(&v)?,
                "authority" => crate::sources::authority_of(&v).map(|x| x.0.to_string()).ok_or_else(|| format!("authority is one of system_of_record, copy, feed, model_output (not `{}`)", v))?,
                "sensitivity" => crate::sources::sensitivity_of(&v).map(|x| x.0.to_string()).ok_or_else(|| format!("sensitivity is one of public, internal, restricted, personal (not `{}`)", v))?,
                // whether the system exists yet (0.3.4 item 12): an agent marks one nobody has confirmed `proposed` (0.4.14)
                "status" => crate::sources::SOURCE_STATUS.iter().find(|s| s.eq_ignore_ascii_case(&v)).map(|s| s.to_string()).ok_or_else(|| format!("status is one of live, planned, proposed (not `{}`)", v))?,
                // what it holds, said again when it is no longer true (0.4.18, W178): one paragraph, no secret
                "description" => {
                    if v.chars().count() > 2000 {
                        return Err("a source's description is at most 2,000 characters".into());
                    }
                    if crate::sheets::secret_value(&v).is_some() || v.split_whitespace().any(|w| crate::sheets::secret_value(w).is_some() || crate::references::ref_secret(w) || (w.contains("://") && ['?', '#', '@'].iter().any(|c| w.contains(*c)) && crate::references::link_problem(w).is_some())) {
                        return Err("a source's description says what it holds; this looks like a secret, which never goes in Lorefile".into());
                    }
                    v
                }
                _ => {
                    if v.chars().count() > 80 {
                        return Err("retention is a short phrase, like `90 days` (80 characters at most)".into());
                    }
                    v
                }
            }
        };
        out.push((k, v));
    }
    Ok(out)
}

/// An MCP source's `url`, `sign_in` and `connect` (0.4.37, `crate::mcp_source`), as the op gives them, checked: each
/// one a person can connect, one of the three words, one line, with nothing that looks like a login, a key or a token.
/// `sign_in` is written as its word. Given on a source that is not `kind: mcp`, they are refused, except the `url` an
/// added website or place for files takes (`adding`). An empty one is kept empty (`set_source_info` removes it;
/// `add_source` writes nothing).
fn mcp_settings(body: &Json, is_mcp: bool, adding: bool) -> Result<Vec<(&'static str, String)>, String> {
    let mut out = Vec::new();
    for k in ["url", "sign_in", "connect"] {
        let Some(v) = body.get(k).filter(|v| !v.is_null()) else { continue };
        let v = v.as_str().ok_or_else(|| format!("`{}` is text", k))?.trim().to_string();
        if !is_mcp {
            // a website's or a place for files' own `url` is read where it was before
            if k == "url" && adding {
                continue;
            }
            return Err(format!("`{}` is for a `kind: mcp` source here: how a person connects the server", k));
        }
        if v.is_empty() {
            out.push((k, v));
            continue;
        }
        let refused = match k {
            "url" => crate::mcp_source::url_refusal(&v),
            "sign_in" => crate::mcp_source::sign_in_refusal(&v),
            _ => crate::mcp_source::connect_refusal(&v),
        };
        if let Some(why) = refused {
            return Err(why);
        }
        let v = match k {
            "sign_in" => crate::mcp_source::word(&v).unwrap_or("each_person").to_string(),
            "connect" => v.split_whitespace().collect::<Vec<_>>().join(" "),
            _ => v,
        };
        out.push((k, v));
    }
    Ok(out)
}

/// A link's file with some of its keys set (`Some`) or taken out (`None`), inline in its entity's file
/// or in a file of its own: the file and its new text.
fn set_link_keys(ont: &Ontology, ws: &Workspace, from: &str, name: &str, set: &[(&str, Option<String>)]) -> Result<(String, String), String> {
    let rel = ont.relationships.iter().find(|r| r.from == from && r.name == name).ok_or_else(|| format!("no link `{}` from {}", name, from))?;
    let t = ont.type_(from).ok_or_else(|| format!("no type named `{}`", from))?;
    let apply = |m: &mut Mapping| {
        for (k, v) in set {
            match v {
                Some(v) => {
                    m.insert(key(k), Yaml::String(v.clone()));
                }
                None => {
                    m.remove(key(k));
                }
            }
        }
    };
    if rel.file == t.file {
        return edit_type_file(ws, from, |m| {
            let rels = m.get_mut(key("relationships")).and_then(|p| p.as_mapping_mut()).ok_or_else(|| format!("{} has no relationships block", from))?;
            let entry = rels.get_mut(key(name)).and_then(|e| e.as_mapping_mut()).ok_or_else(|| format!("{} has no link `{}`", from, name))?;
            apply(entry);
            Ok(())
        });
    }
    // standalone relationship file
    let src = ws.read(&rel.file)?;
    let mut doc: Yaml = serde_yaml::from_str(&src).map_err(|e| format!("{} does not parse: {}", rel.file, e))?;
    let root = doc.as_mapping_mut().ok_or_else(|| format!("{} is not a mapping", rel.file))?;
    if let Some(Yaml::Sequence(items)) = root.get_mut(key("relationships")) {
        let item = items.iter_mut().filter_map(|i| i.as_mapping_mut()).find(|m| m.get(key("relationship")).and_then(|v| v.as_str()) == Some(name) && m.get(key("from")).and_then(|v| v.as_str()) == Some(from)).ok_or_else(|| format!("could not find `{}` in {}", name, rel.file))?;
        apply(item);
    } else {
        apply(root);
    }
    let out = write_yaml(&src, &doc)?;
    Ok((rel.file.clone(), out))
}

/// A source file's text with one of its fields set (or removed when empty): the line where it can
/// be, keeping the file's comments, else through the mapping.
fn set_source_line(text: &str, connection: &str, fld: &str, value: &str) -> Result<String, String> {
    let says = |t: &str| -> Option<String> {
        let mut doc: Yaml = serde_yaml::from_str(t).ok()?;
        find_item(&mut doc, "sources", "connection", connection).map(|m| m.get(key(fld)).and_then(|v| v.as_str()).unwrap_or("").to_string())
    };
    if let Some(t) = set_line(text, "sources", "connection", connection, fld, value, false) {
        if says(&t).as_deref() == Some(value) {
            return Ok(t);
        }
    }
    let mut doc: Yaml = serde_yaml::from_str(text).map_err(|e| format!("the file does not parse: {}", e))?;
    let m = find_item(&mut doc, "sources", "connection", connection).ok_or_else(|| format!("could not find the source `{}` in its file", connection))?;
    if value.is_empty() {
        m.remove(key(fld));
    } else {
        insert_after(m, "description", fld, Yaml::String(value.to_string()));
    }
    write_yaml(text, &doc)
}

/// Who approves an action, as `set_approval` writes it: one line of words, at most 200 characters,
/// with no address and nothing that looks like a secret ("Support Lead above $500" is fine).
fn approval_ok(v: &str) -> Result<(), String> {
    if v.contains('\n') || v.contains('\r') {
        return Err("who approves is one line of words".into());
    }
    if v.chars().count() > 200 {
        return Err(format!("who approves is at most 200 characters; this is {}", v.chars().count()));
    }
    if v.contains('<') || v.contains('>') || v.contains('`') {
        return Err("who approves is words, without `<`, `>` or a backtick".into());
    }
    if v.chars().any(|c| c.is_control() || matches!(c, '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')) {
        return Err("who approves is plain words, with no control or text-direction characters".into());
    }
    if v.contains("://") || v.split_whitespace().any(|w| w.contains('@') && w.contains('.')) {
        return Err("who approves names a person, a role or a team, never an address".into());
    }
    // word by word too: a token inside a sentence is still a token (0.3.6 review, N4)
    if crate::sheets::secret_value(v).is_some() || v.split_whitespace().any(|w| crate::sheets::secret_value(w).is_some()) {
        return Err("who approves names a person, a role or a team; this looks like a secret".into());
    }
    Ok(())
}

/// An `approvals` list as an op sends it, checked (format 5, spec A3): each entry `{when, by}`, `when`
/// a rule (optional: none is "otherwise"), `by` a name, a list of names or `nobody`; at most 20
/// entries. What the rule reads is checked against the action's inputs by `approvals::e040`.
fn approvals_of(v: &Json) -> Result<Vec<crate::schema::Approval>, String> {
    use crate::schema::{Approval, OneOrMany};
    const SHAPE: &str = "`approvals` is a list of entries, the first whose `when` holds applies: [{\"when\": \"amount < 50\", \"by\": \"nobody\"}, {\"when\": \"amount <= 500\", \"by\": \"Store manager\"}, {\"by\": \"Owner\"}]";
    let list = v.as_array().ok_or(SHAPE)?;
    if list.len() > crate::approvals::MAX_ENTRIES {
        return Err(format!("`approvals` holds {} entries at most; this has {}", crate::approvals::MAX_ENTRIES, list.len()));
    }
    let mut out = Vec::new();
    for (i, e) in list.iter().enumerate() {
        let n = i + 1;
        let o = e.as_object().ok_or_else(|| format!("`approvals` entry {} is {{when, by}}. {}", n, SHAPE))?;
        if let Some(k) = o.keys().find(|k| !matches!(k.as_str(), "when" | "by")) {
            return Err(format!("`approvals` entry {} takes `when` and `by`, not `{}`", n, k));
        }
        let when = match o.get("when") {
            None | Some(Json::Null) => None,
            Some(Json::String(w)) if w.trim().is_empty() => None,
            Some(Json::String(w)) => {
                crate::rules::compile(w.trim()).map_err(|e| format!("`approvals` entry {}: its `when` does not parse: {}", n, e))?;
                Some(w.trim().to_string())
            }
            Some(_) => return Err(format!("`approvals` entry {}: `when` is a rule over the action's inputs, as text (\"amount <= 500\")", n)),
        };
        let name = |x: &Json| -> Result<String, String> {
            let t = x.as_str().map(str::trim).filter(|t| !t.is_empty()).ok_or_else(|| format!("`approvals` entry {}: each name in `by` is text: a person, a role or a team", n))?;
            approval_ok(t)?;
            Ok(t.to_string())
        };
        let by = match o.get("by") {
            Some(Json::Array(a)) if !a.is_empty() => OneOrMany::Many(a.iter().map(name).collect::<Result<_, _>>()?),
            Some(x @ Json::String(_)) => OneOrMany::One(name(x)?),
            _ => return Err(format!("`approvals` entry {} needs `by`: who approves, a name, a list of names (each approves) or \"nobody\"", n)),
        };
        out.push(Approval { when, by });
    }
    Ok(out)
}

/// A `may_be_called_by` list as `set_callers` sends it (format 5, spec A5): caller names as the
/// agents say them ("support-agent"), never an address; `[nobody]` alone is no agent; empty lets any.
fn callers_of(v: &Json) -> Result<Vec<String>, String> {
    let list = v.as_array().ok_or("`may_be_called_by` is a list of caller names: [\"support-agent\"], or [\"nobody\"] for no agent, or [] for any caller")?;
    let mut out: Vec<String> = Vec::new();
    for x in list {
        let n = x.as_str().map(|t| t.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|t| !t.is_empty()).ok_or("each caller in `may_be_called_by` is a name, as the agent says it (\"support-agent\")")?;
        crate::approvals::caller_name_ok(&n)?;
        if !out.iter().any(|o| crate::approvals::same_name(o, &n)) {
            out.push(n);
        }
    }
    if crate::approvals::never(&out) && out.len() > 1 {
        return Err("`nobody` stands alone in `may_be_called_by`: it means no agent at all".into());
    }
    Ok(out)
}

/// `set_line` for `owner:`, a new line at the item's end.
fn set_owner_line(text: &str, list: &str, id_key: &str, id: &str, owner: &str) -> Option<String> {
    set_line(text, list, id_key, id, "owner", owner, false)
}

/// The item's mapping in a parsed file: a single-item file, or the list entry with `id_key: id`.
pub(crate) fn find_item<'a>(doc: &'a mut Yaml, list: &str, id_key: &str, id: &str) -> Option<&'a mut Mapping> {
    let root = doc.as_mapping_mut()?;
    if root.get(key(id_key)).and_then(|v| v.as_str()) == Some(id) {
        return Some(root);
    }
    root.get_mut(key(list))?.as_sequence_mut()?.iter_mut().filter_map(|i| i.as_mapping_mut()).find(|m| m.get(key(id_key)).and_then(|v| v.as_str()) == Some(id))
}

/// The owner the item has in `text`, by parsing it.
fn owner_in_text(text: &str, list: &str, id_key: &str, id: &str) -> Option<String> {
    let mut doc: Yaml = serde_yaml::from_str(text).ok()?;
    find_item(&mut doc, list, id_key, id)?.get(key("owner")).and_then(|v| v.as_str()).map(|s| s.to_string())
}

/// `set_owner` through the mapping: the fallback, which drops the file's comments.
fn set_owner_mapping(text: &str, list: &str, id_key: &str, id: &str, owner: &str) -> Result<String, String> {
    let mut doc: Yaml = serde_yaml::from_str(text).map_err(|e| format!("the file does not parse: {}", e))?;
    let m = find_item(&mut doc, list, id_key, id).ok_or_else(|| format!("could not find `{}` in its file", id))?;
    if owner.is_empty() {
        m.remove(key("owner"));
    } else {
        insert_after(m, "description", "owner", Yaml::String(owner.to_string()));
    }
    write_yaml(text, &doc)
}

// ---------------------------------------------------------------------------
// Areas (specs/2026-11-27-people-areas-graph.md, Part 3)
// ---------------------------------------------------------------------------

/// The area ops. All may write `ontology.yaml`; a rename or a move may write entity files too.
pub const AREA_OPS: [&str; 7] = ["add_area", "rename_area", "describe_area", "set_area_steward", "move_to_area", "order_areas", "delete_area"];

/// An owner or reviewer as an area op is given it: absent (`None`, left as it is), empty (removed),
/// or a person's or a team's name by the owner rule (never an address, never an agent).
fn steward_given(body: &Json, k: &str) -> Result<Option<String>, String> {
    match body.get(k) {
        None | Some(Json::Null) => Ok(None),
        Some(Json::String(v)) if v.trim().is_empty() => Ok(Some(String::new())),
        Some(Json::String(v)) => crate::people::owner_ok(v).map(Some).map_err(|e| format!("{}: {}", k, e)),
        Some(_) => Err(format!("{} is a name: a person (\"Priya\") or a team (\"Baggage team\")", k)),
    }
}

/// An area's name: 1 to 60 characters of letters, digits, spaces and `& - ' . / ( ) ,`, trimmed.
fn area_name_ok(name: &str) -> Result<String, String> {
    let n = name.split_whitespace().collect::<Vec<_>>().join(" ");
    if n.is_empty() || n.chars().count() > 60 {
        return Err("an area's name is 1 to 60 characters".into());
    }
    if !n.chars().all(|c| c.is_alphanumeric() || matches!(c, ' ' | '&' | '-' | '\'' | '.' | '/' | '(' | ')' | ',')) {
        return Err(format!("`{}`: an area's name uses letters, digits, spaces and & - ' . / ( ) , only", n));
    }
    Ok(n)
}

/// An area or a sub-area, as an op names it: `Airside`, or `Airside / Stands` (two levels, no
/// more). Each part is checked as an area's name.
fn area_path_ok(name: &str) -> Result<(String, Option<String>), String> {
    let n = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let parts: Vec<&str> = n.split(crate::schema::AREA_SEP).collect();
    match parts.as_slice() {
        [top] => Ok((area_name_ok(top)?, None)),
        [top, sub] => Ok((area_name_ok(top)?, Some(area_name_ok(sub)?))),
        _ => Err(format!("`{}`: an area has two levels at most (`Area / Sub-area`)", n)),
    }
}

/// The area a name means, by its exact name or, failing that, ignoring capitals.
fn find_area(domains: &[Domain], name: &str) -> Option<usize> {
    let n = name.trim();
    domains.iter().position(|d| d.name == n).or_else(|| domains.iter().position(|d| d.name.eq_ignore_ascii_case(n)))
}

/// An area or sub-area by path: the top's place, and the sub-area's within it. A flat area whose
/// own name holds ` / ` (written before sub-areas) is found by its whole name first.
fn find_path(domains: &[Domain], name: &str) -> Option<(usize, Option<usize>)> {
    let n = name.split_whitespace().collect::<Vec<_>>().join(" ");
    if let Some(i) = find_area(domains, &n) {
        return Some((i, None));
    }
    let (top, sub) = n.split_once(crate::schema::AREA_SEP)?;
    let i = find_area(domains, top)?;
    let subs = &domains[i].areas;
    let j = subs.iter().position(|a| a.name == sub.trim()).or_else(|| subs.iter().position(|a| a.name.eq_ignore_ascii_case(sub.trim())))?;
    Some((i, Some(j)))
}

/// The path an area op's place stands for: `Airside`, or `Airside / Stands`.
fn path_of(domains: &[Domain], at: (usize, Option<usize>)) -> String {
    match at.1 {
        None => domains[at.0].name.clone(),
        Some(j) => crate::ontology::area_path(&domains[at.0].name, &domains[at.0].areas[j].name),
    }
}

/// A new or renamed area's name may not be taken, be "Other", or give an existing area's IRI.
fn area_name_free(domains: &[Domain], name: &str, except: Option<usize>) -> Result<(), String> {
    if name.eq_ignore_ascii_case("other") {
        return Err("Other is where entities with no area show; pick another name".into());
    }
    for (i, d) in domains.iter().enumerate() {
        if Some(i) == except {
            continue;
        }
        if d.name.eq_ignore_ascii_case(name) {
            return Err(format!("there is already an area called {}", d.name));
        }
        if crate::iri::slug(&d.name) == crate::iri::slug(name) {
            return Err(format!("{} and {} would both be …domain.{}; pick a name that differs in more than punctuation", name, d.name, crate::iri::slug(name)));
        }
    }
    Ok(())
}

/// The colour an area shows at a position, by name: blue, teal, … in palette order.
fn position_colour(i: usize) -> &'static str {
    crate::schema::AREA_COLORS[i % crate::schema::AREA_COLORS.len()].0
}

/// After a reorder or a delete, every area whose position colour would change keeps the colour it
/// had: `color:` is written on it (decision 26). `before` is each area's position before.
fn keep_colours(domains: &mut [Domain], before: &[(String, usize)]) {
    for (j, d) in domains.iter_mut().enumerate() {
        if d.color.is_some() {
            continue;
        }
        if let Some((_, i)) = before.iter().find(|(n, _)| n == &d.name) {
            if position_colour(*i) != position_colour(j) {
                d.color = Some(position_colour(*i).to_string());
            }
        }
    }
}

/// A flow list of names: `[Order, Customer]`, each quoted when it needs to be.
fn flow_names(names: &[String]) -> String {
    format!("[{}]", names.iter().map(|n| crate::people::yaml_scalar(n)).collect::<Vec<_>>().join(", "))
}

/// `ontology.yaml`'s text with its `domains:` block replaced by `domains` (appended when it has
/// none). Everything outside the block, comments included, stays as it was.
fn with_domains(text: &str, domains: &[Domain]) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let start = lines.iter().position(|l| l.starts_with("areas:"));
    let pad = start
        .and_then(|s| lines.iter().skip(s + 1).find(|l| l.trim_start().starts_with("- ")).map(|l| l.len() - l.trim_start().len()))
        .unwrap_or(2);
    let p = " ".repeat(pad);
    let mut block: Vec<String> = Vec::new();
    if domains.is_empty() {
        block.push("areas: []".into());
    } else {
        block.push("areas:".into());
        for d in domains {
            block.push(format!("{}- name: {}", p, crate::people::yaml_scalar(&d.name)));
            if !d.description.trim().is_empty() {
                block.push(format!("{}  description: {}", p, crate::people::yaml_scalar(d.description.trim())));
            }
            // an area with sub-areas names its entities in their own `area:`; one without keeps its list
            if !d.types.is_empty() || d.areas.is_empty() {
                block.push(format!("{}  entities: {}", p, flow_names(&d.types)));
            }
            if let Some(c) = &d.color {
                block.push(format!("{}  color: {}", p, c));
            }
            for (k, v) in [("owner", &d.owner), ("reviewer", &d.reviewer)] {
                if let Some(v) = v.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
                    block.push(format!("{}  {}: {}", p, k, crate::people::yaml_scalar(v)));
                }
            }
            if !d.areas.is_empty() {
                block.push(format!("{}  areas:", p));
                for a in &d.areas {
                    block.push(format!("{}    - name: {}", p, crate::people::yaml_scalar(&a.name)));
                    if !a.description.trim().is_empty() {
                        block.push(format!("{}      description: {}", p, crate::people::yaml_scalar(a.description.trim())));
                    }
                    for (k, v) in [("owner", &a.owner), ("reviewer", &a.reviewer)] {
                        if let Some(v) = v.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
                            block.push(format!("{}      {}: {}", p, k, crate::people::yaml_scalar(v)));
                        }
                    }
                }
            }
        }
    }
    let mut out: Vec<String> = Vec::new();
    match start {
        None => {
            out.extend(lines.iter().map(|l| l.to_string()));
            out.extend(block);
        }
        Some(s) => {
            // the block runs to the next top-level key; trailing comments and blanks belong to what follows
            let flow = lines[s].trim_end() != "areas:";
            let mut end = s + 1;
            if !flow {
                while end < lines.len() {
                    let l = lines[end];
                    let top = !l.trim().is_empty() && !l.starts_with(' ') && !l.starts_with('-') && !l.starts_with('#');
                    if top {
                        break;
                    }
                    end += 1;
                }
                while end > s + 1 && (lines[end - 1].trim().is_empty() || lines[end - 1].trim_start().starts_with('#')) {
                    end -= 1;
                }
            }
            out.extend(lines[..s].iter().map(|l| l.to_string()));
            out.extend(block);
            out.extend(lines[end..].iter().map(|l| l.to_string()));
        }
    }
    let mut t = out.join("\n");
    t.push('\n');
    t
}

/// The domains as `ontology.yaml` says them now (pending text first), with the file's text.
pub(crate) fn domains_now(ws: &Workspace) -> Result<(String, Vec<Domain>), String> {
    let text = if ws.exists("ontology.yaml") { ws.read("ontology.yaml")? } else { format!("name: {}\n", ws.ont.manifest.name) };
    let m: crate::schema::Manifest = serde_yaml::from_str(&text).map_err(|e| format!("ontology.yaml does not parse: {}", e))?;
    Ok((text, m.domains))
}

/// The manifest with these entities off its areas' lists, for a move that took them to another space; `None` when no
/// area lists them. (A sub-area's entity says its area in its own file, which moves with it.)
pub(crate) fn unlisted(ont: &Ontology, text: &str, names: &[String]) -> Option<String> {
    let mut domains = ont.manifest.domains.clone();
    let mut changed = false;
    for d in domains.iter_mut() {
        let n = d.types.len();
        d.types.retain(|t| !names.contains(t));
        changed |= d.types.len() != n;
    }
    changed.then(|| with_domains(text, &domains))
}

/// The manifest with entities that came from another space in the area they were in there (`area`, that space's;
/// copied here without its entities, its identity or the sub-areas they aren't in, when this space has no area of
/// that name): `listed`, those the other space listed by name; `subs`, the sub-areas they are in. `None` when it says
/// that already.
pub(crate) fn with_area(ont: &Ontology, text: &str, area: &Domain, listed: &[String], subs: &[String]) -> Option<String> {
    let mut domains = ont.manifest.domains.clone();
    let mut changed = false;
    let i = match domains.iter().position(|d| d.name == area.name) {
        Some(i) => i,
        None => {
            let mut d = area.clone();
            d.types.clear();
            d.iri = None;
            d.areas.clear();
            domains.push(d);
            changed = true;
            domains.len() - 1
        }
    };
    for n in listed {
        if !domains[i].types.contains(n) {
            domains[i].types.push(n.clone());
            changed = true;
        }
    }
    for sub in subs {
        if !domains[i].areas.iter().any(|a| a.name == *sub) {
            if let Some(mut a) = area.areas.iter().find(|a| a.name == *sub).cloned() {
                a.iri = None;
                domains[i].areas.push(a);
                changed = true;
            }
        }
    }
    changed.then(|| with_domains(text, &domains))
}

pub(crate) fn manifest_patch(text: &str, domains: &[Domain], summary: String, name: &str) -> Patch {
    Patch { file: "ontology.yaml".into(), text: with_domains(text, domains), kind: "area".into(), name: name.to_string(), summary }
}

/// Where a type's file says its area, if it does: the `domain:` of its block.
fn file_domain(ws: &Workspace, t: &crate::schema::TypeDef) -> Result<Option<String>, String> {
    let text = ws.read(&t.file)?;
    let mut doc: Yaml = serde_yaml::from_str(&text).map_err(|e| format!("{} does not parse: {}", t.file, e))?;
    Ok(find_item(&mut doc, "entities", "entity", &t.name).and_then(|m| m.get(key("area")).and_then(|v| v.as_str()).map(|s| s.to_string())))
}

/// A type's file with its `domain:` line set (or removed for `None`): a line edit where it can be,
/// placed right after `type:` when it is new; the mapping otherwise.
fn set_domain(ws: &Workspace, t: &crate::schema::TypeDef, area: Option<&str>) -> Result<(String, String), String> {
    let text = ws.read(&t.file)?;
    let want = area.unwrap_or("");
    let line = set_line(&text, "entities", "entity", &t.name, "area", want, true);
    let ok = |s: &str| {
        let mut doc: Yaml = match serde_yaml::from_str(s) { Ok(d) => d, Err(_) => return false };
        let got = find_item(&mut doc, "entities", "entity", &t.name).and_then(|m| m.get(key("area")).and_then(|v| v.as_str()).map(|x| x.to_string()));
        got.as_deref() == area
    };
    match line {
        Some(s) if ok(&s) => Ok((t.file.clone(), s)),
        _ => {
            let (file, out) = edit_type_file(ws, &t.name, |m| {
                match area {
                    Some(a) => insert_after(m, "entity", "area", Yaml::String(a.to_string())),
                    None => {
                        m.remove(key("area"));
                    }
                }
                Ok(())
            })?;
            Ok((file, out))
        }
    }
}

/// Plan one area op as the files it writes, in order (`ontology.yaml` first). Every op takes an
/// area or a sub-area by its path (`Airside / Stands`, format 3).
pub fn plan_area(ws: &Workspace, body: &Json) -> Result<Vec<Patch>, String> {
    check_fields(body)?;
    let ont = ws.ont;
    let op = field(body, "op");
    let (text, mut domains) = domains_now(ws)?;
    let missing = |what: &str| format!("there is no area called {}", what);
    match op {
        "add_area" => {
            let (top, sub) = area_path_ok(field(body, "name"))?;
            let description = field(body, "description").to_string();
            // as `describe_area` (0.4.24: `add_area` took any length)
            if description.chars().count() > 600 {
                return Err("an area's description is at most 600 characters".into());
            }
            match sub {
                None => {
                    area_name_free(&domains, &top, None)?;
                    domains.push(Domain { name: top.clone(), description, ..Domain::default() });
                    Ok(vec![manifest_patch(&text, &domains, format!("added the area {}", top), &top)])
                }
                Some(sub) => {
                    if sub.eq_ignore_ascii_case("other") {
                        return Err("Other is where entities with no area show; pick another name".into());
                    }
                    // the area it sits in is made too when there is none yet
                    let i = match find_area(&domains, &top) {
                        Some(i) => i,
                        None => {
                            area_name_free(&domains, &top, None)?;
                            domains.push(Domain { name: top.clone(), ..Domain::default() });
                            domains.len() - 1
                        }
                    };
                    let top = domains[i].name.clone();
                    if let Some(a) = domains[i].areas.iter().find(|a| a.name.eq_ignore_ascii_case(&sub)) {
                        return Err(format!("{} already has a sub-area called {}", top, a.name));
                    }
                    domains[i].areas.push(SubArea { name: sub.clone(), description, ..SubArea::default() });
                    let path = crate::ontology::area_path(&top, &sub);
                    Ok(vec![manifest_patch(&text, &domains, format!("added the sub-area {}", path), &path)])
                }
            }
        }
        "describe_area" => {
            let at = find_path(&domains, field(body, "area")).ok_or_else(|| missing(field(body, "area")))?;
            let t = body.get("text").or_else(|| body.get("description")).and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
            if t.chars().count() > 600 {
                return Err("an area's description is at most 600 characters".into());
            }
            let name = path_of(&domains, at);
            match at.1 {
                None => domains[at.0].description = t,
                Some(j) => domains[at.0].areas[j].description = t,
            }
            Ok(vec![manifest_patch(&text, &domains, format!("described the area {}", name), &name)])
        }
        "set_area_steward" => {
            // who answers for an area and who reads it (screen-gaps batch 4): names, never addresses
            let at = find_path(&domains, field(body, "area")).ok_or_else(|| missing(field(body, "area")))?;
            let (owner, reviewer) = (steward_given(body, "owner")?, steward_given(body, "reviewer")?);
            if owner.is_none() && reviewer.is_none() {
                return Err("set_area_steward needs `owner`, `reviewer` or both (an empty one removes it)".into());
            }
            let name = path_of(&domains, at);
            let (o, r) = match at.1 {
                None => {
                    let d = &mut domains[at.0];
                    (&mut d.owner, &mut d.reviewer)
                }
                Some(j) => {
                    let a = &mut domains[at.0].areas[j];
                    (&mut a.owner, &mut a.reviewer)
                }
            };
            let mut said: Vec<String> = Vec::new();
            for (slot, given, role) in [(o, owner, "owner"), (r, reviewer, "reviewer")] {
                let Some(v) = given else { continue };
                let before = slot.clone().unwrap_or_default();
                if before == v {
                    continue;
                }
                said.push(if v.is_empty() { format!("removed the {} of the area {}", role, name) } else { format!("made {} the {} of the area {}", crate::people::shown(&v), role, name) });
                *slot = (!v.is_empty()).then_some(v);
            }
            if said.is_empty() {
                return Err(format!("{} already has that owner and reviewer", name));
            }
            Ok(vec![manifest_patch(&text, &domains, said.join("; "), &name)])
        }
        "rename_area" => {
            let at = find_path(&domains, field(body, "area")).ok_or_else(|| missing(field(body, "area")))?;
            let old = path_of(&domains, at);
            let new_path = match at.1 {
                None => {
                    let to = area_name_ok(field(body, "to"))?;
                    if to == old {
                        return Err(format!("{} is already called that", old));
                    }
                    if !domains[at.0].areas.is_empty() && to.contains(crate::schema::AREA_SEP) {
                        return Err(format!("{} has sub-areas, so its name can't hold ` / `", old));
                    }
                    area_name_free(&domains, &to, Some(at.0))?;
                    domains[at.0].name = to.clone();
                    to
                }
                Some(j) => {
                    // a sub-area keeps its area: `to` is its new name, or the same area's path
                    let top = domains[at.0].name.clone();
                    let (t2, s2) = area_path_ok(field(body, "to"))?;
                    let sub = match s2 {
                        Some(s2) if t2.eq_ignore_ascii_case(&top) => s2,
                        Some(_) => return Err(format!("a sub-area stays in its area: rename {} within {}", old, top)),
                        None => t2,
                    };
                    if domains[at.0].areas.iter().enumerate().any(|(k, a)| k != j && a.name.eq_ignore_ascii_case(&sub)) {
                        return Err(format!("{} already has a sub-area called {}", top, sub));
                    }
                    let to = crate::ontology::area_path(&top, &sub);
                    if to == old {
                        return Err(format!("{} is already called that", old));
                    }
                    domains[at.0].areas[j].name = sub;
                    to
                }
            };
            let mut out = vec![manifest_patch(&text, &domains, format!("renamed the area {} to {}", old, new_path), &new_path)];
            // every entity file that says `domain: <old>`, or a sub-area of it
            for t in ont.types.values() {
                let Some(says) = file_domain(ws, t)? else { continue };
                let moved = if says == old {
                    new_path.clone()
                } else if at.1.is_none() && crate::ontology::in_area(&says, &old) && says.starts_with(&old) {
                    format!("{}{}", new_path, &says[old.len()..])
                } else {
                    continue;
                };
                let pending: HashMap<String, String> = ws.pending.iter().map(|(k, v)| (k.clone(), v.clone())).chain(out.iter().map(|p| (p.file.clone(), p.text.clone()))).collect();
                let w2 = Workspace { ont, pending: &pending };
                let (file, new) = set_domain(&w2, t, Some(&moved))?;
                match out.iter_mut().find(|p| p.file == file) {
                    Some(p) => p.text = new,
                    None => out.push(Patch { file: file.clone(), text: new, kind: "type".into(), name: t.name.clone(), summary: String::new() }),
                }
            }
            Ok(out)
        }
        "move_to_area" => {
            let t = ont.type_(field(body, "type")).ok_or_else(|| format!("there is no entity called {}", field(body, "type")))?.clone();
            let at = find_path(&domains, field(body, "area")).ok_or_else(|| missing(field(body, "area")))?;
            let i = at.0;
            let to = path_of(&domains, at);
            let from = ont.domain_of(&t.name);
            let says = file_domain(ws, &t)?;
            let listed: Vec<usize> = domains.iter().enumerate().filter(|(_, d)| d.types.iter().any(|x| x == &t.name)).map(|(j, _)| j).collect();
            let into_sub = at.1.is_some();
            if from.as_deref() == Some(to.as_str()) && says.as_deref().map(|s| s == to).unwrap_or(true) && listed.iter().all(|j| *j == i && !into_sub) {
                return Err(format!("{} is already in {}", t.name, to));
            }
            let mut out: Vec<Patch> = Vec::new();
            let was_listed = !listed.is_empty();
            if was_listed {
                for j in &listed {
                    domains[*j].types.retain(|x| x != &t.name);
                }
                // a sub-area has no list: the entity says where it is in its own `domain:`
                if !into_sub {
                    domains[i].types.push(t.name.clone());
                }
            }
            let mut summary = format!("moved {} from {} to {}", t.name, from.clone().unwrap_or_else(|| "Other".into()), to);
            // kinds that follow it go too; a kind moved on its own stops following
            let followers: Vec<String> = ont.all_kinds_of(&t.name).into_iter().filter(|k| ont.types.get(k).map(|x| x.domain_follows).unwrap_or(false)).collect();
            if !followers.is_empty() {
                summary.push_str(&format!(" ({} {} {} and {} too)", followers.join(", "), if followers.len() == 1 { "follows" } else { "follow" }, t.name, if followers.len() == 1 { "moves" } else { "move" }));
            }
            if t.domain_follows {
                summary.push_str(&format!(" ({} stops following {}'s area)", t.name, t.parent.clone().unwrap_or_default()));
            }
            if was_listed {
                out.push(manifest_patch(&text, &domains, summary.clone(), &to));
            }
            // the file's own `domain:` line: changed where it says one, added where nothing said where it is
            if says.is_some() || !was_listed || into_sub {
                let (file, new) = set_domain(ws, &t, Some(&to))?;
                out.push(Patch { file, text: new, kind: "type".into(), name: t.name.clone(), summary: if out.is_empty() { summary } else { String::new() } });
            }
            Ok(out)
        }
        "order_areas" => {
            let order: Vec<String> = body.get("order").and_then(|o| o.as_array()).map(|a| a.iter().filter_map(|x| x.as_str().map(|s| s.trim().to_string())).collect()).unwrap_or_default();
            // the sub-areas of one area, by their paths: that area's `areas:` in this order
            let subs: Vec<(usize, Option<usize>)> = order.iter().filter_map(|n| find_path(&domains, n)).collect();
            if !order.is_empty() && subs.len() == order.len() && subs.iter().all(|(i, j)| j.is_some() && *i == subs[0].0) {
                let i = subs[0].0;
                let mut next: Vec<SubArea> = Vec::new();
                for (_, j) in &subs {
                    let a = domains[i].areas[j.unwrap_or(0)].clone();
                    if next.iter().any(|x| x.name == a.name) {
                        return Err(format!("{} is named twice", a.name));
                    }
                    next.push(a);
                }
                if let Some(m) = domains[i].areas.iter().find(|a| !next.iter().any(|x| x.name == a.name)) {
                    return Err(format!("say where {} goes: `order` names every sub-area of {} once", crate::ontology::area_path(&domains[i].name, &m.name), domains[i].name));
                }
                let top = domains[i].name.clone();
                domains[i].areas = next;
                return Ok(vec![manifest_patch(&text, &domains, format!("reordered the sub-areas of {}", top), &top)]);
            }
            let mut next: Vec<Domain> = Vec::new();
            for n in &order {
                let i = find_area(&domains, n).ok_or_else(|| missing(n))?;
                if next.iter().any(|d| d.name == domains[i].name) {
                    return Err(format!("{} is named twice", domains[i].name));
                }
                next.push(domains[i].clone());
            }
            if let Some(m) = domains.iter().find(|d| !next.iter().any(|x| x.name == d.name)) {
                return Err(format!("say where {} goes: `order` names every area once (or every sub-area of one area, by path)", m.name));
            }
            let before: Vec<(String, usize)> = domains.iter().enumerate().map(|(i, d)| (d.name.clone(), i)).collect();
            keep_colours(&mut next, &before);
            Ok(vec![manifest_patch(&text, &next, "reordered the areas".into(), "")])
        }
        "delete_area" => {
            let at = find_path(&domains, field(body, "area")).ok_or_else(|| missing(field(body, "area")))?;
            let name = path_of(&domains, at);
            let i = at.0;
            let mut held: Vec<String> = if at.1.is_none() { domains[i].types.clone() } else { vec![] };
            for t in ont.types.values() {
                let d = ont.domain_of(&t.name);
                // an area holds what its sub-areas hold; a sub-area only its own
                let inside = match (&d, at.1) {
                    (Some(d), None) => crate::ontology::in_area(d, &name),
                    (Some(d), Some(_)) => d == &name,
                    _ => false,
                };
                if inside && !held.contains(&t.name) {
                    held.push(t.name.clone());
                }
            }
            if !held.is_empty() {
                let shown: Vec<&str> = held.iter().take(2).map(|s| s.as_str()).collect();
                let more = held.len().saturating_sub(2);
                return Err(format!("{} still holds {}{}; move them to another area first", name, shown.join(", "), if more > 0 { format!(" and {} more", more) } else { String::new() }));
            }
            if let Some(j) = at.1 {
                domains[i].areas.remove(j);
                return Ok(vec![manifest_patch(&text, &domains, format!("deleted the empty sub-area {}", name), &name)]);
            }
            let before: Vec<(String, usize)> = domains.iter().enumerate().map(|(i, d)| (d.name.clone(), i)).collect();
            domains.remove(i);
            keep_colours(&mut domains, &before);
            Ok(vec![manifest_patch(&text, &domains, format!("deleted the empty area {}", name), &name)])
        }
        other => Err(format!("`{}` is not an area op", other)),
    }
}

/// What deleting a file also writes: the names of the entities it defined leave every area's
/// `types:` list, in the same save (a list that kept them would be E010).
pub fn delete_files(ont: &Ontology, rel: &str) -> Vec<(String, Option<String>)> {
    let none = HashMap::new();
    delete_files_in(&Workspace { ont, pending: &none }, rel)
}

/// `delete_files` on top of files not written yet (a person's draft).
pub fn delete_files_in(ws: &Workspace, rel: &str) -> Vec<(String, Option<String>)> {
    let ont = ws.ont;
    let mut out = vec![(rel.to_string(), None)];
    let gone: Vec<String> = ont.types.values().filter(|t| t.file == rel).map(|t| t.name.clone()).collect();
    if gone.is_empty() || !ont.manifest.domains.iter().any(|d| d.types.iter().any(|t| gone.contains(t))) {
        return out;
    }
    let Ok(text) = ws.read("ontology.yaml") else { return out };
    let mut domains = ont.manifest.domains.clone();
    for d in domains.iter_mut() {
        d.types.retain(|t| !gone.contains(t));
    }
    out.push(("ontology.yaml".into(), Some(with_domains(&text, &domains))));
    out
}

pub fn plan(ont: &Ontology, body: &Json) -> Result<Patch, String> {
    let none = HashMap::new();
    plan_in(&Workspace { ont, pending: &none }, body)
}

/// One op planned against the space. An op's `decided:` (format 4) is checked first; the ops
/// that make a variant, a row or a skip place it themselves, and every other op's decisions go on
/// what it made or changed (a field, a link or a binding for the ops about those).
pub fn plan_in(ws: &Workspace, body: &Json) -> Result<Patch, String> {
    check_fields(body)?;
    check_blanks(body)?;
    check_descriptions(body)?;
    let decided = decided_of(body)?;
    let op = field(body, "op");
    if decided.is_empty() || matches!(op, "add_decision" | "add_variant" | "set_filter" | "set_row" | "add_skip") {
        return plan_op(ws, body, &decided);
    }
    // the op as it is, then its decisions recorded on what it made or changed
    let mut bare = body.clone();
    if let Some(o) = bare.as_object_mut() {
        o.remove("decided");
    }
    let mut p = plan_op(ws, &bare, &[])?;
    let target = match op {
        "add_property" | "set_property_description" => Target::Field(field(body, "type").to_string(), field(body, "property").to_string()),
        "add_relationship" => Target::Link(field(body, "type").to_string(), field(body, "name").to_string()),
        "set_relationship_description" | "set_relationship_via" => Target::Link(field(body, "type").to_string(), field(body, "relationship").to_string()),
        "set_source" => Target::Binding(field(body, "type").to_string()),
        _ => match p.kind.as_str() {
            "metric" => Target::Metric(p.name.clone(), None),
            "constraint" | "guardrail" => Target::Guardrail(p.name.clone()),
            "term" | "word" => Target::Word(p.name.clone()),
            "type" | "entity" => Target::Entity(p.name.clone()),
            "action" => Target::Action(p.name.clone()),
            "function" => Target::Function(p.name.clone()),
            "source" => Target::Source(p.name.clone()),
            _ => return Err(format!("`{}` can't carry a decision: record it with add_decision on what it is about", op)),
        },
    };
    p.text = record_in_text(&p.text, &p.file, &target, &decided)?;
    p.summary = format!("{} ({})", p.summary, decided_words(&decided));
    Ok(p)
}

/// What a decision is recorded on (format 4).
#[derive(Debug, Clone)]
enum Target {
    /// A metric, or one of its variants by its `when`.
    Metric(String, Option<String>),
    Guardrail(String),
    Word(String),
    Entity(String),
    /// An entity's own field.
    Field(String, String),
    /// A link by the entity it starts at and its name.
    Link(String, String),
    /// An entity's binding (`source:`).
    Binding(String),
    /// One inline `instances:` row of an entity, by its key.
    Row(String, String),
    Action(String),
    Function(String),
    Source(String),
    /// A known question (preview `known-questions@1`), by its name.
    Question(String),
}

/// "decided by Finance lead, 2026-11-20" or "2 decisions".
fn decided_words(ds: &[Decision]) -> String {
    match ds {
        [one] => format!("decided by {}{}", one.by.trim(), if one.at.trim().is_empty() { String::new() } else { format!(", {}", one.at.trim()) }),
        many => format!("{} decisions", many.len()),
    }
}

/// The `decided:` an op carries: one decision or a list, each checked first: who (a name or a
/// role), when (a date), where (the source's kind and link) and what, in our own words (never a
/// quote from the thread). Empty when the op says none.
fn decided_of(body: &Json) -> Result<Vec<Decision>, String> {
    let Some(v) = body.get("decided").filter(|v| !v.is_null()) else { return Ok(Vec::new()) };
    let list: Vec<Json> = match v {
        Json::Array(a) => a.clone(),
        Json::Object(_) => vec![v.clone()],
        _ => return Err("`decided` is a decision {by, at, source: {kind, ref, link}, statement, status} or a list of them".into()),
    };
    let mut out = Vec::new();
    for d in list {
        let dec: Decision = serde_json::from_value(d).map_err(|e| format!("`decided` takes by, at, source {{kind, ref, link}}, statement, status, id and supersedes ({})", e.to_string().split(" at line").next().unwrap_or("")))?;
        // an unknown source kind is kept as written (W139 says so); anything else is refused
        let hard: Vec<String> = crate::decisions::problems(&dec).into_iter().filter(|p| !p.contains("kept as written")).collect();
        if !hard.is_empty() {
            return Err(format!("`decided`: {}", hard.join("; ")));
        }
        out.push(dec);
    }
    Ok(out)
}

/// `ds` added to a mapping's `decided:` list, after the ones it has.
fn push_decisions(m: &mut Mapping, ds: &[Decision]) -> Result<(), String> {
    let mut list: Vec<Yaml> = m.get(key("decided")).and_then(|v| v.as_sequence()).cloned().unwrap_or_default();
    for d in ds {
        list.push(serde_yaml::to_value(d).map_err(|e| e.to_string())?);
    }
    m.insert(key("decided"), Yaml::Sequence(list));
    Ok(())
}

/// Decisions recorded on one item by adding lines, never by writing the item again: a `decided:`
/// block after the item's last line, every other line and comment kept (0.3.6 re-check, P2: a run's
/// `set_approval` claim kept its one-line edit, then lost the file's layout to its decision). The
/// result must read back exactly as writing the item again would; otherwise that is used.
fn record_lines(text: &str, file: &str, list: &str, id_key: &str, id: &str, ds: &[Decision]) -> Result<String, String> {
    let whole = edit_item(text, file, list, id_key, id, |m| push_decisions(m, ds))?;
    let appended = (|| -> Option<String> {
        let (first, end, key) = item_block(text, list, id_key, id)?;
        let mut lines: Vec<String> = text.lines().map(|l| l.to_string()).collect();
        // an item that already has a `decided:` list is left to the mapping
        let has = lines[first..end].iter().enumerate().any(|(i, l)| {
            let t = l.trim_start();
            (l.len() - t.len() == key && t.starts_with("decided:")) || (i == 0 && t.strip_prefix("- ").is_some_and(|r| r.starts_with("decided:")))
        });
        if has {
            return None;
        }
        let list_yaml: Vec<Yaml> = ds.iter().map(|d| serde_yaml::to_value(d).ok()).collect::<Option<Vec<_>>>()?;
        let mut m = Mapping::new();
        m.insert(key_of("decided"), Yaml::Sequence(list_yaml));
        // in the file's style: the list under `decided:` sits where the file puts lists (#63)
        let block = YamlStyle::of(text).lines(&Yaml::Mapping(m), key)?;
        let last = (first..end).rev().find(|i| !lines[*i].trim().is_empty() && !lines[*i].trim_start().starts_with('#')).unwrap_or(first);
        for (n, l) in block.into_iter().enumerate() {
            lines.insert(last + 1 + n, l);
        }
        let mut out = lines.join("\n");
        if text.ends_with('\n') || !out.ends_with('\n') {
            out.push('\n');
        }
        Some(out)
    })();
    let same = |a: &str, b: &str| serde_yaml::from_str::<Yaml>(a).ok().is_some_and(|x| serde_yaml::from_str::<Yaml>(b).ok() == Some(x));
    Ok(match appended {
        Some(t) if same(&t, &whole) => t,
        _ => whole,
    })
}

fn key_of(s: &str) -> Yaml {
    key(s)
}

/// What an op that names one decision's place is about (`add_decision`, `set_decision_status`): `kind` and `name`,
/// and for part of one `when` (a metric's variant), `field`, `link`, `row` (an inline row's key) or `binding`.
fn decision_target(body: &Json, op: &str) -> Result<Target, String> {
    let name = field(body, "name").to_string();
    let kind = field(body, "kind").to_ascii_lowercase();
    let sub = |k: &str| {
        let v = field(body, k);
        if v.is_empty() { None } else { Some(v.to_string()) }
    };
    Ok(match kind.as_str() {
        "metric" | "variant" => Target::Metric(name.clone(), sub("when")),
        "guardrail" | "rule" | "constraint" => Target::Guardrail(name.clone()),
        "word" | "term" => Target::Word(name.clone()),
        "action" => Target::Action(name.clone()),
        "function" => Target::Function(name.clone()),
        "source" => Target::Source(name.clone()),
        "question" | "known question" | "known_question" => Target::Question(name.clone()),
        "entity" | "type" | "field" | "link" | "binding" | "row" => match (sub("field"), sub("link"), sub("row"), body.get("binding").and_then(|b| b.as_bool()).unwrap_or(kind == "binding")) {
            (Some(f), _, _, _) => Target::Field(name.clone(), f),
            (_, Some(l), _, _) => Target::Link(name.clone(), l),
            (_, _, Some(r), _) => Target::Row(name.clone(), r),
            (_, _, _, true) => Target::Binding(name.clone()),
            _ => Target::Entity(name.clone()),
        },
        other => return Err(format!("{} is about a decision on a metric (or a variant with `when`), guardrail, word, entity (or its `field`, `link`, `row` or `binding`), action, function or source; not `{}`", op, other)),
    })
}

/// A file's text with decisions recorded on one target in it; only that item's lines are
/// written again.
fn record_in_text(text: &str, file: &str, target: &Target, ds: &[Decision]) -> Result<String, String> {
    match target {
        Target::Guardrail(id) => record_lines(text, file, "constraints", "id", id, ds),
        Target::Word(term) => record_lines(text, file, "terms", "term", term, ds),
        Target::Action(name) => record_lines(text, file, "actions", "action", name, ds),
        Target::Function(name) => record_lines(text, file, "functions", "function", name, ds),
        Target::Source(conn) => record_lines(text, file, "sources", "connection", conn, ds),
        Target::Entity(name) => record_lines(text, file, "entities", "entity", name, ds),
        Target::Question(name) => record_lines(text, file, "questions", "question", name, ds),
        _ => edit_holder(text, file, target, &mut |m| push_decisions(m, ds)),
    }
}

/// `text` with the mapping that holds a target's `decided:` changed by `f`: what `edit_target` reaches, and a
/// metric's variant (by its `when`), an entity's binding and one of its inline rows (by its key).
fn edit_holder(text: &str, file: &str, target: &Target, f: &mut dyn FnMut(&mut Mapping) -> Result<(), String>) -> Result<String, String> {
    match target {
        Target::Metric(name, Some(w)) => edit_item(text, file, "metrics", "metric", name, |m| {
            let vs = m.get_mut(key("variants")).and_then(|v| v.as_sequence_mut()).ok_or_else(|| format!("metric `{}` has no variants", name))?;
            let v = vs.iter_mut().filter_map(|v| v.as_mapping_mut()).find(|v| v.get(key("when")).and_then(|x| x.as_str()).map(|x| x.trim() == w.trim()).unwrap_or(false)).ok_or_else(|| format!("metric `{}` has no variant `when: {}`", name, w))?;
            f(v)
        }),
        Target::Binding(name) => edit_item(text, file, "entities", "entity", name, |m| {
            let src = m.get_mut(key("source")).and_then(|s| s.as_mapping_mut()).ok_or_else(|| format!("{} has no binding (`source:`) to record a decision on", name))?;
            f(src)
        }),
        Target::Row(name, row) => edit_item(text, file, "entities", "entity", name, |m| {
            if m.get(key("properties")).and_then(|p| p.as_mapping()).map(|p| p.contains_key(key("decided"))).unwrap_or(false) {
                return Err(format!("{} has a field called `decided`, so a decision can't be written on its rows; record it on {} instead", name, name));
            }
            let rows = m.get_mut(key("instances")).and_then(|i| i.as_sequence_mut()).ok_or_else(|| format!("{} has no inline rows (`instances:`)", name))?;
            // a composite key (format 4) is its parts joined with `|`: the row holds every part
            let parts: Vec<&str> = row.split('|').map(str::trim).filter(|p| !p.is_empty()).collect();
            let r = rows
                .iter_mut()
                .filter_map(|r| r.as_mapping_mut())
                .find(|r| !parts.is_empty() && parts.iter().all(|p| r.values().any(|v| crate::ontology::yaml_words(v) == *p)))
                .ok_or_else(|| format!("{} has no inline row {}", name, row))?;
            f(r)
        }),
        _ => edit_target(text, file, target, f),
    }
}

/// `remove_source {connection}` (0.4.31): a source nothing reads any more taken out of its file. Refused while any
/// entity, link, metric or question still reads it, naming what does: the space is checked without it first. Its
/// open questions go with it, and the answer says them, so the AI can say where they went.
fn plan_remove_source(ws: &Workspace, body: &Json) -> Result<Patch, String> {
    let conn = field(body, "connection").trim().to_string();
    if !ws.ont.sources.contains_key(&conn) {
        return Err(format!("there is no source `{}` in this space", conn));
    }
    let file = target_file(ws, &Target::Source(conn.clone()))?;
    if ws.ont.layer_of(&file).is_some() {
        return Err(format!("the source {} comes from a base: take it out there", conn));
    }
    let text = ws.read(&file)?;
    let mut doc: Yaml = serde_yaml::from_str(&text).map_err(|e| format!("{} does not parse: {}", file, e))?;
    let open = |item: &Yaml| -> Vec<String> {
        item.get("decided").and_then(|d| d.as_sequence()).into_iter().flatten().filter(|d| d.get("status").and_then(|s| s.as_str()).is_some_and(|s| matches!(s.trim(), "open" | "conflict"))).filter_map(|d| d.get("statement").map(crate::ontology::yaml_words)).collect()
    };
    let (out, questions) = if doc.get("connection").and_then(|c| c.as_str()) == Some(conn.as_str()) {
        (String::from("sources: []\n"), open(&doc))
    } else {
        let items = doc.get_mut("sources").and_then(|s| s.as_sequence_mut()).ok_or_else(|| format!("could not find the source {} inside {}", conn, file))?;
        let at = items.iter().position(|i| i.get("connection").and_then(|c| c.as_str()) == Some(conn.as_str())).ok_or_else(|| format!("could not find the source {} inside {}", conn, file))?;
        let questions = open(&items[at]);
        items.remove(at);
        (serde_yaml::to_string(&doc).map_err(|e| format!("{} could not be written: {}", file, e))?, questions)
    };
    // what still reads it: the space without it, checked against the space as it is
    let mut ov: Overrides = ws.pending.iter().map(|(k, v)| (k.clone(), Some(v.clone()))).collect();
    ov.insert(file.clone(), Some(out.clone()));
    let after = edit::compile_many(&ws.ont.root, &ov).map_err(|e| format!("{:#}", e))?;
    let before: std::collections::HashSet<String> = crate::validate::validate(ws.ont).diags.into_iter().filter(|d| d.level == crate::validate::Level::Error).map(|d| d.message).collect();
    let named = format!("`{}`", conn);
    let readers: Vec<String> = crate::validate::validate(&after).diags.into_iter().filter(|d| d.level == crate::validate::Level::Error && !before.contains(&d.message) && d.message.contains(&named)).map(|d| d.message).collect();
    if !readers.is_empty() {
        return Err(format!("the source {} is still read: {}. Point those at another source first, or retire it (set_retired kind source).", conn, readers.join("; ")));
    }
    // nor by a space built on this one (a shared base's source, read by each customer's space): checked as it would load
    // without it, and never named, since this caller may not open it (0.4.31 reviews)
    for dir in crate::compose::built_on(&ws.ont.named) {
        let errors_naming = |o: &Ontology| -> std::collections::HashSet<String> { crate::validate::validate(o).diags.into_iter().filter(|d| d.level == crate::validate::Level::Error && d.message.contains(&named)).map(|d| d.message).collect() };
        let was = edit::compile_many(&dir, &Overrides::new()).map(|o| errors_naming(&o)).unwrap_or_default();
        let still = match crate::compose::as_if(&ws.ont.root, &ov, || edit::compile_many(&dir, &Overrides::new())) {
            Ok(now) => errors_naming(&now).iter().any(|m| !was.contains(m)),
            Err(_) => true,
        };
        if still {
            return Err(format!("the source {} is still read by a space built on this one: it would stop loading there. Leave it, or have that space read another source first.", conn));
        }
    }
    let asked = if questions.is_empty() { String::new() } else { format!("; its open question{} went with it: {}", if questions.len() == 1 { "" } else { "s" }, questions.iter().map(|q| format!("“{}”", q.trim())).collect::<Vec<_>>().join(", ")) };
    Ok(Patch { file, text: out, kind: "source".into(), name: conn.clone(), summary: format!("removed the source {}, which nothing reads{}", conn, asked) })
}

/// `remove_question {kind, name, field | link | row | binding | when, decision, statement}` (0.4.31): one open question
/// taken out where it isn't needed any more (asked elsewhere now: a duplicate, or one moved with its definition). Only
/// an entry with `status: open` or `conflict`: a decided one is the record of a choice and stays. It is named as
/// `set_decision_status` names one; the op's `reason` is the commit's message, so History says why.
fn plan_remove_question(ws: &Workspace, body: &Json) -> Result<Patch, String> {
    let which = field(body, "decision").trim().to_string();
    if which.is_empty() {
        return Err("remove_question needs `decision`: the open question's `id`, or the day it was asked (2026-12-14) when it has none".into());
    }
    let target = target_canon(ws, decision_target(body, "remove_question")?);
    let file = target_file(ws, &target)?;
    let text = ws.read(&file)?;
    let by_day = crate::decisions::is_day(&which);
    let words = field(body, "statement").to_string();
    let mut said = String::new();
    let out = edit_holder(&text, &file, &target, &mut |m| {
        let id_of = |d: &Yaml| d.get("id").map(crate::ontology::yaml_words).map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        let at_of = |d: &Yaml| d.get("at").map(crate::ontology::yaml_words).map(|s| s.trim().to_string()).unwrap_or_default();
        let says = |d: &Yaml| words.is_empty() || d.get("statement").map(crate::ontology::yaml_words).is_some_and(|t| t.trim() == words);
        let hit = |d: &Yaml| id_of(d).as_deref() == Some(which.as_str()) || (by_day && id_of(d).is_none() && at_of(d) == which && says(d));
        let open = |d: &Yaml| d.get("status").and_then(|s| s.as_str()).is_some_and(|s| matches!(s.trim(), "open" | "conflict"));
        let mut list: Vec<Yaml> = match m.get(key("decided")) {
            Some(Yaml::Sequence(l)) => l.clone(),
            Some(d @ Yaml::Mapping(_)) => vec![d.clone()],
            _ => Vec::new(),
        };
        let hits: Vec<usize> = list.iter().enumerate().filter(|(_, d)| hit(d)).map(|(i, _)| i).collect();
        let at = match hits.as_slice() {
            [one] => *one,
            [] => return Err(format!("no entry `{}` is there to take out", which)),
            _ => return Err(format!("{} entries match `{}`: add `statement` with the words of the one you mean, or give it an `id`", hits.len(), which)),
        };
        if !open(&list[at]) {
            return Err("that entry is decided, the record of a choice: it stays. Only an open question (`status: open` or `conflict`) is taken out".into());
        }
        said = list[at].get("statement").map(crate::ontology::yaml_words).unwrap_or_default().trim().to_string();
        list.remove(at);
        if list.is_empty() {
            m.remove(key("decided"));
        } else {
            m.insert(key("decided"), Yaml::Sequence(list));
        }
        Ok(())
    })?;
    let (pk, item) = target_kind_name(&target);
    let short: String = said.chars().take(80).collect();
    let quoted = if said.chars().count() > 80 { format!("{}…", short.trim_end()) } else { short };
    Ok(Patch { file, text: out, kind: pk.into(), name: item.clone(), summary: format!("took out the open question “{}” on {}", quoted, item) })
}

/// `set_decision_status {kind, name, field | link | row | binding | when, decision, status: decided, decided_by, at}`
/// (0.4.21): one decision that is there made `status: decided`, and its `by` or `at` changed when given. `decision`
/// names it by its `id`, or, when it has none, by the day it was made (the only one with no id on that item that
/// day, as `supersedes:` names one); `statement`, when given, picks the one with those words among several made that
/// day (what the page sends). Only ever `decided`: asking again is a new open entry. Who decided it is
/// `decided_by`, else the op's `by` when an agent sends it; the page always sends `decided_by`, since its `by`
/// is the person writing.
fn plan_decision_status(ws: &Workspace, body: &Json) -> Result<Patch, String> {
    let status = field(body, "status").to_ascii_lowercase();
    if status != "decided" {
        return Err(format!("set_decision_status only makes a decision `status: decided` (someone chose it, or a question was answered), not `{}`. To ask again, add a new open entry with add_decision (`status: open`)", if status.is_empty() { "(none)" } else { status.as_str() }));
    }
    let which = field(body, "decision").to_string();
    if which.is_empty() {
        return Err("set_decision_status needs `decision`: the decision's `id`, or the day it was made (2026-12-14) when it has none".into());
    }
    let new_by = [field(body, "decided_by"), field(body, "by")].into_iter().find(|b| !b.is_empty()).map(str::to_string);
    if let Some(b) = &new_by {
        crate::people::owner_ok(b).map_err(|why| format!("`decided_by: {}`: {}", b, why))?;
    }
    let new_at = Some(field(body, "at").to_string()).filter(|a| !a.is_empty());
    if let Some(a) = &new_at {
        if chrono::NaiveDate::parse_from_str(a, "%Y-%m-%d").is_err() {
            return Err(format!("set_decision_status's `at` is a date like 2026-12-16, not `{}`", a));
        }
    }
    let target = target_canon(ws, decision_target(body, "set_decision_status")?);
    let file = target_file(ws, &target)?;
    let text = ws.read(&file)?;
    let of = match &target {
        Target::Metric(n, None) => format!("metric {}", n),
        Target::Metric(n, Some(w)) => format!("metric {} [{}]", n, w),
        Target::Guardrail(n) => format!("guardrail {}", n),
        Target::Word(n) => format!("word {}", n),
        Target::Action(n) => format!("action {}", n),
        Target::Function(n) => format!("function {}", n),
        Target::Source(n) => format!("source {}", n),
        Target::Entity(n) => format!("entity {}", n),
        Target::Field(n, f) => format!("field {}.{}", n, f),
        Target::Link(n, l) => format!("link {}.{}", n, l),
        Target::Binding(n) => format!("{}'s binding", n),
        Target::Row(n, r) => format!("row {} of {}", r, n),
        Target::Question(n) => format!("known question {}", n),
    };
    let by_day = crate::decisions::is_day(&which);
    let words = field(body, "statement").to_string();
    let mut said = String::new();
    let out = edit_holder(&text, &file, &target, &mut |m| {
        let entries: Vec<&mut Mapping> = match m.get_mut(key("decided")) {
            Some(Yaml::Sequence(list)) => list.iter_mut().filter_map(|d| d.as_mapping_mut()).collect(),
            Some(Yaml::Mapping(d)) => vec![d],
            _ => Vec::new(),
        };
        let id_of = |d: &Mapping| d.get(key("id")).map(crate::ontology::yaml_words).map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        let at_of = |d: &Mapping| d.get(key("at")).map(crate::ontology::yaml_words).map(|s| s.trim().to_string()).unwrap_or_default();
        let mut found: Vec<&mut Mapping> = Vec::new();
        let mut on_day: Vec<&mut Mapping> = Vec::new();
        let says = |d: &Mapping| words.is_empty() || d.get(key("statement")).map(crate::ontology::yaml_words).is_some_and(|t| t.trim() == words);
        for d in entries {
            if id_of(d).as_deref() == Some(which.as_str()) {
                found.push(d);
            } else if by_day && id_of(d).is_none() && at_of(d) == which && says(d) {
                on_day.push(d);
            }
        }
        let d = match (found.len(), on_day.len()) {
            (1, _) => found.pop(),
            (0, 1) => on_day.pop(),
            (0, 0) if by_day => return Err(format!("no decision on {} without an `id` was made on {}: name it by its `id`", of, which)),
            (0, 0) => return Err(format!("no decision on {} has the id `{}`", of, which)),
            (0, _) => return Err(format!("{} decisions on {} without an `id` were made on {}: add `statement` with the words of the one you mean, or give it an `id`", on_day.len(), of, which)),
            _ => return Err(format!("two decisions on {} have the id `{}`: give them different ids first", of, which)),
        }
        .ok_or_else(|| "no decision found".to_string())?;
        // a question is answered, not marked decided: its answer is a new entry that supersedes it (0.4.21 review)
        if d.get(key("statement")).map(crate::ontology::yaml_words).is_some_and(|t| t.contains('?') || t.contains('？')) {
            return Err("that entry is a question: answer it with add_decision (the answer as its `statement`, `supersedes` its `id` or the day it was made). set_decision_status is for a choice a person made that was saved as an open entry".into());
        }
        d.insert(key("status"), Yaml::String("decided".into()));
        // who reported the open entry and where (#67) said nothing about who decided it: Lorefile's own facts go
        // with the old status, so a decision made now never reads "reported by a person, on the page" (0.4.21 review)
        let mut none_left = false;
        if let Some(Yaml::Mapping(x)) = d.get_mut(key("extra")) {
            for k in crate::decisions::OWNED_EXTRA {
                x.remove(key(k));
            }
            none_left = x.is_empty();
        }
        if none_left {
            d.remove(key("extra"));
        }
        // so is where the open entry came from (#76): "a person" would be wrong when an agent marks it decided
        d.remove(key("origin"));
        if let Some(b) = &new_by {
            d.insert(key("by"), Yaml::String(b.clone()));
        }
        // a decision already made says the day it was made (W139): the day given, else the one it has, else today
        match &new_at {
            Some(a) => {
                d.insert(key("at"), Yaml::String(a.clone()));
            }
            None if at_of(d).is_empty() => {
                d.insert(key("at"), Yaml::String(chrono::Local::now().date_naive().format("%Y-%m-%d").to_string()));
            }
            None => {}
        }
        said = d.get(key("statement")).map(crate::ontology::yaml_words).unwrap_or_default().trim().to_string();
        Ok(())
    })?;
    let (pk, item) = target_kind_name(&target);
    let short: String = said.chars().take(80).collect();
    let quoted = if said.chars().count() > 80 { format!("{}…", short.trim_end()) } else { short };
    let who = new_by.as_deref().map(|b| format!(" by {}", b)).unwrap_or_default();
    // said as Needs you says it: "marked as decided by Priya Shah: "…" (on Agreement term)"
    let label = crate::review::words::label;
    let part = |p: &str| p.replace('_', " ");
    let on = match &target {
        Target::Entity(n) => label(n),
        Target::Field(n, f) => format!("the field {} of {}", part(f), label(n)),
        Target::Link(n, l) => format!("the link {} of {}", part(l), label(n)),
        Target::Row(n, r) => format!("the row {} of {}", r, label(n)),
        Target::Binding(n) => format!("where {}'s rows live", label(n)),
        Target::Metric(n, None) => format!("the metric {}", label(n)),
        Target::Metric(n, Some(w)) => format!("the metric {} [{}]", label(n), w),
        Target::Guardrail(n) => format!("the guardrail {}", n),
        Target::Word(n) => format!("the word \"{}\"", n),
        Target::Action(n) => format!("the action {}", part(n)),
        Target::Function(n) => format!("the function {}", part(n)),
        Target::Source(n) => format!("the source {}", n),
        Target::Question(n) => format!("the known question {}", n),
    };
    Ok(Patch { file, text: out, kind: pk.into(), name: item, summary: format!("marked as decided{}: \"{}\" (on {})", who, quoted, on) })
}

/// `text` with one definition's mapping changed by `f`: a metric, guardrail, word, action,
/// function, source, entity, or an entity's own field or link (a field written as one word becomes
/// `{type: …}` first). Not a variant, a binding or a row.
fn edit_target(text: &str, file: &str, target: &Target, f: &mut dyn FnMut(&mut Mapping) -> Result<(), String>) -> Result<String, String> {
    match target {
        Target::Metric(name, None) => edit_item(text, file, "metrics", "metric", name, f),
        Target::Guardrail(id) => edit_item(text, file, "constraints", "id", id, f),
        Target::Word(term) => edit_item(text, file, "terms", "term", term, f),
        Target::Action(name) => edit_item(text, file, "actions", "action", name, f),
        Target::Function(name) => edit_item(text, file, "functions", "function", name, f),
        Target::Source(conn) => edit_item(text, file, "sources", "connection", conn, f),
        Target::Question(name) => edit_item(text, file, "questions", "question", name, f),
        Target::Entity(name) => edit_item(text, file, "entities", "entity", name, f),
        Target::Field(name, fld) => edit_item(text, file, "entities", "entity", name, |m| {
            let props = m.get_mut(key("properties")).and_then(|p| p.as_mapping_mut()).ok_or_else(|| format!("{} has no fields of its own", name))?;
            let entry = props.get_mut(key(fld)).ok_or_else(|| format!("{} has no field `{}` of its own", name, fld))?;
            if let Yaml::String(kind) = entry {
                let mut mm = Mapping::new();
                mm.insert(key("type"), Yaml::String(kind.clone()));
                *entry = Yaml::Mapping(mm);
            }
            let mm = entry.as_mapping_mut().ok_or_else(|| format!("field `{}` has an unexpected shape", fld))?;
            f(mm)
        }),
        Target::Link(from, link) => {
            // a link in its own file, else one written inside its entity
            let standalone = serde_yaml::from_str::<Yaml>(text).ok().map(|v| v.get("relationship").and_then(|x| x.as_str()) == Some(link.as_str()) || v.get("relationships").map(|r| r.is_sequence()).unwrap_or(false)).unwrap_or(false);
            if standalone {
                return edit_item(text, file, "relationships", "relationship", link, f);
            }
            edit_item(text, file, "entities", "entity", from, |m| {
                let rels = m.get_mut(key("relationships")).and_then(|r| r.as_mapping_mut()).ok_or_else(|| format!("{} has no links of its own", from))?;
                let r = rels.get_mut(key(link)).and_then(|r| r.as_mapping_mut()).ok_or_else(|| format!("{} has no link `{}` of its own", from, link))?;
                f(r)
            })
        }
        Target::Metric(_, Some(_)) | Target::Binding(_) | Target::Row(..) => Err("a variant, a binding or a row is changed through its metric or entity".into()),
    }
}

/// `set_review_by` (preview `review-by@1`, #77): the day a person should look at a definition, or
/// one of its decisions (`decision`: its id), again; an empty `review_by` takes the date out. Only
/// in a space that turns the preview on. An agent's waits for a person (`edit::person_only`): a
/// review date says a person looked again. Accept never moves one.
fn plan_review_by(ws: &Workspace, body: &Json) -> Result<Patch, String> {
    let ont = ws.ont;
    let kind = field(body, "kind").to_ascii_lowercase();
    // a known question's re-check date is part of `known-questions@1`, every other kind's of `review-by@1`
    let question = matches!(kind.as_str(), "question" | "known question");
    if question && !crate::questions::is_on(ont) {
        return Err("a known question is preview `known-questions`, which this space doesn't turn on: a person turns it on with `lorefile preview on known-questions` first".into());
    }
    if !question && !crate::review_dates::is_on(ont) {
        return Err("`review_by` is preview `review-by`, which this space doesn't turn on: a person turns it on with `lorefile preview on review-by` first".into());
    }
    let name = field(body, "name").to_string();
    let date = field(body, "review_by").to_string();
    if !date.is_empty() && chrono::NaiveDate::parse_from_str(&date, "%Y-%m-%d").is_err() {
        return Err(format!("set_review_by's `review_by` is a date like 2026-06-30, not `{}` (empty takes the date out)", date));
    }
    let new: Option<Yaml> = if date.is_empty() { None } else { Some(Yaml::String(date.clone())) };
    let set = |m: &mut Mapping| -> Result<(), String> {
        match &new {
            Some(v) => {
                m.insert(key("review_by"), v.clone());
            }
            None => {
                m.remove(key("review_by"));
            }
        }
        Ok(())
    };
    let what = |of: &str| if new.is_some() { format!("set the review date of {} to {}", of, date) } else { format!("took the review date off {}", of) };
    let sub = |k: &str| {
        let v = field(body, k);
        if v.is_empty() { None } else { Some(v.to_string()) }
    };
    // one decision, by its id
    if let Some(id) = sub("decision") {
        let target = decision_owner(ont, &id).ok_or_else(|| format!("no decision has the id `{}`; give it an `id` with add_decision first", id))?;
        let file = target_file(ws, &target)?;
        let text = ws.read(&file)?;
        let out = edit_target(&text, &file, &target, &mut |m| {
            let list = m.get_mut(key("decided")).and_then(|d| d.as_sequence_mut()).ok_or_else(|| format!("decision `{}` is not in a list of decisions", id))?;
            let d = list.iter_mut().filter_map(|d| d.as_mapping_mut()).find(|d| d.get(key("id")).and_then(|x| x.as_str()) == Some(id.as_str())).ok_or_else(|| format!("no decision with the id `{}` there", id))?;
            set(d)
        })?;
        let (pk, item) = target_kind_name(&target);
        return Ok(Patch { file, text: out, kind: pk.into(), name: item, summary: what(&format!("decision {} on {} {}", id, kind, name)) });
    }
    let manifest = crate::loader::manifest_rel(&ont.root, &Default::default()).to_string();
    let (file, out, pk, item, of) = match kind.as_str() {
        "area" => {
            if name.contains('/') {
                return Err("set_review_by takes a top area here; a sub-area's `review_by:` is written in ontology.yaml by hand".into());
            }
            let area = ont.find_area(&name)?;
            let text = ws.read(&manifest)?;
            (manifest.clone(), edit_item(&text, &manifest, "areas", "name", &area, set)?, "area", area.clone(), format!("area {}", area))
        }
        _ => {
            let target = match kind.as_str() {
                "metric" => Target::Metric(name.clone(), None),
                "guardrail" | "constraint" | "rule" => Target::Guardrail(name.clone()),
                "word" | "term" => Target::Word(name.clone()),
                "action" => Target::Action(name.clone()),
                "function" => Target::Function(name.clone()),
                "question" | "known question" => Target::Question(name.clone()),
                "entity" | "type" | "field" | "link" => match (sub("field"), sub("link")) {
                    (Some(f), _) => Target::Field(name.clone(), f),
                    (_, Some(l)) => Target::Link(name.clone(), l),
                    _ => Target::Entity(name.clone()),
                },
                other => return Err(format!("set_review_by writes on an area, an entity (or its `field` or `link`), a guardrail, an action, a metric, a function or a word, or one of their decisions (`decision`); not `{}`", other)),
            };
            let target = target_canon(ws, target);
            let file = target_file(ws, &target)?;
            let text = ws.read(&file)?;
            // its one `review_by:` line, else the item written again
            let out = match item_keys(&target).and_then(|_| set_item_key(&text, &target, "review_by", new.as_ref())) {
                Some(out) => out,
                None => edit_target(&text, &file, &target, &mut |m| set(m))?,
            };
            let of = match &target {
                Target::Field(e, f) => format!("field {}.{}", e, f),
                Target::Link(e, l) => format!("link {}.{}", e, l),
                Target::Question(q) => format!("known question {}", q),
                _ => format!("{} {}", kind, name),
            };
            let (pk, item) = target_kind_name(&target);
            (file, out, pk, item, of)
        }
    };
    Ok(Patch { file, text: out, kind: pk.into(), name: item, summary: what(&of) })
}

/// `set_extra {kind, name, key, value, field | link}` (format 5, phase 1 3b): one key of a
/// definition's `extra:` set to a plain value (text, a number, true or false, or a list of them),
/// or taken out when the value is empty; the map goes when its last key does. On the space, an
/// area, an entity (or its own field or link), a guardrail, an action, a metric, a function, a
/// source, a word, or a decision named by its `id`, whose values are our words, never the thread's.
fn plan_extra(ws: &Workspace, body: &Json) -> Result<Patch, String> {
    let ont = ws.ont;
    let kind = field(body, "kind").to_ascii_lowercase();
    let name = field(body, "name").to_string();
    let xkey = field(body, "key").to_string();
    if xkey.is_empty() || xkey.chars().any(|c| c.is_control() || c == ':' || c == '#') {
        return Err("set_extra's `key` is one word or name, without `:` or `#` (`icon`, `erp_table`)".into());
    }
    let value = body.get("value").cloned().unwrap_or(Json::Null);
    let empty = value.is_null() || value.as_str().is_some_and(|t| t.trim().is_empty()) || value.as_array().is_some_and(|a| a.is_empty());
    let new: Option<Yaml> = if empty { None } else { Some(serde_yaml::to_value(&value).map_err(|e| e.to_string())?) };
    if kind == "decision" {
        // a decision's extra is our words, as its statement is: no mail header, quote or address
        let texts: Vec<&str> = match &value {
            Json::String(t) => vec![t.as_str()],
            Json::Array(a) => a.iter().filter_map(|x| x.as_str()).collect(),
            _ => vec![],
        };
        for t in texts.iter().filter(|t| !t.trim().is_empty()) {
            crate::decisions::statement_ok(t).map_err(|e| e.replace("a decision's statement", "a decision's extra"))?;
        }
    }
    let set = |m: &mut Mapping| -> Result<(), String> {
        let mut ex: Mapping = m.get(key("extra")).and_then(|x| x.as_mapping()).cloned().unwrap_or_default();
        match &new {
            Some(v) => {
                ex.insert(Yaml::String(xkey.clone()), v.clone());
            }
            None => {
                ex.remove(Yaml::String(xkey.clone()));
            }
        }
        let shown: indexmap::IndexMap<String, Yaml> = ex.iter().filter_map(|(k, v)| k.as_str().map(|k| (k.to_string(), v.clone()))).collect();
        if let Some(why) = crate::extra::e038(&format!("{} {}", kind, name), &shown).into_iter().next() {
            return Err(why);
        }
        if ex.is_empty() {
            m.remove(key("extra"));
        } else {
            m.insert(key("extra"), Yaml::Mapping(ex));
        }
        Ok(())
    };
    let what = if new.is_some() { format!("set extra.{} on {} {}", xkey, kind, name) } else { format!("took extra.{} off {} {}", xkey, kind, name) };
    let sub = |k: &str| {
        let v = field(body, k);
        if v.is_empty() { None } else { Some(v.to_string()) }
    };
    let manifest = crate::loader::manifest_rel(&ont.root, &Default::default()).to_string();
    let (file, out, pk, item) = match kind.as_str() {
        "space" => {
            let text = ws.read(&manifest)?;
            let mut doc: Yaml = serde_yaml::from_str(&text).map_err(|e| format!("{} does not parse: {}", manifest, e))?;
            let m = doc.as_mapping_mut().ok_or("ontology.yaml is not a mapping")?;
            set(m)?;
            (manifest.clone(), with_top_key(&text, "extra", m.get(key("extra"))), "space", ont.manifest.name.clone())
        }
        "area" => {
            if name.contains('/') {
                return Err("set_extra takes a top area here; a sub-area's `extra:` is written in ontology.yaml by hand".into());
            }
            let area = ont.find_area(&name)?;
            let text = ws.read(&manifest)?;
            (manifest.clone(), edit_item(&text, &manifest, "areas", "name", &area, set)?, "area", area)
        }
        "decision" => {
            let target = decision_owner(ont, &name).ok_or_else(|| format!("no decision has the id `{}`; give it an `id` with add_decision first", name))?;
            let file = target_file(ws, &target)?;
            let text = ws.read(&file)?;
            let id = name.clone();
            let out = edit_target(&text, &file, &target, &mut |m| {
                let list = m.get_mut(key("decided")).and_then(|d| d.as_sequence_mut()).ok_or_else(|| format!("decision `{}` is not in a list of decisions", id))?;
                let d = list.iter_mut().filter_map(|d| d.as_mapping_mut()).find(|d| d.get(key("id")).and_then(|x| x.as_str()) == Some(id.as_str())).ok_or_else(|| format!("no decision with the id `{}` there", id))?;
                set(d)
            })?;
            let (pk, item) = target_kind_name(&target);
            (file, out, pk, item)
        }
        _ => {
            let target = match kind.as_str() {
                "metric" => Target::Metric(name.clone(), None),
                "guardrail" | "constraint" | "rule" => Target::Guardrail(name.clone()),
                "word" | "term" => Target::Word(name.clone()),
                "action" => Target::Action(name.clone()),
                "function" => Target::Function(name.clone()),
                "source" => Target::Source(name.clone()),
                "question" | "known question" => Target::Question(name.clone()),
                "entity" | "type" | "field" | "link" => match (sub("field"), sub("link")) {
                    (Some(f), _) => Target::Field(name.clone(), f),
                    (_, Some(l)) => Target::Link(name.clone(), l),
                    _ => Target::Entity(name.clone()),
                },
                other => return Err(format!("set_extra writes on the space, an area, an entity (or its `field` or `link`), a guardrail, an action, a metric, a function, a source, a word or a decision; not `{}`", other)),
            };
            let target = target_canon(ws, target);
            let file = target_file(ws, &target)?;
            let text = ws.read(&file)?;
            // its one `extra:` line where it is written on one line, else the item written again
            let one_line = match item_keys(&target) {
                Some((list, id_key, id)) => {
                    let mut doc: Yaml = serde_yaml::from_str(&text).map_err(|e| format!("{} does not parse: {}", file, e))?;
                    match find_item(&mut doc, list, id_key, &id) {
                        Some(m) => {
                            let mut m = m.clone();
                            set(&mut m)?;
                            set_item_key(&text, &target, "extra", m.get(key("extra")))
                        }
                        None => None,
                    }
                }
                None => None,
            };
            let out = match one_line {
                Some(out) => out,
                None => edit_target(&text, &file, &target, &mut |m| set(m))?,
            };
            let (pk, item) = target_kind_name(&target);
            (file, out, pk, item)
        }
    };
    Ok(Patch { file, text: out, kind: pk.into(), name: item, summary: what })
}

/// `set_private {kind, name, field|link, on}` (format 5 spec, B7): `private: true` written on a
/// definition (an area or a sub-area by its path, an entity, its field or link, a field set, a
/// guardrail, an action, a metric, a function, a source, a word, or a decision by its id), or
/// taken off. Taking it off always waits for a person (`edit::person_only`); putting it on follows
/// the server's usual mode. What `private/` or a `uses:` line makes private, or what is private
/// because another definition is, is refused in words saying what to change instead.
fn plan_private(ws: &Workspace, body: &Json) -> Result<Patch, String> {
    use crate::private::{Kind as PKind, Why};
    let ont = ws.ont;
    let kind = field(body, "kind").to_ascii_lowercase();
    let name = field(body, "name").trim().to_string();
    let on = match body.get("on") {
        Some(Json::Bool(b)) => *b,
        Some(Json::String(s)) if s.trim().eq_ignore_ascii_case("true") => true,
        Some(Json::String(s)) if s.trim().eq_ignore_ascii_case("false") => false,
        _ => return Err("set_private's `on` is true (hide it from agents and exports) or false (show it again, which a person accepts)".into()),
    };
    let sub = |k: &str| {
        let v = field(body, k).trim().to_string();
        if v.is_empty() { None } else { Some(v) }
    };
    let set = |m: &mut Mapping| -> Result<(), String> {
        if on {
            m.insert(key("private"), Yaml::Bool(true));
        } else {
            m.remove(key("private"));
        }
        Ok(())
    };
    let manifest = crate::loader::manifest_rel(&ont.root, &Default::default()).to_string();
    // which definition it is, for the private set, and where it is written
    enum Where {
        Area(String, Option<String>),
        FieldSet(String),
        Decision(String),
        Item(Target),
    }
    let (pk, pname, place) = match PKind::parse(&kind) {
        Some(PKind::Area) => {
            let (top, rest) = match name.split_once('/') {
                Some((t, s)) => (t.trim().to_string(), Some(s.trim().to_string())),
                None => (name.clone(), None),
            };
            let area = ont.find_area(&top)?;
            let d = ont.manifest.domains.iter().find(|d| d.name == area).ok_or_else(|| format!("no area `{}`", top))?;
            let subname = match rest {
                Some(s) => Some(d.areas.iter().find(|x| x.name.eq_ignore_ascii_case(&s)).map(|x| x.name.clone()).ok_or_else(|| format!("{} has no sub-area `{}`", area, s))?),
                None => None,
            };
            let path = match &subname {
                Some(s) => format!("{}{}{}", area, crate::schema::AREA_SEP, s),
                None => area.clone(),
            };
            (PKind::Area, path, Where::Area(area, subname))
        }
        Some(PKind::FieldSet) => {
            let fs = ont.field_set(&name).ok_or_else(|| format!("no field set named `{}`", name))?;
            (PKind::FieldSet, fs.name.clone(), Where::FieldSet(fs.name.clone()))
        }
        Some(PKind::Decision) => {
            // a decision is named in the private set by its place on what it is on
            let owner = crate::private::decision_of_id(ont, &name).ok_or_else(|| format!("no decision has the id `{}`; give it an `id` with add_decision first", name))?;
            (PKind::Decision, owner, Where::Decision(name.clone()))
        }
        Some(k) => {
            let target = match k {
                PKind::Metric => Target::Metric(name.clone(), None),
                PKind::Guardrail => Target::Guardrail(name.clone()),
                PKind::Word => Target::Word(name.clone()),
                PKind::Action => Target::Action(name.clone()),
                PKind::Function => Target::Function(name.clone()),
                PKind::Source => Target::Source(name.clone()),
                PKind::Question => Target::Question(name.clone()),
                _ => match (sub("field"), sub("link")) {
                    (Some(f), _) => Target::Field(name.clone(), f),
                    (_, Some(l)) => Target::Link(name.clone(), l),
                    _ => Target::Entity(name.clone()),
                },
            };
            let target = target_canon(ws, target);
            target_file(ws, &target)?;
            let (pk, pname) = match &target {
                Target::Metric(n, _) => (PKind::Metric, n.clone()),
                Target::Guardrail(n) => (PKind::Guardrail, n.clone()),
                Target::Word(n) => (PKind::Word, n.clone()),
                Target::Action(n) => (PKind::Action, n.clone()),
                Target::Function(n) => (PKind::Function, n.clone()),
                Target::Source(n) => (PKind::Source, n.clone()),
                Target::Question(n) => (PKind::Question, n.clone()),
                Target::Field(e, f) => (PKind::Field, format!("{}.{}", e, f)),
                Target::Link(e, l) => (PKind::Link, format!("{}.{}", e, l)),
                Target::Entity(e) | Target::Binding(e) | Target::Row(e, _) => (PKind::Entity, e.clone()),
            };
            (pk, pname, Where::Item(target))
        }
        None => return Err(format!("set_private marks an area (or a sub-area, `Clients / Billing`), an entity (or its `field` or `link`), a field set, a guardrail, an action, a metric, a function, a source, a word or a decision by its id; not `{}`", kind)),
    };
    let words = crate::private::Item::new(pk, pname.clone()).words();
    let pset = crate::private::PrivateSet::of(ont);
    match pset.entry(pk, &pname).map(|e| e.why.clone()) {
        Some(Why::Folder) => {
            return Err(if on { format!("{} is private already: its file is under private/", words) } else { format!("{} is in a file under private/, which stays on this computer. To share it, a person moves the file out of private/", words) });
        }
        Some(Why::Base(b)) => {
            return Err(if on { format!("{} is private already: it comes from {}, which `uses:` marks private", words, b) } else { format!("{} comes from {}, which `uses:` marks private. A person changes that line in ontology.yaml", words, b) });
        }
        Some(Why::With(i)) if !on => return Err(format!("{} is private because {} is. Use set_private on that instead", words, i.words())),
        Some(Why::With(i)) => return Err(format!("{} is private already, because {} is", words, i.words())),
        Some(Why::Key) if on => return Err(format!("{} is private already", words)),
        None if !on && !pset.is_private(pk, &pname) => return Err(format!("{} is not private", words)),
        None if !on => return Err(format!("{} is private because the definition it is part of is. Use set_private on that instead", words)),
        _ => {}
    }
    let (file, out, patch_kind, item) = match place {
        Where::Area(area, None) => {
            let text = ws.read(&manifest)?;
            (manifest.clone(), edit_item(&text, &manifest, "areas", "name", &area, set)?, "area", area)
        }
        Where::Area(area, Some(s)) => {
            let text = ws.read(&manifest)?;
            let out = edit_item(&text, &manifest, "areas", "name", &area, |m| {
                let list = m.get_mut(key("areas")).and_then(|l| l.as_sequence_mut()).ok_or("the area has no sub-areas")?;
                let item = list.iter_mut().filter_map(|x| x.as_mapping_mut()).find(|x| x.get(key("name")).and_then(|n| n.as_str()) == Some(s.as_str())).ok_or("no such sub-area")?;
                set(item)
            })?;
            (manifest.clone(), out, "area", area)
        }
        Where::FieldSet(n) => {
            let file = ont.field_set(&n).map(|f| f.file.clone()).unwrap_or_default();
            let text = ws.read(&file)?;
            let out = edit_item(&text, &file, "field_sets", "field_set", &n, set).or_else(|_| edit_item(&text, &file, "field_sets", "name", &n, set))?;
            (file, out, "field_set", n)
        }
        Where::Decision(id) => {
            let target = decision_owner(ont, &id).ok_or_else(|| format!("no decision has the id `{}`", id))?;
            let file = target_file(ws, &target)?;
            let text = ws.read(&file)?;
            let out = edit_target(&text, &file, &target, &mut |m| {
                let list = m.get_mut(key("decided")).and_then(|d| d.as_sequence_mut()).ok_or_else(|| format!("decision `{}` is not in a list of decisions", id))?;
                let d = list.iter_mut().filter_map(|d| d.as_mapping_mut()).find(|d| d.get(key("id")).and_then(|x| x.as_str()) == Some(id.as_str())).ok_or_else(|| format!("no decision with the id `{}` there", id))?;
                set(d)
            })?;
            let (k, item) = target_kind_name(&target);
            (file, out, k, item)
        }
        Where::Item(target) => {
            let file = target_file(ws, &target)?;
            let text = ws.read(&file)?;
            let value = on.then_some(Yaml::Bool(true));
            let out = match set_item_key(&text, &target, "private", value.as_ref()) {
                Some(out) => out,
                None => edit_target(&text, &file, &target, &mut |m| set(m))?,
            };
            let (k, item) = target_kind_name(&target);
            (file, out, k, item)
        }
    };
    let summary = if on { format!("made {} private: hidden from agents and exports unless they ask", words) } else { format!("made {} shown to agents and exports again", words) };
    Ok(Patch { file, text: out, kind: patch_kind.into(), name: item, summary })
}

/// A target's list key, id key and id, for a definition that is one item of its file (not a
/// field, link, variant, binding or row).
fn item_keys(t: &Target) -> Option<(&'static str, &'static str, String)> {
    Some(match t {
        Target::Metric(n, None) => ("metrics", "metric", n.clone()),
        Target::Guardrail(n) => ("constraints", "id", n.clone()),
        Target::Word(n) => ("terms", "term", n.clone()),
        Target::Action(n) => ("actions", "action", n.clone()),
        Target::Function(n) => ("functions", "function", n.clone()),
        Target::Source(n) => ("sources", "connection", n.clone()),
        Target::Entity(n) => ("entities", "entity", n.clone()),
        Target::Question(n) => ("questions", "question", n.clone()),
        _ => return None,
    })
}

/// A YAML value written on one line, in flow style.
fn flow_yaml(v: &Yaml) -> String {
    match v {
        Yaml::String(s) => flow_scalar(s),
        Yaml::Number(n) => n.to_string(),
        Yaml::Bool(b) => b.to_string(),
        Yaml::Null => "null".into(),
        Yaml::Sequence(xs) => format!("[{}]", xs.iter().map(flow_yaml).collect::<Vec<_>>().join(", ")),
        Yaml::Mapping(m) => format!("{{ {} }}", m.iter().map(|(k, v)| format!("{}: {}", flow_yaml(k), flow_yaml(v))).collect::<Vec<_>>().join(", ")),
        Yaml::Tagged(t) => flow_yaml(&t.value),
    }
}

/// One key of a definition set to `value`, written on one line in flow style, or taken out
/// (`None`): that line changed, added or removed, every other line of the file as written. `None`
/// when the key is written over several lines or the edit doesn't read back as meant; the caller
/// then rewrites the item (its values kept, its layout written again).
fn set_item_key(text: &str, t: &Target, fld: &str, value: Option<&Yaml>) -> Option<String> {
    let (list, id_key, id) = item_keys(t)?;
    let (first, end, ind) = item_block(text, list, id_key, &id)?;
    let head = format!("{}:", fld);
    let lines: Vec<&str> = text.lines().collect();
    if let Some(l) = lines[first..end].iter().find(|l| l.len() - l.trim_start().len() == ind && l.trim_start().starts_with(&head)) {
        let rest = l.trim_start()[head.len()..].trim();
        if rest.is_empty() || rest.starts_with('#') {
            return None;
        }
    }
    let raw = value.map(flow_yaml).unwrap_or_default();
    let out = set_line_raw(text, list, id_key, &id, fld, &raw, false)?;
    let mut doc: Yaml = serde_yaml::from_str(&out).ok()?;
    let item = find_item(&mut doc, list, id_key, &id)?;
    (item.get(key(fld)) == value).then_some(out)
}

/// The kind word and the item a patch on a target names.
fn target_kind_name(t: &Target) -> (&'static str, String) {
    match t {
        Target::Metric(n, _) => ("metric", n.clone()),
        Target::Guardrail(n) => ("constraint", n.clone()),
        Target::Word(n) => ("term", n.clone()),
        Target::Action(n) => ("action", n.clone()),
        Target::Function(n) => ("function", n.clone()),
        Target::Source(n) => ("source", n.clone()),
        Target::Question(n) => ("question", n.clone()),
        Target::Entity(e) | Target::Field(e, _) | Target::Link(e, _) | Target::Binding(e) | Target::Row(e, _) => ("type", e.clone()),
    }
}

/// The definition a decision with this `id` is recorded on, as a target.
fn decision_owner(ont: &Ontology, id: &str) -> Option<Target> {
    let has = |ds: &[Decision]| ds.iter().any(|d| d.id.as_deref() == Some(id));
    if let Some(m) = ont.metrics.values().find(|m| has(&m.decided)) {
        return Some(Target::Metric(m.name.clone(), None));
    }
    if let Some(c) = ont.constraints.values().find(|c| has(&c.decided)) {
        return Some(Target::Guardrail(c.id.clone()));
    }
    if let Some(a) = ont.actions.values().find(|a| has(&a.decided)) {
        return Some(Target::Action(a.name.clone()));
    }
    if let Some(f) = ont.functions.values().find(|f| has(&f.decided)) {
        return Some(Target::Function(f.name.clone()));
    }
    if let Some(s) = ont.sources.values().find(|s| has(&s.decided)) {
        return Some(Target::Source(s.connection.clone()));
    }
    if let Some(g) = ont.glossary.iter().find(|g| has(&g.decided)) {
        return Some(Target::Word(g.term.clone()));
    }
    for t in ont.types.values() {
        if has(&t.decided) {
            return Some(Target::Entity(t.name.clone()));
        }
        for (n, p) in t.own_properties() {
            if let crate::schema::PropertySpec::Full(p) = p {
                if has(&p.decided) {
                    return Some(Target::Field(t.name.clone(), n.clone()));
                }
            }
        }
        if let Some((n, _)) = t.relationships.iter().find(|(_, l)| has(&l.decided)) {
            return Some(Target::Link(t.name.clone(), n.clone()));
        }
    }
    None
}

/// `text` with one top-level key of a file set to `value` written as block YAML under it (its old
/// lines replaced in place, or the key added at the end), or taken out when `value` is `None`.
/// Every other line stays as written.
pub(crate) fn with_top_key(text: &str, k: &str, value: Option<&Yaml>) -> String {
    let top = |l: &str| l.strip_prefix(k).map(|r| r.starts_with(':')).unwrap_or(false);
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    let at = lines.iter().position(|l| top(l));
    if let Some(i) = at {
        let mut end = i + 1;
        while end < lines.len() && (lines[end].starts_with(' ') || lines[end].starts_with('-')) {
            end += 1;
        }
        lines.drain(i..end);
    }
    if let Some(v) = value {
        let mut m = Mapping::new();
        m.insert(key(k), v.clone());
        // in the file's style (#63); serde's own layout for a key that style can't write
        let one = Yaml::Mapping(m);
        let block: Vec<String> = YamlStyle::of(text).lines(&one, 0).or_else(|| serde_yaml::to_string(&one).ok().map(|t| t.lines().map(str::to_string).collect())).unwrap_or_default();
        let i = at.unwrap_or(lines.len());
        for (n, l) in block.into_iter().enumerate() {
            lines.insert(i + n, l);
        }
    }
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

/// The file a target is written in, from the space as it is (with what a batch wrote before).
fn target_file(ws: &Workspace, t: &Target) -> Result<String, String> {
    let ont = ws.ont;
    let ty = |n: &str| ont.type_(n).map(|t| t.file.clone()).ok_or_else(|| format!("no entity named `{}`", n));
    match t {
        Target::Metric(n, _) => ont.metrics.get(n).map(|m| m.file.clone()).ok_or_else(|| format!("no metric named `{}`", n)),
        Target::Guardrail(id) => ont.constraint(id).map(|c| c.file.clone()).ok_or_else(|| format!("no guardrail with id `{}`", id)),
        Target::Word(w) => ont.glossary.iter().find(|g| g.term.eq_ignore_ascii_case(w)).map(|g| g.file_or_default().to_string()).ok_or_else(|| format!("no word `{}` in the glossary", w)),
        Target::Action(n) => ont.action(n).map(|a| a.file.clone()).ok_or_else(|| format!("no action named `{}`", n)),
        Target::Function(n) => ont.functions.get(n).map(|f| f.file.clone()).ok_or_else(|| format!("no function named `{}`", n)),
        Target::Source(n) => ont.sources.get(n).map(|s| s.file.clone()).ok_or_else(|| format!("no source named `{}`", n)),
        Target::Question(n) => ont.questions.get(n).map(|q| q.file.clone()).ok_or_else(|| {
            // `kind: "question"` is a known question (`add_question`), not what an open question is about
            let is = if ont.type_(n).is_some() { "an entity: send kind: \"entity\"" } else if ont.metrics.contains_key(n) { "a metric: send kind: \"metric\"" } else if ont.sources.contains_key(n) { "a source: send kind: \"source\"" } else { "" };
            format!("no known question named `{}`{}", n, if is.is_empty() { String::new() } else { format!(". It is {}, what the question is about", is) })
        }),
        Target::Link(from, l) => ont.relationship(&format!("{}.{}", from, l)).first().map(|r| r.file.clone()).ok_or_else(|| format!("{} has no link `{}`", from, l)),
        Target::Entity(n) | Target::Field(n, _) | Target::Binding(n) | Target::Row(n, _) => ty(n),
    }
}

/// An op's `does` as YAML, checked: a function's name, `{function, when, with}`, or a list of them,
/// each naming a function that exists.
fn does_yaml(ont: &Ontology, d: &Json) -> Result<Yaml, String> {
    let y: Yaml = serde_yaml::to_value(d).map_err(|e| e.to_string())?;
    let probe = crate::schema::ActionDef { does: Some(y.clone()), ..Default::default() };
    let steps = probe.does_steps()?;
    for st in &steps {
        if !ont.functions.contains_key(&st.function) {
            return Err(format!("there is no function `{}`; add it with add_function first", st.function));
        }
        if !st.when.is_empty() {
            crate::rules::compile(&st.when).map_err(|e| format!("the `when` of `{}` does not parse: {}", st.function, e))?;
        }
    }
    Ok(y)
}

/// The real name a target names (a word's own spelling, an entity's name from one of its words).
fn target_canon(ws: &Workspace, t: Target) -> Target {
    let ont = ws.ont;
    let ent = |n: &str| ont.type_(n).map(|t| t.name.clone()).unwrap_or_else(|| n.to_string());
    match t {
        Target::Guardrail(id) => Target::Guardrail(ont.constraint(&id).map(|c| c.id.clone()).unwrap_or(id)),
        Target::Word(w) => Target::Word(ont.glossary.iter().find(|g| g.term.eq_ignore_ascii_case(&w)).map(|g| g.term.clone()).unwrap_or(w)),
        Target::Action(n) => Target::Action(ont.action(&n).map(|a| a.name.clone()).unwrap_or(n)),
        Target::Entity(n) => Target::Entity(ent(&n)),
        Target::Field(n, f) => Target::Field(ent(&n), f),
        Target::Link(n, l) => Target::Link(ent(&n), l),
        Target::Binding(n) => Target::Binding(ent(&n)),
        Target::Row(n, r) => Target::Row(ent(&n), r),
        other => other,
    }
}

fn plan_op(ws: &Workspace, body: &Json, decided: &[Decision]) -> Result<Patch, String> {
    let ont = ws.ont;
    let op = field(body, "op");
    match op {
        // queued in another space by the MCP hub or `lorefile propose promote`, never planned here
        "promote" => Err("promote is queued in the space it goes up into: send it on its own through `propose_patch` (not in a batch), or use `lorefile propose promote`".into()),
        "move" | "merge_space" | "split_space" => Err(format!("{} changes which space definitions live in, and waits for a person: send it on its own through `propose_patch` (not in a batch)", op)),
        "suggest_house_rule" => Err("suggest_house_rule is the workspace's, not a space's: send it on its own through `propose_patch` to a Lorefile server (lorefile serve), never in a batch, and it waits for the workspace's owner".into()),
        "setup_answers" | "not_now" => Err(format!("{} changes no definition: send it on its own through `propose_patch`, never in a batch", op)),
        "set_type_description" => {
            let t = field(body, "type").to_string();
            let text = field(body, "text").to_string();
            let (file, out) = edit_type_file(ws, &t, |m| {
                insert_after(m, "entity", "description", Yaml::String(text.clone()));
                Ok(())
            })?;
            Ok(Patch { file, text: out, kind: "type".into(), name: t.clone(), summary: format!("described {}", t) })
        }
        "set_key" => {
            // the fields whose values together name one row (0.4.15, W171): `key: true` on each, and off the
            // others; a field from a parent or a field set is that one's to mark
            let t = field(body, "type").to_string();
            let wanted: Vec<String> = match body.get("key") {
                Some(Json::String(s)) => s.split(',').map(|x| x.trim().to_string()).collect(),
                Some(Json::Array(a)) => a.iter().filter_map(|v| v.as_str()).map(|s| s.trim().to_string()).collect(),
                _ => Vec::new(),
            };
            let mut wanted: Vec<String> = wanted.into_iter().filter(|s| !s.is_empty()).collect();
            wanted.dedup();
            if wanted.is_empty() {
                return Err("set_key needs `key`: the field, or a list of the fields, whose values together name one row (`[date, location]`)".into());
            }
            if wanted.len() > 16 {
                return Err("a key is at most 16 fields".into());
            }
            let ty = ont.type_(&t).ok_or_else(|| format!("no type named `{}`", t))?;
            for f in &wanted {
                // never "did you mean": a field a caller may not see would be among them (0.4.15 review)
                if !ty.properties.contains_key(f) {
                    return Err(format!("{} has no field `{}`: describe {} lists its fields", t, f, t));
                }
                if let Some(from) = ty.inherited.get(f) {
                    return Err(format!("`{}` comes from {}, so the key is {}'s to set", f, from, from));
                }
                if let Some(set) = ty.from_set.get(f) {
                    return Err(format!("`{}` comes from the field set {}, which never holds a key: add the field to {} itself", f, set, t));
                }
            }
            // a binding that names its own key column must name the same rows (0.4.15 review): its `key:`
            // read as fields through `columns:`
            for (what, b) in [("source", ty.source.as_ref()), ("sample", ty.sample.as_ref())] {
                let Some(b) = b.filter(|b| !b.key.trim().is_empty()) else { continue };
                let as_field = |c: &str| b.columns.iter().find(|(_, col)| col.eq_ignore_ascii_case(c)).map(|(f, _)| f.clone()).unwrap_or_else(|| c.to_string());
                let mut said: Vec<String> = b.key_columns().iter().map(|c| as_field(c)).collect();
                let mut want = wanted.clone();
                said.sort();
                want.sort();
                if said != want {
                    return Err(format!("{}'s {} says `key: {}`: name those fields, or change the binding's key with set_source", ty.name, what, b.key.trim()));
                }
            }
            // a key of several is read in the file's order of the fields, whatever order `key` gives
            let wanted: Vec<String> = ty.own_properties().map(|(n, _)| n.clone()).filter(|n| wanted.contains(n)).collect();
            let (file, out) = edit_type_file(ws, &t, |m| {
                let props = m.get_mut(key("properties")).and_then(|p| p.as_mapping_mut()).ok_or_else(|| format!("{} has no properties block", t))?;
                for (k, entry) in props.iter_mut() {
                    let name = k.as_str().unwrap_or("");
                    let want = wanted.iter().any(|w| w == name);
                    match entry {
                        Yaml::String(kind) if want => {
                            let mut mm = Mapping::new();
                            mm.insert(key("type"), Yaml::String(kind.clone()));
                            mm.insert(key("key"), Yaml::Bool(true));
                            *entry = Yaml::Mapping(mm);
                        }
                        Yaml::Mapping(mm) if want => {
                            mm.insert(key("key"), Yaml::Bool(true));
                        }
                        Yaml::Mapping(mm) => {
                            mm.remove(key("key"));
                        }
                        _ => {}
                    }
                }
                Ok(())
            })?;
            let names: Vec<String> = wanted.iter().map(|w| format!("`{}`", w)).collect();
            let said = match names.len() {
                1 => names[0].clone(),
                n => format!("{} and {}", names[..n - 1].join(", "), names[n - 1]),
            };
            Ok(Patch { file, text: out, kind: "type".into(), name: ty.name.clone(), summary: format!("made {} the key of {}", said, ty.name) })
        }
        "set_property_description" => {
            let t = field(body, "type").to_string();
            let prop = field(body, "property").to_string();
            let text = field(body, "text").to_string();
            let (file, out) = edit_type_file(ws, &t, |m| {
                let props = m.get_mut(key("properties")).and_then(|p| p.as_mapping_mut()).ok_or_else(|| format!("{} has no properties block", t))?;
                let entry = props.get_mut(key(&prop)).ok_or_else(|| format!("{} has no field `{}`", t, prop))?;
                match entry {
                    Yaml::String(kind) => {
                        let mut mm = Mapping::new();
                        mm.insert(key("type"), Yaml::String(kind.clone()));
                        mm.insert(key("description"), Yaml::String(text.clone()));
                        *entry = Yaml::Mapping(mm);
                    }
                    Yaml::Mapping(mm) => {
                        mm.insert(key("description"), Yaml::String(text.clone()));
                    }
                    _ => return Err(format!("field `{}` has an unexpected shape", prop)),
                }
                Ok(())
            })?;
            Ok(Patch { file, text: out, kind: "type".into(), name: t.clone(), summary: format!("described {}.{}", t, prop) })
        }
        "set_relationship_description" => {
            let from = field(body, "type").to_string();
            let name = field(body, "relationship").to_string();
            let text = field(body, "text").to_string();
            let (file, out) = set_link_keys(ont, ws, &from, &name, &[("description", Some(text))])?;
            Ok(Patch { file, text: out, kind: "relationship".into(), name: format!("{}.{}", from, name), summary: format!("described the link {} {}", from, name) })
        }
        "set_relationship_via" => {
            // how a link's rows meet (0.4.14, W172): the field holding the other end's key, or `elsewhere`
            let from = field(body, "type").to_string();
            let name = field(body, "relationship").to_string();
            let (via, resolved) = (body.get("via").map(|_| field(body, "via").to_string()), body.get("resolved").map(|_| field(body, "resolved").to_string()));
            if via.is_none() && resolved.is_none() {
                return Err("set_relationship_via needs `via` (the field, on either end, that holds the other end's key) or `resolved: elsewhere`; an empty one removes it".into());
            }
            if let Some(r) = resolved.as_deref().filter(|r| !r.is_empty() && *r != "elsewhere") {
                return Err(format!("`resolved` is `elsewhere` (the pairs are kept where a check can't read them), not `{}`", r));
            }
            if let Some(v) = via.as_deref().filter(|v| !v.is_empty()) {
                plain_name(v, "a field name")?;
            }
            let set: Vec<(&str, Option<String>)> = [("via", via.clone()), ("resolved", resolved.clone())].into_iter().filter_map(|(k, v)| v.map(|v| (k, Some(v).filter(|v| !v.is_empty())))).collect();
            let (file, out) = set_link_keys(ont, ws, &from, &name, &set)?;
            let said = match (via.as_deref().unwrap_or(""), resolved.as_deref().unwrap_or("")) {
                (v, _) if !v.is_empty() => format!("said the link {} {} meets through {}", from, name, v),
                (_, r) if !r.is_empty() => format!("said the link {} {} is resolved elsewhere", from, name),
                _ => format!("took how the link {} {} meets out", from, name),
            };
            Ok(Patch { file, text: out, kind: "relationship".into(), name: format!("{}.{}", from, name), summary: said })
        }
        "add_relationship" => {
            let from = field(body, "type").to_string();
            let name = snake(field(body, "name"));
            let to = field(body, "to").to_string();
            let card = { let c = field(body, "cardinality"); if c.is_empty() { "many-to-one".to_string() } else { c.to_string() } };
            let desc = field(body, "description").to_string();
            let (via, resolved) = (field(body, "via").to_string(), field(body, "resolved").to_string());
            if name.is_empty() {
                return Err("the link needs a name, like `placed_by`".into());
            }
            if !resolved.is_empty() && resolved != "elsewhere" {
                return Err(format!("`resolved` is `elsewhere` (the pairs are kept where a check can't read them), not `{}`", resolved));
            }
            if !via.is_empty() {
                plain_name(&via, "a field name")?;
            }
            plain_name(&name, "a link name")?;
            if ont.type_(&to).is_none() {
                return Err(format!("no type named `{}` to link to", to));
            }
            if ont.relationships.iter().any(|r| r.from == from && r.name == name) {
                return Err(format!("{} already has a link called `{}`", from, name));
            }
            let (file, out) = edit_type_file(ws, &from, |m| {
                if !m.contains_key(key("relationships")) {
                    insert_after(m, "properties", "relationships", Yaml::Mapping(Mapping::new()));
                }
                let rels = m.get_mut(key("relationships")).and_then(|p| p.as_mapping_mut()).ok_or_else(|| "relationships is not a mapping".to_string())?;
                let mut e = Mapping::new();
                e.insert(key("to"), Yaml::String(to.clone()));
                e.insert(key("cardinality"), Yaml::String(card.clone()));
                if !desc.is_empty() {
                    e.insert(key("description"), Yaml::String(desc.clone()));
                }
                // how its rows meet (0.4.14, W172)
                for (k, v) in [("via", &via), ("resolved", &resolved)] {
                    if !v.is_empty() {
                        e.insert(key(k), Yaml::String(v.clone()));
                    }
                }
                rels.insert(key(&name), Yaml::Mapping(e));
                Ok(())
            })?;
            Ok(Patch { file, text: out, kind: "relationship".into(), name: format!("{}.{}", from, name), summary: format!("linked {} {} {}", from, name, to) })
        }
        "add_constraint" => {
            let applies_to = field(body, "applies_to").to_string();
            let name = field(body, "name").to_string();
            let rule = field(body, "rule").to_string();
            if applies_to.is_empty() || name.is_empty() || rule.is_empty() {
                return Err("a guardrail needs applies_to, name and rule".into());
            }
            guardrail_name_ok(&name)?;
            if !field(body, "id").is_empty() {
                plain_name(field(body, "id"), "a guardrail id")?;
            }
            if ont.kind_of(&applies_to).is_none() {
                return Err(format!("`{}` is not a type, link or action", applies_to));
            }
            let id = { let i = field(body, "id"); if i.is_empty() { next_rule_id(ont, &applies_to) } else { i.to_string() } };
            if ont.constraint(&id).is_some() {
                return Err(format!("a guardrail with id {} already exists", id));
            }
            let severity = severity_ok(field(body, "severity"))?;
            let mut m = Mapping::new();
            m.insert(key("id"), Yaml::String(id.clone()));
            m.insert(key("name"), Yaml::String(name.clone()));
            m.insert(key("applies_to"), Yaml::String(applies_to.clone()));
            m.insert(key("rule"), Yaml::String(rule));
            m.insert(key("severity"), Yaml::String(severity));
            let rationale = field(body, "rationale");
            if !rationale.is_empty() {
                m.insert(key("rationale"), Yaml::String(rationale.to_string()));
            }
            let owner = field(body, "owner");
            if !owner.is_empty() {
                m.insert(key("owner"), Yaml::String(owner.to_string()));
            }
            let content = write_yaml("", &Yaml::Mapping(m))?;
            // put it with its siblings: the file other rules on the same thing live in
            let explicit = field(body, "file");
            let sibling = ont.constraints.values().find(|c| c.applies_to == applies_to).map(|c| c.file.clone());
            let file = if !explicit.is_empty() { explicit.to_string() } else { sibling.unwrap_or_else(|| ws.made(&format!("constraints/{}.yaml", snake(&applies_to)))) };
            // on top of the batch's own texts (0.3.6 review of #23, E1): a second guardrail for the same
            // file goes after the first, never over it
            let (rel, text) = edit::plan_create_over(&ont.root, ws.pending, "constraint", &id, &content, Some(&file))?;
            Ok(Patch { file: rel, text, kind: "constraint".into(), name: id.clone(), summary: format!("added guardrail {}: {}", id, name) })
        }
        "add_action" => {
            // something an agent may do: its inputs, the links it makes or removes, the guardrails in front of it
            let name = { let n = field(body, "action"); if n.is_empty() { field(body, "name") } else { n } }.to_string();
            if name.is_empty() || !name.chars().next().map(|c| c.is_ascii_alphabetic()).unwrap_or(false) || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') || name.len() > 80 {
                return Err("an action needs a name of letters, digits and underscores, starting with a letter, like `close_gate`".into());
            }
            if ont.actions.contains_key(&name) {
                return Err(format!("an action named `{}` already exists", name));
            }
            if ont.type_(&name).is_some() || ont.metrics.contains_key(&name) || ont.functions.contains_key(&name) {
                return Err(format!("`{}` already names something else here; give the action its own name", name));
            }
            let mut inputs = Mapping::new();
            if let Some(v) = body.get("inputs").filter(|v| !v.is_null()) {
                let o = v.as_object().ok_or("`inputs` maps each input to its entity: {\"gate\": \"Gate\"}")?;
                for (n, t) in o {
                    let t = t.as_str().map(str::trim).unwrap_or("");
                    if !n.chars().next().map(|c| c.is_ascii_alphabetic()).unwrap_or(false) || !n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                        return Err(format!("the input name `{}` must start with a letter and use only letters, digits and `_`", n));
                    }
                    // an entity of this space (the rows its guardrails are checked against), one of
                    // several (`A | B`), optional (`Client?`), or a value (format 4)
                    let mut spec = crate::schema::InputSpec::parse(t);
                    if spec.value.as_deref() == Some("enum") && spec.values.is_empty() {
                        return Err(format!("the input `{}` is an enum with no values: `enum[open, won, lost]`", n));
                    }
                    let mut names = Vec::new();
                    for e in &spec.entities {
                        let Some(x) = ont.type_(e).map(|x| x.name.clone()) else {
                            return Err(format!("the input `{}` needs an entity of this space (or `A | B`, `Name?`, or a value: string, integer, number, boolean, date, datetime, enum[a, b]), not `{}`", n, e));
                        };
                        names.push(x);
                    }
                    if spec.entities.is_empty() && !spec.is_value() {
                        return Err(format!("say what the input `{}` takes: an entity, `A | B`, `Name?` or a value", n));
                    }
                    spec.entities = names;
                    inputs.insert(key(n), Yaml::String(spec.text()));
                }
            }
            let mut effects: Vec<Yaml> = Vec::new();
            if let Some(v) = body.get("effects").filter(|v| !v.is_null()) {
                let list = v.as_array().ok_or("`effects` is a list: [{\"create\": {\"relationship\": \"assigned_to\", \"from\": \"flight\", \"to\": \"gate\"}}]")?;
                for e in list {
                    let eff: crate::schema::Effect = serde_json::from_value(e.clone()).map_err(|err| format!("an effect is {{create: {{relationship, from, to}}}} or {{remove: …}}: {}", err))?;
                    let edge = match (&eff.create, &eff.remove) {
                        (Some(c), None) => c,
                        (None, Some(r)) => r,
                        _ => return Err("each effect either creates or removes one link".into()),
                    };
                    if !ont.relationships.iter().any(|r| r.name == edge.relationship || r.qualified() == edge.relationship) {
                        return Err(format!("the effect names the link `{}`, which doesn't exist", edge.relationship));
                    }
                    for end in [&edge.from, &edge.to] {
                        if !inputs.contains_key(key(end)) {
                            return Err(format!("the effect's `{}` is not one of the action's inputs", end));
                        }
                    }
                    effects.push(serde_yaml::to_value(&eff).map_err(|err| err.to_string())?);
                }
            }
            let mut checks: Vec<Yaml> = Vec::new();
            if let Some(v) = body.get("checks").filter(|v| !v.is_null()) {
                let list = v.as_array().ok_or("`checks` is a list of guardrail ids: [\"OPS-001\"]")?;
                for c in list {
                    let id = c.as_str().map(str::trim).unwrap_or("");
                    let g = ont.constraint(id).ok_or_else(|| format!("`checks` names the guardrail `{}`, which doesn't exist", id))?;
                    checks.push(Yaml::String(g.id.clone()));
                }
            }
            let n_checks = checks.len();
            let mut m = Mapping::new();
            m.insert(key("action"), Yaml::String(name.clone()));
            m.insert(key("description"), Yaml::String(field(body, "description").to_string()));
            if !inputs.is_empty() {
                m.insert(key("inputs"), Yaml::Mapping(inputs));
            }
            if !effects.is_empty() {
                m.insert(key("effects"), Yaml::Sequence(effects));
            }
            if !checks.is_empty() {
                m.insert(key("checks"), Yaml::Sequence(checks));
            }
            // who approves: one entry from the one-line field (format 5 `approvals:`, M4), or the list
            let approver = { let a = field(body, "requires_approval_from"); if a.is_empty() { field(body, "approval") } else { a } };
            let listed = match body.get("approvals").filter(|v| !v.is_null()) {
                Some(v) => approvals_of(v)?,
                None => Vec::new(),
            };
            if !approver.is_empty() && !listed.is_empty() {
                return Err("add_action takes who approves once: `requires_approval_from` (one name) or `approvals` (the list), not both".into());
            }
            if !approver.is_empty() {
                approval_ok(approver)?;
                m.insert(key("approvals"), approvals_yaml(&[crate::schema::Approval { when: None, by: crate::schema::OneOrMany::One(approver.to_string()) }]));
            } else if !listed.is_empty() {
                let input_names: Vec<String> = m.get(key("inputs")).and_then(|v| v.as_mapping()).map(|i| i.keys().filter_map(|k| k.as_str().map(str::to_string)).collect()).unwrap_or_default();
                let probe = crate::schema::ActionDef { name: name.clone(), approvals: listed.clone(), ..Default::default() };
                if let Some((_, why)) = crate::approvals::e040(&probe, &input_names, crate::validate::rule_reads).into_iter().next() {
                    return Err(why);
                }
                m.insert(key("approvals"), approvals_yaml(&listed));
            }
            let side = field(body, "side_effects");
            if !side.is_empty() {
                m.insert(key("side_effects"), Yaml::String(side.to_string()));
            }
            if let Some(tags) = body.get("tags").and_then(|v| v.as_array()) {
                let t: Vec<Yaml> = tags.iter().filter_map(|x| x.as_str()).map(|x| Yaml::String(x.trim().to_string())).filter(|x| x.as_str() != Some("")).collect();
                if !t.is_empty() {
                    m.insert(key("tags"), Yaml::Sequence(t));
                }
            }
            if let Some(d) = body.get("does").filter(|d| !d.is_null()) {
                m.insert(key("does"), does_yaml(ont, d)?);
            }
            let content = write_yaml("", &Yaml::Mapping(m))?;
            let explicit = field(body, "file");
            let (rel, text) = edit::plan_create_over(&ont.root, ws.pending, "action", &name, &content, if explicit.is_empty() { None } else { Some(explicit) })?;
            let gate = match n_checks { 0 => String::new(), 1 => ", checked by 1 guardrail".to_string(), n => format!(", checked by {} guardrails", n) };
            Ok(Patch { file: rel, text, kind: "action".into(), name: name.clone(), summary: format!("added the action {}{}", name, gate) })
        }
        "set_source" => {
            let t = field(body, "type").to_string();
            let connection = field(body, "connection").to_string();
            let table = field(body, "table").to_string();
            let tool = field(body, "tool").to_string();
            let keyp = field(body, "key").to_string();
            if connection.is_empty() {
                return Err("a binding needs a connection".into());
            }
            let src_def = ont.sources.get(&connection).ok_or_else(|| format!("no connection named `{}`; add it under sources/ first", connection))?;
            let is_mcp = src_def.kind.eq_ignore_ascii_case("mcp");
            if is_mcp && tool.is_empty() {
                return Err(format!("`{}` is an MCP source, so the binding needs the tool that returns the rows", connection));
            }
            if !is_mcp && table.is_empty() {
                return Err("a binding needs a connection and a table".into());
            }
            // a shape a base brings is every space's that builds on it: this space's table is a kind of it (0.4.38)
            if let Some((t, base)) = ont.type_(&t).and_then(|t| ont.layer_of(&t.file).map(|b| (t, b))) {
                return Err(format!("{} comes from {} and other spaces share it, so it can't read a table of this space's own. Add a kind of it here (`add_type` with `extends: {}` and a name of its own), then connect that with set_source", t.name, base, t.name));
            }
            // a website binding's `table:` names one of the site's pages (0.3.6, #10)
            if let Some(why) = crate::site::read(src_def).and_then(|site| crate::site::table_refusal(&site, &table)) {
                return Err(why);
            }
            let params = body.get("params").filter(|p| p.as_object().map(|o| !o.is_empty()).unwrap_or(false)).cloned();
            // field → the file's column, when they differ
            let mut columns = Mapping::new();
            if let Some(cols) = body.get("columns") {
                let o = cols.as_object().ok_or("`columns` maps a field to its column: {\"unit_price\": \"Unit Price ($)\"}")?;
                let ty = ont.type_(&t).ok_or_else(|| format!("no type named `{}`", t))?;
                for (f, c) in o {
                    let c = c.as_str().map(|x| x.trim()).filter(|x| !x.is_empty()).ok_or_else(|| format!("`columns`: the column for `{}` must be its name", f))?;
                    if !ty.properties.contains_key(f) {
                        return Err(format!("`columns`: {} has no field `{}`", t, f));
                    }
                    columns.insert(key(f), Yaml::String(c.to_string()));
                }
            }
            let (file, out) = edit_type_file(ws, &t, |m| {
                let mut src = Mapping::new();
                src.insert(key("connection"), Yaml::String(connection.clone()));
                if !table.is_empty() {
                    src.insert(key("table"), Yaml::String(table.clone()));
                }
                if !tool.is_empty() {
                    src.insert(key("tool"), Yaml::String(tool.clone()));
                }
                if let Some(p) = &params {
                    src.insert(key("params"), serde_yaml::to_value(p).map_err(|e| e.to_string())?);
                }
                if !keyp.is_empty() {
                    src.insert(key("key"), Yaml::String(keyp.clone()));
                }
                if !columns.is_empty() {
                    src.insert(key("columns"), Yaml::Mapping(columns.clone()));
                }
                insert_after(m, "relationships", "source", Yaml::Mapping(src));
                Ok(())
            })?;
            let where_ = if is_mcp { format!("{} tool {}", connection, tool) } else { format!("{}.{}", connection, table) };
            Ok(Patch { file, text: out, kind: "type".into(), name: t.clone(), summary: format!("bound {} to {}", t, where_) })
        }
        "add_source" => {
            let connection = field(body, "connection").to_string();
            let kind = field(body, "kind").to_string().to_ascii_lowercase();
            if connection.is_empty() || kind.is_empty() {
                return Err("a source needs `connection` (its name) and `kind` (bigquery, snowflake, postgres, google_sheets, csv, parquet, s3, duckdb, mcp…)".into());
            }
            // a Google Sheet called a file (0.4.38): a small model has no better word when nothing names the kind
            if matches!(kind.as_str(), "csv" | "xlsx" | "excel" | "file" | "spreadsheet") && field(body, "path").is_empty() && format!("{} {}", connection, field(body, "description")).to_lowercase().replace('_', " ").contains("google sheet") {
                return Err(format!("a Google Sheet is `kind: google_sheets`; `{}` is a file, and needs its `path`", kind));
            }
            if !connection.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                return Err("a connection name is letters, digits and underscores, like `shop_bigquery` or `meta_ads`".into());
            }
            if ont.sources.contains_key(&connection) {
                return Err(format!("a source named `{}` already exists", connection));
            }
            let mut m = Mapping::new();
            m.insert(key("connection"), Yaml::String(connection.clone()));
            m.insert(key("kind"), Yaml::String(kind.clone()));
            if kind == "mcp" {
                let server = field(body, "server");
                if server.is_empty() {
                    return Err("a `kind: mcp` source needs `server`: the name of the MCP server agents call".into());
                }
                m.insert(key("server"), Yaml::String(server.to_string()));
            }
            // how a person connects an MCP server (0.4.37): checked before anything is queued, never said back
            let connect = mcp_settings(body, kind == "mcp", true)?;
            m.insert(key("description"), Yaml::String(field(body, "description").to_string()));
            // a website (0.3.6, #10): its address, the account it is signed in as, its pages and notes,
            // each checked before anything is queued; none of them is ever echoed back
            let website = kind == "website";
            if website {
                let url = field(body, "url");
                if url.is_empty() {
                    return Err("a `kind: website` source needs `url`: the site's address, like https://social.example".into());
                }
                if let Some(why) = crate::site::url_refusal(url) {
                    return Err(why);
                }
                if let Some(why) = Some(field(body, "account")).filter(|a| !a.is_empty()).and_then(crate::site::account_refusal) {
                    return Err(why);
                }
            }
            for k in ["pages", "notes"] {
                if body.get(k).is_some_and(|v| !v.is_null()) && !website {
                    return Err(format!("`{}` is for a `kind: website` source: its page map and its notes", k));
                }
            }
            if let Some(why) = body.get("pages").filter(|v| !v.is_null()).and_then(crate::site::pages_refusal) {
                return Err(why);
            }
            // each page on the site's own address: never a look-alike host (0.3.6 review, S6)
            if let Some(why) = body.get("pages").and_then(|v| v.as_object()).and_then(|ps| ps.iter().find_map(|(name, pat)| crate::site::host_refusal(field(body, "url"), name, pat.as_str().unwrap_or("")))) {
                return Err(why);
            }
            if let Some(why) = body.get("notes").filter(|v| !v.is_null()).and_then(crate::site::notes_refusal) {
                return Err(why);
            }
            // a place for files (0.4.17): `holds: references`, its https address, the saving rule, the default
            if let Some(why) = crate::references::op_refusal(body) {
                return Err(why);
            }
            // who owns it, how far its rows are the truth, who may see them, how long they are kept
            for (k, v) in source_info(body)? {
                if !v.is_empty() {
                    m.insert(key(k), Yaml::String(v));
                }
            }
            for k in ["path", "project", "dataset", "database", "schema", "account", "warehouse", "env", "url"] {
                let v = field(body, k);
                if !v.is_empty() && !connect.iter().any(|(c, _)| *c == k) {
                    if v.contains("password") || v.contains("secret") || v.contains("token") {
                        return Err(format!("`{}` looks like a credential; sources name an environment variable instead, never the value", k));
                    }
                    m.insert(key(k), Yaml::String(v.to_string()));
                }
            }
            for (k, v) in connect.into_iter().filter(|(_, v)| !v.is_empty()) {
                m.insert(key(k), Yaml::String(v));
            }
            for k in ["pages", "notes"] {
                if let Some(v) = body.get(k).filter(|v| !v.is_null()) {
                    m.insert(key(k), serde_yaml::to_value(v).map_err(|e| e.to_string())?);
                }
            }
            if body.get("holds").is_some_and(|v| !v.is_null()) {
                m.insert(key("holds"), Yaml::String(crate::references::HOLDS.to_string()));
                let rule = field(body, "save_to");
                if !rule.is_empty() {
                    m.insert(key("save_to"), Yaml::String(rule.to_string()));
                }
                if body.get("default").and_then(|v| v.as_bool()) == Some(true) {
                    m.insert(key("default"), Yaml::Bool(true));
                }
            }
            let content = write_yaml("", &Yaml::Mapping(m))?;
            let (rel, text) = edit::plan_create_over(&ont.root, ws.pending, "source", &connection, &content, None)?;
            let summary = if body.get("holds").is_some_and(|v| !v.is_null()) { format!("added {}, a place for files ({})", connection, crate::references::kind_words(&kind)) } else { format!("added the {} source {}", kind, connection) };
            Ok(Patch { file: rel, text, kind: "source".into(), name: connection.clone(), summary })
        }
        "add_term" => {
            let term = field(body, "term").to_string();
            let mut means = field(body, "means").to_string();
            if term.is_empty() || means.is_empty() {
                return Err("a glossary term needs `term` (the word people use) and `means` (the entity it refers to, or a field written `Entity.field`)".into());
            }
            plain_name(&term, "a glossary word")?;
            if ont.glossary.iter().any(|g| g.term.eq_ignore_ascii_case(&term)) {
                return Err(format!("the glossary already has `{}`", term));
            }
            if ont.type_(&means).is_none() {
                // a word for a field (0.4.21): `Client.onboarding_contact`, written as the space writes the two names
                match ont.word_field(&means) {
                    Some((e, f)) => means = format!("{}.{}", e, f),
                    None => return Err(format!("`{}` is not an entity here, nor a field written `Entity.field`; name an entity, or a field as `Entity.field` (add it first if it is new)", means)),
                }
            }
            let mut m = Mapping::new();
            m.insert(key("term"), Yaml::String(term.clone()));
            m.insert(key("means"), Yaml::String(means.clone()));
            let d = field(body, "description");
            if !d.is_empty() {
                m.insert(key("description"), Yaml::String(d.to_string()));
            }
            let file = { let f = field(body, "file"); if f.is_empty() { ws.made("glossary.yaml") } else { f.to_string() } };
            let (rel, text) = append_list_item(ws, &file, "terms", Yaml::Mapping(m))?;
            let what = match means.split_once('.') {
                Some((e, f)) => format!("the field {} of {}", f, e),
                None => means.clone(),
            };
            Ok(Patch { file: rel, text, kind: "term".into(), name: term.clone(), summary: format!("added the word \"{}\" for {}", term, what) })
        }
        "add_metric" => {
            let name = field(body, "metric").to_string();
            if name.is_empty() {
                return Err("a metric needs a name; `success` is the conventional name for the one number the business is run on".into());
            }
            if !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                return Err("a metric name is letters, digits and underscores, like `success` or `blended_cac`".into());
            }
            if ont.metrics.contains_key(&name) {
                return Err(format!("a metric named `{}` already exists; edit it in the Logic step instead", name));
            }
            let mut m = Mapping::new();
            m.insert(key("metric"), Yaml::String(name.clone()));
            m.insert(key("description"), Yaml::String(field(body, "description").to_string()));
            let variants = body.get("variants").and_then(|v| v.as_array()).cloned().unwrap_or_default();
            let sql = field(body, "sql");
            if !variants.is_empty() {
                let mut list = Vec::new();
                for v in &variants {
                    let when = field(v, "when");
                    if when.is_empty() {
                        return Err("each variant needs `when`: the condition it applies to, like product_line == \"saas\"".into());
                    }
                    check_variant(v, when)?;
                    let mut vm = Mapping::new();
                    vm.insert(key("when"), Yaml::String(when.to_string()));
                    let d = field(v, "description");
                    if !d.is_empty() {
                        vm.insert(key("description"), Yaml::String(d.to_string()));
                    }
                    vm.insert(key("source"), Yaml::Mapping(metric_source(ont, v, &format!("variant `{}`", when))?));
                    if let Some(b) = basis(v)? {
                        vm.insert(key("basis"), Yaml::String(b));
                    }
                    list.push(Yaml::Mapping(vm));
                }
                m.insert(key("variants"), Yaml::Sequence(list));
            } else if !field(body, "connection").is_empty() {
                m.insert(key("source"), Yaml::Mapping(metric_source(ont, body, "the metric")?));
            } else if sql.is_empty() {
                return Err("a metric needs where it comes from: a connection with a table or tool, variants, or sql".into());
            }
            for k in ["grain", "sql", "owner", "caveats"] {
                let v = field(body, k);
                if !v.is_empty() {
                    m.insert(key(k), Yaml::String(v.to_string()));
                }
            }
            if let Some(b) = basis(body)? {
                m.insert(key("basis"), Yaml::String(b));
            }
            // join the file the other metrics already live in, else logic/metrics.yaml
            let explicit = field(body, "file");
            let sibling = ont.metrics.values().next().map(|x| x.file.clone());
            let file = if !explicit.is_empty() { explicit.to_string() } else { sibling.unwrap_or_else(|| ws.made("logic/metrics.yaml")) };
            let (rel, text) = append_list_item(ws, &file, "metrics", Yaml::Mapping(m))?;
            let where_ = if !variants.is_empty() { format!("{} variants", variants.len()) } else if !sql.is_empty() { "sql".to_string() } else { let t = field(body, "tool"); if t.is_empty() { format!("{}.{}", field(body, "connection"), field(body, "table")) } else { format!("{} tool {}", field(body, "connection"), t) } };
            Ok(Patch { file: rel, text, kind: "metric".into(), name: name.clone(), summary: format!("added metric {} ({})", name, where_) })
        }
        "add_question" => {
            let (item, name) = crate::questions::op_item(ont, body)?;
            // join the file the other questions live in, else logic/questions.yaml
            let explicit = field(body, "file");
            let sibling = ont.questions.values().next().map(|x| x.file.clone());
            let file = if !explicit.is_empty() { explicit.to_string() } else { sibling.unwrap_or_else(|| ws.made("logic/questions.yaml")) };
            let (rel, text) = append_list_item(ws, &file, "questions", item)?;
            Ok(Patch { file: rel, text, kind: "question".into(), name: name.clone(), summary: format!("added known question {}", name) })
        }
        "set_question" => {
            let name = field(body, "question").to_string();
            let q = ont.questions.get(&name).ok_or_else(|| format!("no known question named `{}`; add it with add_question", name))?;
            let file = q.file.clone();
            let text = ws.read(&file)?;
            let mut changed: Vec<String> = Vec::new();
            let out = edit_item(&text, &file, "questions", "question", &name, |m| crate::questions::op_set(ont, body, m, &mut changed))?;
            let recipe = changed.iter().any(|k| !crate::questions::WORDS.contains(&k.as_str()));
            let summary = format!("changed {} of known question {}{}", changed.join(", "), name, if recipe { " (its recipe: a check of it ends)" } else { "" });
            Ok(Patch { file, text: out, kind: "question".into(), name, summary })
        }
        "set_metric" => {
            // words only: who owns it, what it is, its caveats, grain and basis. The recipe is what
            // the number is, so changing it is a new proposal of the metric, not a word fix.
            let name = field(body, "metric").to_string();
            let m = ont.metrics.get(&name).ok_or_else(|| format!("no metric named `{}`", name))?;
            let obj = body.as_object().cloned().unwrap_or_default();
            for k in obj.keys() {
                match k.as_str() {
                    // a save's `title` (0.4.36) is the save's, read beside the op
                    "op" | "metric" | "reason" | "title" | "by" | "owner" | "description" | "caveats" | "grain" | "basis" => {}
                    "source" | "filter" | "measure" | "variants" | "sql" | "connection" | "table" | "tool" | "params" => {
                        return Err(format!("set_metric changes words only (owner, description, caveats, grain, basis); `{}` changes what the number is, so propose the metric again with propose_change", k))
                    }
                    other => return Err(format!("set_metric takes owner, description, caveats, grain and basis, not `{}`", other)),
                }
            }
            let b = basis(body)?;
            let mut set: Vec<(&str, String)> = Vec::new();
            for k in ["owner", "description", "caveats", "grain"] {
                if let Some(v) = body.get(k).and_then(|v| v.as_str()) {
                    let v = v.trim();
                    if v.is_empty() {
                        return Err(format!("`{}` is empty; leave it out to keep it as it is", k));
                    }
                    if v.chars().count() > 600 {
                        return Err(format!("`{}` is longer than 600 characters", k));
                    }
                    set.push((k, v.to_string()));
                }
            }
            if let Some(b) = b {
                set.push(("basis", b));
            }
            if set.is_empty() {
                return Err("set_metric needs at least one of owner, description, caveats, grain or basis".into());
            }
            let file = m.file.clone();
            let text = ws.read(&file)?;
            // only this metric's lines are written again: the other metrics keep their comments
            let out = edit_item(&text, &file, "metrics", "metric", &name, |item| {
                for (k, v) in &set {
                    insert_after(item, "description", k, Yaml::String(v.clone()));
                }
                Ok(())
            })?;
            let what: Vec<String> = set.iter().map(|(k, v)| if *k == "owner" { format!("owner {}", v) } else { (*k).to_string() }).collect();
            Ok(Patch { file, text: out, kind: "metric".into(), name: name.clone(), summary: format!("set the {} of metric {}", what.join(", "), name) })
        }
        "add_field_set" => {
            // a named group of fields entities include (format 3): fields only, never the key
            let name = field(body, "name").to_string();
            if name.is_empty() || !name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_') {
                return Err("a field set's name is lower-case letters, digits and _: `validity`, `planned_actual`".into());
            }
            if ont.field_set(&name).is_some() {
                return Err(format!("there is already a field set called {}", name));
            }
            let given = match body.get("properties") {
                Some(Json::Object(o)) if !o.is_empty() => o.clone(),
                _ => return Err("`properties` maps each field to its type, e.g. {\"valid_from\": {\"type\": \"datetime\", \"description\": \"…\"}}".into()),
            };
            let mut props = Mapping::new();
            for (pname, spec) in &given {
                prop_name_ok(pname)?;
                let y = property_yaml(pname, spec)?;
                if y.get("key").and_then(|k| k.as_bool()).unwrap_or(false) {
                    return Err(format!("`{}` can't be the key: a field set's fields are shared, so the key stays the entity's own", pname));
                }
                props.insert(key(pname), y);
            }
            let mut m = Mapping::new();
            m.insert(key("field_set"), Yaml::String(name.clone()));
            m.insert(key("description"), Yaml::String(field(body, "description").to_string()));
            m.insert(key("properties"), Yaml::Mapping(props));
            let content = write_yaml("", &Yaml::Mapping(m))?;
            let (rel, text) = edit::plan_create_over(&ont.root, ws.pending, "field_set", &name, &content, None)?;
            Ok(Patch { file: rel, text, kind: "field_set".into(), name: name.clone(), summary: format!("created the field set {}", name) })
        }
        "include_field_set" => {
            // an entity takes a field set's fields, optionally under a prefix (`off_block_` …)
            let t = field(body, "type").to_string();
            let ty = ont.type_(&t).ok_or_else(|| format!("no type named `{}`", t))?.clone();
            let set = ont.field_set(field(body, "set")).ok_or_else(|| format!("there is no field set called {}", field(body, "set")))?.name.clone();
            let prefix = field(body, "prefix").trim().to_string();
            if !prefix.is_empty() && !prefix.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_') {
                return Err("a prefix is lower-case letters, digits and _".into());
            }
            let item = if prefix.is_empty() { crate::schema::Include::Set(set.clone()) } else { crate::schema::Include::Prefixed(crate::schema::PrefixedInclude { set: set.clone(), prefix: prefix.clone() }) };
            if ty.includes.iter().any(|i| i.set() == set && i.prefix().unwrap_or("") == prefix) {
                return Err(format!("{} already includes {}{}", ty.name, set, if prefix.is_empty() { String::new() } else { format!(" with the prefix {}", prefix) }));
            }
            let item_yaml = serde_yaml::to_value(&item).map_err(|e| e.to_string())?;
            let (file, out) = edit_type_file(ws, &ty.name, |m| {
                match m.get_mut(key("includes")) {
                    Some(Yaml::Sequence(list)) => list.push(item_yaml.clone()),
                    _ => insert_after(m, "properties", "includes", Yaml::Sequence(vec![item_yaml.clone()])),
                }
                Ok(())
            })?;
            Ok(Patch { file, text: out, kind: "type".into(), name: ty.name.clone(), summary: format!("{} now includes the field set {}{}", ty.name, set, if prefix.is_empty() { String::new() } else { format!(" (prefix {})", prefix) }) })
        }
        "add_type" => {
            let name = field(body, "name").to_string();
            if name.is_empty() {
                return Err("the entity needs a name".into());
            }
            plain_name(&name, "an entity name")?;
            if let Some(t) = ont.type_(&name) {
                let from = t.file.strip_prefix("uses/").map(|_| ": it comes from a base this space builds on, so it is there to use. For a table of this space's own, add a kind of it under another name (`extends: ");
                return Err(match from {
                    Some(why) => format!("a type named `{}` already exists{}{}`), then connect that with set_source", name, why, t.name),
                    None => format!("a type named `{}` already exists", name),
                });
            }
            let mut m = Mapping::new();
            m.insert(key("entity"), Yaml::String(name.clone()));
            // a kind of another entity: its fields, links and guardrails come with it
            let extends = field(body, "extends").to_string();
            if !extends.is_empty() {
                let p = ont.type_(&extends).ok_or_else(|| format!("{} can't be a kind of {}: there is no entity called {}", name, extends, extends))?;
                m.insert(key("extends"), Yaml::String(p.name.clone()));
                if let Some(w) = where_yaml(body)? {
                    m.insert(key("where"), w);
                }
            } else if body.get("where").map(|w| !w.is_null()).unwrap_or(false) {
                return Err("`where` picks a parent's rows, so it needs `extends`".into());
            }
            let domain = field(body, "domain");
            if !domain.is_empty() {
                m.insert(key("area"), Yaml::String(domain.to_string()));
            }
            m.insert(key("description"), Yaml::String(field(body, "description").to_string()));
            // one field, or the several that name one row together, as `set_key` takes them (0.4.38)
            let mut keys: Vec<String> = match body.get("key") {
                Some(Json::String(s)) => s.split(',').map(|x| x.trim().to_string()).collect(),
                Some(Json::Array(a)) => a.iter().filter_map(|v| v.as_str()).map(|s| s.trim().to_string()).collect(),
                None | Some(Json::Null) => Vec::new(),
                Some(_) => return Err("`key` is the field, or a list of the fields, whose values together name one row (`[date, location]`)".into()),
            };
            keys.retain(|k| !k.is_empty());
            keys.dedup();
            if keys.len() > 16 {
                return Err("a key is at most 16 fields".into());
            }
            let mut props = Mapping::new();
            match body.get("properties") {
                // the fields as the YAML writes them: `units: integer`, or `{type, key, unit, description}`
                Some(Json::Object(given)) if !given.is_empty() => {
                    if given.len() > 300 {
                        return Err("at most 300 properties in one entity".into());
                    }
                    for (pname, spec) in given {
                        prop_name_ok(pname)?;
                        props.insert(key(pname), property_yaml(pname, spec)?);
                    }
                    let keyed: Vec<String> = props.iter().filter(|(_, v)| v.get("key").and_then(|k| k.as_bool()).unwrap_or(false)).filter_map(|(k, _)| k.as_str().map(|s| s.to_string())).collect();
                    if !keys.is_empty() {
                        if keyed.iter().any(|k| !keys.contains(k)) {
                            return Err(format!("`key` names {}, but {} says `key: true`", keys.join(", "), keyed.join(", ")));
                        }
                        for k in &keys {
                            let entry = props.get_mut(key(k)).ok_or_else(|| format!("`key` must be one of the properties; `{}` is not", k))?;
                            set_key(entry);
                        }
                    }
                }
                Some(Json::Object(_)) | None if !extends.is_empty() => {
                    // a kind gets its parent's fields and key: nothing of its own to add
                }
                Some(Json::Object(_)) | None => {
                    // no fields given: one identifier, the key, as before
                    if keys.len() > 1 {
                        return Err(format!("`key` names {}: send them in `properties` too, each with its type", keys.join(", ")));
                    }
                    let keyp = keys.first().cloned().unwrap_or_default();
                    let mut idp = Mapping::new();
                    idp.insert(key("type"), Yaml::String("string".into()));
                    idp.insert(key("key"), Yaml::Bool(true));
                    idp.insert(key("description"), Yaml::String(format!("Identifier of one {}", name)));
                    let id = if keyp.is_empty() { format!("{}_id", snake(&name)) } else { prop_name_ok(&keyp).map(|_| keyp.clone())? };
                    props.insert(key(&id), Yaml::Mapping(idp));
                }
                Some(_) => return Err("`properties` maps each field to its type, e.g. {\"units\": \"integer\", \"revenue\": {\"type\": \"number\", \"unit\": \"USD\"}}".into()),
            }
            m.insert(key("properties"), Yaml::Mapping(props));
            let content = write_yaml("", &Yaml::Mapping(m))?;
            let (rel, text) = edit::plan_create_over(&ont.root, ws.pending, "type", &name, &content, None)?;
            Ok(Patch { file: rel, text, kind: "type".into(), name: name.clone(), summary: if extends.is_empty() { format!("created {}", name) } else { format!("created {}, a kind of {}", name, extends) } })
        }
        "set_kind_of" => {
            // an existing entity becomes a kind of another: the fields it now gets unchanged go,
            // differing words stay as narrowings, and a real conflict refuses in words
            let t = field(body, "type").to_string();
            let p = field(body, "extends").to_string();
            let ty = ont.type_(&t).ok_or_else(|| format!("no type named `{}`", t))?.clone();
            let pt = ont.type_(&p).ok_or_else(|| format!("{} can't be a kind of {}: there is no entity called {}", t, p, p))?.clone();
            if ty.name == pt.name || ont.is_a(&pt.name, &ty.name) {
                return Err(format!("{} can't be a kind of {}: {} is already {} or a kind of it", ty.name, pt.name, pt.name, ty.name));
            }
            if let Some(cur) = &ty.parent {
                if cur != &pt.name {
                    return Err(format!("{} is already a kind of {}; an entity extends one other entity", ty.name, cur));
                }
            }
            let pkey = pt.key_property();
            let mut dropped: Vec<String> = Vec::new();
            let mut kept: Vec<String> = Vec::new();
            for (f, spec) in ty.own_properties() {
                let Some(pf) = pt.properties.get(f).map(|x| x.normalize()) else { continue };
                let mine = spec.normalize();
                if mine.kind != pf.kind {
                    return Err(format!("{}.{} is {} but {}'s is {}; a kind can't change a field's type", ty.name, f, mine.kind, pt.name, pf.kind));
                }
                if mine.unit.is_some() && pf.unit.is_some() && mine.unit != pf.unit {
                    return Err(format!("{}.{} is in {} but {}'s is in {}; a kind can't change a field's unit", ty.name, f, mine.unit.clone().unwrap_or_default(), pt.name, pf.unit.clone().unwrap_or_default()));
                }
                if mine.key && pkey.as_deref() != Some(f.as_str()) {
                    if let Some(k) = &pkey {
                        return Err(format!("{} is identified by {}; {} can't be identified by {}", pt.name, k, ty.name, f));
                    }
                }
                let same_words = mine.description.trim().is_empty() || mine.description.trim() == pf.description.trim();
                if same_words && mine.unit == pf.unit && mine.required == pf.required && mine.values == pf.values {
                    dropped.push(f.clone());
                } else {
                    kept.push(f.clone());
                }
            }
            let w = where_yaml(body)?;
            let pname = pt.name.clone();
            let (file, out) = edit_type_file(ws, &ty.name, |m| {
                insert_after(m, "entity", "extends", Yaml::String(pname.clone()));
                if let Some(w) = w {
                    insert_after(m, "extends", "where", w);
                }
                if let Some(props) = m.get_mut(key("properties")).and_then(|x| x.as_mapping_mut()) {
                    for f in &dropped {
                        props.remove(key(f));
                    }
                }
                Ok(())
            })?;
            let mut summary = format!("made {} a kind of {}", ty.name, pt.name);
            if !dropped.is_empty() {
                summary.push_str(&format!(" ({} now from {})", dropped.join(", "), pt.name));
            }
            if !kept.is_empty() {
                summary.push_str(&format!("; keeps its own words for {}", kept.join(", ")));
            }
            Ok(Patch { file, text: out, kind: "type".into(), name: ty.name.clone(), summary })
        }
        "add_property" => {
            let t = field(body, "type").to_string();
            let prop = field(body, "property").to_string();
            if t.is_empty() || prop.is_empty() {
                return Err("add_property needs `type` (the entity) and `property` (the new field's name)".into());
            }
            prop_name_ok(&prop)?;
            let ty = ont.type_(&t).ok_or_else(|| format!("no type named `{}`", t))?;
            if let Some(have) = ty.properties.keys().find(|k| k.eq_ignore_ascii_case(&prop)) {
                return Err(format!("{} already has a field `{}`", t, have));
            }
            let mut pm = Mapping::new();
            let datatype = { let d = field(body, "datatype"); if d.is_empty() { "string" } else { d } };
            pm.insert(key("type"), Yaml::String(datatype.to_string()));
            let is_key = body.get("key").and_then(|k| k.as_bool()).unwrap_or(false);
            if is_key {
                if let Some(k) = ty.key_property() {
                    return Err(format!("{} already has a key, `{}`", t, k));
                }
                pm.insert(key("key"), Yaml::Bool(true));
            }
            let unit = field(body, "unit");
            if !unit.is_empty() {
                pm.insert(key("unit"), Yaml::String(unit.to_string()));
            }
            let desc = field(body, "description");
            if !desc.is_empty() {
                pm.insert(key("description"), Yaml::String(desc.to_string()));
            }
            // an enum's values, and who may see the field's values (0.4.22: a draft from a warehouse marks a
            // column named like personal data)
            if let Some(vals) = body.get("values").filter(|v| !v.is_null()) {
                let list = vals.as_array().ok_or("`values` is the list of an enum field's values")?;
                if datatype != "enum" {
                    return Err("`values` are an enum field's: say `datatype: enum`".into());
                }
                pm.insert(key("values"), Yaml::Sequence(list.iter().map(|v| serde_yaml::to_value(v).unwrap_or(Yaml::Null)).collect()));
            }
            let sensitivity = field(body, "sensitivity");
            if !sensitivity.is_empty() {
                pm.insert(key("sensitivity"), Yaml::String(sensitivity.to_string()));
            }
            serde_yaml::from_value::<crate::schema::Property>(Yaml::Mapping(pm.clone())).map_err(|e| format!("field `{}`: {}", prop, e))?;
            let column = field(body, "column").to_string();
            let mapped = !column.is_empty() && column != prop;
            if mapped && ty.source.is_none() {
                return Err(format!("`column` maps the field to a column of the binding, and {} has no binding", t));
            }
            // a field added to a used entity goes into what this space adds to it (#71): never a key,
            // and never mapped to a column of the base's binding
            if let Some(base) = ont.layer_of(&ty.file) {
                if is_key || mapped {
                    return Err(format!("{} comes from {}: a field this space adds to it is never its key and never mapped to a column of its binding (that needs a copy of the entity)", ty.name, base));
                }
                let name = ty.name.clone();
                let (file, out) = edit_extension(ws, &name, |m| {
                    if !m.contains_key(key("properties")) {
                        insert_after(m, "extend", "properties", Yaml::Mapping(Mapping::new()));
                    }
                    let props = m.get_mut(key("properties")).and_then(|p| p.as_mapping_mut()).ok_or_else(|| "properties is not a mapping".to_string())?;
                    props.insert(key(&prop), Yaml::Mapping(pm.clone()));
                    Ok(())
                })
                .unwrap_or_else(|| Err(format!("{} has no file in this space to add a field to", name)))?;
                return Ok(Patch { file, text: out, kind: "type".into(), name, summary: format!("added the field {}.{} (to {}'s {})", t, prop, base, t) });
            }
            let (file, out) = edit_type_file(ws, &t, |m| {
                if !m.contains_key(key("properties")) {
                    insert_after(m, "description", "properties", Yaml::Mapping(Mapping::new()));
                }
                let props = m.get_mut(key("properties")).and_then(|p| p.as_mapping_mut()).ok_or_else(|| "properties is not a mapping".to_string())?;
                props.insert(key(&prop), Yaml::Mapping(pm.clone()));
                if mapped {
                    let src = m.get_mut(key("source")).and_then(|s| s.as_mapping_mut()).ok_or_else(|| format!("{} has no binding", t))?;
                    if !src.contains_key(key("columns")) {
                        src.insert(key("columns"), Yaml::Mapping(Mapping::new()));
                    }
                    let cols = src.get_mut(key("columns")).and_then(|c| c.as_mapping_mut()).ok_or_else(|| "columns is not a mapping".to_string())?;
                    cols.insert(key(&prop), Yaml::String(column.clone()));
                }
                Ok(())
            })?;
            Ok(Patch { file, text: out, kind: "type".into(), name: t.clone(), summary: format!("added the field {}.{}", t, prop) })
        }
        "add_function" => {
            let name = field(body, "function").to_string();
            if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                return Err("a function needs a name of letters, digits and underscores, like `forecast_success`".into());
            }
            if ont.functions.contains_key(&name) {
                return Err(format!("a function named `{}` already exists", name));
            }
            let kind = field(body, "kind");
            let server = field(body, "server");
            let tool = field(body, "tool");
            let url = field(body, "url");
            let runs = match kind {
                "" => return Err("say where it runs: kind mcp (with server and tool), http (with url), or manual".into()),
                "mcp" => {
                    let steps = body.get("steps").and_then(|v| v.as_array()).cloned().unwrap_or_default();
                    if server.is_empty() || (tool.is_empty() && steps.is_empty()) {
                        return Err("kind mcp needs `server` (a kind: mcp source) and `tool`, or `steps: [{tool, args}, …]` for several calls".into());
                    }
                    if !ont.sources.values().any(|s| s.kind.eq_ignore_ascii_case("mcp") && (s.connection == server || s.server.as_deref() == Some(server))) {
                        return Err(format!("no `kind: mcp` source declares the server `{}`; add it under sources/ first", server));
                    }
                    let mut r = Mapping::new();
                    r.insert(key("kind"), Yaml::String("mcp".into()));
                    r.insert(key("server"), Yaml::String(server.to_string()));
                    if !tool.is_empty() {
                        r.insert(key("tool"), Yaml::String(tool.to_string()));
                    }
                    if let Some(a) = body.get("args").filter(|a| a.as_object().map(|o| !o.is_empty()).unwrap_or(false)) {
                        r.insert(key("args"), serde_yaml::to_value(a).map_err(|e| e.to_string())?);
                    }
                    if !steps.is_empty() {
                        let parsed: Vec<crate::schema::RunStep> = serde_json::from_value(Json::Array(steps)).map_err(|e| format!("each step is {{tool, args, server, description}} ({})", e.to_string().split(" at line").next().unwrap_or("")))?;
                        if parsed.iter().any(|st| st.tool.trim().is_empty()) {
                            return Err("each step names its `tool`".into());
                        }
                        r.insert(key("steps"), serde_yaml::to_value(&parsed).map_err(|e| e.to_string())?);
                    }
                    r
                }
                "http" => {
                    if url.is_empty() {
                        return Err("kind http needs `url`".into());
                    }
                    let mut r = Mapping::new();
                    r.insert(key("kind"), Yaml::String("http".into()));
                    r.insert(key("url"), Yaml::String(url.to_string()));
                    let method = field(body, "method");
                    if !method.is_empty() {
                        r.insert(key("method"), Yaml::String(method.to_string()));
                    }
                    r
                }
                "manual" => {
                    let mut r = Mapping::new();
                    r.insert(key("kind"), Yaml::String("manual".into()));
                    r
                }
                other => return Err(format!("runs.kind `{}` is not mcp, http or manual", other)),
            };
            let io = |k: &str| -> Result<Mapping, String> {
                let mut m = Mapping::new();
                if let Some(o) = body.get(k).and_then(|v| v.as_object()) {
                    for (n, t) in o {
                        let t = t.as_str().unwrap_or("").trim();
                        if t.is_empty() {
                            return Err(format!("{} `{}` needs a type: an entity name or string/integer/number/boolean/date/json", k, n));
                        }
                        m.insert(key(n), Yaml::String(t.to_string()));
                    }
                }
                Ok(m)
            };
            let mut m = Mapping::new();
            m.insert(key("function"), Yaml::String(name.clone()));
            m.insert(key("description"), Yaml::String(field(body, "description").to_string()));
            let inputs = io("inputs")?;
            let outputs = io("outputs")?;
            if !inputs.is_empty() {
                m.insert(key("inputs"), Yaml::Mapping(inputs));
            }
            if !outputs.is_empty() {
                m.insert(key("outputs"), Yaml::Mapping(outputs));
            }
            m.insert(key("runs"), Yaml::Mapping(runs));
            if let Some(list) = body.get("may_be_called_by").and_then(|v| v.as_array()) {
                let roles: Vec<Yaml> = list.iter().filter_map(|x| x.as_str()).map(|x| Yaml::String(x.to_string())).collect();
                if !roles.is_empty() {
                    m.insert(key("may_be_called_by"), Yaml::Sequence(roles));
                }
            }
            for k in ["owner", "caveats"] {
                let v = field(body, k);
                if !v.is_empty() {
                    m.insert(key(k), Yaml::String(v.to_string()));
                }
            }
            // who can make the call, and what it writes back (format 4)
            let auth = field(body, "auth");
            if !auth.is_empty() {
                if !crate::schema::FUNCTION_AUTH.contains(&auth) {
                    return Err(format!("auth is one of {}", crate::schema::FUNCTION_AUTH.join(", ")));
                }
                m.insert(key("auth"), Yaml::String(auth.to_string()));
            }
            if let Some(w) = body.get("writes_back").filter(|w| !w.is_null()) {
                let list: Vec<crate::schema::WritesBack> = match w {
                    Json::String(e) => vec![crate::schema::WritesBack { entity: e.clone(), ..Default::default() }],
                    Json::Array(a) => a.iter().map(|x| match x { Json::String(e) => Ok(crate::schema::WritesBack { entity: e.clone(), ..Default::default() }), o => serde_json::from_value(o.clone()).map_err(|e| e.to_string()) }).collect::<Result<_, _>>()?,
                    o => vec![serde_json::from_value(o.clone()).map_err(|e| e.to_string())?],
                };
                for x in &list {
                    if ont.type_(&x.entity).is_none() {
                        return Err(format!("writes_back names `{}`, which is no entity here", x.entity));
                    }
                }
                let y = if list.len() == 1 { serde_yaml::to_value(&list[0]) } else { serde_yaml::to_value(&list) };
                m.insert(key("writes_back"), y.map_err(|e| e.to_string())?);
            }
            let explicit = field(body, "file");
            let sibling = ont.functions.values().next().map(|x| x.file.clone());
            let file = if !explicit.is_empty() { explicit.to_string() } else { sibling.unwrap_or_else(|| ws.made("logic/functions.yaml")) };
            let (rel, text) = append_list_item(ws, &file, "functions", Yaml::Mapping(m))?;
            let how = match kind { "mcp" => format!("tool {} on {}", tool, server), "http" => url.to_string(), _ => "done by a person".to_string() };
            Ok(Patch { file: rel, text, kind: "function".into(), name: name.clone(), summary: format!("added function {} ({})", name, how) })
        }
        "set_source_info" => {
            // a source's owner, authority, sensitivity and retention (screen-gaps batch 3); an empty one goes
            let connection = field(body, "connection").to_string();
            let s = ont.sources.get(&connection).ok_or_else(|| {
                let near = crate::ontology::nearest(&connection, ont.sources.keys().map(|k| k.as_str()), 5);
                format!("no source named `{}`{}", connection, if near.is_empty() { String::new() } else { format!("; nearest: {}", near.join(", ")) })
            })?;
            let mut set = source_info(body)?;
            // how a person connects an MCP server (0.4.37), an empty one removes it
            set.extend(mcp_settings(body, crate::mcp_source::is_mcp(s), false)?);
            if set.is_empty() {
                return Err("set_source_info needs at least one of owner, authority, sensitivity, retention, status, description, and on an MCP source url, sign_in, connect (an empty one removes it, except the description)".into());
            }
            let mut text = ws.read(&s.file)?;
            let mut said = Vec::new();
            for (k, v) in &set {
                text = set_source_line(&text, &connection, k, v)?;
                // a new description, address or connect line is said as that, never written out whole in the summary and the commit line
                said.push(match *k {
                    _ if v.is_empty() => format!("no {}", k),
                    "description" => "a new description".to_string(),
                    "url" => "a new address".to_string(),
                    "connect" => "a new connect line".to_string(),
                    _ => format!("{} {}", k, v),
                });
            }
            Ok(Patch { file: s.file.clone(), text, kind: "source".into(), name: connection.clone(), summary: format!("set {} on the source {}", said.join(", "), connection) })
        }
        "set_owner" if matches!(field(body, "kind"), "area") => {
            // an area's owner, as set_area_steward sets it (the People screen's "Use …" sends this)
            let given = body.get("owner").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
            let mut ps = plan_area(ws, &json!({ "op": "set_area_steward", "area": field(body, "name"), "owner": given }))?;
            Ok(ps.remove(0))
        }
        "set_owner" if matches!(field(body, "kind"), "source") => {
            let connection = field(body, "name").to_string();
            let s = ont.sources.get(&connection).ok_or_else(|| format!("no source named `{}`", connection))?;
            let given = body.get("owner").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
            let owner = if given.is_empty() { String::new() } else { crate::people::owner_ok(&given)? };
            let text = set_source_line(&ws.read(&s.file)?, &connection, "owner", &owner)?;
            let summary = if owner.is_empty() { format!("removed the owner of source {}", connection) } else { format!("made {} the owner of source {}", crate::people::shown(&owner), connection) };
            Ok(Patch { file: s.file.clone(), text, kind: "source".into(), name: connection, summary })
        }
        "set_owner" => {
            // who owns an entity, metric, function or guardrail (decision 8): one line where it can be
            let kind = field(body, "kind");
            let name = field(body, "name").to_string();
            let given = body.get("owner").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
            let (file, list, id_key, pk, item) = match kind {
                "entity" | "type" => {
                    let t = ont.type_(&name).ok_or_else(|| format!("no entity called `{}`", name))?;
                    (t.file.clone(), "entities", "entity", "entity", t.name.clone())
                }
                "metric" => {
                    let m = ont.metrics.get(&name).ok_or_else(|| format!("no metric named `{}`", name))?;
                    (m.file.clone(), "metrics", "metric", "metric", m.name.clone())
                }
                "function" => {
                    let f = ont.functions.get(&name).ok_or_else(|| format!("no function named `{}`", name))?;
                    (f.file.clone(), "functions", "function", "function", f.name.clone())
                }
                "guardrail" | "constraint" => {
                    let c = ont.constraint(&name).ok_or_else(|| format!("no guardrail with id `{}`", name))?;
                    (c.file.clone(), "constraints", "id", "constraint", c.id.clone())
                }
                "question" | "known question" => {
                    let q = ont.questions.get(&name).ok_or_else(|| format!("no known question named `{}`", name))?;
                    (q.file.clone(), "questions", "question", "question", q.name.clone())
                }
                other => return Err(format!("set_owner's kind is entity, metric, function, guardrail, source or area, not `{}`", other)),
            };
            // a name already in the space (an existing team address included) is used as written;
            // a new one must pass the owner name rule
            let owner = if given.is_empty() {
                String::new()
            } else {
                let known = crate::people::derive(ont, &[]);
                match known.find(&given) {
                    Some(_) if given.contains('@') || given.to_lowercase().contains("agent") => given.clone(),
                    _ => crate::people::owner_ok(&given)?,
                }
            };
            let text = ws.read(&file)?;
            let noun = match pk { "type" => "entity", "constraint" => "guardrail", "question" => "known question", k => k };
            let new = match set_owner_line(&text, list, id_key, &item, &owner) {
                Some(t) if owner_in_text(&t, list, id_key, &item).as_deref() == Some(owner.as_str()) || (owner.is_empty() && owner_in_text(&t, list, id_key, &item).is_none()) => t,
                // a flow-style item, or a line edit that didn't land: the mapping (comments in this file go)
                _ => set_owner_mapping(&text, list, id_key, &item, &owner)?,
            };
            let summary = if owner.is_empty() { format!("removed the owner of {} {}", noun, item) } else { format!("made {} the owner of {} {}", crate::people::shown(&owner), noun, item) };
            Ok(Patch { file, text: new, kind: pk.into(), name: item, summary })
        }
        "add_decision" => {
            // who decided a definition, when and where, recorded on it without changing it (format 4)
            let target = decision_target(body, "add_decision")?;
            if decided.is_empty() {
                return Err("add_decision needs `decided`: who decided, when, where and what".into());
            }
            let target = target_canon(ws, target);
            let file = target_file(ws, &target)?;
            let text = ws.read(&file)?;
            let out = record_in_text(&text, &file, &target, decided)?;
            let (k, n) = match &target {
                Target::Metric(n, None) => ("metric", n.clone()),
                Target::Metric(n, Some(w)) => ("metric", format!("{} [{}]", n, w)),
                Target::Guardrail(n) => ("constraint", n.clone()),
                Target::Word(n) => ("term", n.clone()),
                Target::Action(n) => ("action", n.clone()),
                Target::Function(n) => ("function", n.clone()),
                Target::Source(n) => ("source", n.clone()),
                Target::Entity(n) => ("type", n.clone()),
                Target::Field(n, f) => ("type", format!("{}.{}", n, f)),
                Target::Link(n, l) => ("type", format!("{}.{}", n, l)),
                Target::Binding(n) => ("type", format!("{}'s binding", n)),
                Target::Row(n, r) => ("type", format!("{} row {}", n, r)),
                Target::Question(n) => ("question", n.clone()),
            };
            let item = match &target { Target::Metric(m, _) => m.clone(), Target::Field(e, _) | Target::Link(e, _) | Target::Binding(e) | Target::Row(e, _) => e.clone(), _ => n.clone() };
            Ok(Patch { file, text: out, kind: k.into(), name: item, summary: format!("recorded a decision on {} ({})", n, decided_words(decided)) })
        }
        "set_decision_status" => plan_decision_status(ws, body),
        "remove_question" => plan_remove_question(ws, body),
        "describe_space" => {
            // the space's own description (0.4.31), as describe_area sets an area's
            let t = body.get("text").or_else(|| body.get("description")).and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
            if t.is_empty() {
                return Err("describe_space needs `text`: what this space holds, in a paragraph".into());
            }
            let file = crate::loader::manifest_rel(&ont.root, &Default::default()).to_string();
            let text = ws.read(&file)?;
            let out = with_top_key(&text, "description", Some(&Yaml::String(t)));
            Ok(Patch { file, text: out, kind: "space".into(), name: ont.manifest.name.clone(), summary: "described the space".into() })
        }
        "remove_source" => plan_remove_source(ws, body),
        "set_extra" => plan_extra(ws, body),
        "set_private" => plan_private(ws, body),
        "set_review_by" => plan_review_by(ws, body),
        "set_preview" => {
            // `preview:` in ontology.yaml, with this preview's current revision added or taken out
            let name = field(body, "name").to_string();
            let on = body.get("on").and_then(|v| v.as_bool()).ok_or("set_preview's `on` is true or false")?;
            let mut list = ont.previews_on.clone();
            if on {
                let p = crate::preview::current(&name).ok_or_else(|| format!("Lorefile {} has no preview `{}`", env!("CARGO_PKG_VERSION"), name))?;
                list.retain(|n| n.name != name);
                list.push(crate::preview::Named { name: name.clone(), revision: p.revision });
            } else if list.iter().any(|n| n.name == name) {
                list.retain(|n| n.name != name);
            } else {
                return Err(format!("preview `{}` is not on in this space", name));
            }
            let file = crate::loader::manifest_rel(&ont.root, &Default::default()).to_string();
            let text = ws.read(&file)?;
            let out = crate::preview::set_in_manifest(&text, &list);
            Ok(Patch { file, text: out, kind: "space".into(), name: ont.manifest.name.clone(), summary: format!("turned preview {} {}", name, if on { "on" } else { "off" }) })
        }
        "set_retired" => {
            // a definition replaced, kept so nothing built on it breaks (format 5, D6); an empty
            // `since` brings it back. Never a guardrail, and it never changes a verdict. The file's
            // `reason:` comes from `why`: every op's own `reason` says why the change was sent
            let name = field(body, "name").to_string();
            let kind = field(body, "kind").to_ascii_lowercase();
            let sub = |k: &str| {
                let v = field(body, k);
                if v.is_empty() { None } else { Some(v.to_string()) }
            };
            let target = match kind.as_str() {
                "metric" => Target::Metric(name.clone(), None),
                "word" | "term" => Target::Word(name.clone()),
                "action" => Target::Action(name.clone()),
                "function" => Target::Function(name.clone()),
                "source" => Target::Source(name.clone()),
                "entity" | "type" | "field" | "link" => match (sub("field"), sub("link")) {
                    (Some(f), _) => Target::Field(name.clone(), f),
                    (_, Some(l)) => Target::Link(name.clone(), l),
                    _ => Target::Entity(name.clone()),
                },
                "question" | "known question" => Target::Question(name.clone()),
                "guardrail" | "constraint" | "rule" => return Err("a guardrail is never retired: a rule runs or it doesn't. To leave it out of one action's check, use add_skip with the reason".into()),
                other => return Err(format!("set_retired retires an entity (or its `field` or `link`), metric, word, action, function or source; not `{}`", other)),
            };
            let since = field(body, "since").to_string();
            let (successor, reason) = (sub("use"), sub("why"));
            if since.is_empty() && (successor.is_some() || reason.is_some()) {
                return Err("set_retired needs `since` (the day it was retired, 2026-11-03) with `use` or `why`; an empty `since` brings the definition back".into());
            }
            for (k, v) in [("since", Some(&since)), ("use", successor.as_ref()), ("why", reason.as_ref())] {
                if v.map(|v| v.chars().any(char::is_control)).unwrap_or(false) {
                    return Err(format!("set_retired's `{}` is one line", k));
                }
            }
            let target = target_canon(ws, target);
            let file = target_file(ws, &target)?;
            let text = ws.read(&file)?;
            let retired: Option<Yaml> = (!since.is_empty()).then(|| {
                let mut r = Mapping::new();
                r.insert(key("since"), Yaml::String(since.clone()));
                if let Some(s) = &successor {
                    r.insert(key("use"), Yaml::String(s.clone()));
                }
                if let Some(w) = &reason {
                    r.insert(key("reason"), Yaml::String(w.clone()));
                }
                Yaml::Mapping(r)
            });
            // one line where it can be (every other line of the file as written), else the item
            let out = match set_item_key(&text, &target, "retired", retired.as_ref()) {
                Some(out) => out,
                None => edit_target(&text, &file, &target, &mut |m| {
                    match &retired {
                        Some(r) => {
                            m.insert(key("retired"), r.clone());
                        }
                        None => {
                            m.remove(key("retired"));
                        }
                    }
                    Ok(())
                })?,
            };
            let (k, n, item) = match &target {
                Target::Metric(n, _) => ("metric", format!("metric {}", n), n.clone()),
                Target::Word(n) => ("term", format!("word {}", n), n.clone()),
                Target::Action(n) => ("action", format!("action {}", n), n.clone()),
                Target::Function(n) => ("function", format!("function {}", n), n.clone()),
                Target::Source(n) => ("source", format!("source {}", n), n.clone()),
                Target::Question(n) => ("question", format!("known question {}", n), n.clone()),
                Target::Field(e, f) => ("type", format!("field {}.{}", e, f), e.clone()),
                Target::Link(e, l) => ("type", format!("link {}.{}", e, l), e.clone()),
                Target::Entity(e) | Target::Binding(e) | Target::Row(e, _) => ("type", format!("entity {}", e), e.clone()),
                Target::Guardrail(g) => ("constraint", format!("guardrail {}", g), g.clone()),
            };
            let summary = match (&since.is_empty(), &successor) {
                (true, _) => format!("brought back {}", n),
                (false, Some(s)) => format!("retired {} (use {})", n, s),
                (false, None) => format!("retired {}", n),
            };
            Ok(Patch { file, text: out, kind: k.into(), name: item, summary })
        }
        "add_variant" => {
            // one more definition of an existing metric, chosen by a condition: a recipe change
            let name = field(body, "metric").to_string();
            let m = ont.metrics.get(&name).ok_or_else(|| format!("no metric named `{}`; add it with add_metric", name))?;
            let when = field(body, "when").to_string();
            // the variant's own fields, as add_metric's `variants` items have them
            let mut vbody = body.clone();
            if let Some(o) = vbody.as_object_mut() {
                for k in ANY_OP.iter().chain(["metric"].iter()) {
                    o.remove(*k);
                }
            }
            check_variant(&vbody, &when)?;
            if m.variants.iter().any(|v| v.when.trim() == when.trim()) {
                return Err(format!("metric `{}` already has a variant `when: {}`; change its filter with set_filter", name, when));
            }
            let mut vm = Mapping::new();
            vm.insert(key("when"), Yaml::String(when.clone()));
            let d = field(body, "description");
            if !d.is_empty() {
                vm.insert(key("description"), Yaml::String(d.to_string()));
            }
            vm.insert(key("source"), Yaml::Mapping(metric_source(ont, body, &format!("variant `{}`", when))?));
            if let Some(b) = basis(body)? {
                vm.insert(key("basis"), Yaml::String(b));
            }
            if !decided.is_empty() {
                push_decisions(&mut vm, decided)?;
            }
            let file = m.file.clone();
            let text = ws.read(&file)?;
            let out = edit_item(&text, &file, "metrics", "metric", &name, |item| {
                let mut list: Vec<Yaml> = item.get(key("variants")).and_then(|v| v.as_sequence()).cloned().unwrap_or_default();
                list.push(Yaml::Mapping(vm.clone()));
                item.insert(key("variants"), Yaml::Sequence(list));
                Ok(())
            })?;
            let tail = if decided.is_empty() { String::new() } else { format!(" ({})", decided_words(decided)) };
            Ok(Patch { file, text: out, kind: "metric".into(), name: name.clone(), summary: format!("added a variant of metric {} when {}{}", name, when, tail) })
        }
        "set_filter" => {
            // which rows a metric counts: a recipe change, so a person accepts it again
            let name = field(body, "metric").to_string();
            let m = ont.metrics.get(&name).ok_or_else(|| format!("no metric named `{}`", name))?;
            let filter = body.get("filter").and_then(|f| f.as_str()).unwrap_or("").trim().to_string();
            let when = field(body, "when").to_string();
            if when.is_empty() && m.source.is_none() {
                return Err(format!("metric `{}` has no single `source:`; name the variant whose filter changes with `when`", name));
            }
            if !when.is_empty() && !m.variants.iter().any(|v| v.when.trim() == when.trim()) {
                return Err(format!("metric `{}` has no variant `when: {}`", name, when));
            }
            if filter.chars().count() > 600 {
                return Err("a filter is at most 600 characters".into());
            }
            let file = m.file.clone();
            let text = ws.read(&file)?;
            let out = edit_item(&text, &file, "metrics", "metric", &name, |item| {
                let src: &mut Mapping = if when.is_empty() {
                    item.get_mut(key("source")).and_then(|s| s.as_mapping_mut()).ok_or("the metric has no source")?
                } else {
                    let vs = item.get_mut(key("variants")).and_then(|v| v.as_sequence_mut()).ok_or("the metric has no variants")?;
                    let v = vs.iter_mut().filter_map(|v| v.as_mapping_mut()).find(|v| v.get(key("when")).and_then(|x| x.as_str()).map(|x| x.trim() == when.trim()).unwrap_or(false)).ok_or("no such variant")?;
                    if !decided.is_empty() {
                        push_decisions(v, decided)?;
                    }
                    v.get_mut(key("source")).and_then(|s| s.as_mapping_mut()).ok_or("the variant has no source")?
                };
                if filter.is_empty() {
                    src.remove(key("filter"));
                } else {
                    insert_after(src, "tool", "filter", Yaml::String(filter.clone()));
                }
                Ok(())
            })?;
            let out = if when.is_empty() && !decided.is_empty() { record_in_text(&out, &file, &Target::Metric(name.clone(), None), decided)? } else { out };
            let on = if when.is_empty() { format!("metric {}", name) } else { format!("metric {}'s variant when {}", name, when) };
            let tail = if decided.is_empty() { String::new() } else { format!(" ({})", decided_words(decided)) };
            let what = if filter.is_empty() { format!("removed the filter of {}{}", on, tail) } else { format!("set the filter of {} to {}{}", on, filter, tail) };
            Ok(Patch { file, text: out, kind: "metric".into(), name: name.clone(), summary: what })
        }
        "set_row" => {
            // one inline row of an entity, added or changed: reference rows and settings
            let t = field(body, "type").to_string();
            let ty = ont.type_(&t).ok_or_else(|| format!("no entity named `{}`", t))?;
            // rows read from notes are the notes' (#70): Lorefile never writes there, nor beside them
            if let Some(s) = ty.rows_binding().and_then(|b| ont.sources.get(&b.connection)).filter(|s| crate::data::is_markdown(s)) {
                return Err(format!("{} reads its rows from the notes in source `{}`: rows from notes are read in place; edit the note", ty.name, s.connection));
            }
            // every key field, in order: a composite key (format 4) names its row by their values joined with `|`
            let keys = ty.key_properties();
            if keys.is_empty() {
                return Err(format!("{} has no key field, so a row can't be named", ty.name));
            }
            let kp = keys.join("|");
            let row_key = match body.get("key") { Some(Json::String(s)) => s.trim().to_string(), Some(Json::Number(n)) => n.to_string(), _ => String::new() };
            if row_key.is_empty() {
                return Err(format!("set_row needs `key`: the row's {}", kp));
            }
            let parts: Vec<String> = if keys.len() > 1 { row_key.split('|').map(|p| p.trim().to_string()).collect() } else { vec![row_key.clone()] };
            if parts.len() != keys.len() || parts.iter().any(|p| p.is_empty()) {
                return Err(format!(
                    "{} is keyed by {}, so a row's key is their {} values joined with `|` (like `{}`); `{}` has {} part{}",
                    ty.name,
                    keys.iter().map(|k| format!("`{}`", k)).collect::<Vec<_>>().join(" and "),
                    keys.len(),
                    keys.iter().map(|k| format!("<{}>", k)).collect::<Vec<_>>().join("|"),
                    row_key,
                    parts.iter().filter(|p| !p.is_empty()).count(),
                    if parts.iter().filter(|p| !p.is_empty()).count() == 1 { "" } else { "s" }
                ));
            }
            let set = body.get("set").and_then(|v| v.as_object()).filter(|o| !o.is_empty()).ok_or("`set` maps each field to its new value: {\"margin\": 0.42}")?;
            for (f, v) in set {
                if !ty.properties.contains_key(f) {
                    return Err(format!("{} has no field `{}`", ty.name, f));
                }
                if (v.is_object() || v.is_array()) && !matches!(ty.properties[f].normalize().kind.as_str(), "json") {
                    return Err(format!("`{}` is a value, not a list or an object", f));
                }
            }
            if !decided.is_empty() && ty.properties.contains_key("decided") {
                return Err(format!("{} has a field called `decided`, so a decision can't be written on its rows", ty.name));
            }
            let mut added = false;
            let name = ty.name.clone();
            // a row of a used entity's own (#71): that is the base's, never changed by an extension
            if let Some(base) = ont.layer_of(&ty.file) {
                // every row the base has, written inline or read through its binding (the 0.4.4
                // review, engineer 1): a row an extension adds never stands in for one of them
                let data = crate::data::DataLayer::new(ont);
                let rows = data.instances(&name).unwrap_or_default();
                let origins = data.row_origins(&name);
                let row_of_base = rows.iter().enumerate().any(|(i, r)| {
                    let file = origins.get(i).unwrap_or(&ty.file);
                    ont.layer_of(file).is_some() && keys.iter().zip(&parts).all(|(k, p)| r.get(k.as_str()).map(|v| crate::ontology::yaml_words_json(v).eq_ignore_ascii_case(p)).unwrap_or(false))
                });
                if row_of_base {
                    return Err(format!("{}'s row {} comes from {}; an extension adds rows, so a change to it needs a copy of the entity (an override)", name, row_key, base));
                }
            }
            let write_row = |m: &mut Mapping| -> Result<(), String> {
                let mut rows: Vec<Yaml> = m.get(key("instances")).and_then(|v| v.as_sequence()).cloned().unwrap_or_default();
                // the row whose every key field holds its part of the key
                let pos = rows.iter().position(|r| keys.iter().zip(&parts).all(|(k, p)| r.get(k.as_str()).map(|v| crate::ontology::yaml_words(v) == *p).unwrap_or(false)));
                let row = match pos {
                    Some(i) => &mut rows[i],
                    None => {
                        added = true;
                        let mut r = Mapping::new();
                        for (k, p) in keys.iter().zip(&parts) {
                            r.insert(key(k), Yaml::String(p.clone()));
                        }
                        rows.push(Yaml::Mapping(r));
                        rows.last_mut().unwrap()
                    }
                };
                let rm = row.as_mapping_mut().ok_or("a row is a mapping of fields")?;
                for (f, v) in set {
                    rm.insert(key(f), serde_yaml::to_value(v).map_err(|e| e.to_string())?);
                }
                if !decided.is_empty() {
                    push_decisions(rm, decided)?;
                }
                m.insert(key("instances"), Yaml::Sequence(rows));
                Ok(())
            };
            // a used entity's rows go into what this space adds to it (#71)
            let (file, out) = if ont.layer_of(&ty.file).is_some() {
                edit_extension(ws, &name, write_row).unwrap_or_else(|| Err(format!("{} has no file in this space to add a row to", name)))?
            } else {
                edit_type_file(ws, &name, write_row)?
            };
            let fields: Vec<String> = set.keys().cloned().collect();
            let tail = if decided.is_empty() { String::new() } else { format!(" ({})", decided_words(decided)) };
            let what = if added { format!("added {}'s row {} ({}){}", name, row_key, fields.join(", "), tail) } else { format!("set {} of {}'s row {}{}", fields.join(", "), name, row_key, tail) };
            Ok(Patch { file, text: out, kind: "type".into(), name, summary: what })
        }
        "set_does" => {
            // which function does an action (format 4): Lorefile names it and never calls it
            let name = field(body, "action").to_string();
            let a = ont.action(&name).ok_or_else(|| format!("no action named `{}`", name))?;
            let d = body.get("does").filter(|d| !d.is_null() && d.as_str().map(|s| !s.trim().is_empty()).unwrap_or(true));
            let y = match d { Some(d) => Some(does_yaml(ont, d)?), None => None };
            let words = match &y { Some(Yaml::String(f)) => format!("{} is done by {}", a.name, f), Some(Yaml::Sequence(l)) => format!("{} is done by one of {} functions", a.name, l.len()), Some(_) => format!("{} names the function that does it", a.name), None => format!("{} names no function", a.name) };
            let an = a.name.clone();
            let (file, out) = edit_action_file(ws, &an, |m| {
                match &y {
                    Some(v) => insert_after(m, "inputs", "does", v.clone()),
                    None => {
                        m.remove(key("does"));
                    }
                }
                Ok(())
            })?;
            Ok(Patch { file, text: out, kind: "action".into(), name: an, summary: words })
        }
        "add_skip" => {
            // an action's check leaves out one rule it would run, with the reason written down
            let name = field(body, "action").to_string();
            let a = ont.action(&name).ok_or_else(|| format!("no action named `{}`", name))?;
            let wanted = { let i = field(body, "id"); if i.is_empty() { field(body, "guardrail") } else { i } }.to_string();
            let c = ont.constraint(&wanted).ok_or_else(|| format!("no guardrail with id `{}`", wanted))?;
            let reason = field(body, "reason").split_whitespace().collect::<Vec<_>>().join(" ");
            if reason.is_empty() {
                return Err(format!("a skip needs its reason: say why `{}`'s check leaves {} out", a.name, c.id));
            }
            if reason.chars().count() > 300 {
                return Err("a skip's reason is one or two sentences (300 characters at most)".into());
            }
            if a.checks.iter().any(|x| x.eq_ignore_ascii_case(&c.id)) {
                return Err(format!("`{}` lists {} in `checks`; take it out of `checks` before skipping it", a.name, c.id));
            }
            let plan = ont.check_plan(a);
            let before = a.skips.iter().find(|k| k.id.eq_ignore_ascii_case(&c.id)).map(|k| k.reason.clone());
            if before.is_none() && plan.planned(&c.id).is_none() {
                let why = plan.not_run.iter().find(|(x, _)| x.id == c.id).map(|(_, w)| w.clone()).unwrap_or_else(|| format!("{} is on {}, which is not one of its inputs' entities, their parents or their links", c.id, c.applies_to));
                return Err(format!("`{}`'s check would not run {} anyway: {}", a.name, c.id, why));
            }
            let id = c.id.clone();
            let (file, out) = edit_action_file(ws, &a.name, |m| {
                let mut list: Vec<Yaml> = m.get(key("skips")).and_then(|v| v.as_sequence()).cloned().unwrap_or_default();
                list.retain(|i| !i.get("id").and_then(|v| v.as_str()).map(|x| x.eq_ignore_ascii_case(&id)).unwrap_or(false));
                let mut one = Mapping::new();
                one.insert(key("id"), Yaml::String(id.clone()));
                one.insert(key("reason"), Yaml::String(reason.clone()));
                // who decided the exception, when and where (format 4): the first decision given
                if let Some(d) = decided.first() {
                    if !d.by.trim().is_empty() {
                        one.insert(key("by"), Yaml::String(d.by.trim().to_string()));
                    }
                    if !d.at.trim().is_empty() {
                        one.insert(key("at"), Yaml::String(d.at.trim().to_string()));
                    }
                    if let Some(s) = d.sources().first() {
                        one.insert(key("source"), serde_yaml::to_value(s).map_err(|e| e.to_string())?);
                    }
                }
                list.push(Yaml::Mapping(one));
                m.insert(key("skips"), Yaml::Sequence(list));
                Ok(())
            })?;
            let summary = match before {
                Some(_) => format!("changed why {} skips {}: {}", a.name, id, reason),
                None => format!("{} skips {}: {}", a.name, id, reason),
            };
            Ok(Patch { file, text: out, kind: "action".into(), name: a.name.clone(), summary })
        }
        "add_site_page" | "add_site_note" => {
            // what an agent learned about a website (0.3.6, #10): one page or one note, always waiting for a person
            let connection = field(body, "connection").to_string();
            let src = ont.sources.get(&connection).ok_or_else(|| {
                let near = crate::ontology::nearest(&connection, ont.sources.keys().map(|k| k.as_str()), 5);
                format!("no source named `{}`{}", connection, if near.is_empty() { String::new() } else { format!("; nearest: {}", near.join(", ")) })
            })?;
            let site = crate::site::read(src).ok_or_else(|| format!("`{}` is a `{}` source, not a website: pages and notes are for `kind: website`", connection, src.kind))?;
            let text = ws.read(&src.file)?;
            if op == "add_site_page" {
                let page = field(body, "page").to_string();
                let pattern = field(body, "pattern").to_string();
                if let Some(why) = crate::site::page_refusal(&page, &pattern).or_else(|| crate::site::host_refusal(&site.url, &page, &pattern)) {
                    return Err(why);
                }
                let was = site.page(&page).map(|p| p.pattern.clone());
                if was.as_deref() == Some(pattern.as_str()) {
                    return Err(format!("`{}` already has the page `{}` with that pattern", connection, page));
                }
                let out = edit_item(&text, &src.file, "sources", "connection", &connection, |m| {
                    let mut pages = match m.get(key("pages")) {
                        Some(Yaml::Mapping(p)) => p.clone(),
                        None | Some(Yaml::Null) => Mapping::new(),
                        Some(_) => return Err(format!("`{}`'s `pages` is not a map of page name to pattern; fix it in the file first", connection)),
                    };
                    pages.insert(key(&page), Yaml::String(pattern.clone()));
                    insert_after(m, "account", "pages", Yaml::Mapping(pages));
                    Ok(())
                })?;
                let summary = if was.is_some() { format!("changed the page {} of {}", page, connection) } else { format!("added the page {} to {}", page, connection) };
                Ok(Patch { file: src.file.clone(), text: out, kind: "source".into(), name: connection.clone(), summary })
            } else {
                let note = field(body, "note").to_string();
                if let Some(why) = crate::site::note_refusal(&note) {
                    return Err(why);
                }
                if site.notes.iter().any(|n| n.eq_ignore_ascii_case(&note)) {
                    return Err(format!("`{}` already has that note", connection));
                }
                let out = edit_item(&text, &src.file, "sources", "connection", &connection, |m| {
                    let mut notes = match m.get(key("notes")) {
                        Some(Yaml::Sequence(n)) => n.clone(),
                        None | Some(Yaml::Null) => Vec::new(),
                        Some(_) => return Err(format!("`{}`'s `notes` is not a list; fix it in the file first", connection)),
                    };
                    notes.push(Yaml::String(note.clone()));
                    insert_after(m, "pages", "notes", Yaml::Sequence(notes));
                    Ok(())
                })?;
                Ok(Patch { file: src.file.clone(), text: out, kind: "source".into(), name: connection.clone(), summary: format!("added a note to {}", connection) })
            }
        }
        "set_approval" => {
            // who approves an existing action (0.3.6, #11): one entry of `approvals:` (format 5), the
            // file's other lines and comments kept
            let name = field(body, "action").to_string();
            let a = ont.action(&name).ok_or_else(|| {
                let near = crate::ontology::nearest(&name, ont.actions.keys().map(|k| k.as_str()), 5);
                format!("no action named `{}`{}", name, if near.is_empty() { String::new() } else { format!("; nearest: {}", near.join(", ")) })
            })?;
            // text or nothing: a list or a map is refused, never read as "nobody" (0.3.6 review, N4)
            let given = match body.get("requires_approval_from").or_else(|| body.get("approval")) {
                None | Some(Json::Null) => String::new(),
                Some(Json::String(v)) => v.trim().to_string(),
                Some(_) => return Err("who approves is written as words, like \"Store manager\", or empty for nobody".into()),
            };
            approval_ok(&given)?;
            // one entry over several, or over one with a condition, would drop conditions without a
            // word (format 5 spec, amendment M4): the whole list goes through set_approvals
            if a.approvals.len() > 1 || a.approvals.iter().any(|e| e.when.as_deref().is_some_and(|w| !w.trim().is_empty())) {
                return Err(format!("{} has {} approval {}{}. Send the whole list with set_approvals.", a.name, a.approvals.len(), if a.approvals.len() == 1 { "entry" } else { "entries" }, if a.approvals.len() == 1 { " with a condition" } else { "" }));
            }
            if a.requires_approval_from.trim() == given {
                return Err(format!("{} already {}", a.name, if given.is_empty() { "needs nobody's approval".to_string() } else { format!("needs approval from {}", given) }));
            }
            let want: Vec<crate::schema::Approval> = if given.is_empty() { Vec::new() } else { vec![crate::schema::Approval { when: None, by: crate::schema::OneOrMany::One(given.clone()) }] };
            let (file, out) = set_approvals_text(ws, a, &want)?;
            let summary = if given.is_empty() { format!("{} needs nobody's approval", a.name) } else { format!("{} needs approval from {}", a.name, given) };
            Ok(Patch { file, text: out, kind: "action".into(), name: a.name.clone(), summary })
        }
        "set_approvals" => {
            // who approves an existing action, by its inputs (format 5, #14): the whole list, the
            // first entry whose `when` holds applies; an empty list takes `approvals:` out
            let name = field(body, "action").to_string();
            let a = ont.action(&name).ok_or_else(|| {
                let near = crate::ontology::nearest(&name, ont.actions.keys().map(|k| k.as_str()), 5);
                format!("no action named `{}`{}", name, if near.is_empty() { String::new() } else { format!("; nearest: {}", near.join(", ")) })
            })?;
            let want = approvals_of(body.get("approvals").unwrap_or(&Json::Null))?;
            let mut probe = a.clone();
            probe.approvals = want.clone();
            let inputs: Vec<String> = a.inputs.keys().cloned().collect();
            if let Some((_, why)) = crate::approvals::e040(&probe, &inputs, crate::validate::rule_reads).into_iter().next() {
                return Err(why);
            }
            if a.approvals == want {
                return Err(format!("{} already has these approvals", a.name));
            }
            let (file, out) = set_approvals_text(ws, a, &want)?;
            let summary = if want.is_empty() { format!("{} needs nobody's approval", a.name) } else { format!("who approves {}: {}", a.name, crate::schema::Approval::words(&want)) };
            Ok(Patch { file, text: out, kind: "action".into(), name: a.name.clone(), summary })
        }
        "set_callers" => {
            // who may ask for an action, or call a function (format 5, #14): caller names, as the
            // agents say them; `[nobody]` is no agent; an empty list lets any caller
            let list = callers_of(body.get("may_be_called_by").unwrap_or(&Json::Null))?;
            let (an, fname) = (field(body, "action"), field(body, "function"));
            let (file, list_key, id_key, item, kind, now) = match (an.is_empty(), fname.is_empty()) {
                (false, true) => {
                    let a = ont.action(an).ok_or_else(|| format!("no action named `{}`", an))?;
                    (a.file.clone(), "actions", "action", a.name.clone(), "action", a.may_be_called_by.clone())
                }
                (true, false) => {
                    let f = ont.functions.get(fname).ok_or_else(|| format!("no function named `{}`", fname))?;
                    (f.file.clone(), "functions", "function", f.name.clone(), "function", f.may_be_called_by.clone())
                }
                _ => return Err("set_callers names one `action` or one `function`".into()),
            };
            if now == list {
                return Err(format!("{} {} already {}", kind, item, if list.is_empty() { "lets any caller".to_string() } else { format!("lists [{}]", list.join(", ")) }));
            }
            let text = ws.read(&file)?;
            let reads_back = |t: &String| {
                let Ok(mut doc) = serde_yaml::from_str::<Yaml>(t) else { return false };
                let got: Vec<String> = find_item(&mut doc, list_key, id_key, &item).and_then(|m| m.get(key("may_be_called_by")).cloned()).map(|v| serde_yaml::from_value(v).unwrap_or_default()).unwrap_or_default();
                got == list
            };
            let raw = if list.is_empty() { String::new() } else { format!("[{}]", list.iter().map(|n| flow_scalar(n)).collect::<Vec<_>>().join(", ")) };
            let out = match set_line_raw(&text, list_key, id_key, &item, "may_be_called_by", &raw, false).filter(reads_back) {
                Some(t) => t,
                None => edit_item(&text, &file, list_key, id_key, &item, |m| {
                    if list.is_empty() {
                        m.remove(key("may_be_called_by"));
                    } else {
                        insert_after(m, "inputs", "may_be_called_by", Yaml::Sequence(list.iter().map(|n| Yaml::String(n.clone())).collect()));
                    }
                    Ok(())
                })?,
            };
            let summary = match list.as_slice() {
                [] => format!("any caller may call {} {}", kind, item),
                [n] if n.eq_ignore_ascii_case(crate::schema::NOBODY) => format!("no agent may call {} {}", kind, item),
                l => format!("only {} may call {} {}", l.join(", "), kind, item),
            };
            Ok(Patch { file, text: out, kind: kind.into(), name: item, summary })
        }
        "remove_skip" => {
            // the action's check runs the rule again
            let name = field(body, "action").to_string();
            let a = ont.action(&name).ok_or_else(|| format!("no action named `{}`", name))?;
            let wanted = { let i = field(body, "id"); if i.is_empty() { field(body, "guardrail") } else { i } }.to_string();
            let Some(k) = a.skips.iter().find(|k| k.id.eq_ignore_ascii_case(&wanted)) else {
                return Err(format!("`{}` skips no `{}`{}", a.name, wanted, if a.skips.is_empty() { String::new() } else { format!(" (it skips {})", a.skips.iter().map(|k| k.id.as_str()).collect::<Vec<_>>().join(", ")) }));
            };
            let id = k.id.clone();
            let (file, out) = edit_action_file(ws, &a.name, |m| {
                let mut list: Vec<Yaml> = m.get(key("skips")).and_then(|v| v.as_sequence()).cloned().unwrap_or_default();
                list.retain(|i| i.get("id").and_then(|v| v.as_str()) != Some(id.as_str()));
                if list.is_empty() {
                    m.remove(key("skips"));
                } else {
                    m.insert(key("skips"), Yaml::Sequence(list));
                }
                Ok(())
            })?;
            Ok(Patch { file, text: out, kind: "action".into(), name: a.name.clone(), summary: format!("{} runs {} again", a.name, id) })
        }
        a if AREA_OPS.contains(&a) => {
            let mut ps = plan_area(ws, body)?;
            if ps.len() != 1 {
                return Err(format!("{} writes several files here; send it in `ops`", a));
            }
            Ok(ps.remove(0))
        }
        "record_check" => Err("record_check reports a check, it changes no file; send it on its own, not in `ops`".into()),
        other => Err(format!("unknown op `{}`; one of add_type, add_property, set_type_description, set_metric, set_owner, set_source_info, add_area, rename_area, describe_area, set_area_steward, move_to_area, order_areas, delete_area, set_property_description, add_relationship, set_relationship_description, add_constraint, set_source, add_source, add_term, add_metric, add_function, add_skip, remove_skip, record_check, set_approval, set_approvals, set_callers, add_site_page, add_site_note", other)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::load_ontology;
    use serde_json::json;
    use std::path::Path;

    fn ecommerce() -> Ontology {
        load_ontology(&Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/ecommerce")).unwrap().0
    }

    /// A made-up space in a temp folder, one folder per call.
    fn scratch(tag: &str, files: &[(&str, &str)]) -> (std::path::PathBuf, Ontology) {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("lorefile-patch-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        let _ = std::fs::remove_dir_all(&dir);
        for (rel, text) in files {
            let p = dir.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
        let ont = load_ontology(&dir).unwrap().0;
        (dir, ont)
    }

    const TWO_METRICS: &str = "# the shop's numbers\nmetrics:\n  # decision: finance lead, 2026-11-20, the order-day thread\n  - metric: revenue\n    description: Paid orders, staff orders left out.\n    source: { connection: shop, table: orders, filter: \"channel != 'staff'\", measure: sum(total) }\n    basis: transactional\n  # decision: growth lead, 2026-11-21, the weekly call\n  - metric: orders\n    description: Paid orders.\n    source: { connection: shop, table: orders, measure: count(*) }\n";

    #[test]
    fn set_metric_rewrites_only_its_own_metric_and_keeps_every_other_comment() {
        let (dir, ont) = scratch("setmetric", &[("ontology.yaml", "name: shop\nformat: 5\n"), ("sources/shop.yaml", "connection: shop\nkind: bigquery\n"), ("logic/metrics.yaml", TWO_METRICS)]);
        let p = plan(&ont, &json!({ "op": "set_metric", "metric": "orders", "owner": "Growth team" })).unwrap();
        assert!(p.text.starts_with("# the shop's numbers\nmetrics:\n  # decision: finance lead, 2026-11-20, the order-day thread\n  - metric: revenue\n"), "{}", p.text);
        assert!(p.text.contains("  # decision: growth lead, 2026-11-21, the weekly call\n  - metric: orders\n"), "{}", p.text);
        assert!(p.text.contains("owner: Growth team"), "{}", p.text);
        let doc: Yaml = serde_yaml::from_str(&p.text).unwrap();
        assert_eq!(doc["metrics"][1]["owner"], "Growth team");
        assert_eq!(doc["metrics"][0]["source"]["filter"], "channel != 'staff'");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn set_approvals_and_set_callers_change_one_line_and_keep_the_comments() {
        let refund = "# who says yes\naction: refund_order\ndescription: Money back.\ninputs:\n  order: Order\n  amount: number\napprovals:\n  - by: Owner   # since March\ntags: [money]\n";
        let (dir, ont) = scratch("approvals", &[("ontology.yaml", "name: shop\nformat: 5\n"), ("types/order.yaml", "entity: Order\ndescription: An order.\nproperties: { order_id: { type: string, key: true } }\n"), ("actions/refund.yaml", refund), ("logic/fns.yaml", "# the till\nfunctions:\n  - function: issue_refund\n    description: Refund at the till.\n    runs: { kind: manual }\n")]);
        let p = plan(&ont, &json!({ "op": "set_approvals", "action": "refund_order", "approvals": [{ "when": "amount < 50", "by": "nobody" }, { "by": ["Owner", "Finance"] }] })).unwrap();
        assert!(p.text.starts_with("# who says yes\n") && p.text.contains("approvals: [{ when: amount < 50, by: nobody }, { by: [Owner, Finance] }]\ntags: [money]\n"), "{}", p.text);
        assert_eq!(p.summary, "who approves refund_order: nobody when amount < 50; Owner and Finance otherwise");
        // an empty list takes the key out
        let p = plan(&ont, &json!({ "op": "set_approvals", "action": "refund_order", "approvals": [] })).unwrap();
        assert!(!p.text.contains("approvals") && p.text.contains("tags: [money]"), "{}", p.text);
        // set_callers on a function in a list file, and on the action
        let p = plan(&ont, &json!({ "op": "set_callers", "function": "issue_refund", "may_be_called_by": ["billing-agent"] })).unwrap();
        assert!(p.text.starts_with("# the till\n") && p.text.contains("may_be_called_by: [billing-agent]"), "{}", p.text);
        assert_eq!(p.summary, "only billing-agent may call function issue_refund");
        let p = plan(&ont, &json!({ "op": "set_callers", "action": "refund_order", "may_be_called_by": ["nobody"] })).unwrap();
        assert!(p.text.contains("may_be_called_by: [nobody]") && p.text.starts_with("# who says yes\n"), "{}", p.text);
        // refusals: an entry with no `by`, too many entries, both `action` and `function`, the same list again
        assert!(plan(&ont, &json!({ "op": "set_approvals", "action": "refund_order", "approvals": [{ "when": "amount > 5" }] })).err().unwrap_or_default().contains("needs `by`"));
        let many: Vec<Json> = (0..21).map(|i| json!({ "when": format!("amount > {}", i), "by": "Owner" })).collect();
        assert!(plan(&ont, &json!({ "op": "set_approvals", "action": "refund_order", "approvals": many })).err().unwrap_or_default().contains("20 entries at most"));
        assert!(plan(&ont, &json!({ "op": "set_callers", "action": "refund_order", "function": "issue_refund", "may_be_called_by": [] })).err().unwrap_or_default().contains("one `action` or one `function`"));
        assert!(plan(&ont, &json!({ "op": "set_approvals", "action": "refund_order", "approvals": [{ "by": "Owner" }] })).err().unwrap_or_default().contains("already has these approvals"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_flow_style_item_is_rewritten_alone_too() {
        let text = "metrics:\n  # kept\n  - { metric: a, description: A., source: { connection: s, table: t } }\n  # also kept\n  - { metric: b, description: B., source: { connection: s, table: t } }\n";
        let out = edit_item(text, "logic/m.yaml", "metrics", "metric", "b", |m| {
            m.insert(key("owner"), Yaml::String("Ops".into()));
            Ok(())
        })
        .unwrap();
        assert!(out.starts_with("metrics:\n  # kept\n  - { metric: a, description: A., source: { connection: s, table: t } }\n  # also kept\n  - metric: b\n"), "{}", out);
        assert!(out.contains("    owner: Ops\n"), "{}", out);
    }

    #[test]
    fn a_guardrail_name_validate_accepts_can_be_proposed() {
        let ont = ecommerce();
        let p = plan(&ont, &json!({ "op": "add_constraint", "applies_to": "Order", "name": "Don't refund twice, ever: it costs us 2%", "rule": "true", "severity": "warn" }));
        assert!(p.is_ok(), "{:?}", p.err());
        assert!(plan(&ont, &json!({ "op": "add_constraint", "applies_to": "Order", "name": "<script>", "rule": "true" })).is_err());
        assert!(plan(&ont, &json!({ "op": "add_constraint", "applies_to": "Order", "name": "x".repeat(161), "rule": "true" })).is_err());
    }

    #[test]
    fn add_term_appends_to_the_glossary_with_its_indentation() {
        let ont = ecommerce();
        let p = plan(&ont, &json!({ "op": "add_term", "term": "cart", "means": "Order", "description": "What the app calls an unpaid order." })).unwrap();
        assert_eq!(p.file, "glossary.yaml");
        assert!(p.text.starts_with("terms:\n"), "existing file kept");
        assert!(p.text.ends_with("  - term: cart\n    means: Order\n    description: What the app calls an unpaid order.\n"), "{}", p.text);
        assert!(p.text.contains("- term: basket"), "existing terms kept");
        assert!(plan(&ont, &json!({ "op": "add_term", "term": "SKU", "means": "Variant" })).is_err(), "duplicates refused");
        assert!(plan(&ont, &json!({ "op": "add_term", "term": "x", "means": "Nope" })).is_err(), "unknown entity refused");
    }

    /// 0.4.38, from the trials: a source named with a hyphen is written with underscores, wherever the call names it; a name
    /// some source has stays; and a Google Sheet called a file is told its kind.
    #[test]
    fn a_sources_name_may_come_with_a_hyphen() {
        let dir = std::env::temp_dir().join(format!("lorefile-patch-hyphen-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("ontology.yaml"), "name: globex\nformat: 5\n").unwrap();
        std::fs::write(dir.join("sources.yaml"), "sources:\n  - connection: old_one\n    kind: bigquery\n").unwrap();
        let ont = load_ontology(&dir).unwrap().0;
        let mut b = json!({ "ops": [
            { "op": "add_source", "connection": "globex-bigquery", "kind": "bigquery" },
            { "op": "add_type", "name": "AdDay", "description": "One ad on one day" },
            { "op": "set_source", "type": "AdDay", "connection": "globex-bigquery", "table": "ads.meta-insights" },
        ] });
        plain_connections(&ont, &mut b);
        assert_eq!((&b["ops"][0]["connection"], &b["ops"][2]["connection"], &b["ops"][2]["table"]), (&json!("globex_bigquery"), &json!("globex_bigquery"), &json!("ads.meta-insights")));
        assert!(plan_many(&ont, b["ops"].as_array().unwrap()).is_ok());
        // in a later call, by the name first typed; and a name of nothing here stays as it came
        for (sent, got) in [("old-one", "old_one"), ("nobody-s", "nobody-s"), ("old_one", "old_one")] {
            let mut one = json!({ "op": "set_source", "type": "AdDay", "connection": sent, "table": "t" });
            plain_connections(&ont, &mut one);
            assert_eq!(one["connection"], got);
        }
        let why = plan(&ont, &json!({ "op": "add_source", "connection": "globex_promos", "kind": "csv", "description": "Their promo calendar, a Google Sheet" })).err().unwrap();
        assert!(why.contains("`kind: google_sheets`"), "{}", why);
        assert!(plan(&ont, &json!({ "op": "add_source", "connection": "globex_promos", "kind": "google_sheets", "description": "Their promo calendar, a Google Sheet" })).is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_first_word_in_a_blank_space_turns_the_empty_list_into_a_block() {
        let dir = std::env::temp_dir().join(format!("lorefile-patch-blank-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("types")).unwrap();
        std::fs::write(dir.join("ontology.yaml"), "name: blank\nformat: 5\n").unwrap();
        std::fs::write(dir.join("glossary.yaml"), "# words\nterms: []\n").unwrap();
        std::fs::write(dir.join("types/order.yaml"), "entity: Order\nproperties: { order_id: { type: string, key: true } }\n").unwrap();
        let ont = load_ontology(&dir).unwrap().0;
        let p = plan(&ont, &json!({ "op": "add_term", "term": "checkout", "means": "Order" })).unwrap();
        assert_eq!(p.text, "# words\nterms:\n  - term: checkout\n    means: Order\n", "{}", p.text);
        let parsed: serde_yaml::Value = serde_yaml::from_str(&p.text).unwrap();
        assert_eq!(parsed["terms"][0]["term"], "checkout");
        let s = plan(&ont, &json!({ "op": "add_source", "connection": "shop_warehouse", "kind": "bigquery", "project": "acme", "dataset": "shop", "description": "The warehouse." })).unwrap();
        assert_eq!(s.file, "sources/shop_warehouse.yaml");
        assert!(s.text.contains("kind: bigquery") && s.text.contains("dataset: shop"), "{}", s.text);
        assert!(plan(&ont, &json!({ "op": "add_source", "connection": "x", "kind": "mcp" })).is_err(), "mcp needs a server");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A value that is still the blank a next step left is refused in every op that takes words, keys or names, naming it
    /// (0.4.38 reviews); text that only holds `<` and `>`, an address in brackets and a pattern are saved as they are.
    #[test]
    fn a_blank_nobody_filled_in_is_refused() {
        let dir = std::env::temp_dir().join(format!("lorefile-blanks-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("types")).unwrap();
        std::fs::write(dir.join("ontology.yaml"), "name: acme\nformat: 5\n").unwrap();
        std::fs::write(dir.join("types/order.yaml"), "entity: Order\ndescription: One order.\nproperties:\n  order_id: { type: string, key: true, description: Its number. }\n  total: { type: number, unit: USD, description: What it came to. }\n").unwrap();
        let ont = load_ontology(&dir).unwrap().0;
        for (op, at) in [
            (json!({ "op": "set_type_description", "type": "Order", "text": "<what it is>" }), "`text`"),
            (json!({ "op": "add_term", "term": " <word> ", "means": "Order" }), "`term`"),
            (json!({ "op": "set_row", "type": "Order", "key": "<order_id>", "set": { "total": 3 } }), "`key`"),
            (json!({ "op": "set_row", "type": "Order", "key": "o-1", "set": { "total": "<what it came to>" } }), "`set.total`"),
            (json!({ "op": "add_type", "name": "Shop", "description": "A shop.", "properties": { "<field>": { "type": "string" } } }), "`properties`"),
            (json!({ "op": "add_source", "connection": "<name>", "kind": "bigquery" }), "`connection`"),
            (json!({ "op": "add_decision", "kind": "entity", "name": "Order", "decided": { "statement": "Gift cards count", "by": "<who decided it>", "at": "2026-12-29" } }), "`decided.by`"),
        ] {
            let e = plan_many(&ont, std::slice::from_ref(&op)).err().unwrap_or_else(|| panic!("saved: {}", op));
            assert!(e.contains(at) && e.contains("blank") && e.contains('<'), "{}: {}", op, e);
        }
        for text in ["Orders with a total < 5 or > 10", "Ask at <https://acme.example/orders>", "<b>Loud</b>", "Written <by hand> as they come"] {
            assert!(!left_blank(text), "{}", text);
        }
        assert!(left_blank("<dana>") && !left_blank("<dana@acme.example>") && !left_blank("<>"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_blank_space_is_taught_in_one_batch() {
        let dir = std::env::temp_dir().join(format!("lorefile-batch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("types")).unwrap();
        std::fs::write(dir.join("ontology.yaml"), "name: blank\nformat: 5\nareas:\n  - name: Core\n    entities: []\n").unwrap();
        std::fs::write(dir.join("glossary.yaml"), "terms: []\n").unwrap();
        let ont = load_ontology(&dir).unwrap().0;
        let ops = vec![
            json!({ "op": "add_source", "connection": "shop", "kind": "bigquery", "project": "acme", "dataset": "shop", "description": "The warehouse." }),
            json!({ "op": "add_type", "name": "Order", "domain": "Core", "description": "One checkout." }),
            json!({ "op": "set_source", "type": "Order", "connection": "shop", "table": "orders", "key": "order_id" }),
            json!({ "op": "add_metric", "metric": "success", "description": "Paid orders.", "connection": "shop", "table": "orders", "filter": "payment_status = 'paid'", "measure": "count distinct order_id", "grain": "day", "owner": "growth" }),
            json!({ "op": "add_term", "term": "basket", "means": "Order" }),
        ];
        let plan = plan_many(&ont, &ops).unwrap();
        let files: Vec<&str> = plan.files.iter().map(|(f, _)| f.as_str()).collect();
        assert_eq!(files, vec!["sources/shop.yaml", "types/order.yaml", "logic/metrics.yaml", "glossary.yaml"], "{:?}", files);
        let order = &plan.files[1].1;
        assert!(order.contains("entity: Order") && order.contains("connection: shop") && order.contains("table: orders"), "the binding landed on the new entity:\n{}", order);
        assert_eq!(plan.summaries.len(), 5);
        // the whole batch compiles clean together
        let ov: Overrides = plan.files.iter().map(|(f, t)| (f.clone(), Some(t.clone()))).collect();
        let (o, report) = edit::check_many(&dir, &ov).unwrap();
        assert!(report.ok(), "{:?}", report.diags);
        assert!(o.metrics.contains_key("success") && o.glossary.iter().any(|g| g.term == "basket"));
        // and the single-sitting failure of the trial is gone: the metric's source was only pending
        assert!(plan_many(&ont, &ops[3..4]).is_err(), "alone, the metric still needs its source first");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn add_type_takes_the_fields_and_makes_no_generated_id() {
        let ont = ecommerce();
        let p = plan(&ont, &json!({ "op": "add_type", "name": "PromoSale", "description": "One order line.", "properties": {
            "line_id": { "type": "string", "key": true, "description": "Identifier of one order line." },
            "units": "integer",
            "revenue": { "type": "number", "unit": "USD", "description": "What the customer paid." }
        } })).unwrap();
        assert!(!p.text.contains("promo_sale_id"), "{}", p.text);
        assert!(p.text.contains("  line_id:\n    type: string\n    key: true\n    description: Identifier of one order line.\n"), "{}", p.text);
        assert!(p.text.contains("  units: integer\n"), "shorthand kept: {}", p.text);
        assert!(p.text.contains("    unit: USD\n"), "{}", p.text);
        // `key` names the key when no property says so
        let k = plan(&ont, &json!({ "op": "add_type", "name": "Sheet", "properties": { "code": "string", "n": "integer" }, "key": "code" })).unwrap();
        assert!(k.text.contains("  code:\n    type: string\n    key: true\n"), "{}", k.text);
        let e = plan(&ont, &json!({ "op": "add_type", "name": "Bad", "properties": { "x": { "type": "string", "descripton": "typo" } } })).err().unwrap();
        assert!(e.contains("descripton"), "an unknown key is an error, as in a file: {}", e);
        assert!(plan(&ont, &json!({ "op": "add_type", "name": "Bad", "properties": { "x": "string" }, "key": "y" })).is_err(), "the key must be a property");
        assert!(plan(&ont, &json!({ "op": "add_type", "name": "Bad", "properties": { "Unit Price": "number" } })).is_err(), "field names are plain");
        // without properties, the old shape: one generated key
        let old = plan(&ont, &json!({ "op": "add_type", "name": "Voucher" })).unwrap();
        assert!(old.text.contains("voucher_id:"), "{}", old.text);
    }

    #[test]
    fn add_property_adds_a_field_and_maps_its_column() {
        let ont = ecommerce();
        let p = plan(&ont, &json!({ "op": "add_property", "type": "Order", "property": "gift_wrap", "datatype": "boolean", "description": "True when the order is gift wrapped." })).unwrap();
        assert!(p.text.contains("  gift_wrap:\n    type: boolean\n    description: True when the order is gift wrapped.\n"), "{}", p.text);
        assert_eq!(p.summary, "added the field Order.gift_wrap");
        let c = plan(&ont, &json!({ "op": "add_property", "type": "Order", "property": "gift_wrap", "datatype": "boolean", "column": "Gift Wrap?" })).unwrap();
        assert!(c.text.contains("columns:\n    gift_wrap: Gift Wrap?"), "{}", c.text);
        let (o, report) = edit::check_many(&ont.root, &[(c.file.clone(), Some(c.text.clone()))].into_iter().collect()).unwrap();
        assert!(report.ok(), "{:?}", report.diags);
        assert_eq!(o.type_("Order").unwrap().source.as_ref().unwrap().columns["gift_wrap"], "Gift Wrap?");
        assert!(plan(&ont, &json!({ "op": "add_property", "type": "Order", "property": "order_id" })).err().unwrap().contains("already has a field"));
        assert!(plan(&ont, &json!({ "op": "add_property", "type": "Order", "property": "x", "key": true })).err().unwrap().contains("already has a key"));
        let s = plan(&ont, &json!({ "op": "set_source", "type": "Order", "connection": "shop_files", "table": "orders", "key": "order_id", "columns": { "order_id": "Order ID" } })).unwrap();
        assert!(s.text.contains("columns:\n    order_id: Order ID"), "set_source takes columns: {}", s.text);
        assert!(plan(&ont, &json!({ "op": "set_source", "type": "Order", "connection": "shop_files", "table": "orders", "columns": { "nope": "x" } })).is_err());
    }

    #[test]
    fn set_metric_changes_words_only() {
        let ont = ecommerce();
        let name = ont.metrics.keys().next().unwrap().clone();
        let p = plan(&ont, &json!({ "op": "set_metric", "metric": name, "owner": "Vinay", "caveats": "Refunds are not counted." })).unwrap();
        assert!(p.text.contains("owner: Vinay") && p.text.contains("caveats: Refunds are not counted."), "{}", p.text);
        assert!(p.summary.starts_with("set the owner Vinay, caveats of metric"), "{}", p.summary);
        let e = plan(&ont, &json!({ "op": "set_metric", "metric": name, "filter": "x = 1" })).err().unwrap();
        assert!(e.contains("changes what the number is"), "{}", e);
        assert!(plan(&ont, &json!({ "op": "set_metric", "metric": name })).is_err(), "needs one field");
        assert!(plan(&ont, &json!({ "op": "set_metric", "metric": "nope", "owner": "x" })).is_err());
        // a save's `title` (0.4.36) beside the op is the save's: never refused
        assert!(plan(&ont, &json!({ "op": "set_metric", "metric": name, "owner": "Buying team", "title": "Spend is owned by buying" })).is_ok());
        assert!(plan(&ont, &json!({ "op": "set_metric", "metric": name, "basis": "vibes" })).is_err());
    }

    #[test]
    fn add_metric_builds_a_recipe_and_refuses_half_a_binding() {
        let ont = ecommerce();
        let p = plan(&ont, &json!({ "op": "add_metric", "metric": "returns_rate", "description": "Returned orders over orders.", "connection": "shop_bigquery", "table": "orders", "filter": "returned", "measure": "count distinct order_id", "grain": "week", "owner": "ops@lumenhome" })).unwrap();
        assert_eq!(p.file, "logic/measurement.yaml", "joins the file the other metrics live in");
        assert!(p.text.contains("  - metric: success"), "existing metrics kept");
        assert!(p.text.ends_with("      measure: count distinct order_id\n    grain: week\n    owner: ops@lumenhome\n"), "{}", p.text);
        assert_eq!(p.summary, "added metric returns_rate (shop_bigquery.orders)");
        let v = plan(&ont, &json!({ "op": "add_metric", "metric": "spend", "description": "x", "variants": [{ "when": "channel == 'meta'", "connection": "meta_ads", "tool": "get_insights", "params": { "level": "campaign" } }] })).unwrap();
        assert!(v.text.contains("tool: get_insights") && v.text.contains("level: campaign"), "{}", v.text);
        assert!(plan(&ont, &json!({ "op": "add_metric", "metric": "bad", "connection": "meta_ads" })).is_err(), "an MCP source needs a tool");
        assert!(plan(&ont, &json!({ "op": "add_metric", "metric": "success", "connection": "shop_bigquery", "table": "orders" })).is_err(), "exists already");
        assert!(plan(&ont, &json!({ "op": "add_metric", "metric": "lonely" })).is_err(), "needs a source");
    }
    #[test]
    fn set_owner_edits_one_line_and_keeps_comments() {
        let dir = std::env::temp_dir().join(format!("lorefile-set-owner-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("types")).unwrap();
        std::fs::create_dir_all(dir.join("logic")).unwrap();
        std::fs::create_dir_all(dir.join("constraints")).unwrap();
        std::fs::write(dir.join("ontology.yaml"), "name: shop\nformat: 5\n").unwrap();
        std::fs::write(dir.join("types/order.yaml"), "# orders\nentity: Order\ndescription: One checkout.\nproperties:\n  order_id: { type: string, key: true, description: The id. }\n").unwrap();
        std::fs::write(dir.join("logic/metrics.yaml"), "metrics:\n  - metric: revenue # the one number\n    description: Money in.\n    sql: select 1\n    owner: vinay  # set in the trial\n  - metric: refunds\n    description: Money back.\n    sql: select 2\n  - { metric: orders, description: Orders., sql: select 3 }\n").unwrap();
        std::fs::write(dir.join("constraints/order.yaml"), "constraints:\n  - id: OR-001\n    name: No negative totals\n    applies_to: Order\n    rule: |\n      true\n    severity: warn\n").unwrap();
        let ont = load_ontology(&dir).unwrap().0;
        let p = plan(&ont, &json!({ "op": "set_owner", "kind": "metric", "name": "revenue", "owner": "Vinay Karode" })).unwrap();
        assert!(p.text.contains("    owner: Vinay Karode  # set in the trial\n") && p.text.contains("# the one number"), "{}", p.text);
        assert_eq!(p.summary, "made Vinay Karode the owner of metric revenue");
        let r = plan(&ont, &json!({ "op": "set_owner", "kind": "metric", "name": "refunds", "owner": "Priya" })).unwrap();
        assert!(r.text.contains("    sql: select 2\n    owner: Priya\n  - { metric: orders"), "added after the item's last line: {}", r.text);
        assert!(r.text.contains("# the one number"), "{}", r.text);
        let f = plan(&ont, &json!({ "op": "set_owner", "kind": "metric", "name": "orders", "owner": "Priya" })).unwrap();
        let parsed: serde_yaml::Value = serde_yaml::from_str(&f.text).unwrap();
        assert_eq!(parsed["metrics"][2]["owner"], "Priya", "a flow item goes through the mapping: {}", f.text);
        let e = plan(&ont, &json!({ "op": "set_owner", "kind": "entity", "name": "Order", "owner": "Growth team" })).unwrap();
        assert!(e.text.starts_with("# orders\n") && e.text.ends_with("owner: Growth team\n"), "{}", e.text);
        let g = plan(&ont, &json!({ "op": "set_owner", "kind": "guardrail", "name": "OR-001", "owner": "R&D" })).unwrap();
        assert!(g.text.contains("      true\n    severity: warn\n    owner: R&D\n"), "after a block scalar: {}", g.text);
        let x = plan(&ont, &json!({ "op": "set_owner", "kind": "metric", "name": "revenue", "owner": "" })).unwrap();
        assert!(!x.text.contains("owner:") && x.text.contains("# the one number"), "removed: {}", x.text);
        assert!(plan(&ont, &json!({ "op": "set_owner", "kind": "metric", "name": "revenue", "owner": "x@y.example" })).is_err(), "a new name is a name");
        assert!(plan(&ont, &json!({ "op": "set_owner", "kind": "metric", "name": "revenue", "owner": "my agent" })).is_err());
        assert!(plan(&ont, &json!({ "op": "set_owner", "kind": "metric", "name": "nope", "owner": "Priya" })).is_err());
        assert!(plan(&ont, &json!({ "op": "set_owner", "kind": "action", "name": "revenue", "owner": "Priya" })).is_err());
        for t in [&p.text, &r.text, &e.text, &g.text, &x.text] {
            assert!(serde_yaml::from_str::<serde_yaml::Value>(t).is_ok(), "{}", t);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_misspelt_or_missing_field_is_refused_in_words_never_written_empty() {
        let ont = ecommerce();
        // the reported one: `description` for set_type_description's `text`
        let e = plan(&ont, &json!({ "op": "set_type_description", "type": "Order", "description": "One checkout." })).err().unwrap();
        assert!(e.contains("set_type_description needs `text`, not `description`"), "{}", e);
        let e = plan(&ont, &json!({ "op": "set_type_description", "type": "Order" })).err().unwrap();
        assert!(e.contains("needs `text`"), "{}", e);
        let e = plan(&ont, &json!({ "op": "set_type_description", "type": "Order", "text": "  " })).err().unwrap();
        assert!(e.contains("needs `text`"), "an empty text is no text: {}", e);
        let ok = plan(&ont, &json!({ "op": "set_type_description", "type": "Order", "text": "One checkout.", "reason": "settled", "space": "shop" })).unwrap();
        assert!(ok.text.contains("description: One checkout."), "{}", ok.text);
        // every op alike: a field it does not read, or one it needs left out
        for (op, want) in [
            (json!({ "op": "set_property_description", "type": "Order", "property": "order_id", "description": "x" }), "needs `text`, not `description`"),
            (json!({ "op": "set_relationship_description", "type": "Order", "relationship": "placed_by", "description": "x" }), "needs `text`, not `description`"),
            (json!({ "op": "set_owner", "kind": "entity", "name": "Order", "person": "Priya" }), "set_owner needs `owner`, not `person`"),
            (json!({ "op": "add_constraint", "applies_to": "Order", "name": "Paid", "condition": "true" }), "add_constraint needs `rule`, not `condition`"),
            (json!({ "op": "add_constraint", "applies_to": "Order", "name": "Paid", "rule": "true", "level": "warn" }), "add_constraint does not take `level`"),
            (json!({ "op": "add_property", "type": "Order", "property": "gift", "type_": "boolean" }), "add_property does not take `type_`"),
            (json!({ "op": "add_type", "name": "Voucher", "fields": { "code": "string" } }), "add_type does not take `fields`"),
            (json!({ "op": "add_relationship", "type": "Order", "name": "paid_with", "target": "Customer" }), "add_relationship needs `to`, not `target`"),
            (json!({ "op": "add_term", "term": "cart", "entity": "Order" }), "add_term needs `means`, not `entity`"),
            (json!({ "op": "add_metric", "metric": "m", "connection": "shop", "table": "orders", "measur": "count(*)" }), "add_metric does not take `measur`"),
            (json!({ "op": "add_metric", "metric": "m", "variants": [{ "when": "true", "connection": "shop", "table": "orders", "measur": "x" }] }), "the variant `true` does not take `measur`"),
            (json!({ "op": "add_source", "connection": "wh", "type": "postgres" }), "add_source needs `kind`, not `type`"),
            (json!({ "op": "set_source", "type": "Order", "connection": "shop", "tabel": "orders" }), "set_source does not take `tabel`"),
            (json!({ "op": "describe_area", "area": "Core", "words": "x" }), "describe_area needs `text`, not `words`"),
            (json!({ "op": "move_to_area", "type": "Order", "domain": "Core" }), "move_to_area needs `area`, not `domain`"),
            (json!({ "op": "add_function", "function": "f", "kind": "manual", "input": {} }), "add_function does not take `input`"),
            (json!({ "op": "include_field_set", "type": "Order", "field_set": "audit" }), "include_field_set needs `set`, not `field_set`"),
        ] {
            let e = plan(&ont, &op).err().unwrap_or_default();
            assert!(e.contains(want), "{}: {}", op, e);
        }
        let e = plan_many(&ont, &[json!({ "op": "make_parent", "name": "Party", "kids": ["Customer", "Order"] })]).err().unwrap();
        assert!(e.contains("make_parent needs `children`, not `kids`"), "{}", e);
        let e = plan_check(&ont, &json!({ "op": "record_check", "name": "x", "against": "shop", "comment": "y" })).err().unwrap();
        assert!(e.contains("record_check needs `note`, not `comment`"), "{}", e);
        // the spellings that always worked still do
        let a = plan(&ont, &json!({ "op": "add_action", "name": "flag_order", "description": "Flag an order.", "approval": "Ops lead" })).unwrap();
        assert!(a.text.contains("action: flag_order") && a.text.contains("approvals:") && a.text.contains("by: Ops lead"), "{}", a.text);
        let e = plan(&ont, &json!({ "op": "add_action", "description": "Flag an order." })).err().unwrap();
        assert!(e.contains("add_action needs `action`") && e.contains("`action` (or `name`)"), "{}", e);
        let w = plan_many(&ont, &[json!({ "op": "add_area", "name": "Money" }), json!({ "op": "describe_area", "area": "Money", "description": "Where money moves." })]).unwrap();
        assert!(w.files.iter().any(|(_, t)| t.contains("Where money moves.")), "describe_area still takes `description`");
        let x = plan(&ont, &json!({ "op": "set_owner", "kind": "entity", "name": "Order", "owner": "" }));
        assert!(x.is_ok(), "an empty owner removes it: {:?}", x.err());
    }

    #[test]
    fn a_description_past_2000_characters_is_refused_by_every_op() {
        // 0.4.24: an AI saved a 19,400-character email summary as an entity's description, with no warning
        let ont = ecommerce();
        let email = "Hi team, following up on the call with Globex about the November invoices. ".repeat(260);
        let (at, over) = ("x".repeat(MAX_DESCRIPTION), "x".repeat(MAX_DESCRIPTION + 1));
        let e = plan(&ont, &json!({ "op": "set_type_description", "type": "Order", "text": email, "reason": "summary of the email thread" })).err().unwrap();
        assert_eq!(e, format!("Order's description is {} characters; a description says what it is in a paragraph (2,000 characters at most). Keep the thread or the document behind a link, and save what was decided as a decision (`add_decision`)", crate::ontology::grouped(email.trim().chars().count())));
        // 2,000 is taken; spaces around it don't count
        assert!(plan(&ont, &json!({ "op": "set_type_description", "type": "Order", "text": format!("  {at}  ") })).is_ok());
        let props = |d: &str| json!({ "sku": { "type": "string", "key": true }, "note": { "type": "string", "description": d } });
        for (op, said) in [
            (json!({ "op": "set_type_description", "type": "Order", "text": over }), "Order's description is 2,001 characters"),
            (json!({ "op": "set_property_description", "type": "Order", "property": "order_id", "text": over }), "Order.order_id's description is 2,001"),
            (json!({ "op": "set_relationship_description", "type": "Order", "relationship": "placed_by", "text": over }), "link `Order.placed_by`'s description is 2,001"),
            (json!({ "op": "add_type", "name": "Voucher", "description": over }), "Voucher's description is 2,001"),
            (json!({ "op": "add_type", "name": "Voucher", "description": "A voucher.", "properties": props(&over) }), "Voucher.note's description is 2,001"),
            (json!({ "op": "add_field_set", "name": "audit", "properties": props(&over) }), "audit.note's description is 2,001"),
            (json!({ "op": "add_property", "type": "Order", "property": "gift", "datatype": "boolean", "description": over }), "Order.gift's description is 2,001"),
            (json!({ "op": "add_relationship", "type": "Order", "name": "paid_with", "to": "Customer", "description": over }), "link `Order.paid_with`'s description is 2,001"),
            (json!({ "op": "add_constraint", "applies_to": "Order", "name": "Paid", "rule": "true", "rationale": over }), "the guardrail Paid's rationale is 2,001"),
            (json!({ "op": "add_action", "action": "flag_order", "description": over }), "the action flag_order's description is 2,001"),
            (json!({ "op": "add_action", "name": "flag_order", "description": over }), "the action flag_order's description is 2,001"),
            (json!({ "op": "add_term", "term": "cart", "means": "Order", "description": over }), "the word cart's description is 2,001"),
            (json!({ "op": "add_metric", "metric": "m", "description": over, "connection": "shop", "table": "orders" }), "the metric m's description is 2,001"),
            (json!({ "op": "add_metric", "metric": "m", "description": "M.", "variants": [{ "when": "true", "description": over, "connection": "shop", "table": "orders" }] }), "the variant true of m's description is 2,001"),
            (json!({ "op": "set_metric", "metric": "success", "description": over }), "the metric success's description is 2,001"),
            (json!({ "op": "add_variant", "metric": "success", "when": "true", "description": over }), "the variant true of success's description is 2,001"),
            (json!({ "op": "add_function", "function": "f", "kind": "manual", "description": over }), "the function f's description is 2,001"),
            (json!({ "op": "add_question", "question": "q", "asks": "Q?", "answer": over, "uses": ["Order"] }), "the known question q's answer is 2,001"),
            (json!({ "op": "set_question", "question": "q", "answer": over }), "the known question q's answer is 2,001"),
        ] {
            let e = plan(&ont, &op).err().unwrap_or_default();
            assert!(e.starts_with(said) && e.contains("`add_decision`"), "{}: {}", op, e);
        }
        // in a batch, with its place, and make_parent's description through the add_type it stands for
        let e = plan_many(&ont, &[json!({ "op": "add_term", "term": "cart", "means": "Order" }), json!({ "op": "set_type_description", "type": "Order", "text": over })]).err().unwrap();
        assert!(e.starts_with("op 2 (set_type_description): Order's description is 2,001 characters"), "{}", e);
        let e = plan_many(&ont, &[json!({ "op": "make_parent", "name": "Party", "description": over, "children": ["Customer", "Order"] })]).err().unwrap();
        assert!(e.contains("Party's description is 2,001 characters"), "{}", e);
        // an area's stays 600, now for add_area as for describe_area; a source's and a row's are their own
        let e = plan_many(&ont, &[json!({ "op": "add_area", "name": "Money", "description": "y".repeat(601) })]).err().unwrap();
        assert!(e.contains("an area's description is at most 600 characters"), "{}", e);
        let e = plan(&ont, &json!({ "op": "add_source", "connection": "wh", "kind": "postgres", "description": over })).err().unwrap_or_default();
        assert!(e.contains("a source's description is at most 2,000 characters"), "{}", e);
        assert!(plan(&ont, &json!({ "op": "set_row", "type": "Order", "key": "o-1", "set": { "description": over } })).err().is_none_or(|e| !e.contains("`add_decision`")));
    }

    // ---- #63: a file written again keeps its style -------------------------------------------

    fn parse(t: &str) -> Yaml {
        serde_yaml::from_str(t).unwrap_or_else(|e| panic!("does not parse ({}):\n{}", e, t))
    }

    /// Every list item's `- ` in `t`, in order, as (its column, the key the item starts with, or ""
    /// for a value), outside the text of a value written over several lines.
    fn list_lines(t: &str) -> Vec<(usize, String)> {
        let mut out = Vec::new();
        let mut inside: Option<usize> = None;
        for l in t.lines() {
            let s = l.trim_start_matches(' ');
            if s.is_empty() || s.starts_with('#') {
                continue;
            }
            let ind = l.len() - s.len();
            match inside {
                Some(c) if ind > c => continue,
                _ => inside = None,
            }
            let (mut col, mut rest, mut dashes) = (ind, s, Vec::new());
            while let Some(r) = rest.strip_prefix("- ") {
                dashes.push(col);
                let r2 = r.trim_start_matches(' ');
                col += rest.len() - r2.len();
                rest = r2;
            }
            if rest == "-" {
                dashes.push(col);
            }
            let keyed = value_after_key(rest);
            // a flow mapping item (`- { id: X, … }`) comes out as a block one: its first key heads it
            let keyed_text = rest.strip_prefix('{').map(str::trim_start).filter(|r| value_after_key(r).is_some()).or(keyed.map(|_| rest));
            let head = keyed_text.map(|r| r.split(':').next().unwrap_or("").trim_matches(['"', '\'']).to_string()).unwrap_or_default();
            out.extend(dashes.iter().map(|d| (*d, head.clone())));
            match keyed {
                Some(v) if v.is_empty() || v.starts_with('#') => {}
                Some(_) => inside = Some(col),
                None if rest != "-" => inside = Some(dashes.last().copied().unwrap_or(col)),
                None => {}
            }
        }
        out
    }

    fn dash_indents(t: &str) -> Vec<usize> {
        list_lines(t).into_iter().map(|(c, _)| c).collect()
    }

    #[test]
    fn a_step_wider_than_eight_is_not_kept() {
        // the release review of #63: one line indented 20,000 spaces set the step, and a one-line
        // change wrote every nested line 20,000 spaces in, a 30 KB file coming back at 20 MB
        let deep = " ".repeat(20_000);
        let mut order = format!("entity: Order\ndescription:\n{}An order, its text on the next line.\nproperties:\n", deep);
        for i in 0..50 {
            order.push_str(&format!("  field_{i}: {{ type: string, description: Field {i}. }}\n"));
        }
        let s = YamlStyle::of(&order);
        assert_eq!((s.unit, s.dash), (YamlStyle::HOUSE.unit, YamlStyle::HOUSE.dash));
        // a list set wider than eight, and one at eight, which is kept
        assert_eq!(YamlStyle::of(&format!("notes:\n{}- one\n", " ".repeat(9))), YamlStyle::HOUSE);
        let s = YamlStyle::of("a:\n        b: 1\nnotes:\n        - one\n");
        assert_eq!((s.unit, s.dash), (8, 8));
        // a four-space file whose one list sits wider than eight keeps its four
        let s = YamlStyle::of(&format!("a:\n    b: 1\nnotes:\n{}- one\n", " ".repeat(12)));
        assert_eq!((s.unit, s.dash), (4, 4));
        // written again whole, it comes back about its own size, and reads the same
        let value: Yaml = serde_yaml::from_str(&order).unwrap();
        let out = write_yaml(&order, &value).unwrap();
        assert!(out.len() < order.len(), "{} bytes from {}", out.len(), order.len());
        assert_eq!(serde_yaml::from_str::<Yaml>(&out).unwrap(), value);
        // and through the op the review used
        let (dir, ont) = scratch("deep", &[("ontology.yaml", SHOP), ("types/order.yaml", &order)]);
        let p = plan(&ont, &json!({ "op": "set_property_description", "type": "Order", "property": "field_3", "text": "The third." })).unwrap();
        assert!(p.text.len() < order.len() + 100, "{} bytes from {}", p.text.len(), order.len());
        assert!(p.text.contains("The third."));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_style_is_read_from_the_file() {
        let s = YamlStyle::of("notes:\n  - one\n  - two\n");
        assert_eq!((s.unit, s.dash, s.crlf, s.final_newline), (2, 2, false, true));
        let s = YamlStyle::of("notes:\n- one\nmeta:\n  a: 1\n");
        assert_eq!((s.unit, s.dash), (2, 0));
        let s = YamlStyle::of("entity: X\nproperties:\n    id:\n        type: string\ntags:\n    - a\n");
        assert_eq!((s.unit, s.dash), (4, 4));
        // four-space mappings, lists in by two
        let s = YamlStyle::of("entity: X\nproperties:\n    id: string\ntags:\n  - a\n");
        assert_eq!((s.unit, s.dash), (4, 2));
        // no list: lists sit in by the unit
        assert_eq!(YamlStyle::of("a:\n    b: 1\n").dash, 4);
        assert_eq!(YamlStyle::of(""), YamlStyle::HOUSE);
        assert_eq!(YamlStyle::of("name: x\n"), YamlStyle::HOUSE);
        // CRLF, and no final newline
        let s = YamlStyle::of("notes:\r\n  - one\r\n");
        assert!(s.crlf && s.final_newline);
        assert!(!YamlStyle::of("a: 1").final_newline);
        // a key with an empty flow list says nothing; the first block list decides
        assert_eq!(YamlStyle::of("tags: []\nterms:\n- a\n").dash, 0);
        // the first top-level list decides, over a nested one written the other way
        assert_eq!(YamlStyle::of("entities:\n  - entity: X\n    decided:\n    - a\n").dash, 2);
        // a nested list decides when there is no top-level one
        assert_eq!(YamlStyle::of("entity: X\nproperties:\n  id:\n    tags:\n    - a\n").dash, 0);
        // text inside a block scalar or a long string is never read as structure
        assert_eq!(YamlStyle::of("description: |\n  Notes:\n  - one\nnotes:\n  - two\n").dash, 2);
        assert_eq!(YamlStyle::of("- |\n  Notes:\n  - one\n").dash, 2);
        assert_eq!(YamlStyle::of("description: First\n  Notes:\n  - one\nnotes:\n    - two\n").dash, 4);
        assert_eq!(YamlStyle::of("\"a: b\":\n- x\n").dash, 0);
        // comments and blank lines between a key and its list are skipped
        assert_eq!(YamlStyle::of("notes:   # the site's\n\n  # first\n  - one\n").dash, 2);
    }

    #[test]
    fn write_yaml_keeps_lists_where_the_file_has_them() {
        // the issue's case: a note added to an indented list
        let before = "connection: social\nkind: website\nurl: https://social.example\nnotes:\n  - The account switcher is the avatar, top right.\n";
        let mut v = parse(before);
        v["notes"].as_sequence_mut().unwrap().push(Yaml::String("New posts start in Drafts.".into()));
        assert_eq!(write_yaml(before, &v).unwrap(), format!("{}  - New posts start in Drafts.\n", before));
        // flush left stays flush left
        let flush = "connection: social\nnotes:\n- The account switcher is the avatar.\n";
        let mut v = parse(flush);
        v["notes"].as_sequence_mut().unwrap().push(Yaml::String("New posts start in Drafts.".into()));
        assert_eq!(write_yaml(flush, &v).unwrap(), format!("{}- New posts start in Drafts.\n", flush));
        // a list of mappings with lists and mappings inside, at every depth
        let nested = "entities:\n  - entity: Order\n    tags:\n      - money\n    properties:\n      id:\n        type: string\n        enum:\n          - a\n          - b\n  - entity: Customer\n    decided:\n      - when: 2026-11-20\n        by: Sam\n";
        assert_eq!(write_yaml(nested, &parse(nested)).unwrap(), nested);
        let flat = "entities:\n- entity: Order\n  tags:\n  - money\n  properties:\n    id:\n      type: string\n      enum:\n      - a\n      - b\n- entity: Customer\n  decided:\n  - when: 2026-11-20\n    by: Sam\n";
        assert_eq!(write_yaml(flat, &parse(flat)).unwrap(), flat);
        // the same value written in the other file's style: only the list lines move
        assert_eq!(write_yaml(nested, &parse(flat)).unwrap(), nested);
        assert_eq!(write_yaml(flat, &parse(nested)).unwrap(), flat);
        // four spaces stay four spaces
        let four = "entity: Order\nproperties:\n    id:\n        type: string\ntags:\n    - money\n    - orders\nrelationships:\n    placed_by:\n        to: Customer\n        decided:\n            - by: Sam\n              why: The till says so.\n";
        assert_eq!(write_yaml(four, &parse(four)).unwrap(), four);
        // a list of lists stays compact
        let lol = "rows:\n  - - a\n    - b\n  - - c\n";
        assert_eq!(write_yaml(lol, &parse(lol)).unwrap(), lol);
        // empty collections and nulls are written by serde, on their line
        let empty = "tags: []\nextra: {}\nowner: null\nnotes:\n  - x\n";
        assert_eq!(write_yaml(empty, &parse(empty)).unwrap(), empty);
    }

    #[test]
    fn write_yaml_moves_a_string_over_several_lines_whole() {
        // two paragraphs, a line that starts with `- `, and a key-looking line: one block scalar
        let mut m = Mapping::new();
        m.insert(key("entity"), Yaml::String("Order".into()));
        m.insert(key("description"), Yaml::String("First paragraph.\n\n- not a list item\nkey: not a key\n".into()));
        let mut item = Mapping::new();
        item.insert(key("why"), Yaml::String("One.\n  Indented two.\n- dash".into()));
        item.insert(key("by"), Yaml::String("- starts with a dash".into()));
        m.insert(key("decided"), Yaml::Sequence(vec![Yaml::Mapping(item), Yaml::String("two\nlines".into())]));
        let v = Yaml::Mapping(m);
        for before in ["", "a:\n- b\n", "a:\n    - b\n", "a:\n    b: 1\nc:\n  - d\n"] {
            let t = write_yaml(before, &v).unwrap();
            assert_eq!(parse(&t), v, "{:?}:\n{}", before, t);
            let st = YamlStyle::of(before);
            // the only list lines are the two items of `decided`, at the file's list indent
            assert_eq!(dash_indents(&t), vec![st.dash, st.dash], "{:?}:\n{}", before, t);
        }
        // a value that starts with spaces keeps serde's indentation digit, and still reads back
        let mut m = Mapping::new();
        m.insert(key("notes"), Yaml::Sequence(vec![Yaml::String("  two spaces first\nthen none".into())]));
        let v = Yaml::Mapping(m);
        for before in ["", "a:\n    b: 1\n", "a:\n- b\n"] {
            let t = write_yaml(before, &v).unwrap();
            assert_eq!(parse(&t), v, "{:?}:\n{}", before, t);
        }
    }

    #[test]
    fn set_decision_status_makes_one_entry_decided_by_its_id_or_its_day() {
        // 0.4.21: a rule an AI saved as a question, made a decision someone made, in one op
        let term = "entity: AgreementTerm\nproperties:\n  term_id: { type: string, key: true }\n  status:\n    type: string\n    decided:\n      - { by: Acme, at: 2026-12-14, statement: Keep status as open text because new agreements can add states., status: open }\ndecided:\n  - { id: fee, by: Acme, at: 2026-12-14, statement: Record the counterproposal without inferring acceptance., status: open }\n  - { by: Acme, at: 2026-12-13, statement: Track the fee in USD., status: open }\n  - { by: Acme, at: 2026-12-13, statement: Keep the old rate card., status: open }\n";
        let (dir, ont) = scratch("decision-status", &[("ontology.yaml", "name: acme\n"), ("types/agreement_term.yaml", term)]);
        // by its id, and who decided it
        let p = plan(&ont, &json!({ "op": "set_decision_status", "kind": "entity", "name": "AgreementTerm", "decision": "fee", "status": "decided", "decided_by": "Priya Shah", "at": "2026-12-16" })).unwrap();
        let v: Yaml = serde_yaml::from_str(&p.text).unwrap();
        assert_eq!(v["decided"][0]["status"], Yaml::String("decided".into()), "{}", p.text);
        assert_eq!(v["decided"][0]["by"], Yaml::String("Priya Shah".into()));
        assert_eq!(v["decided"][0]["at"], Yaml::String("2026-12-16".into()));
        assert_eq!(v["decided"][1]["status"], Yaml::String("open".into()), "the others stay: {}", p.text);
        assert_eq!(p.summary, "marked as decided by Priya Shah: \"Record the counterproposal without inferring acceptance.\" (on Agreement term)");
        // a field's, by the day it was made, `by` kept as written when none is given
        let p = plan(&ont, &json!({ "op": "set_decision_status", "kind": "entity", "name": "AgreementTerm", "field": "status", "decision": "2026-12-14", "status": "decided" })).unwrap();
        let v: Yaml = serde_yaml::from_str(&p.text).unwrap();
        assert_eq!(v["properties"]["status"]["decided"][0]["status"], Yaml::String("decided".into()), "{}", p.text);
        assert_eq!(v["properties"]["status"]["decided"][0]["by"], Yaml::String("Acme".into()));
        // an agent's `by` says who decided it too
        let p = plan(&ont, &json!({ "op": "set_decision_status", "kind": "entity", "name": "AgreementTerm", "field": "status", "decision": "2026-12-14", "status": "decided", "by": "Priya Shah" })).unwrap();
        assert!(p.text.contains("by: Priya Shah"), "{}", p.text);
        // two made that day with no id: the day names none
        let e = plan(&ont, &json!({ "op": "set_decision_status", "kind": "entity", "name": "AgreementTerm", "decision": "2026-12-13", "status": "decided" })).err().unwrap();
        assert!(e.contains("add `statement` with the words of the one you mean"), "{}", e);
        // its words pick one of them (what the page sends)
        let p = plan(&ont, &json!({ "op": "set_decision_status", "kind": "entity", "name": "AgreementTerm", "decision": "2026-12-13", "statement": "Keep the old rate card.", "status": "decided" })).unwrap();
        let v: Yaml = serde_yaml::from_str(&p.text).unwrap();
        assert_eq!((v["decided"][1]["status"].as_str(), v["decided"][2]["status"].as_str()), (Some("open"), Some("decided")), "{}", p.text);
        // only ever decided
        for st in ["open", "conflict", ""] {
            let e = plan(&ont, &json!({ "op": "set_decision_status", "kind": "entity", "name": "AgreementTerm", "decision": "fee", "status": st })).err().unwrap();
            assert!(e.contains("only makes a decision `status: decided`") || e.contains("needs"), "{:?}: {}", st, e);
        }
        // an address is never who decided
        assert!(plan(&ont, &json!({ "op": "set_decision_status", "kind": "entity", "name": "AgreementTerm", "decision": "fee", "status": "decided", "decided_by": "priya@acme.example" })).is_err());
        // no such id
        assert!(plan(&ont, &json!({ "op": "set_decision_status", "kind": "entity", "name": "AgreementTerm", "decision": "nope", "status": "decided" })).err().unwrap().contains("has the id `nope`"));
        // a question is answered, never marked decided; Lorefile's facts of who reported it go (0.4.21 review)
        let asked = "entity: Plan\nproperties:\n  plan_id: { type: string, key: true }\ndecided:\n  - { id: q1, by: Priya Shah, at: 2026-12-14, statement: Does Globex pay up front?, status: open }\n  - { id: r1, by: Acme, at: 2026-12-14, statement: Keep the fee in USD., status: open, origin: person, extra: { reported_by: person, confirmed_in: page, team_code: x7 } }\n";
        let (dir2, ont2) = scratch("decision-status-asked", &[("ontology.yaml", "name: acme\n"), ("types/plan.yaml", asked)]);
        let e = plan(&ont2, &json!({ "op": "set_decision_status", "kind": "entity", "name": "Plan", "decision": "q1", "status": "decided" })).err().unwrap();
        assert!(e.starts_with("that entry is a question: answer it with add_decision"), "{}", e);
        let p = plan(&ont2, &json!({ "op": "set_decision_status", "kind": "entity", "name": "Plan", "decision": "r1", "status": "decided", "by": "Dana Reyes" })).unwrap();
        assert!(!p.text.contains("reported_by") && !p.text.contains("confirmed_in") && !p.text.contains("origin") && p.text.contains("team_code"), "{}", p.text);
        let _ = std::fs::remove_dir_all(&dir2);
        // and W184 is gone after it
        std::fs::write(dir.join("types/agreement_term.yaml"), plan(&ont, &json!({ "op": "set_decision_status", "kind": "entity", "name": "AgreementTerm", "decision": "fee", "status": "decided", "decided_by": "Priya Shah", "at": "2026-12-16" })).unwrap().text).unwrap();
        let after = load_ontology(&dir).unwrap().0;
        let w184: Vec<String> = crate::validate::validate(&after).diags.into_iter().filter(|d| d.code == "W184").map(|d| d.message).collect();
        assert!(!w184.iter().any(|m| m.contains("counterproposal")), "{:?}", w184);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn add_term_takes_a_field_written_entity_dot_field() {
        let client = "entity: Client\nproperties:\n  client_id: { type: string, key: true }\n  onboarding_contact: string\n";
        let (dir, ont) = scratch("field-word", &[("ontology.yaml", "name: acme\n"), ("types/client.yaml", client)]);
        let p = plan(&ont, &json!({ "op": "add_term", "term": "POC", "means": "client.Onboarding_Contact", "description": "Short for point of contact." })).unwrap();
        assert!(p.text.contains("means: Client.onboarding_contact"), "written as the space writes the names: {}", p.text);
        assert!(p.summary.contains("the field onboarding_contact of Client"), "{}", p.summary);
        let e = plan(&ont, &json!({ "op": "add_term", "term": "x", "means": "Client.no_such_field" })).err().unwrap();
        assert!(e.contains("`Entity.field`"), "{}", e);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn write_yaml_keeps_the_line_end_and_the_last_newline() {
        let crlf = "name: shop\r\nnotes:\r\n  - one\r\n";
        let mut v = parse(crlf);
        v["notes"].as_sequence_mut().unwrap().push(Yaml::String("two".into()));
        assert_eq!(write_yaml(crlf, &v).unwrap(), "name: shop\r\nnotes:\r\n  - one\r\n  - two\r\n");
        assert_eq!(write_yaml("name: shop\nnotes:\n  - one", &v).unwrap(), "name: shop\nnotes:\n  - one\n  - two");
        // a new file: the house style
        assert_eq!(write_yaml("", &v).unwrap(), "name: shop\nnotes:\n  - one\n  - two\n");
        // no list at all in the file: lists come out in by two
        assert_eq!(write_yaml("name: shop\nowner: Sam\n", &v).unwrap(), "name: shop\nnotes:\n  - one\n  - two\n");
    }

    /// The lines `after` takes out of `before` and puts in, in order, by a longest-common-subsequence
    /// diff (what a commit's diff shows). Line ends are left out: CRLF is checked on its own.
    fn line_diff(before: &str, after: &str) -> (Vec<String>, Vec<String>) {
        let (a, b): (Vec<&str>, Vec<&str>) = (before.lines().collect(), after.lines().collect());
        let (n, m) = (a.len(), b.len());
        let mut l = vec![vec![0usize; m + 1]; n + 1];
        for i in (0..n).rev() {
            for j in (0..m).rev() {
                l[i][j] = if a[i] == b[j] { l[i + 1][j + 1] + 1 } else { l[i + 1][j].max(l[i][j + 1]) };
            }
        }
        let (mut i, mut j, mut removed, mut added) = (0, 0, Vec::new(), Vec::new());
        while i < n && j < m {
            if a[i] == b[j] {
                i += 1;
                j += 1;
            } else if l[i + 1][j] >= l[i][j + 1] {
                removed.push(a[i].to_string());
                i += 1;
            } else {
                added.push(b[j].to_string());
                j += 1;
            }
        }
        removed.extend(a[i..].iter().map(|s| s.to_string()));
        added.extend(b[j..].iter().map(|s| s.to_string()));
        (removed, added)
    }

    fn strings(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    /// An Order entity with lists at two depths, written three ways.
    const ORDER_IN: &str = "entity: Order\ndescription: An order.\nproperties:\n  order_id:\n    type: string\n    key: true\n  status:\n    type: enum\n    values:\n      - open\n      - paid\nrelationships:\n  placed_by:\n    to: Customer\n    cardinality: many-to-one\ntags:\n  - orders\n  - core\n";
    const ORDER_FLUSH: &str = "entity: Order\ndescription: An order.\nproperties:\n  order_id:\n    type: string\n    key: true\n  status:\n    type: enum\n    values:\n    - open\n    - paid\nrelationships:\n  placed_by:\n    to: Customer\n    cardinality: many-to-one\ntags:\n- orders\n- core\n";
    const ORDER_FOUR: &str = "entity: Order\ndescription: An order.\nproperties:\n    order_id:\n        type: string\n        key: true\n    status:\n        type: enum\n        values:\n            - open\n            - paid\nrelationships:\n    placed_by:\n        to: Customer\n        cardinality: many-to-one\ntags:\n    - orders\n    - core\n";
    const CUSTOMER: &str = "entity: Customer\ndescription: A buyer.\nproperties:\n  customer_id:\n    type: string\n    key: true\n";
    const SHOP: &str = "name: shop\nformat: 5\n";

    #[test]
    fn describing_an_entity_changes_its_one_line_in_every_style() {
        for (style, order) in [("indented", ORDER_IN.to_string()), ("flush", ORDER_FLUSH.to_string()), ("four spaces", ORDER_FOUR.to_string()), ("crlf", ORDER_IN.replace('\n', "\r\n"))] {
            let (dir, ont) = scratch("describe", &[("ontology.yaml", SHOP), ("types/order.yaml", &order), ("types/customer.yaml", CUSTOMER)]);
            let p = plan(&ont, &json!({ "op": "set_type_description", "type": "Order", "text": "One checkout." })).unwrap();
            assert_eq!(line_diff(&order, &p.text), (strings(&["description: An order."]), strings(&["description: One checkout."])), "{}:\n{}", style, p.text);
            // a field described: one line added, at the field's indent
            let p = plan(&ont, &json!({ "op": "set_property_description", "type": "Order", "property": "status", "text": "Where the order is." })).unwrap();
            let pad = if style == "four spaces" { "        " } else { "    " };
            assert_eq!(line_diff(&order, &p.text), (vec![], vec![format!("{}description: Where the order is.", pad)]), "{}:\n{}", style, p.text);
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn a_decision_is_added_as_lines_in_the_files_list_style() {
        let decided = json!({ "by": "Sam", "at": "2026-11-20", "statement": "Orders are counted when paid." });
        let no_list = "entity: Order\ndescription: An order.\nproperties:\n  order_id:\n    type: string\n    key: true\n";
        for (style, order, dash) in [("indented", ORDER_IN, "  "), ("flush", ORDER_FLUSH, ""), ("four spaces", ORDER_FOUR, "    "), ("no list yet", no_list, "  ")] {
            let (dir, ont) = scratch("decided", &[("ontology.yaml", SHOP), ("types/order.yaml", order), ("types/customer.yaml", CUSTOMER)]);
            let p = plan(&ont, &json!({ "op": "add_decision", "kind": "entity", "name": "Order", "decided": decided })).unwrap();
            let (removed, added) = line_diff(order, &p.text);
            assert!(removed.is_empty(), "{}: {:?}\n{}", style, removed, p.text);
            assert_eq!(added.first().map(String::as_str), Some("decided:"), "{}:\n{}", style, p.text);
            assert_eq!(added.get(1).cloned(), Some(format!("{}- by: Sam", dash)), "{}:\n{}", style, p.text);
            assert!(added[2..].iter().all(|l| l.starts_with(&format!("{}  ", dash))), "{}: {:?}", style, added);
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn a_note_added_to_a_site_changes_one_line() {
        // the issue's case (#63): sources/social.yaml after "add a note"
        let social = "connection: social\nkind: website\ndescription: The brand's page.\nurl: https://social.example\nnotes:\n  - The account switcher is the avatar, top right.\n";
        let flush = social.replace("\n  - ", "\n- ");
        let four = social.replace("\n  - ", "\n    - ");
        for (style, text, line) in [("indented", social.to_string(), "  - New posts start in Drafts."), ("flush", flush, "- New posts start in Drafts."), ("four spaces", four, "    - New posts start in Drafts."), ("crlf", social.replace('\n', "\r\n"), "  - New posts start in Drafts.")] {
            let (dir, ont) = scratch("note", &[("ontology.yaml", SHOP), ("sources/social.yaml", &text)]);
            let p = plan(&ont, &json!({ "op": "add_site_note", "connection": "social", "note": "New posts start in Drafts." })).unwrap();
            assert_eq!(line_diff(&text, &p.text), (vec![], strings(&[line])), "{}:\n{}", style, p.text);
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// Two entities in one file whose list line carries a comment, so an item can't be found as
    /// text and the whole file is written again from its mapping (the fallback).
    const ALL_IN: &str = "entities:   # every entity in one file\n  - entity: Order\n    description: An order.\n    properties:\n      order_id:\n        type: string\n        key: true\n    tags:\n      - orders\n      - core\n  - entity: Customer\n    description: A buyer.\n    properties:\n      customer_id:\n        type: string\n        key: true\n";

    #[test]
    fn the_whole_file_fallbacks_change_only_the_lines_they_mean_to() {
        let flush = "entities:   # every entity in one file\n- entity: Order\n  description: An order.\n  properties:\n    order_id:\n      type: string\n      key: true\n  tags:\n  - orders\n  - core\n- entity: Customer\n  description: A buyer.\n  properties:\n    customer_id:\n      type: string\n      key: true\n".to_string();
        // the flush copy: items flush with `entities:`, `tags:` items flush with `tags:`
        assert!(flush.contains("\n- entity: Customer\n  description: A buyer.\n") && flush.contains("\n  tags:\n  - orders\n"), "{}", flush);
        for (style, all) in [("indented", ALL_IN.to_string()), ("flush", flush.clone()), ("crlf", ALL_IN.replace('\n', "\r\n"))] {
            let (dir, ont) = scratch("fallback", &[("ontology.yaml", SHOP), ("types/all.yaml", &all)]);
            let pad = if style == "flush" { "  " } else { "    " };
            // edit_item's fallback (set_type_description), then set_owner's: the comment goes with
            // the whole-file write, and the one line the op means
            let p = plan(&ont, &json!({ "op": "set_type_description", "type": "Customer", "text": "Someone who buys." })).unwrap();
            assert_eq!(line_diff(&all, &p.text), (strings(&["entities:   # every entity in one file", &format!("{}description: A buyer.", pad)]), strings(&["entities:", &format!("{}description: Someone who buys.", pad)])), "{}:\n{}", style, p.text);
            let out = set_owner_mapping(&all, "entities", "entity", "Order", "Sales").unwrap();
            assert_eq!(line_diff(&all, &out), (strings(&["entities:   # every entity in one file"]), strings(&["entities:", &format!("{}owner: Sales", pad)])), "{}:\n{}", style, out);
            assert_eq!(out.contains("\r\n"), style == "crlf", "{}: {:?}", style, out);
            let _ = std::fs::remove_dir_all(&dir);
        }
        // set_source_line's fallback: a source in a list whose line carries a comment
        let sources = "sources:   # where the rows live\n  - connection: shop\n    kind: bigquery\n    description: The shop's warehouse.\n  - connection: social\n    kind: website\n    description: The brand's page.\n    url: https://social.example\n    notes:\n      - The switcher is top right.\n";
        let (dir, ont) = scratch("source-fallback", &[("ontology.yaml", SHOP), ("sources/all.yaml", sources)]);
        let p = plan(&ont, &json!({ "op": "set_source_info", "connection": "shop", "owner": "Data team" })).unwrap();
        assert_eq!(line_diff(sources, &p.text), (strings(&["sources:   # where the rows live"]), strings(&["sources:", "    owner: Data team"])), "{}", p.text);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_link_in_its_own_file_and_the_spaces_extra_keep_their_lists() {
        // set_relationship_description writes a link's own file whole
        let link = "relationship: placed_by\nfrom: Order\nto: Customer\ncardinality: many-to-one\ndescription: Who placed it.\ndecided:\n  - by: Sam\n    at: 2026-11-20\n    statement: The till says so.\n";
        let order = "entity: Order\nproperties:\n  order_id:\n    type: string\n    key: true\n";
        for (style, text) in [("indented", link.to_string()), ("flush", link.replace("\n  - ", "\n- ").replace("\n    ", "\n  "))] {
            let (dir, ont) = scratch("link", &[("ontology.yaml", SHOP), ("types/order.yaml", order), ("types/customer.yaml", CUSTOMER), ("relationships/placed_by.yaml", &text)]);
            let p = plan(&ont, &json!({ "op": "set_relationship_description", "type": "Order", "relationship": "placed_by", "text": "The customer who placed it." })).unwrap();
            assert_eq!(line_diff(&text, &p.text), (strings(&["description: Who placed it."]), strings(&["description: The customer who placed it."])), "{}:\n{}", style, p.text);
            let _ = std::fs::remove_dir_all(&dir);
        }
        // with_top_key writes the space's `extra:` block again: its list stays where it was
        let manifest = "name: shop\nformat: 5\nareas:\n  - name: Sales\n    description: Selling.\nextra:\n  channels:\n    - email\n    - shop\n";
        let (dir, ont) = scratch("extra", &[("ontology.yaml", manifest)]);
        let p = plan(&ont, &json!({ "op": "set_extra", "kind": "space", "name": "shop", "key": "region", "value": "east" })).unwrap();
        assert_eq!(line_diff(manifest, &p.text), (vec![], strings(&["  region: east"])), "{}", p.text);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_new_file_is_written_in_the_house_style() {
        let (dir, ont) = scratch("new-file", &[("ontology.yaml", SHOP), ("types/customer.yaml", CUSTOMER)]);
        let p = plan(&ont, &json!({ "op": "add_action", "name": "flag_customer", "description": "Flag a customer.", "requires_approval_from": "Ops lead", "tags": ["risk", "customers"] })).unwrap();
        assert!(p.text.contains("approvals:\n  - by: Ops lead\n"), "{}", p.text);
        assert!(p.text.contains("tags:\n  - risk\n  - customers\n"), "{}", p.text);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Every YAML file under a folder, by path.
    fn yaml_files(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                yaml_files(&p, out);
            } else if matches!(p.extension().and_then(|x| x.to_str()), Some("yaml" | "yml")) {
                out.push(p);
            }
        }
    }

    #[test]
    fn every_shipped_file_written_again_reads_the_same_and_keeps_every_list_line_where_it_was() {
        // the strongest check that the writer matches the house style: each example and pack file,
        // parsed and written again, reads back the same and every `- ` line keeps its indent
        // (quoting and block scalars may change: serde writes those its own way)
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut files = Vec::new();
        yaml_files(&root.join("examples"), &mut files);
        yaml_files(&root.join("packs"), &mut files);
        files.sort();
        assert!(files.len() > 250, "{} files", files.len());
        let mut lists = 0;
        for f in &files {
            let text = std::fs::read_to_string(f).unwrap();
            let Ok(v) = serde_yaml::from_str::<Yaml>(&text) else { continue };
            let out = write_yaml(&text, &v).unwrap();
            assert_eq!(parse(&out), v, "{} reads differently:\n{}", f.display(), out);
            // every list item the file had is still there, at its column, in order; a flow list
            // (`tags: [a, b]`) comes out as a block list, whose items are new lines
            let (was, now) = (list_lines(&text), list_lines(&out));
            let mut it = now.iter();
            for w in &was {
                assert!(it.any(|n| n == w), "{}: the item {:?} moved:\n{}", f.display(), w, out);
            }
            lists += was.len();
        }
        assert!(lists > 1000, "only {} list lines checked", lists);
    }

    /// 0.4.34: JSON an AI sent as a YAML file's text is written as YAML; YAML is never rewritten.
    #[test]
    fn json_sent_for_a_yaml_file_is_written_as_yaml_and_yaml_is_kept_as_sent() {
        // a new file: the kind first, then its area and description, then the rest as sent, in the house style
        let sent = r#"{"description": "Who acme buys from.", "properties": {"supplier_id": {"type": "string", "key": true}, "verified": {"type": "boolean"}}, "entity": "Supplier", "area": "Buying"}"#;
        let y = json_as_yaml("types/supplier.yaml", sent, None).unwrap();
        assert_eq!(y, "entity: Supplier\narea: Buying\ndescription: Who acme buys from.\nproperties:\n  supplier_id:\n    type: string\n    key: true\n  verified:\n    type: boolean\n");
        assert_eq!(parse(&y), serde_yaml::from_str::<Yaml>(sent).unwrap(), "the same value");
        // a list file: each guardrail with its id first
        let rules = r#"{"constraints": [{"name": "verified", "applies_to": "Supplier", "rule": "verified == true", "id": "SUP-002", "severity": "block"}]}"#;
        assert!(json_as_yaml("constraints/supplier.yaml", rules, Some("")).unwrap().starts_with("constraints:\n  - id: SUP-002\n    name: verified\n"));
        // an existing file: its keys keep their order, at the top and inside each field it had; new keys come after,
        // in the order sent; four spaces stay four spaces
        let old = "entity: Supplier\ndescription: Who acme buys from.\nproperties:\n    supplier_id:\n        type: string\n        key: true\n    name:\n        type: string\nowner: Dana\n";
        let sent = r#"{"owner": "Dana", "properties": {"name": {"description": "As on the invoice.", "type": "string"}, "supplier_id": {"key": true, "type": "string"}, "country": {"type": "string"}}, "area": "Buying", "description": "Who acme buys from.", "entity": "Supplier"}"#;
        let y = json_as_yaml("types/supplier.yml", sent, Some(old)).unwrap();
        assert_eq!(y, "entity: Supplier\ndescription: Who acme buys from.\nproperties:\n    supplier_id:\n        type: string\n        key: true\n    name:\n        type: string\n        description: As on the invoice.\n    country:\n        type: string\nowner: Dana\narea: Buying\n");
        // a list item keeps its keys' order by its id, wherever it is in the list now
        let old = "constraints:\n  - id: SUP-001\n    applies_to: Supplier\n    rule: name != \"\"\n    severity: block\n";
        let sent = r#"{"constraints": [{"severity": "block", "rule": "verified == true", "id": "SUP-002", "applies_to": "Supplier"}, {"rule": "name != \"\"", "severity": "block", "applies_to": "Supplier", "id": "SUP-001"}]}"#;
        let y = json_as_yaml("constraints/supplier.yaml", sent, Some(old)).unwrap();
        let v = parse(&y);
        let keys = |i: usize| v["constraints"][i].as_mapping().unwrap().keys().map(|k| k.as_str().unwrap().to_string()).collect::<Vec<_>>();
        assert_eq!(keys(0), ["severity", "rule", "id", "applies_to"], "a new item as sent: {}", y);
        assert_eq!(keys(1), ["id", "applies_to", "rule", "severity"], "an item it had, in its order: {}", y);
        // YAML is never rewritten, flow style included; nor what isn't a YAML file, nor Lorefile's own files
        for (path, text) in [("types/supplier.yaml", "# who we buy from\nentity: Supplier\n"), ("types/supplier.yaml", "{entity: Supplier, description: Who acme buys from.}"), ("types/supplier.yaml", "{\"entity\": \"Supplier\""), ("data/supplier.json", "{\"entity\": \"Supplier\"}"), ("trust.yaml", "{\"types\": {}}"), ("people.yaml", "{\"people\": []}")] {
            assert_eq!(json_as_yaml(path, text, None), None, "{} {}", path, text);
        }
        // spaces before it are fine
        assert!(json_as_yaml("glossary.yaml", "  \n {\"terms\": [{\"means\": \"Supplier\", \"term\": \"vendor\"}]}", None).unwrap().starts_with("terms:\n  - term: vendor\n    means: Supplier\n"));
    }

    /// The 0.4.34 review (security S1, engineering 8): JSON sent over a file with a long list is put in the file's order
    /// in time in step with the list, not its square; each item still goes by its id.
    #[test]
    fn a_long_list_sent_as_json_is_ordered_in_step_with_its_length() {
        let n = 20_000;
        let was: Vec<Yaml> = (0..n).map(|i| serde_yaml::from_str(&format!("{{ id: R-{}, applies_to: Part, rule: \"qty > {}\", severity: block }}", i, i)).unwrap()).collect();
        let now: Vec<Yaml> = (0..n).rev().map(|i| serde_yaml::from_str(&format!("{{ severity: block, rule: \"qty > {}\", applies_to: Part, id: R-{} }}", i, i)).unwrap()).collect();
        let started = std::time::Instant::now();
        let out = ordered_like(&Yaml::Sequence(was), Yaml::Sequence(now));
        assert!(started.elapsed() < std::time::Duration::from_secs(5), "{:?} for {} items over {}", started.elapsed(), n, n);
        let items = out.as_sequence().unwrap();
        assert_eq!(items.len(), n);
        let keys = |i: usize| items[i].as_mapping().unwrap().keys().map(|k| k.as_str().unwrap().to_string()).collect::<Vec<_>>();
        assert_eq!((keys(0), keys(n - 1)), (vec!["id".to_string(), "applies_to".into(), "rule".into(), "severity".into()], vec!["id".to_string(), "applies_to".into(), "rule".into(), "severity".into()]));
        assert_eq!(items[0]["id"], Yaml::from("R-19999"), "the order sent stays");
        // a mapping with many keys, too
        let w: Mapping = (0..n).map(|i| (Yaml::from(format!("k{}", i)), Yaml::from(i as u64))).collect();
        let m: Mapping = (0..n).rev().map(|i| (Yaml::from(format!("k{}", i)), Yaml::from(i as u64))).collect();
        let started = std::time::Instant::now();
        let out = ordered_like(&Yaml::Mapping(w), Yaml::Mapping(m));
        assert!(started.elapsed() < std::time::Duration::from_secs(5), "{:?}", started.elapsed());
        assert_eq!(out.as_mapping().unwrap().keys().next(), Some(&Yaml::from("k0")));
    }

    /// The 0.4.34 review (engineering 3): writing JSON as YAML costs no more than the JSON's own size allows. Nested past
    /// any definition, or with values whose indents would make it grow several times over, it is kept as sent.
    #[test]
    fn json_too_deep_or_growing_too_much_as_yaml_is_kept_as_sent() {
        let deep = format!("{}1{}", "{\"a\":".repeat(40), "}".repeat(40));
        assert_eq!(json_as_yaml("types/x.yaml", &deep, None), None);
        let ok = format!("{{\"entity\": \"X\", \"extra\": {}1{}}}", "{\"a\":".repeat(10), "}".repeat(10));
        assert!(json_as_yaml("types/x.yaml", &ok, None).is_some(), "a dozen levels is fine");
        // tiny values deep down: their indents would be most of the text
        let wide = format!("{{\"entity\": \"X\", \"extra\": {}[{}]{}}}", "{\"a\":".repeat(12), vec!["1"; 40_000].join(","), "}".repeat(12));
        let started = std::time::Instant::now();
        assert_eq!(json_as_yaml("types/x.yaml", &wide, None), None);
        assert!(started.elapsed() < std::time::Duration::from_secs(2), "{:?}", started.elapsed());
        // a real list of many rows still comes out as YAML
        let rows: Vec<String> = (0..5_000).map(|i| format!("{{\"part_id\": \"P-{}\", \"qty\": {}, \"name\": \"Part {}\"}}", i, i, i)).collect();
        let part = format!("{{\"entity\": \"Part\", \"properties\": {{\"part_id\": {{\"type\": \"string\", \"key\": true}}}}, \"instances\": [{}]}}", rows.join(", "));
        assert!(json_as_yaml("types/part.yaml", &part, None).is_some_and(|y| y.starts_with("entity: Part\n")));
    }
}
