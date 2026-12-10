//! Which guardrails an action's check runs, worked out from the definitions alone (screen-gaps
//! batch 2, airport decision 14): every rule on the action, on each input's entity, its parents
//! and its links (the set `constraints_for` finds for the entity), the rules of the kinds an
//! input's row may be, and the ones `checks` lists; less the ones it `skips`, each with a reason.
//!
//! `rules::check_action` runs this plan against rows. The page, MCP `describe` (`checked_by`,
//! an action's `checks`), `list(coverage=…)` and `validate` (W127, W128, E028) read it as it is.

use crate::ontology::{a_an, Kind, Ontology, Relationship};
use crate::schema::{ActionDef, Constraint};
use indexmap::IndexMap;
use serde::Serialize;
use serde_json::{json, Value as Json};
use std::collections::HashMap;

/// One reason an action's check runs a guardrail. A rule may have several.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Because {
    /// `action` (the rule is on the action itself), `input` (on an input's entity), `parent` (on
    /// a parent of an input's entity), `kind` (on a kind of an input's entity: it runs when the
    /// input's row is of that kind), `link` (on a link the action creates, or whose two ends are
    /// both its inputs), `listed` (named in `checks`).
    pub how: &'static str,
    /// The inputs it reads.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub inputs: Vec<String>,
    /// The same, in words: "`bag` is a Bag".
    pub words: String,
    /// It holds only for some calls: the input may be left out, may be another entity, or is of that
    /// kind only for some rows.
    #[serde(skip)]
    pub when: bool,
}

/// A guardrail an action's check runs (or would, before a skip).
#[derive(Debug, Clone)]
pub struct Planned<'a> {
    pub rule: &'a Constraint,
    pub because: Vec<Because>,
    /// Named in the action's `checks`.
    pub listed: bool,
}

impl Planned<'_> {
    /// Reached only through a kind of an input's entity: it runs when that input's row is one.
    pub fn conditional(&self) -> bool {
        !self.because.is_empty() && self.because.iter().all(|b| b.how == "kind")
    }

    /// Whether a check with `now` in this one's place runs the same guardrail on less: an input it read,
    /// or read every time, that it no longer does; fewer inputs or links in all; `checks` without it. An
    /// input under a new name counts as the same one, unless its old name is still an input (`stays`).
    pub fn runs_less_as(&self, now: &Planned<'_>, stays: impl Fn(&str) -> bool) -> bool {
        use std::collections::HashSet;
        fn inputs<'p>(p: &'p Planned<'_>, every: bool) -> HashSet<&'p str> {
            p.because.iter().filter(|b| matches!(b.how, "input" | "parent" | "kind") && !(every && b.when)).flat_map(|b| b.inputs.iter().map(String::as_str)).collect()
        }
        let links = |p: &Planned<'_>, every: bool| p.because.iter().filter(|b| b.how == "link" && !(every && b.when)).count();
        let less = [false, true].into_iter().any(|every| {
            let (was, is) = (inputs(self, every), inputs(now, every));
            is.len() < was.len() || was.iter().any(|i| stays(i) && !is.contains(i)) || links(now, every) < links(self, every)
        });
        less || (self.listed && !now.listed && inputs(now, true).len() + links(now, true) == 0 && !now.because.iter().any(|b| b.how == "action"))
    }

    /// "`bag` is a Bag; listed in `checks`"
    pub fn words(&self) -> String {
        self.because.iter().map(|b| b.words.clone()).collect::<Vec<_>>().join("; ")
    }
}

/// The two inputs a link's rule reads when no effect creates the link but both its ends are inputs.
#[derive(Debug, Clone)]
pub struct BothEnds<'a> {
    pub from: String,
    pub to: String,
    pub link: &'a Relationship,
}

