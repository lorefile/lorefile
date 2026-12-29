//! `make_space` (0.4.38, experimental; specs/2026-12-29-spaces-pr-view-and-advice.md, item 1): an AI makes a new space
//! when the person it acts for may make one themselves, and leaves a suggestion for a person when they may not. Nothing
//! else on the person's branch is touched or published. A child of `mcp`, so the hub's own reach and roles decide.

use super::*;

/// Whether this caller may make a space, as the server works it out for one request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MayMake {
    /// Now, in the name of whoever it acts for.
    Now,
    /// It leaves a suggestion for a person: why, in words.
    Suggest(String),
    /// Not at all: why, in words. The tool is not offered.
    No(String),
}

/// What a server adds to a new space (HTTP only): who still lists its id, who opens it, and telling the open pages.
pub trait SpaceHost {
    /// Why the id can't be taken as it is (somebody's list, key or connection still names it), or `None`.
    fn listed(&self, id: &str) -> Option<String>;
    /// Who can open it, in words.
    fn opens(&self, id: &str) -> String;
    /// It is made: the open pages read the list of spaces again.
    fn made(&self, id: &str);
}

/// What a caller may do about the workspace itself (0.4.38).
pub struct AboutSpaces<'r> {
    pub may_make: MayMake,
    /// The workspace's owner, or an AI that acts for them: told which space is internal and which customer keys read one.
    pub owner: bool,
    pub host: Option<&'r dyn SpaceHost>,
}

impl AboutSpaces<'_> {
    /// Over stdio and in tests: a person's own folder. It makes a space where it may write (`--allow-edit`).
    pub fn local(edit: EditConfig) -> AboutSpaces<'static> {
        AboutSpaces { may_make: if edit.allow { MayMake::Now } else { MayMake::Suggest("this server was started without --allow-edit".into()) }, owner: true, host: None }
    }

    /// One space only (`--space`, a customer key, a library session): none is made here.
    pub fn none() -> AboutSpaces<'static> {
        AboutSpaces { may_make: MayMake::No(ONE_SPACE_ONLY.into()), owner: false, host: None }
    }
}

/// What a connection that serves one space is told.
pub const ONE_SPACE_ONLY: &str = "This connection serves one space, so no other is made here. A person makes one on the page (New space)";

/// The `make_space` tool as a client sees it.
pub fn make_space_tool(may: &MayMake) -> Json {
    let how = match may {
        MayMake::Now => "It is made at once: it needs no publish, and nothing else you saved is touched or published.",
        _ => "This connection may only suggest one: it waits for a person, who makes it on the page.",
    };
    let mut t = json!({
        "name": "make_space",
        "description": format!("[experimental] Make a new space: one ontology for one more customer, brand or business unit. Call it when the user sets up a business that has no space here yet, before you save anything about it; never put two customers in one space. {} The answer says who can open it, whether it is internal, which customer keys could read it, and the questions to ask the user first. Then send its name as `space` in every call about it.", how),
        "inputSchema": {
            "type": "object",
            "required": ["name"],
            "properties": {
                "name": { "type": "string", "maxLength": 60, "description": "The new space's name, as the others here are named: \"client-globex\" beside \"client-initech\". Letters, digits and dashes; it becomes the id you send as `space`" },
                "description": { "type": "string", "maxLength": 400, "description": "One or two sentences: whose business this is and what the space is for, in the user's words. Everybody who opens the space reads it, a customer too: no names of people, and nothing from the user's own notes" },
                "builds_on": { "type": "array", "items": { "type": "string" }, "description": "The spaces here it builds on, by id: a shared base whose entities, words and rules it should have. `spaces` says what the others build on; a customer's space builds on the same base as the other customers' do, whatever business each is in. [] for none" },
                "template": { "type": "string", "description": "A business template to start from (`list_templates`), only when the user picked one. Leave it out for a blank space" },
                "internal": { "type": "boolean", "description": "true for the business's own notes and work (contacts, call notes, approvals), which no customer key may ever read. Only the workspace's owner, or their own AI, may set it" },
                "reason": { "type": "string", "description": "Why, for the person who sees it" }
            }
        },
    });
    with_level(&mut t);
    t
}

/// What was asked for, read and checked: the same for a space made now and a suggested one.
struct Asked {
    name: String,
    id: String,
    description: String,
    bases: Vec<String>,
    template: String,
    internal: bool,
    reason: String,
}

