//! `propose_patch`'s ops that change which space definitions live in (specs/2026-12-18-changing-spaces-on-your-branch.md,
//! Part 10): `move`, `merge_space` and `split_space`. Each always waits for a person, whatever the connection may
//! write, like `add_template`: it is kept at the workspace's level, and accepting it on the page puts it on the
//! accepter's own branch, which is when any new space is made. A child of `mcp`, so the hub's own reach and roles
//! decide who may ask.

use super::*;

impl Hub<'_> {
    /// One of the three ops, asked in `space` (what moves out, merges away or splits).
    pub(super) fn structure_op(&mut self, space: &str, args: &Json) -> Json {
        let op = args.get("op").and_then(|o| o.as_str()).unwrap_or("").to_string();
        let get = |k: &str| args.get(k).and_then(|v| v.as_str()).map(str::trim).filter(|v| !v.is_empty()).map(str::to_string);
        let names: Vec<(String, String)> = args.get("names").and_then(|n| n.as_array()).into_iter().flatten().filter_map(|x| Some((x.get("kind")?.as_str()?.trim().to_string(), x.get("name")?.as_str()?.trim().to_string()))).collect();
        if self.only.is_some() {
            return Server::text(format!("this connection serves {} only, and changing which space a definition lives in names another space (nothing was written)", space), true);
        }
        let other = match op.as_str() {
            "move" => get("to"),
            "merge_space" => get("into"),
            _ => None,
        };
        if op != "split_space" && other.is_none() {
            return Server::text(format!("{} needs `{}`: the space it goes {} (nothing was written)", op, if op == "move" { "to" } else { "into" }, if op == "move" { "to" } else { "into" }), true);
        }
        if op != "merge_space" && names.is_empty() {
            return Server::text(format!("{} needs `names`: [{{kind, name}}], the definitions it takes (nothing was written)", op), true);
        }
        let new_space = get("new_space").unwrap_or_default();
        if op == "split_space" && crate::spaces::slug(&new_space).is_empty() {
            return Server::text("split_space needs `new_space`: the new space's name (nothing was written)", true);
        }
        // the other space: one this caller reaches, where its person may suggest
        let (root, target, loaded) = {
            let mut r = self.reg();
            let root = r.root.clone();
            let target = other.as_deref().and_then(|o| r.resolve(Some(o)).ok()).filter(|id| self.may_reach(id)).and_then(|id| r.info(&id).cloned());
            (root, target, r.get(space).map_err(|e| format!("{:#}", e)))
        };
        let loaded = match loaded {
            Ok(l) => l,
            Err(e) => return Server::text(e, true),
        };
        let mut to = String::new();
        if let Some(o) = &other {
            let Some(t) = target.filter(|t| !t.builtin) else { return Server::text(format!("no space named '{}' (nothing was written)", o), true) };
            to = t.id.clone();
        }
        for id in [space, to.as_str()].into_iter().filter(|s| !s.is_empty()) {
            if let Some(no) = self.suggest_refusal(id) {
                return Server::text(no, true);
            }
        }
        // what a person's own AI saved is on their branch, which is what it moves from (0.4.38)
        let branch = self.mine.as_ref().and_then(|m| {
            let records = crate::structure::records::Folder::new(&root);
            let ws = crate::structure::Ws { root: &root, reg: self.reg, records: &records, saves: &crate::structure::Plain };
            crate::structure::View::of(&ws, space, &m.id).ok()
        });
        let ont = branch.as_ref().map(|v| &v.ont).unwrap_or(&loaded.ont);
        let sees_private = self.may_private && args.get("include_private").and_then(|v| v.as_bool()).unwrap_or(false);
        let set = crate::private::PrivateSet::of(ont);
        for (k, n) in &names {
            let kind = match crate::structure::moves::kind_of(k) {
                Ok(w) => w.0,
                Err(e) => return Server::text(format!("{} (nothing was written)", e), true),
            };
            // a private definition, to an AI that may not see private ones, is one that isn't there (security review, nit),
            // on main or on the branch
            let word = crate::structure::moves::private_kind(kind);
            let found = crate::structure::moves::find(ont, kind, n).filter(|(name, _)| sees_private || !(set.is_private(word, name) || loaded.private_set().is_private(word, name)));
            if found.is_none() {
                return Server::text(format!("{} has no {} `{}` (nothing was written)", space, crate::structure::kind_words(kind), n), true);
            }
        }
        let person = self.mine.as_ref().map(|m| m.person.clone()).or_else(|| self.roles.as_ref().and_then(|r| r.person.clone()));
        // checked now, as the page's preview checks it (S14): against main and the person's branch when there is one;
        // one that can't work says what it needs, and nothing is kept
        let mut look = String::new();
        if op == "move" {
            let records = crate::structure::records::Folder::new(&root);
            let ws = crate::structure::Ws { root: &root, reg: self.reg, records: &records, saves: &crate::structure::Plain };
            let draft = self.mine.as_ref().map(|m| m.id.clone()).or_else(|| person.as_deref().map(crate::branch::draft_id)).unwrap_or_else(|| "ai-check".into());
            let who_name = person.clone().unwrap_or_else(|| self.author());
            let roles = self.roles.clone();
            let role = move |id: &str| -> Option<crate::api::Role> { roles.as_ref().map_or(Some(crate::api::Role::Editor), |r| r.role_in(id)) };
            let who = crate::structure::moves::Who { draft: &draft, person: &who_name, by: &who_name, role: &role, private: self.may_private && args.get("include_private").and_then(|v| v.as_bool()).unwrap_or(false) };
            match crate::structure::moves::plan_move(&ws, &who, &names, space, &to, &Default::default()) {
                Ok(p) => look = p.cautions.iter().map(|c| format!(" {}. Tell the user.", c)).collect(),
                Err(e) => return Server::text(cant_go("move", &self.shown_to(&loaded, args, &e)), true),
            }
        }
        // a split too (0.4.31): planned into a blank space that is never made, as accepting it would
        if op == "split_space" {
            let records = crate::structure::records::Folder::new(&root);
            let ws = crate::structure::Ws { root: &root, reg: self.reg, records: &records, saves: &crate::structure::Plain };
            let draft = self.mine.as_ref().map(|m| m.id.clone()).or_else(|| person.as_deref().map(crate::branch::draft_id)).unwrap_or_else(|| "ai-check".into());
            let who_name = person.clone().unwrap_or_else(|| self.author());
            let roles = self.roles.clone();
            let role = move |id: &str| -> Option<crate::api::Role> { roles.as_ref().map_or(Some(crate::api::Role::Editor), |r| r.role_in(id)) };
            let who = crate::structure::moves::Who { draft: &draft, person: &who_name, by: &who_name, role: &role, private: self.may_private && args.get("include_private").and_then(|v| v.as_bool()).unwrap_or(false) };
            let as_base = args.get("as_base").and_then(|v| v.as_bool()).unwrap_or(false);
            if let Err(e) = crate::structure::moves::check_split(&ws, &who, &names, space, &new_space, as_base) {
                return Server::text(cant_go("split", &self.shown_to(&loaded, args, &e)), true);
            }
        }
        let s = crate::structure::suggest::Suggestion {
            id: crate::structure::new_id("ai"),
            op: op.clone(),
            space: space.to_string(),
            to,
            new_space,
            names,
            reason: get("reason").unwrap_or_default(),
            description: if op == "split_space" { get("description").unwrap_or_default() } else { String::new() },
            as_base: op == "split_space" && args.get("as_base").and_then(|v| v.as_bool()).unwrap_or(false),
            builds_on: Vec::new(),
            template: String::new(),
            internal: false,
            by: self.author(),
            person: person.clone(),
            at: crate::proposals::now(),
        };
        let records = crate::structure::records::Folder::new(&root);
        if let Err(e) = crate::structure::suggest::keep(&records, &s) {
            return Server::text(format!("{} (nothing was written)", e), true);
        }
        let whom = person.map(|p| format!("{} on the page", p)).unwrap_or_else(|| "a person on the page".into());
        let answer = json!({
            "suggested": s.id,
            "op": op,
            "waits_for": whom,
            "note": format!("Suggested: {}. It waits for {}; nothing changed. Accepting it puts it on that person's own branch{}, and one Publish takes it to main.{}{}", s.words().split_once(": ").map(|(_, w)| w).unwrap_or(""), whom, if op == "split_space" { " (the new space is made then)" } else { "" }, if s.as_base { format!(" {} will build on {} and read these through it; every space built on {} reads what it holds, and so does each of their customer keys.", s.space, s.new_space, s.new_space) } else { String::new() }, look),
        });
        Server::text(Server::pretty(&answer), false)
    }
}