/// What one action's check runs.
#[derive(Debug, Clone, Default)]
pub struct CheckPlan<'a> {
    /// What it runs, most severe first, then by id. A `conditional` one runs only when an
    /// input's row is of the kind it is on.
    pub runs: Vec<Planned<'a>>,
    /// What it would run but leaves out, with the reason the action gives.
    pub skipped: Vec<(Planned<'a>, String)>,
    /// Rules on its inputs' links that it does not run, and why: the link's other end is not an
    /// input, the action removes the link, or the rule can't say which link it guards (W125).
    /// Never run, so never "could not evaluate".
    pub not_run: Vec<(&'a Constraint, String)>,
    /// Rule id → the inputs that are its link's two ends, when no effect creates the link.
    pub both_ends: HashMap<String, BothEnds<'a>>,
}

impl<'a> CheckPlan<'a> {
    pub fn planned(&self, id: &str) -> Option<&Planned<'a>> {
        self.runs.iter().find(|p| p.rule.id == id)
    }
}

/// One action whose check runs a guardrail, or skips it.
#[derive(Debug, Clone, Serialize)]
pub struct CheckedBy {
    pub action: String,
    /// Why it runs it, in words (left out when it is skipped).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub because: String,
    /// Only when the input's row is of the rule's kind.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub when_kind: bool,
    /// The action skips it: the reason it gives.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skipped: Option<String>,
}

/// The coverage view's three lists (`list(coverage=…)`, the Guardrails screen's Coverage tab).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Coverage {
    /// Entities no guardrail is on: not their own, a parent's, or one on their links.
    NoRule,
    /// Actions whose check runs no guardrail at all.
    ChecksNothing,
    /// Guardrails no action's check runs (W127).
    Unreached,
}

impl Coverage {
    pub const WORDS: &'static str = "no_rule (entities), checks_nothing (actions) or unreached (guardrails)";

    pub fn parse(s: &str) -> Option<Coverage> {
        match s.trim().to_ascii_lowercase().replace(['-', ' '], "_").as_str() {
            "no_rule" | "no_rules" | "unguarded" => Some(Coverage::NoRule),
            "checks_nothing" | "no_checks" => Some(Coverage::ChecksNothing),
            "unreached" | "unchecked" | "no_action" => Some(Coverage::Unreached),
            _ => None,
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            Coverage::NoRule => "no_rule",
            Coverage::ChecksNothing => "checks_nothing",
            Coverage::Unreached => "unreached",
        }
    }

    /// The kind of thing this list holds: entity, action or guardrail.
    pub fn kind_word(self) -> &'static str {
        match self {
            Coverage::NoRule => "entity",
            Coverage::ChecksNothing => "action",
            Coverage::Unreached => "guardrail",
        }
    }
}

impl Ontology {
    /// The links a guardrail on a link guards: the one its `applies_to` names (`Supplier.supplies`,
    /// or a bare name only one entity declares). A bare name two entities declare can't say which
    /// (W125), so it guards none that a check can tell: it runs only where an action lists it, on
    /// the link that action makes.
    pub fn links_guarded(&self, c: &Constraint) -> Vec<&Relationship> {
        let rels = self.relationship(&c.applies_to);
        if rels.len() > 1 && !c.applies_to.contains('.') {
            Vec::new()
        } else {
            rels
        }
    }

    /// The guardrails that guard this one link (written on its bare name or on `From.name`).
    pub fn rules_on_link(&self, r: &Relationship) -> Vec<&Constraint> {
        let mut on: Vec<&Constraint> = self.rules_on(&r.name);
        for c in self.rules_on(&r.qualified()) {
            if !on.iter().any(|x| x.id == c.id) {
                on.push(c);
            }
        }
        on.into_iter().filter(|c| self.links_guarded(c).iter().any(|g| std::ptr::eq(*g, r))).collect()
    }

    /// The links an effect makes or removes, from its inputs' declared types: the one `link_for`
    /// finds, else every link of that name whose ends fit the inputs either way (the check then
    /// tells them apart through the rows' kinds).
    fn effect_links(&self, a: &ActionDef, rel: &str, from: &str, to: &str) -> Vec<&Relationship> {
        // an effect's ends are inputs of one entity each (E007 says so of an either-or input)
        let ty = |input: &str| a.input(input).and_then(|s| s.entities.first().cloned()).unwrap_or_default();
        let (ft, tt) = (ty(from), ty(to));
        let (ft, tt) = (ft.as_str(), tt.as_str());
        match self.link_for(rel, &[ft], &[tt]) {
            Ok(r) => vec![r],
            Err(all) => all.into_iter().filter(|r| (self.is_a(ft, &r.from) || self.is_a(&r.from, ft)) && (self.is_a(tt, &r.to) || self.is_a(&r.to, tt))).collect(),
        }
    }

