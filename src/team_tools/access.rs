//! Who may use which tool of which entry (specs/2027-01-01-team-tools-open-source.md, Part 4), as plain functions.
//!
//! Everybody starts with nothing, the owner too. A line of an entry (`May`) gives one person, the owner, a group or an app
//! key some of its tools: a quick pick, kept as its word so it follows along when a tool is switched on, or a list picked by
//! hand, which never grows. A tool that takes an address (`address`) is in no quick pick: it can reach other places than the
//! MCP it belongs to, so it is ticked by hand or not at all. Of two lines that fit somebody, their own counts and the group's doesn't; of two groups, only
//! the tools both tick.

use super::{Door, Entry, Tool};
use crate::api::Role;
use serde_json::{json, Value};

/// Who a line is for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum To {
    /// Whoever holds the server's login, through the AI apps they allowed.
    Owner,
    /// One person, by the id the people's list keeps them under.
    Person(String),
    /// Everybody who opens this space (by its id) at this role or above.
    Group(String, Role),
    /// One app key, by the id made from its first secret's hash (`tokens::key_id`), never by its name.
    Key(String),
}

/// The longest id a line has.
const ID_MAX: usize = 255;

impl To {
    /// Whether a record can say it: one with a line for nobody isn't read back, and then the whole entry is nobody's.
    pub fn check(&self) -> Result<(), String> {
        let (what, id) = match self {
            To::Owner => return Ok(()),
            To::Person(id) => ("The person's id", id),
            To::Key(id) => ("The app key's id", id),
            To::Group(id, _) => ("The space's id", id),
        };
        match id {
            id if id.trim().is_empty() => Err(format!("{} is empty.", what)),
            id if id.len() > ID_MAX => Err(format!("{} is too long: {} characters at most.", what, ID_MAX)),
            id if id.trim() != id || id.chars().any(char::is_control) => Err(format!("{} has a space at one of its ends, or a character nobody sees.", what)),
            _ => Ok(()),
        }
    }
}

/// What a line gives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Gives {
    /// Every tool that only reads, but for one that takes an address; so too the next two.
    Read,
    /// Every tool that changes things, and none that reads.
    Write,
    All,
    /// Just these, by name.
    Only(Vec<String>),
}

/// One line: who, what, and who gave it when.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct May {
    pub to: To,
    pub gives: Gives,
    pub by: String,
    pub at: i64,
}

impl Gives {
    pub fn parse(v: &Value) -> Result<Gives, String> {
        match v {
            Value::String(s) if s == "read" => Ok(Gives::Read),
            Value::String(s) if s == "write" => Ok(Gives::Write),
            Value::String(s) if s == "all" => Ok(Gives::All),
            Value::Array(names) => names.iter().map(|n| n.as_str().map(str::to_string).ok_or_else(|| "a tool's name isn't text".to_string())).collect::<Result<_, _>>().map(Gives::Only),
            _ => Err("it gives something this Lorefile doesn't know".into()),
        }
    }

    /// What `--mcp <entry>=…` takes: `read`, or `only:find,count`.
    #[cfg_attr(not(feature = "cli"), allow(dead_code))]
    pub fn typed(text: &str) -> Result<Gives, String> {
        let names = |t: &str| t.split(',').map(|n| n.trim().to_string()).filter(|n| !n.is_empty()).collect::<Vec<_>>();
        match (text.trim(), text.trim().strip_prefix("only:").map(names)) {
            (_, Some(n)) if !n.is_empty() => Ok(Gives::Only(n)),
            ("read", _) => Ok(Gives::Read),
            ("write" | "all", _) => Err("this version only reads: say read, or only: and the tools' names, like only:find,count".into()),
            _ => Err("say read, or only: and the tools' names, like only:find,count".into()),
        }
    }

    pub fn json(&self) -> Value {
        match self {
            Gives::Read => json!("read"),
            Gives::Write => json!("write"),
            Gives::All => json!("all"),
            Gives::Only(names) => json!(names),
        }
    }

