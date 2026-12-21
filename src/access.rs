//! Who opens which space, and as what (specs/2026-12-18-access-per-space-in-workspace.md). One function,
//! [`Reach::open_as`], answers "may this caller open this space, and as what?" for every kind of caller: the
//! workspace's owner, one of the people on the page, a person's token or connection, and a caller an app's
//! own sign-in verified. Every place that lists, opens or writes a space asks it (Part 13).
//!
//! What a caller reaches is the lesser of two things in each space: the access it follows (the owner's, a
//! person's from `team.json` read on every request, or what an app passed) and what its token, connection or
//! sign-in was given (a level, and its own list of spaces, #78, which only narrows). A space it can't open is
//! one that isn't there: the same 404 sentence as an unknown space, checked before the space is looked up.
//! Nothing here is ever read from a space's own files (decision 15).

use crate::api::{Access, Role};
use crate::tokens::Level;

/// What a caller reaches, worked out once for a request from who it is.
#[derive(Debug, Clone, PartialEq)]
pub struct Reach {
    /// The access it follows: the owner's (every space, Owner), a person's, an app's caller's.
    pub access: Access,
    /// What its token, connection or sign-in was given; `None`: no cap (the owner, a person on the page).
    pub cap: Option<Level>,
    /// Its own list of spaces (#78), by id: it only narrows. `None`: no list of its own.
    pub list: Option<Vec<String>>,
    /// The person it is, by name, for the sentences; `None` for the owner and a caller of nobody's.
    pub person: Option<String>,
    /// The archived spaces (Part 14), by id: hidden from it, unless it `sees_archived`.
    pub archived: Vec<String>,
    /// The workspace's owner on the page: an archived space opens for it, read-only.
    pub sees_archived: bool,
    /// Why the workspace's list of spaces could not be read: the server answers with this rather than with what it
    /// reaches (one list, one meaning), and every space of the workspace stays closed to it meanwhile, unless it
    /// `sees_archived` (fail closed).
    pub archive_unread: Option<String>,
    /// Spaces made on somebody else's branch that it must not see (changing spaces on a branch, Part 2): they
    /// aren't there, to it, until that branch is published.
    pub hidden: Vec<String>,
}

/// The most a level lets do in any space: `read` reads, `propose` suggests, `direct` does what the role says.
pub fn cap_of(level: Level) -> Role {
    match level {
        Level::Read => Role::Reader,
        Level::Propose => Role::Suggester,
        Level::Direct => Role::Owner,
    }
}

impl Reach {
    /// The workspace's owner: every space, as Owner.
    pub fn owner() -> Reach {
        Reach { access: Access::every(Role::Owner), cap: None, list: None, person: None, archived: Vec::new(), sees_archived: true, archive_unread: None, hidden: Vec::new() }
    }

    /// One that follows `access`, capped by `cap`, narrowed by `list`, for `person`, with no space archived.
    pub fn of(access: Access, cap: Option<Level>, list: Option<Vec<String>>, person: Option<String>) -> Reach {
        Reach { access, cap, list, person, archived: Vec::new(), sees_archived: false, archive_unread: None, hidden: Vec::new() }
    }

    /// The same, with these spaces on somebody else's branch hidden (`crate::structure::hidden`).
    pub fn with_hidden(mut self, hidden: Vec<String>) -> Reach {
        self.hidden = hidden;
        self
    }

    /// The same, with the workspace's archived spaces (Part 14), or `Err` when their list can't be read.
    pub fn with_archived(mut self, archived: Result<Vec<String>, String>) -> Reach {
        match archived {
            Ok(a) => self.archived = a,
            Err(why) => self.archive_unread = Some(why),
        }
        self
    }

    /// Whether `id` is archived (Part 14).
    pub fn is_archived(&self, id: &str) -> bool {
        self.archived.iter().any(|a| a == id)
    }