/// The longest description a new space is made with, from an AI or the page.
pub const SPACE_ABOUT_MAX: usize = 400;

impl Hub<'_> {
    pub(super) fn make_space(&mut self, args: &Json) -> Json {
        let no = |why: &str| Server::text(format!("{} (nothing was made)", why.trim_end_matches('.')), true);
        let may = match (&self.about.may_make, self.only.is_some() || self.customer || self.reg().single) {
            (_, true) => return no(ONE_SPACE_ONLY),
            (MayMake::No(why), _) => return no(&why.clone()),
            (m, _) => m.clone(),
        };
        if !self.can_propose {
            return Server::text(self.read_only, true);
        }
        let asked = match self.asked_space(args) {
            Ok(a) => a,
            Err(e) => return no(&e),
        };
        match may {
            MayMake::Suggest(why) => self.suggest_space(asked, &why),
            _ => self.make_now(asked),
        }
    }

    fn asked_space(&self, args: &Json) -> Result<Asked, String> {
        let get = |k: &str| args.get(k).and_then(|v| v.as_str()).map(str::trim).unwrap_or("").to_string();
        let name = get("name");
        let id = crate::spaces::slug(&name);
        if name.is_empty() || !id.chars().next().is_some_and(|c| c.is_ascii_alphabetic()) {
            return Err("make_space needs `name`: the new space's name, starting with a letter, e.g. \"client-globex\"".into());
        }
        let description = get("description").split_whitespace().collect::<Vec<_>>().join(" ");
        if description.chars().count() > SPACE_ABOUT_MAX {
            return Err(format!("`description` is at most {} characters: whose business this is and what the space is for", SPACE_ABOUT_MAX));
        }
        let wants: Vec<String> = match args.get("builds_on") {
            Some(Json::String(s)) => s.split(',').map(|x| x.trim().to_string()).collect(),
            Some(Json::Array(a)) => a.iter().filter_map(|v| v.as_str().map(|s| s.trim().to_string())).collect(),
            _ => Vec::new(),
        };
        let mut r = self.reg();
        r.rescan();
        let mut bases: Vec<String> = Vec::new();
        for w in wants.iter().filter(|w| !w.is_empty()) {
            // one it can't open is one that isn't there, to it
            let found = r.resolve(Some(w)).ok().filter(|b| r.info(b).is_some_and(|s| !s.builtin) && self.may_open(b));
            let Some(b) = found else { return Err(format!("nothing to build on: no space named '{}' here. `spaces` lists them", w)) };
            if !bases.contains(&b) {
                bases.push(b);
            }
        }
        if r.spaces.contains_key(&id) || r.root.join(&id).exists() {
            let whose = if r.info(&id).is_some_and(|s| !s.builtin) && self.may_open(&id) { format!("send space: \"{}\" to work in it, or give the new one another name", id) } else { "give the new one another name".into() };
            return Err(format!("a space called '{}' already exists: {}", id, whose));
        }
        let template = get("template").trim_start_matches("template:").to_string();
        if !template.is_empty() && template != "blank" {
            crate::templates::parse_text(&format!("template:{}", template))?;
        }
        let internal = args.get("internal").is_some_and(|v| v.as_bool() == Some(true) || v.as_str().is_some_and(|s| s.trim().eq_ignore_ascii_case("true")));
        if internal && !self.about.owner {
            return Err("only the workspace's owner marks a space internal: leave `internal` out, and ask the owner to mark it (Settings › Workspace › Spaces)".into());
        }
        // nothing said about a base the others share: asked before it is made, as nobody adds one by accident later
        if bases.is_empty() && !internal && template.is_empty() && args.get("builds_on").is_none_or(Json::is_null) {
            if let Some((base, by)) = self.shared_base(&r) {
                return Err(format!("say what it builds on. {by} here builds on {base}, which holds what your customers' spaces share, whatever business each is in: send builds_on: [\"{base}\"] for one more customer, or builds_on: [] when it shares nothing with them"));
            }
        }
        Ok(Asked { name, id, description, bases, template: if template == "blank" { String::new() } else { template }, internal, reason: get("reason") })
    }

    /// Whether this caller opens the space `id`.
    pub(super) fn may_open(&self, id: &str) -> bool {
        self.may_reach(id) && self.roles.as_ref().is_none_or(|r| r.role_in(id).is_some())
    }

    fn make_now(&mut self, a: Asked) -> Json {
        let no = |why: &str| Server::text(format!("{} (nothing was made)", why.trim_end_matches('.')), true);
        // an id somebody's list, key or connection still names would open for them at once: said, never made quietly
        if let Some(why) = self.about.host.and_then(|h| h.listed(&a.id)) {
            return no(&why);
        }
        let by = self.author();
        let from = if a.template.is_empty() { String::new() } else { format!("template:{}", a.template) };
        // the folder is taken under the lock; writing it and starting its history happen without it
        let plan = self.reg().plan_space(&a.name, &from).map(|p| p.building_on(&a.bases).described(&a.description));
        let space = match plan.and_then(|p| p.make_by(&by)) {
            Ok(s) => s,
            Err(e) => return no(&e),
        };
        let (space, root) = {
            let mut r = self.reg();
            (r.add_space(space), r.root.clone())
        };
        crate::proposals::log(&space.dir, &by, &format!("created the space {}{}", space.id, if from.is_empty() { String::new() } else { format!(" from {}", from) }), "ontology.yaml");
        crate::events::emit(&space.dir, crate::events::saved(&by, &[("ontology.yaml".to_string(), None)], &format!("Created the space {}", space.id), None, &[]));
        // this session reads it from now on, whatever list it began with
        if let Some(l) = self.spaces.as_mut() {
            l.push(space.id.clone());
        }
        if let Some(r) = self.roles.as_mut() {
            let role = if self.mine.is_some() { crate::api::Role::Suggester } else { crate::api::Role::Owner };
            r.of.insert(space.id.clone(), role);
        }
        #[cfg(feature = "serve")]
        let marked = if a.internal { crate::workspace::set_internal(&root, &space.id, true, &by).err() } else { None };
        #[cfg(not(feature = "serve"))]
        let marked: Option<String> = a.internal.then(|| "this build has no internal mark".to_string());
        crate::advice::forget(&root, &space.id);
        if let Some(h) = self.about.host {
            h.made(&space.id);
        }
        let internal = a.internal && marked.is_none();
        let mut j = json!({ "made": space.id, "ok": true });
        if !a.bases.is_empty() {
            j["builds_on"] = json!(a.bases);
        }
        j["who_opens_it"] = json!(self.about.host.map(|h| h.opens(&space.id)).unwrap_or_else(|| "whoever reads this folder".into()));
        j["internal"] = json!(internal);
        if let Some(why) = marked {
            j["not_marked_internal"] = json!(why);
        }
        j["customer_keys"] = json!(self.keys_on(&root, &space.id, internal, &a.bases));
        let mut next = vec![format!("send space: \"{}\" in every call about it, from now on", space.id)];
        if let Some(m) = &self.mine {
            next.push(format!("what you save there goes to {}'s branch, as anywhere else", m.person));
        }
        next.push("ask the user the questions in `ask_first` in one message, with their ready answers, before you save anything there (say what they told you already as your answer to it, and let them correct it); keep what they say with propose_patch {op: \"setup_answers\", answers: {…}}".into());
        j["next"] = json!(next.join("; "));
        j["ask_first"] = self.first_questions(&space.id);
        if let Some(b) = &self.link_base {
            j["open_at"] = json!(format!("{}/s/{}/", b.trim_end_matches('/'), space.id));
        }
        Server::text(Server::pretty(&j), false)
    }

    /// The first questions of a space that is new, or not made yet: with the space of the business's own named, when this
    /// caller opens one.
    fn first_questions(&self, id: &str) -> Json {
        let one = self.only.is_some();
        let other = self.reg().user_spaces().iter().map(|s| s.id.clone()).find(|x| x != id && self.may_open(x));
        let near = other.and_then(|x| {
            // what is around any space it opens is around this one; that space itself is one of them
            let mut a = crate::advice::around(self.reg, if self.reg().info(id).is_some() { id } else { &x }, &|i| !one && self.may_open(i))?;
            a.owner = self.about.owner && !one;
            a.said = Default::default();
            Some(a)
        });
        near.map(|a| crate::advice::unanswered_in(&a)).unwrap_or_else(crate::advice::questions)
    }

    /// The base the caller's other spaces build on, and one of those: what a new customer's space usually shares too.
    fn shared_base(&self, r: &crate::spaces::Registry) -> Option<(String, String)> {
        let mut on: std::collections::BTreeMap<String, Vec<String>> = Default::default();
        for s in r.user_spaces().iter().filter(|s| self.may_open(&s.id)) {
            for b in crate::compose::base_dirs(&s.dir) {
                let beside = b.parent() == s.dir.parent();
                if let Some(id) = b.file_name().and_then(|n| n.to_str()).filter(|id| beside && r.info(id).is_some_and(|x| !x.builtin) && self.may_open(id)) {
                    on.entry(id.to_string()).or_default().push(s.id.clone());
                }
            }
        }
        on.into_iter().max_by_key(|(id, by)| (by.len(), std::cmp::Reverse(id.clone()))).map(|(id, by)| (id, by[0].clone()))
    }

    /// What is around a space for what to do next (`advice`): the other spaces this caller opens, never one it can't, and
    /// what people said about each. `None` for a customer key, a shipped example, and a caller that can't suggest here.
    pub(super) fn advice_around(&self, space: &str) -> Option<crate::advice::Around> {
        if self.customer || !self.can_propose || self.suggest_refusal(space).is_some() {
            return None;
        }
        let open = |id: &str| self.may_open(id);
        let one = self.only.is_some();
        let mut a = crate::advice::around(self.reg, space, &|id| !one && open(id))?;
        a.owner = self.about.owner && !one;
        a.may_make = self.about.may_make == MayMake::Now;
        a.draft = self.mine.as_ref().map(|m| (self.reg().root.clone(), m.id.clone()));
        Some(a)
    }

    /// `setup_answers` and `not_now` (0.4.38, experimental): what a person said a space is for, and a next step they
    /// set aside. Neither changes a definition: both are kept beside the space, at once. `None` for any other op.
    pub(super) fn advice_op(&mut self, space: &str, args: &Json) -> Option<Json> {
        let alone = args.get("ops").and_then(|o| o.as_array()).filter(|o| o.len() == 1).map(|o| o[0].clone());
        let a = alone.as_ref().unwrap_or(args);
        let op = a.get("op").and_then(|o| o.as_str()).filter(|o| matches!(*o, "setup_answers" | "not_now"))?.to_string();
        let no = |why: &str| Some(Server::text(format!("{} (nothing was kept)", why.trim_end_matches('.')), true));
        if self.customer || !self.can_propose {
            return no(self.read_only);
        }
        let root = self.reg().root.clone();
        let by = self.mine.as_ref().map(|m| m.person.clone()).unwrap_or_else(|| self.author());
        let kept = if op == "setup_answers" {
            crate::advice::read_answers(a.get("answers").unwrap_or(&Json::Null)).and_then(|v| crate::advice::answer(&root, space, &v, &by).map(|_| ()))
        } else {
            let id = a.get("id").and_then(|v| v.as_str()).map(str::trim).unwrap_or("");
            crate::advice::not_now(&root, space, id, a.get("back").and_then(|b| b.as_bool()) == Some(true), &by).map(|_| ())
        };
        if let Err(e) = kept {
            return no(&e);
        }
        if let Some(h) = self.about.host {
            h.made("");
        }
        let around = self.advice_around(space).map(|advice| crate::clash::Around { id: space.to_string(), no_fields: true, advice: Some(advice), ..Default::default() });
        let done = self.with_space_release(space, false, Some(space.to_string()), "needs_you", ReleaseAsk::default(), around, |srv| {
            let mut j = json!({ "ok": true, "kept": op, "note": "Kept beside the space: it changes no definition and needs no publish" });
            if let Some(a) = srv.around.as_ref().and_then(|a| a.advice.as_ref()) {
                let diags = crate::validate::validate(srv.ont).diags;
                let left = crate::advice::unanswered_in(a);
                if left.as_array().is_some_and(|l| !l.is_empty()) && crate::advice::asks(srv.ont, a) {
                    j["ask_first"] = left;
                }
                j["next_steps"] = Json::Array(crate::advice::steps(srv.ont, &diags, a, &[]).iter().take(crate::advice::STEPS).map(crate::advice::Step::json).collect());
            }
            Server::text(Server::pretty(&j), false)
        });
        Some(done.unwrap_or_else(|e| Server::text(e, true)))
    }

    /// The same two ops sent among others in one batch: kept, and taken out of it, so the rest is planned as usual. An `Err`
    /// is the refusal of one of them; nothing of the batch is saved then.
    pub(super) fn advice_among(&mut self, space: &str, args: &mut Json) -> Result<Vec<&'static str>, Json> {
        let mine = |o: &Json| ["setup_answers", "not_now"].into_iter().find(|n| o["op"].as_str() == Some(*n));
        let Some(ops) = args.get("ops").and_then(|o| o.as_array()).filter(|o| o.iter().any(|x| mine(x).is_some())).cloned() else { return Ok(Vec::new()) };
        let mut kept = Vec::new();
        for (name, op) in ops.iter().filter_map(|o| Some((mine(o)?, o))) {
            if let Some(said) = self.advice_op(space, op).filter(|s| s["isError"] == true) {
                return Err(said);
            }
            if !kept.contains(&name) {
                kept.push(name);
            }
        }
        args["ops"] = Json::Array(ops.into_iter().filter(|o| mine(o).is_none()).collect());
        Ok(kept)
    }

    /// Which customer keys could read a new space, in words: by name to its owner's AI, else who says.
    fn keys_on(&self, root: &std::path::Path, id: &str, internal: bool, bases: &[String]) -> String {
        if internal {
            return "none, ever: it is marked internal".into();
        }
        if !self.about.owner {
            return "no key reads it now; the workspace's owner decides which customer keys may".into();
        }
        #[cfg(feature = "serve")]
        {
            let marked = crate::workspace::internal(root).unwrap_or_default();
            if let Some(b) = bases.iter().find(|b| marked.contains(b)) {
                return format!("none: it builds on {}, which is internal, so a customer key for it stays paused", b);
            }
            let rows = crate::tokens::list(root).unwrap_or_default();
            let makers: Vec<String> = rows.iter().filter(|r| r.kind == Some("makes_keys") && r.spaces.as_ref().is_none_or(|s| s.iter().any(|x| x == id))).map(|r| format!("\"{}\"", r.name)).collect();
            if !makers.is_empty() {
                return format!("none reads it now, but the key-making key{} {} can make one that does: tell the user, and keep internal notes out of it", if makers.len() == 1 { "" } else { "s" }, makers.join(", "));
            }
        }
        let _ = (root, id, bases);
        "no customer key reads it".into()
    }

    /// A space this caller may not make itself: kept for a person, who makes it on the page.
    fn suggest_space(&mut self, a: Asked, why: &str) -> Json {
        #[cfg(feature = "serve")]
        {
            if !self.may_suggest_somewhere() {
                return Server::text(format!("{} (nothing was made)", self.read_only.trim_end_matches('.')), true);
            }
            let root = self.reg().root.clone();
            let person = self.mine.as_ref().map(|m| m.person.clone()).or_else(|| self.roles.as_ref().and_then(|r| r.person.clone()));
            let records = crate::structure::records::Folder::new(&root);
            // asked twice, it waits once
            let same = crate::structure::suggest::all(&records).into_iter().find(|s| s.op == "make_space" && crate::spaces::slug(&s.new_space) == a.id && s.person == person);
            let new = same.is_none();
            let s = same.unwrap_or_else(|| crate::structure::suggest::Suggestion {
                id: crate::structure::new_id("ai"),
                op: "make_space".into(),
                space: String::new(),
                to: String::new(),
                new_space: a.name.clone(),
                names: Vec::new(),
                reason: a.reason.clone(),
                description: a.description.clone(),
                as_base: false,
                builds_on: a.bases.clone(),
                template: a.template.clone(),
                internal: a.internal,
                by: self.author(),
                person: person.clone(),
                at: crate::proposals::now(),
            });
            if let Err(e) = if new { crate::structure::suggest::keep(&records, &s) } else { Ok(()) } {
                return Server::text(format!("{} (nothing was made)", e), true);
            }
            if let Some(h) = self.about.host {
                h.made("");
            }
            let mut j = json!({
                "suggested": s.id,
                "name": a.name,
                "waits_for": "a person who may make spaces, in Needs you on the page",
                "note": format!("Not made yet: {}. It waits for a person, who presses Make it on the page (Needs you). Don't save this customer's facts in another space meanwhile: ask the user to make it, then send space: \"{}\".", why, a.id),
                "ask_first": self.first_questions(&a.id),
            });
            if let Some(b) = &self.link_base {
                j["open_at"] = json!(format!("{}/#needs", b.trim_end_matches('/')));
            }
            Server::text(Server::pretty(&j), false)
        }
        #[cfg(not(feature = "serve"))]
        {
            let _ = a;
            Server::text(format!("Not made: {}. Start the server with --allow-edit, or make the folder yourself. (nothing was made)", why), true)
        }
    }
}