    /// Whether the tool would be ticked once it is on as it is known now.
    pub fn names(&self, t: &Tool) -> bool {
        match self {
            Gives::Read => t.reads() && !t.address,
            Gives::Write => !t.reads() && !t.address,
            Gives::All => !t.address,
            Gives::Only(names) => names.contains(&t.name),
        }
    }
}

impl May {
    pub fn parse(v: &Value) -> Result<May, String> {
        let text = |k: &str| v[k].as_str().filter(|s| !s.is_empty()).map(str::to_string);
        // exactly one of these: a line that could be read two ways is none of Lorefile's
        let to = match (v["owner"] == true, text("person"), text("key"), text("space")) {
            (true, None, None, None) => To::Owner,
            (false, Some(p), None, None) => To::Person(p),
            (false, None, Some(k), None) => To::Key(k),
            (false, None, None, Some(s)) => To::Group(s, text("role").and_then(|r| Role::parse(&r)).ok_or("a group has no role")?),
            _ => return Err("a line doesn't say who it is for".into()),
        };
        Ok(May { to, gives: Gives::parse(&v["gives"])?, by: text("by").unwrap_or_default(), at: v["at"].as_i64().unwrap_or(0) })
    }

    pub fn json(&self) -> Value {
        let mut v = match &self.to {
            To::Owner => json!({ "owner": true }),
            To::Person(p) => json!({ "person": p }),
            To::Key(k) => json!({ "key": k }),
            To::Group(s, r) => json!({ "space": s, "role": r.word() }),
        };
        (v["gives"], v["by"], v["at"]) = (self.gives.json(), json!(self.by), json!(self.at));
        v
    }
}

/// Who is calling: what the six checks need to know of them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Who {
    Owner,
    /// A person, by their id, and the role they have in each space they open now (`opens`). An archived space, or one that
    /// is gone, isn't among them.
    Person { id: String, opens: Vec<(String, Role)> },
    /// An app key. `production`: what it is for; None for a key from before, or one that is for neither yet.
    Key { id: String, production: Option<bool> },
}

/// The lines of an entry that count for somebody: their own one alone, else every group they are in.
fn lines<'a>(may: &'a [May], who: &Who) -> Vec<&'a May> {
    let own = |to: To| may.iter().filter(|m| m.to == to).collect::<Vec<_>>();
    match who {
        Who::Owner => own(To::Owner),
        Who::Key { id, .. } => own(To::Key(id.clone())),
        Who::Person { id, opens } => {
            let mine = own(To::Person(id.clone()));
            if !mine.is_empty() {
                return mine;
            }
            may.iter().filter(|m| matches!(&m.to, To::Group(space, least) if opens.iter().any(|(s, r)| s == space && r >= least))).collect()
        }
    }
}

/// Why somebody may use nothing at all of an entry. The caller is told none of it but that they can't use it; the log says
/// why.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Not {
    /// Its owner stopped it.
    Stopped,
    /// No line is for them, or it ticks nothing.
    NoLine,
    /// An app key that nobody said is for production, or not.
    KeyUnmarked,
    /// An app key for production, and an entry that isn't, or the other way round.
    OtherMark,
}

impl Not {
    pub fn said(self) -> &'static str {
        match self {
            Not::Stopped => "it is stopped",
            Not::NoLine => "not given to them",
            Not::KeyUnmarked => "the key isn't for production, or not, yet",
            Not::OtherMark => "not for this key",
        }
    }
}

/// The tools of an entry that are ticked for somebody, which may be ones that are off or changed: what a call of one is
/// told then. Checks 1, 3 and 5 of Part 4; `readable` adds check 2, and whether the AI app was allowed it is check 4.
pub fn given<'a>(e: &'a Entry, who: &Who) -> Result<Vec<&'a Tool>, Not> {
    if e.stopped {
        return Err(Not::Stopped);
    }
    if let Who::Key { production, .. } = who {
        match production {
            None => return Err(Not::KeyUnmarked),
            Some(p) if *p != e.production => return Err(Not::OtherMark),
            Some(_) => {}
        }
    }
    let lines = lines(&e.may, who);
    if lines.is_empty() {
        return Err(Not::NoLine);
    }
    // of two lines, only what both tick
    Ok(e.tools.iter().filter(|t| e.door(t.door).is_some() && lines.iter().all(|m| m.gives.names(t))).collect())
}