    /// May this caller open the space `id`, and as what? `None`: it isn't there, to this caller.
    pub fn open_as(&self, id: &str) -> Option<Role> {
        if self.list.as_ref().is_some_and(|l| !l.iter().any(|s| s == id)) {
            return None;
        }
        if self.hidden.iter().any(|h| h == id) {
            return None;
        }
        // an archived space is hidden from everybody but the owner, who reads it (Part 14); a list that can't be
        // read hides every space of the workspace (never a shipped example) from everybody else
        if !self.sees_archived && (self.is_archived(id) || (self.archive_unread.is_some() && !id.starts_with('@'))) {
            return None;
        }
        if self.sees_archived && self.is_archived(id) {
            return self.access.role_in(id).map(|_| Role::Reader);
        }
        let role = self.access.role_in(id)?;
        Some(match self.cap {
            Some(level) => role.min(cap_of(level)),
            None => role,
        })
    }

    /// Whether some space may be closed to it: a person's list, a list of its own, or a space archived.
    pub fn limited(&self) -> bool {
        self.list.is_some() || self.access.spaces().is_some() || (!self.sees_archived && (self.archive_unread.is_some() || !self.archived.is_empty()))
    }

    /// The spaces of `ids` it opens, in their order.
    pub fn opens<'a>(&self, ids: impl IntoIterator<Item = &'a String>) -> Vec<String> {
        ids.into_iter().filter(|id| self.open_as(id).is_some()).cloned().collect()
    }

    /// Whether a list it reads names `id`: a space it opens, and never an archived one (the owner finds those
    /// under Archived).
    pub fn lists(&self, id: &str) -> bool {
        self.open_as(id).is_some() && !self.is_archived(id)
    }

    /// Whether it owns every space, as the workspace's owner does: Owner of every space, with no list of its own, and no
/// level below Direct (a viewer an app passes at Read or Propose is not told, reviews of 0.4.32). An
    /// app's own sign-in passes the workspace's owner so (0.4.32): what the owner alone is told on the page, such as
    /// which space is internal, is told to it too.
    pub fn owns_every_space(&self) -> bool {
        self.list.is_none() && self.access.every_role() == Some(Role::Owner) && self.cap.is_none_or(|l| l == Level::Direct)
    }

    /// Whether it may make a new space (decision 14): the workspace's owner, and a person set to every space as
    /// Editor or Owner; nobody limited to some spaces.
    pub fn may_make_space(&self) -> bool {
        self.list.is_none() && self.access.every_role().is_some_and(|r| r >= Role::Editor) && self.cap.is_none_or(|l| l == Level::Direct)
    }
}

/// What a person who may only read a space is told when they try to change it (Part 2).
pub fn reader_refusal(space: &str) -> String {
    format!("You can read {}. The workspace's owner or an Owner of {} can let you suggest or edit.", space, space)
}

/// What a person who may suggest in a space is told when they try more (Part 2).
pub fn suggester_refusal(space: &str) -> String {
    format!("You can suggest changes in {}, not make or accept them: edit on your branch and press Ask for review, and an Editor or an Owner of {} takes it in.", space, space)
}

/// What a promote is told when its person can't suggest in one of the two spaces (Part 7, decision 8).
pub fn promote_refusal(person: Option<&str>, space: &str) -> String {
    format!("{} can't suggest in {}, so this can't be promoted there. (nothing was written)", person.unwrap_or("This connection"), space)
}

/// What somebody with no space left sees (Part 13, watch 4).
pub const NO_SPACE_YET: &str = "You have no space here yet. Ask the workspace's owner to give you one.";

/// What a person limited to some spaces is told when they try to make a space (decision 14).
pub const NO_NEW_SPACE: &str = "You open some spaces only, so you can't make a new one here. The workspace's owner, or somebody who opens every space as an Editor, can.";

#[cfg(test)]
mod tests {
    use super::*;

    fn person(a: Access) -> Reach {
        Reach::of(a, None, None, Some("Priya".into()))
    }