impl Hub<'_> {
    /// `suggest_house_rule` (0.4.34): an AI's suggested house rule, kept for the workspace's owner, who adds it or sets
    /// it aside in Needs you. Never added by itself, whatever this connection may write.
    pub(super) fn suggest_house_rule(&mut self, args: &Json) -> Json {
        if self.customer || !self.may_suggest_somewhere() {
            return Server::text("This connection may only read: it can't suggest a house rule (nothing was written)", true);
        }
        let get = |k: &str| args.get(k).and_then(|v| v.as_str()).map(str::trim).unwrap_or("").to_string();
        let rule = get("rule");
        if rule.is_empty() {
            return Server::text("suggest_house_rule needs `rule`: the rule in one line, 300 characters at most (nothing was written)", true);
        }
        let root = self.reg().root.clone();
        let person = self.mine.as_ref().map(|m| m.person.clone()).or_else(|| self.roles.as_ref().and_then(|r| r.person.clone()));
        // the space the AI was working in, for the owner's context, and the definitions there the rule names: what it
        // says of them may belong on them (the 0.4.34 ontology review, 1)
        let want = Some(get("space")).filter(|s| !s.is_empty());
        let space = self.pick(want.as_deref()).ok().filter(|id| self.reg().info(id).is_some_and(|s| !s.builtin));
        // a private name only to a caller who asked for private definitions and may read them, as every other answer
        // (the 0.4.34 security review, N3)
        let asked = args.get("include_private").is_some_and(|v| v.as_bool() == Some(true) || v.as_str().is_some_and(|s| s.trim().eq_ignore_ascii_case("true")));
        let names = space.as_deref().and_then(|id| self.reg().get(id).ok()).map(|l| names_in(&rule, &l.ont, asked && self.may_private)).unwrap_or_default();
        match crate::house_rules::suggest(&root, &rule, &get("reason"), &self.author(), person, space.clone(), names.clone()) {
            Ok(s) => {
                let mut answer = json!({
                    "suggested": s.id,
                    "rule": s.rule,
                    "waits_for": "the workspace's owner, in Needs you",
                    "note": "Suggested, not added yet: it waits for the workspace's owner in Needs you. Keep following it in this chat, and if part of it says what something means, save that part in its space too.",
                });
                if !names.is_empty() {
                    let them = names.join(", ");
                    answer["names"] = json!(names);
                    answer["also"] = json!(format!("It names {} in {}: if it says what {} means, which rows count, or what an action on it needs, save that there instead (set_type_description, set_filter, add_constraint, add_term), and keep the house rule to what is left.", them, space.as_deref().unwrap_or(""), them));
                }
                Server::text(Server::pretty(&answer), false)
            }
            Err(e) => Server::text(format!("{} (nothing was written)", e), true),
        }
    }
}