/// The reading tools somebody may use now, in the entry's own order. Empty: to them, the entry isn't there.
pub fn readable<'a>(e: &'a Entry, who: &Who) -> Vec<&'a Tool> {
    given(e, who).unwrap_or_default().into_iter().filter(|t| t.on && t.changed.is_none() && t.door == Door::Read && t.reads()).collect()
}

/// Who gets a tool when it is switched on, without the owner giving it to anybody then: the lines with a quick pick it fits,
/// and those it was picked for by hand before it was off.
pub fn follow<'a>(e: &'a Entry, t: &Tool) -> Vec<&'a May> {
    e.may.iter().filter(|m| m.gives.names(t)).collect()
}

/// Whether somebody could use a tool of the entry, once it is on, as `after` that they couldn't as `before`: also while its
/// owner has it stopped, or the tool is off. Of two groups only what both tick counts, so leaving one can give more.
pub fn gains(e: &Entry, before: &Who, after: &Who) -> bool {
    // as it is when everything of it runs: one that is off is only known to read once the owner says so as they switch it on
    let mut on = Entry { stopped: false, ..e.clone() };
    for t in on.tools.iter_mut().filter(|t| !t.on) {
        t.owner_checked = true;
        // (one that took an address, and doesn't any more)
        t.address = t.address && t.changed.as_ref().is_none_or(|c| super::address::taken(&c.args).is_some());
    }
    let had: Vec<&str> = given(&on, before).unwrap_or_default().iter().map(|t| t.name.as_str()).collect();
    given(&on, after).unwrap_or_default().iter().any(|t| !had.contains(&t.name.as_str()))
}

/// Whether a line for a group fits somebody as `after` that didn't as `before`, whatever it gives them now.
pub fn crosses(e: &Entry, before: &Who, after: &Who) -> bool {
    let fits = |m: &May, who: &Who| matches!((&m.to, who), (To::Group(space, least), Who::Person { opens, .. }) if opens.iter().any(|(s, r)| s == space && r >= least));
    e.may.iter().any(|m| fits(m, after) && !fits(m, before))
}

/// A group in words: `everybody who opens acme as Editor or above`.
pub fn group_words(space: &str, role: Role) -> String {
    match role {
        Role::Reader => format!("everybody who opens {}", space),
        Role::Owner => format!("every Owner of {}", space),
        Role::Editor => format!("everybody who opens {} as Editor or above", space),
        Role::Suggester => format!("everybody who opens {} as Suggester or above", space),
    }
}

/// Everybody of a space that is gone, for the log.
pub fn space_words(space: &str) -> String {
    format!("everybody who opened the {} from before", space)
}

/// Names as a sentence has them: `find`, `find and count`, `find, count and sum`.
pub fn and(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [one] => one.to_string(),
        [most @ .., last] => format!("{} and {}", most.join(", "), last),
    }
}

#[cfg(test)]
mod tests {
    use super::super::client::Says;
    use super::*;

    fn tool(name: &str, says: Says) -> Tool {
        Tool { name: name.into(), on: true, says, door: if says == Says::Changes { Door::Change } else { Door::Read }, owner_checked: says == Says::Nothing, ..Default::default() }
    }

    fn may(to: To, gives: Gives) -> May {
        May { to, gives, by: "the owner".into(), at: 1 }
    }

    fn only(names: &[&str]) -> Gives {
        Gives::Only(names.iter().map(|n| n.to_string()).collect())
    }

    /// An entry with four reading tools and two that change things (behind a changing door, as step 3 will have).
    fn entry(production: bool, may: Vec<May>) -> Entry {
        let tools = vec![tool("find", Says::Reads), tool("count", Says::Reads), tool("aggregate", Says::Reads), tool("explain", Says::Nothing), tool("update-many", Says::Changes), tool("delete-many", Says::Changes)];
        Entry { name: "acme-mongodb".into(), production, change: Some(Default::default()), tools, may, ..Default::default() }
    }

