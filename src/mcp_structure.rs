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
        for (k, n) in &names {
            let Some(&(kind, ..)) = crate::promote::kind_word(k) else { return Server::text(format!("a move takes an entity, a word (term), a metric, an action, a guardrail or a function; not `{}` (nothing was written)", k), true) };
            if crate::structure::moves::find(&loaded.ont, kind, n).is_none() {
                return Server::text(format!("{} has no {} `{}` (nothing was written)", space, crate::structure::kind_words(kind), n), true);
            }
        }
        let person = self.mine.as_ref().map(|m| m.person.clone()).or_else(|| self.roles.as_ref().and_then(|r| r.person.clone()));
        let s = crate::structure::suggest::Suggestion {
            id: crate::structure::new_id("ai"),
            op: op.clone(),
            space: space.to_string(),
            to,
            new_space,
            names,
            reason: get("reason").unwrap_or_default(),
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
            "note": format!("Suggested: {}. It waits for {}; nothing changed. Accepting it puts it on that person's own branch (a new space is made then), and one Publish takes it to main.", s.words().split_once(": ").map(|(_, w)| w).unwrap_or(""), whom),
        });
        Server::text(Server::pretty(&answer), false)
    }
}