    /// Every guardrail one action's check runs, why, what it skips and what it leaves out.
    pub fn check_plan<'a>(&'a self, a: &'a ActionDef) -> CheckPlan<'a> {
        let mut found: IndexMap<String, Planned<'a>> = IndexMap::new();
        fn add<'a>(found: &mut IndexMap<String, Planned<'a>>, c: &'a Constraint, b: Because) {
            let p = found.entry(c.id.clone()).or_insert_with(|| Planned { rule: c, because: Vec::new(), listed: false });
            if !p.because.contains(&b) {
                p.because.push(b);
            }
        }
        let mut plan = CheckPlan::default();
        // the rules on the action itself
        for c in self.rules_on(&a.name) {
            if self.kind_of(&c.applies_to) == Some(Kind::Action) {
                add(&mut found, c, Because { how: "action", inputs: Vec::new(), words: "it is on the action".into(), when: false });
            }
        }
        // each input's entity, its parents, the kinds its rows may be, and its links
        let mut link_rules: Vec<&'a Constraint> = Vec::new();
        for (input, ty) in a.input_entities() {
            let Some(t) = self.type_(&ty) else { continue };
            // an input that takes one of several entities, or may be left out: its rules run when
            // it is this one, or when it is given (format 4, item 9)
            let spec = a.input(&input).unwrap_or_default();
            let when = spec.is_either() || spec.optional;
            let is = if spec.is_either() {
                format!("when `{}` is {}", input, a_an(&t.name))
            } else if spec.optional {
                format!("when `{}` is given ({})", input, a_an(&t.name))
            } else {
                format!("`{}` is {}", input, a_an(&t.name))
            };
            for c in self.constraints_for(&t.name) {
                match self.kind_of(&c.applies_to) {
                    Some(Kind::Type) => {
                        let on = self.type_(&c.applies_to).map(|x| x.name.as_str()).unwrap_or("");
                        let words = if on == t.name { is.clone() } else { format!("{}, a kind of {}", is, on) };
                        add(&mut found, c, Because { how: if on == t.name { "input" } else { "parent" }, inputs: vec![input.clone()], words, when });
                    }
                    // a rule on a field set the input's entity includes (format 4)
                    Some(Kind::FieldSet) => {
                        add(&mut found, c, Because { how: "input", inputs: vec![input.clone()], words: format!("{}, which includes the fields of `{}`", is, c.applies_to), when });
                    }
                    Some(Kind::Relationship) if !link_rules.iter().any(|x| x.id == c.id) => link_rules.push(c),
                    _ => {}
                }
            }
            for k in self.all_kinds_of(&t.name) {
                for c in self.rules_on(&k) {
                    if self.kind_of(&c.applies_to) == Some(Kind::Type) {
                        add(&mut found, c, Because { how: "kind", inputs: vec![input.clone()], words: format!("when `{}` is {} (a kind of {})", input, a_an(&k), t.name), when: true });
                    }
                }
            }
        }
        // the links it creates: their rules read the two inputs the effect names
        for edge in a.effects.iter().filter_map(|e| e.create.as_ref()) {
            for r in self.effect_links(a, &edge.relationship, &edge.from, &edge.to) {
                let mut on: Vec<&'a Constraint> = self.rules_on(&r.name);
                on.extend(self.rules_on(&r.qualified()));
                for c in on {
                    if self.links_guarded(c).iter().any(|g| std::ptr::eq(*g, r)) {
                        add(&mut found, c, Because { how: "link", inputs: vec![edge.from.clone(), edge.to.clone()], words: format!("it creates the link `{}` (`{}` → `{}`)", r.qualified(), edge.from, edge.to), when: false });
                    }
                }
            }
        }
        // the rules on its inputs' other links: only when both ends are inputs, one each, and the
        // action does not remove the link. One whose other end is not an input is left out, never
        // run as "could not evaluate": nothing tells the check which row is at that end. The check
        // then runs it only when the two rows are linked, where the rows can say (`rules::linked`).
        for c in link_rules {
            if found.get(&c.id).map(|p| p.because.iter().any(|b| b.how == "link")).unwrap_or(false) {
                continue;
            }
            let guarded = self.links_guarded(c);
            if guarded.is_empty() {
                let all = self.relationship(&c.applies_to);
                plan.not_run.push((c, format!("it names `{}`, a link of {}, so the check can't tell which one it guards (W125)", c.applies_to, Ontology::link_owners_words(&all))));
                continue;
            }
            let mut why: Option<String> = None;
            for r in guarded {
                let removes = a.effects.iter().filter_map(|e| e.remove.as_ref()).any(|edge| self.effect_links(a, &edge.relationship, &edge.from, &edge.to).iter().any(|x| std::ptr::eq(*x, r)));
                if removes {
                    why = Some(format!("`{}` removes the link `{}`, and a rule on a link is about the link existing", a.name, r.qualified()));
                    continue;
                }
                let ends = |end: &str| -> Vec<String> {
                    let mut names: Vec<String> = a.input_entities().into_iter().filter(|(_, ty)| self.type_(ty).map(|t| self.is_a(&t.name, end)).unwrap_or(false)).map(|(n, _)| n).collect();
                    names.dedup();
                    names
                };
                let (froms, tos) = (ends(&r.from), ends(&r.to));
                if froms.len() == 1 && tos.len() == 1 && froms[0] != tos[0] {
                    let (f, t) = (froms[0].clone(), tos[0].clone());
                    add(&mut found, c, Because { how: "link", inputs: vec![f.clone(), t.clone()], words: format!("both ends of the link `{}` are its inputs (`{}` → `{}`), when their rows are linked", r.qualified(), f, t), when: true });
                    plan.both_ends.insert(c.id.clone(), BothEnds { from: f, to: t, link: r });
                    why = None;
                    break;
                }
                why = Some(if froms.is_empty() || tos.is_empty() {
                    let missing = if froms.is_empty() { &r.from } else { &r.to };
                    format!("it is on the link `{}` ({} → {}), and no input of `{}` is {}", r.qualified(), r.from, r.to, a.name, a_an(missing))
                } else {
                    format!("it is on the link `{}` ({} → {}), and more than one input of `{}` could be its ends", r.qualified(), r.from, r.to, a.name)
                });
            }
            if let Some(w) = why {
                plan.not_run.push((c, w));
            }
        }
        // what `checks` names
        for id in &a.checks {
            if let Some(c) = self.constraint(id) {
                add(&mut found, c, Because { how: "listed", inputs: Vec::new(), words: "listed in `checks`".into(), when: false });
                if let Some(p) = found.get_mut(&c.id) {
                    p.listed = true;
                }
                plan.not_run.retain(|(x, _)| x.id != c.id);
            }
        }
        // what it skips, with its reason; a skip without one is no skip (E028 says so), and a rule
        // `checks` also names still runs (W128 says so)
        let mut runs: Vec<Planned<'a>> = Vec::new();
        for (id, p) in found {
            match a.skips.iter().find(|s| s.id.eq_ignore_ascii_case(&id) && !s.reason.trim().is_empty()) {
                Some(s) if !p.listed => plan.skipped.push((p, s.reason.trim().to_string())),
                _ => runs.push(p),
            }
        }
        runs.sort_by(|x, y| y.rule.severity.cmp(&x.rule.severity).then(x.rule.id.cmp(&y.rule.id)));
        plan.skipped.sort_by(|x, y| x.0.rule.id.cmp(&y.0.rule.id));
        plan.runs = runs;
        plan
    }

    /// Every action's check, once: rule id → the actions that run it (or skip it). In the order
    /// of the actions' files.
    pub fn checked_by_all(&self) -> HashMap<String, Vec<CheckedBy>> {
        let mut out: HashMap<String, Vec<CheckedBy>> = HashMap::new();
        for a in self.actions.values() {
            let plan = self.check_plan(a);
            for p in &plan.runs {
                out.entry(p.rule.id.clone()).or_default().push(CheckedBy { action: a.name.clone(), because: p.words(), when_kind: p.conditional(), skipped: None });
            }
            for (p, why) in &plan.skipped {
                out.entry(p.rule.id.clone()).or_default().push(CheckedBy { action: a.name.clone(), because: String::new(), when_kind: false, skipped: Some(why.clone()) });
            }
        }
        out
    }

    /// The actions whose check runs one guardrail, and those that skip it.
    pub fn checked_by(&self, id: &str) -> Vec<CheckedBy> {
        let Some(c) = self.constraint(id) else { return Vec::new() };
        self.checked_by_all().remove(&c.id).unwrap_or_default()
    }

    /// `checked_by` in one sentence: "Checked by 2 actions: load_bag, offload_bag. Skipped by
    /// screen_bag: offloading happens before screening." or "Checked by none: …".
    pub fn checked_by_words(c: &Constraint, by: &[CheckedBy]) -> String {
        let runs: Vec<String> = by.iter().filter(|b| b.skipped.is_none()).map(|b| if b.when_kind { format!("{} (when the row is {})", b.action, a_an(&c.applies_to)) } else { b.action.clone() }).collect();
        let skips: Vec<String> = by.iter().filter_map(|b| b.skipped.as_ref().map(|w| format!("{} ({})", b.action, w))).collect();
        let mut s = match runs.len() {
            0 => format!("Checked by none: no action's check runs {}.", c.id),
            1 => format!("Checked by 1 action: {}.", runs[0]),
            n if n > 12 => format!("Checked by {} actions: {}, and {} more.", n, runs[..12].join(", "), n - 12),
            n => format!("Checked by {} actions: {}.", n, runs.join(", ")),
        };
        if !skips.is_empty() {
            s.push_str(&format!(" Skipped by {}.", skips.join("; ")));
        }
        s
    }

    /// The names on one coverage list, in the order of the files.
    pub fn coverage(&self, which: Coverage) -> Vec<String> {
        match which {
            Coverage::NoRule => self.types.keys().filter(|n| self.constraints_for(n).is_empty()).cloned().collect(),
            Coverage::ChecksNothing => self.actions.values().filter(|a| self.check_plan(a).runs.is_empty()).map(|a| a.name.clone()).collect(),
            Coverage::Unreached => {
                let by = self.checked_by_all();
                self.constraints.keys().filter(|id| !by.get(*id).map(|v| v.iter().any(|b| b.skipped.is_none())).unwrap_or(false)).cloned().collect()
            }
        }
    }

    /// An action's check for `describe`: every rule it runs and why, what it skips and why, and
    /// the rules on its inputs' links it leaves out. Each rule in brief (its id, sentence,
    /// severity, what it is on and its grade); `describe` of the rule, or `constraints_for` of
    /// the action, has the expression and the rationale.
    pub fn plan_json(&self, a: &ActionDef) -> Json {
        let plan = self.check_plan(a);
        let brief = |c: &Constraint| -> Json {
            let mut j = json!({ "id": c.id, "name": c.name, "severity": c.severity, "applies_to": c.applies_to });
            if self.graded.has_file {
                let st = self.grade_of(crate::trust::Kind::Guardrail, &c.id);
                j["grade"] = json!(st.word());
                // with who and when, as the page's lists carry it (its stamp)
                let mut g = st.to_json(crate::trust::Kind::Guardrail);
                g["kind"] = json!("guardrail");
                g["name"] = json!(c.id);
                j["graded"] = g;
            }
            j
        };
        let runs: Vec<Json> = plan
            .runs
            .iter()
            .map(|p| {
                let mut j = brief(p.rule);
                j["because"] = json!(p.words());
                j["how"] = json!(p.because.iter().map(|b| b.how).collect::<Vec<_>>());
                if p.listed {
                    j["listed"] = json!(true);
                }
                if p.conditional() {
                    j["when_kind"] = json!(true);
                }
                j
            })
            .collect();
        let skips: Vec<Json> = plan
            .skipped
            .iter()
            .map(|(p, why)| {
                let mut j = brief(p.rule);
                j["reason"] = json!(why);
                j["would_run_because"] = json!(p.words());
                j
            })
            .collect();
        let not_run: Vec<Json> = plan.not_run.iter().map(|(c, why)| json!({ "id": c.id, "name": c.name, "severity": c.severity, "applies_to": c.applies_to, "why": why })).collect();
        json!({ "checks": runs, "skips": skips, "not_run": not_run })
    }
}