    /// What can reach other places is in no quick pick, and is somebody's only when it was ticked for them by name.
    #[test]
    fn a_tool_that_takes_an_address_is_in_no_quick_pick() {
        let named = |gives: Gives| {
            let mut e = entry(false, vec![may(To::Owner, gives)]);
            e.tools.extend([Tool { address: true, ..tool("connect", Says::Reads) }, Tool { address: true, ..tool("send-to", Says::Changes) }]);
            given(&e, &Who::Owner).unwrap().iter().filter(|t| t.address).map(|t| t.name.clone()).collect::<Vec<_>>()
        };
        for gives in [Gives::Read, Gives::Write, Gives::All, only(&["find"])] {
            assert!(named(gives.clone()).is_empty(), "{:?}", gives);
        }
        assert_eq!(named(only(&["connect", "find"])), ["connect"]);
        // who gets it when it is switched on: those who had it by hand, and nobody by Read
        let e = entry(false, vec![may(To::Owner, Gives::Read), may(To::Person("u-sam".into()), only(&["connect"]))]);
        let gets = |address: bool| follow(&e, &Tool { address, ..tool("connect", Says::Reads) }).iter().map(|m| m.to.clone()).collect::<Vec<_>>();
        assert_eq!((gets(true), gets(false)), (vec![To::Person("u-sam".into())], vec![To::Owner, To::Person("u-sam".into())]));
    }

    fn sam(opens: &[(&str, Role)]) -> Who {
        Who::Person { id: "u-sam".into(), opens: opens.iter().map(|(s, r)| (s.to_string(), *r)).collect() }
    }

    fn key(production: Option<bool>) -> Who {
        Who::Key { id: "k1".into(), production }
    }

    fn got(e: &Entry, who: &Who) -> Vec<String> {
        readable(e, who).iter().map(|t| t.name.clone()).collect()
    }

    const READS: [&str; 4] = ["find", "count", "aggregate", "explain"];

    /// Somebody in two groups has what both tick. Out of the one that ticks nothing they have more, which counts just the same
    /// while the entry is stopped, or the tool is off.
    #[test]
    fn what_is_stopped_or_off_is_a_gain_too() {
        let (acme, shop) = (("acme", Role::Reader), ("shop", Role::Reader));
        let lines = || vec![may(To::Group("acme".into(), Role::Reader), Gives::Read), may(To::Group("shop".into(), Role::Reader), only(&[]))];
        let out = |e: &Entry| gains(e, &sam(&[acme, shop]), &sam(&[acme]));
        let with = |t: Tool| Entry { tools: vec![t], ..entry(true, lines()) };
        assert!(out(&entry(true, lines())));
        assert!(out(&Entry { stopped: true, ..entry(true, lines()) }), "stopped");
        let off = |says: Says| Tool { on: false, owner_checked: false, ..tool("find", says) };
        assert!(out(&with(off(Says::Reads))) && out(&with(off(Says::Nothing))), "off");
        assert!(out(&with(Tool { changed: Some(Default::default()), ..off(Says::Reads) })), "changed, and waiting for the owner");
        // never by Read: one that changes things, or takes an address; unless it takes none any more
        assert!(!out(&with(off(Says::Changes))) && !out(&with(Tool { address: true, ..off(Says::Reads) })));
        assert!(out(&with(Tool { address: true, changed: Some(Default::default()), ..off(Says::Reads) })));
        // the other way round, and with nothing else, they have no more
        let e = Entry { stopped: true, ..entry(true, lines()) };
        assert!(!gains(&e, &sam(&[acme]), &sam(&[acme, shop])) && !gains(&e, &sam(&[acme, shop]), &sam(&[shop])) && !gains(&e, &sam(&[acme]), &sam(&[acme])));
    }

    #[test]
    fn a_line_says_who_it_is_for() {
        let long = "m".repeat(ID_MAX + 1);
        for id in ["", "  ", " m-7", "m-7\n", long.as_str()] {
            for to in [To::Person(id.into()), To::Key(id.into()), To::Group(id.into(), Role::Reader)] {
                assert!(to.check().is_err(), "{:?}", to);
            }
        }
        for to in [To::Owner, To::Person("m-7".into()), To::Person("Priya of Acme".into()), To::Key("k".repeat(ID_MAX))] {
            assert_eq!(to.check(), Ok(()));
        }
    }