/// The entities and metrics of `ont` a rule names, as words (`Order`, `orders`, `revenue`): a private one only to a
/// caller who asked for private definitions and may read them (`shows_private`).
fn names_in(rule: &str, ont: &crate::ontology::Ontology, shows_private: bool) -> Vec<String> {
    let words: Vec<String> = rule.split(|c: char| !c.is_alphanumeric() && c != '_').filter(|w| !w.is_empty()).map(str::to_lowercase).collect();
    let says = |name: &str| {
        let n = name.to_lowercase();
        words.iter().any(|w| *w == n || w.strip_suffix('s') == Some(n.as_str()))
    };
    let private = crate::private::PrivateSet::of(ont);
    let entities = ont.types.keys().filter(|n| shows_private || !private.is_private(crate::private::Kind::Entity, n));
    let metrics = ont.metrics.keys().filter(|n| shows_private || !private.is_private(crate::private::Kind::Metric, n));
    let mut out: Vec<String> = entities.chain(metrics).filter(|n| says(n)).cloned().collect();
    out.sort();
    out.dedup();
    out.truncate(8);
    out
}

/// "This split can't go as it is: …" (0.4.31 reviews): what it needs moved with it is asked for only when that is why.
fn cant_go(what: &str, e: &str) -> String {
    let e = e.trim().trim_end_matches("(nothing was written)").trim().trim_end_matches('.');
    let again = if e.contains(" too") { format!(" Send the {} again with what it needs in `names`.", what) } else { String::new() };
    format!("This {} can't go as it is: {}.{} (nothing was kept)", what, e, again)
}

impl Hub<'_> {
    /// A check's words as this caller may read them (0.4.31 reviews): a private definition's name reads `(private)` to
    /// one who didn't ask with include_private or may not.
    fn shown_to(&self, loaded: &crate::spaces::Loaded, args: &Json, e: &str) -> String {
        let asked = args.get("include_private").and_then(|v| v.as_bool()).unwrap_or(false);
        if asked && self.may_private {
            e.to_string()
        } else {
            loaded.scrub().generated(e)
        }
    }
}