    #[test]
    fn a_space_outside_the_list_is_not_there_and_a_level_caps_the_role() {
        let priya = person(Access::only([("acme-base", Role::Reader), ("client-globex", Role::Suggester)]));
        assert_eq!(priya.open_as("acme-base"), Some(Role::Reader));
        assert_eq!(priya.open_as("client-globex"), Some(Role::Suggester));
        assert_eq!(priya.open_as("client-northwind"), None);
        assert_eq!(priya.open_as("@supply-chain"), None, "a person with a list doesn't see the shipped examples (#78)");
        // her ChatGPT set to read: reads in both
        let chat = Reach { cap: Some(Level::Read), ..priya.clone() };
        assert_eq!((chat.open_as("acme-base"), chat.open_as("client-globex")), (Some(Role::Reader), Some(Role::Reader)));
        // a connection's own list only narrows: it never opens a space its person can't
        let narrow = Reach { list: Some(vec!["client-globex".into(), "client-northwind".into()]), cap: Some(Level::Propose), ..priya.clone() };
        assert_eq!((narrow.open_as("acme-base"), narrow.open_as("client-globex"), narrow.open_as("client-northwind")), (None, Some(Role::Suggester), None));
        // every space, and new ones
        let kit = person(Access::every(Role::Reader));
        assert_eq!((kit.open_as("anything-new"), kit.open_as("@supply-chain")), (Some(Role::Reader), Some(Role::Reader)));
        assert!(Reach::owner().open_as("x") == Some(Role::Owner) && !Reach::owner().limited() && priya.limited());
    }

    #[test]
    fn an_archived_space_is_hidden_from_everybody_but_the_owner_who_reads_it() {
        let gone = || Ok(vec!["client-old".to_string()]);
        let kit = person(Access::every(Role::Editor)).with_archived(gone());
        assert_eq!((kit.open_as("client-old"), kit.open_as("acme-dev")), (None, Some(Role::Editor)));
        assert!(kit.limited() && !kit.lists("client-old"));
        let owner = Reach::owner().with_archived(gone());
        assert_eq!(owner.open_as("client-old"), Some(Role::Reader), "read-only for the owner");
        assert!(!owner.lists("client-old"), "listed under Archived only");
        // a list that can't be read hides every space but the shipped examples from everybody but the owner
        let unread = person(Access::every(Role::Editor)).with_archived(Err("broken".into()));
        assert_eq!((unread.open_as("acme-dev"), unread.open_as("@supply-chain")), (None, Some(Role::Editor)));
        assert_eq!(Reach::owner().with_archived(Err("broken".into())).open_as("acme-dev"), Some(Role::Owner));
    }

    #[test]
    fn only_the_owner_and_every_space_editors_make_a_space() {
        assert!(Reach::owner().may_make_space());
        assert!(person(Access::every(Role::Editor)).may_make_space());
        assert!(person(Access::every(Role::Owner)).may_make_space());
        assert!(!person(Access::every(Role::Suggester)).may_make_space());
        assert!(!person(Access::only([("acme-dev", Role::Owner)])).may_make_space());
        assert!(!Reach { cap: Some(Level::Propose), ..person(Access::every(Role::Editor)) }.may_make_space());
    }

    #[test]
    fn the_file_keeps_an_object_per_space_and_refuses_what_it_doesnt_know() {
        let a = Access::only([("acme-dev", Role::Editor)]);
        let text = serde_json::to_string(&a).unwrap();
        assert_eq!(text, r#"{"spaces":{"acme-dev":{"role":"editor"}}}"#);
        assert_eq!(serde_json::from_str::<Access>(&text).unwrap(), a);
        assert_eq!(serde_json::to_string(&Access::every(Role::Reader)).unwrap(), r#"{"every":{"role":"reader"}}"#);
        for bad in [
            r#"{"spaces":{"acme-dev":"editor"}}"#,
            r#"{"spaces":{"acme-dev":{"role":"editor","areas":{}}}}"#,
            r#"{"spaces":{"acme-dev":{"role":"admin"}}}"#,
            r#"{"every":{"role":"reader"},"spaces":{}}"#,
            r#"{}"#,
            r#"{"every":{"role":"reader"},"groups":[]}"#,
        ] {
            assert!(serde_json::from_str::<Access>(bad).is_err(), "{}", bad);
        }
    }
}