    #[test]
    fn nobody_has_anything_until_a_line_says_so() {
        for who in [Who::Owner, sam(&[("acme", Role::Owner)]), key(Some(true)), key(Some(false)), key(None)] {
            for production in [true, false] {
                assert!(got(&entry(production, vec![]), &who).is_empty(), "{:?}", who);
            }
        }
        // each line is for who it names, and nobody else; the owner is in no group
        let all = [(To::Owner, 0), (To::Person("u-sam".into()), 1), (To::Group("acme".into(), Role::Reader), 1), (To::Key("k1".into()), 2)];
        for (to, for_whom) in all {
            let e = entry(true, vec![may(to.clone(), Gives::Read)]);
            for (i, who) in [Who::Owner, sam(&[("acme", Role::Owner)]), key(Some(true))].iter().enumerate() {
                assert_eq!(got(&e, who).len(), if i == for_whom { 4 } else { 0 }, "{:?} for {:?}", to, who);
            }
        }
        // another person, another key
        let e = entry(true, vec![may(To::Person("u-priya".into()), Gives::Read), may(To::Key("k2".into()), Gives::Read)]);
        assert!(got(&e, &sam(&[])).is_empty() && got(&e, &key(Some(true))).is_empty());
    }

    #[test]
    fn a_quick_pick_follows_along_and_a_list_never_grows() {
        let mut e = entry(true, vec![may(To::Owner, Gives::Read), may(To::Person("u-sam".into()), only(&["find", "gone-tool"])), may(To::Key("k1".into()), Gives::All)]);
        let (sam, key) = (sam(&[]), key(Some(true)));
        assert_eq!((got(&e, &Who::Owner), got(&e, &sam), got(&e, &key)), (READS.map(String::from).to_vec(), vec!["find".to_string()], READS.map(String::from).to_vec()));
        // switched on later
        e.tools.push(tool("list-collections", Says::Reads));
        assert_eq!((got(&e, &Who::Owner).len(), got(&e, &sam).len(), got(&e, &key).len()), (5, 1, 5));
        assert_eq!(follow(&e, &tool("sum", Says::Reads)).len(), 2, "said before it is switched on");
        assert_eq!(follow(&e, &tool("drop", Says::Changes)).len(), 1, "All alone");
        // one the list names that comes, and is on: the owner picked that name
        e.tools.push(tool("gone-tool", Says::Reads));
        assert_eq!(got(&e, &sam), ["find", "gone-tool"]);
        // off, or changed since: for nobody, ticked or not
        for broken in [Tool { on: false, ..tool("find", Says::Reads) }, Tool { changed: Some(Default::default()), ..tool("find", Says::Reads) }, Tool { on: false, changed: Some(Default::default()), ..tool("find", Says::Reads) }] {
            e.tools[0] = broken;
            for who in [&Who::Owner, &sam, &key] {
                assert!(!got(&e, who).contains(&"find".to_string()));
            }
        }
        // it reads no more: a reading call never runs it, whoever ticked it
        e.tools[0] = tool("find", Says::Changes);
        for who in [&Who::Owner, &sam, &key] {
            assert!(!got(&e, who).contains(&"find".to_string()));
        }
        // renamed: the list has the old name, and gives nothing
        e.tools[0] = tool("find-all", Says::Reads);
        assert_eq!(got(&e, &sam), ["gone-tool"]);
    }

    #[test]
    fn write_ticks_what_changes_things_and_none_that_reads() {
        let e = entry(false, vec![may(To::Owner, Gives::Write), may(To::Person("u-sam".into()), Gives::All), may(To::Key("k1".into()), only(&["update-many", "find"]))]);
        let ticked = |who: &Who| given(&e, who).unwrap().iter().map(|t| t.name.as_str()).collect::<Vec<_>>();
        assert_eq!(ticked(&Who::Owner), ["update-many", "delete-many"]);
        assert_eq!(ticked(&sam(&[])).len(), 6);
        assert_eq!(ticked(&key(Some(false))), ["find", "update-many"]);
        assert!(got(&e, &Who::Owner).is_empty(), "nothing to read with");
        // with no changing door nobody has a tool that changes things
        let e = Entry { change: None, ..e };
        assert_eq!(given(&e, &Who::Owner), Ok(vec![]));
        assert_eq!(given(&e, &sam(&[])).unwrap().len(), 4);
        // a tool that doesn't say, and that nobody checked, counts as changing
        let unsaid = Tool { owner_checked: false, ..tool("explain", Says::Nothing) };
        assert!(!Gives::Read.names(&unsaid) && Gives::Write.names(&unsaid));
    }

    #[test]
    fn a_persons_own_line_counts_and_of_two_groups_what_both_tick() {
        let editors = || may(To::Group("acme".into(), Role::Editor), Gives::Read);
        let hr = || may(To::Group("acme-hr".into(), Role::Reader), only(&["count", "aggregate"]));
        let none = may(To::Person("u-sam".into()), only(&[]));
        let opens = [("acme", Role::Editor), ("acme-hr", Role::Reader)];
        for (lines, opens, gets) in [
            (vec![editors()], &opens[..], 4),
            (vec![hr()], &opens[..], 2),
            (vec![editors(), hr()], &opens[..], 2),
            (vec![editors(), hr()], &opens[..1], 4),
            (vec![editors()], &[("acme", Role::Suggester)][..], 0),
            (vec![editors()], &[("acme", Role::Owner)][..], 4),
            (vec![editors()], &[("acme-2", Role::Owner)][..], 0),
            (vec![editors(), none.clone()], &opens[..], 0),
            (vec![none, editors(), hr()], &opens[..], 0),
            (vec![may(To::Person("u-sam".into()), only(&["explain"])), editors(), hr()], &opens[..], 1),
        ] {
            assert_eq!(got(&entry(true, lines.clone()), &sam(opens)).len(), gets, "{:?} {:?}", lines, opens);
        }
        assert_eq!(given(&entry(true, vec![editors()]), &sam(&[])), Err(Not::NoLine));
    }

    #[test]
    fn an_app_key_and_an_entry_have_the_same_mark_or_nothing() {
        for (marked, production, why) in [(Some(true), true, None), (Some(false), false, None), (Some(true), false, Some(Not::OtherMark)), (Some(false), true, Some(Not::OtherMark)), (None, true, Some(Not::KeyUnmarked)), (None, false, Some(Not::KeyUnmarked))] {
            let e = entry(production, vec![may(To::Key("k1".into()), Gives::Read), may(To::Group("acme".into(), Role::Reader), Gives::Read), may(To::Owner, Gives::Read)]);
            assert_eq!(given(&e, &key(marked)).err(), why, "{:?} {}", marked, production);
        }
        let stopped = Entry { stopped: true, ..entry(true, vec![may(To::Owner, Gives::Read)]) };
        assert_eq!(given(&stopped, &Who::Owner), Err(Not::Stopped));
    }

    #[test]
    fn a_line_reads_back_as_it_was_and_an_odd_one_is_refused() {
        for to in [To::Owner, To::Person("u1".into()), To::Group("acme".into(), Role::Editor), To::Key("k1".into())] {
            for gives in [Gives::Read, Gives::Write, Gives::All, only(&["find"]), only(&[])] {
                let m = may(to.clone(), gives);
                assert_eq!(May::parse(&m.json()), Ok(m));
            }
        }
        for odd in [json!({}), json!({ "gives": "read" }), json!({ "owner": false, "gives": "read" }), json!({ "owner": true, "person": "u1", "gives": "read" }), json!({ "person": "", "gives": "read" }), json!({ "space": "acme", "gives": "read" }), json!({ "space": "acme", "role": "king", "gives": "read" }), json!({ "owner": true }), json!({ "owner": true, "gives": "everything" }), json!({ "owner": true, "gives": [1] }), json!({ "owner": true, "gives": true })] {
            assert!(May::parse(&odd).is_err(), "{}", odd);
        }
    }

    #[test]
    fn names_make_a_sentence() {
        assert_eq!([and(&[]), and(&["find"]), and(&["find", "count"]), and(&["find", "count", "sum"])], ["", "find", "find and count", "find, count and sum"]);
    }
}
