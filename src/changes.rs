//! Announced verdict changes (format freeze spec, steps 2a and 2b; format 5 spec, E4): the table of
//! changes to what a check answers, each with a finder that names the places in a space it touches;
//! W156 for the ones a person has not said they have seen (`checked_with:` in `ontology.yaml`); and
//! the lines `lorefile migrate --dry-run` prints under "Checks that may answer differently".
//!
//! Lorefile does not have a space's rows, so it can't run every check before and after. A finder
//! reads the definitions instead, the way W135 found guarded links keyed by one name in 0.3.4.

use crate::ontology::Ontology;
use std::cmp::Ordering;

/// Which way a change moves a verdict. Read by the test that holds the table to
/// `stability/verdict-changes.toml`; no announced change is looser yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub enum Direction {
    /// A pass may become a fail or unknown.
    Stricter,
    /// A fail or unknown may become a pass. It needs the owner's yes in the release review.
    Looser,
    /// Neither as such, but something may read differently (a key, say).
    Neither,
}

impl Direction {
    /// `stricter`, `looser` or `neither`, as `stability/verdict-changes.toml` writes it.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn word(self) -> &'static str {
        match self {
            Direction::Stricter => "stricter",
            Direction::Looser => "looser",
            Direction::Neither => "neither",
        }
    }
}

/// One place in a space that a change touches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    /// What it is, as `validate` names a subject: `action`, `guardrail` or `entity`.
    pub kind: &'static str,
    pub name: String,
    /// The file it is written in.
    pub file: String,
    /// What changes there, in words and with no full stop: "send_report does send_report_email,
    /// which is limited to [reporting-agent]".
    pub what: String,
}

/// One announced change to what a check answers.
#[derive(Clone, Copy)]
pub struct Change {
    /// Its short id: `0.4-function-callers`.
    pub id: &'static str,
    /// The version it arrives in: `0.4.0`. Every pre-release of that version carries it too.
    pub since: &'static str,
    #[cfg_attr(not(test), allow(dead_code))]
    pub direction: Direction,
    /// The CHANGELOG's sentence for it, under "Checks whose answer changes", and the `changelog =`
    /// line of its `[[change]]` in `stability/verdict-changes.toml`.
    #[cfg_attr(not(test), allow(dead_code))]
    pub changelog: &'static str,
    /// The lowest format a space must say on disk for the change to apply to it: 5 for a change
    /// that comes with format 5 (spec E4: a format 4 space read in memory keeps its verdicts), 0
    /// for every space.
    pub from_format: u32,
    /// What W156 says after naming the place: what a check does now, and what to do about it.
    pub now: &'static str,
    /// The dry run's first words for a place (`stricter`), and what follows the place there.
    pub dry_lead: &'static str,
    pub dry_tail: &'static str,
    /// The places in a space it touches.
    pub find: fn(&Ontology) -> Vec<Place>,
}

impl Change {
    /// The first version that carries it: its `since`, or the first pre-release of it when `since`
    /// is a release (`0.4.0-rc.1` carries a change announced for `0.4.0`).
    pub fn arrives(&self) -> Version {
        let mut v = Version::parse(self.since).unwrap_or_default();
        if v.pre.is_empty() {
            v.pre = vec![Pre::Number(0)];
        }
        v
    }

    /// W156's sentence for one place (format freeze spec, step 2a).
    pub fn sentence(&self, p: &Place) -> String {
        format!("Since Lorefile {}, {}. {} (change {}; CHANGELOG {}, \"Checks whose answer changes\")", self.since, p.what, self.now, self.id, self.since)
    }

    /// The dry run's line for one place: "stricter  send_report does send_report_email, which is
    /// limited to [reporting-agent]. Its check will now want `caller`."
    pub fn dry_line(&self, p: &Place) -> String {
        format!("{}  {}{}", self.dry_lead, p.what, self.dry_tail)
    }
}

/// Every announced change W156 knows, oldest first. 0.x's changes are found by codes of their own
/// (W135, E035, a note on the check) and are not repeated here.
pub const CHANGES: &[Change] = &[
    Change {
        id: "0.4-function-callers",
        since: "0.4.0",
        direction: Direction::Stricter,
        changelog: "A function's `may_be_called_by` is honoured when an action's `does:` picks it: the caller must be in both lists.",
        from_format: 5,
        now: "Its check now wants `caller`, and fails for a caller not on that list. A check that passed may now stop. Pass `caller` with each check.",
        dry_lead: "stricter",
        dry_tail: ". Its check will now want `caller`.",
        find: function_callers,
    },
    Change {
        id: "0.4-key-escape",
        since: "0.4.0",
        direction: Direction::Neither,
        // no backslash in the sentence: tests/format_guard.rs reads the toml line without unescaping
        changelog: "A `|` or a backslash inside a part of a composite key is escaped with a backslash, wherever a row key is written.",
        from_format: 5,
        now: "A waiver, or a key passed to a check, written the old way may no longer find its row. Write a `|` inside a part as `\\|` and a `\\` as `\\\\`.",
        dry_lead: "a key may read differently",
        dry_tail: "",
        find: key_escape,
    },
];

/// Spec A5: every action whose `does:` can pick a function with its own `may_be_called_by`. In
/// format 5 the caller must be in that list too, so its check wants `caller`. One place for each
/// action and function, however many `does:` entries pick it.
fn function_callers(ont: &Ontology) -> Vec<Place> {
    let mut out = Vec::new();
    for a in ont.actions.values() {
        let mut named: Vec<&str> = Vec::new();
        for step in a.does_steps().unwrap_or_default() {
            let Some(f) = ont.functions.get(&step.function).filter(|f| !f.may_be_called_by.is_empty()) else { continue };
            if named.contains(&f.name.as_str()) {
                continue;
            }
            named.push(&f.name);
            out.push(Place { kind: "action", name: a.name.clone(), file: a.file.clone(), what: format!("{} does {}, which is limited to [{}]", a.name, f.name, f.may_be_called_by.join(", ")) });
        }
    }
    out
}

/// A row key written in a file that reads differently once `\|` and `\\` are escapes: it holds a
/// `\`, or more `|` than a key of `parts` parts has between them (a part that holds one).
fn written_key_moves(row: &str, parts: usize) -> bool {
    row.contains('\\') || row.matches('|').count() >= parts
}

/// Spec D3: every composite-key entity whose row keys in the files read differently in format 5:
/// a waiver's `row`, and an inline row whose key parts hold a `\` or a `|`; and every action
/// waiver whose `row` is the key of a composite-key input. (Decisions carry no `row` of their own:
/// a row's `decided:` sits on the row.) Keys passed to a check and rows read from a table are not
/// in the files, so no finder sees them.
fn key_escape(ont: &Ontology) -> Vec<Place> {
    let mut out = Vec::new();
    for t in ont.types.values().filter(|t| t.composite_key()) {
        let kp = t.key_properties();
        let mut keys: Vec<String> = t.waivers.iter().map(|w| w.row.clone()).filter(|r| written_key_moves(r, kp.len())).collect();
        keys.extend(t.instances.iter().filter_map(|row| {
            let parts: Vec<String> = kp.iter().map(|k| row.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string()).collect();
            parts.iter().any(|p| p.contains('\\') || p.contains('|')).then(|| parts.join("|"))
        }));
        if !keys.is_empty() {
            out.push(Place { kind: "entity", name: t.name.clone(), file: t.file.clone(), what: format!("{}'s composite key: `\\` and `|` inside a part are written `\\\\` and `\\|` in format 5 ({})", t.name, keys.join(", ")) });
        }
    }
    for a in ont.actions.values() {
        for w in &a.waivers {
            let taken: Vec<String> = a.input_entities().into_iter().filter(|(i, _)| w.input.as_deref().is_none_or(|n| n == i)).map(|(_, e)| e).collect();
            let Some(t) = taken.iter().filter_map(|e| ont.type_(e)).find(|t| t.composite_key() && written_key_moves(&w.row, t.key_properties().len())) else { continue };
            out.push(Place { kind: "action", name: a.name.clone(), file: a.file.clone(), what: format!("{}'s waiver of {} for {} reads {}'s composite key, where `\\` and `|` inside a part are written `\\\\` and `\\|` in format 5", a.name, w.rule, w.row, t.name) });
        }
    }
    out
}

/// One W156: the change, what it is about (as `validate` names a subject), and the sentence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Warning {
    /// The change's id.
    pub change: &'static str,
    pub kind: &'static str,
    pub name: String,
    pub file: String,
    pub message: String,
}

/// W156 for a space: each announced change this copy carries (`running`, its version) that is
/// newer than `checked_with` and applies to the format the space says on disk, once for each place
/// its finder names. A space with no `checked_with:`, or one that is no version, has seen nothing.
pub fn w156(ont: &Ontology, checked_with: Option<&str>, running: &str) -> Vec<Warning> {
    w156_in(CHANGES, ont, checked_with, running)
}

/// `w156` over another table of changes (a test adds one of its own).
pub fn w156_in(table: &[Change], ont: &Ontology, checked_with: Option<&str>, running: &str) -> Vec<Warning> {
    let seen = checked_with.and_then(Version::parse);
    let running = Version::parse(running);
    // an older space is read as format 5 in memory, and keeps its verdicts until it is moved
    let disk = ont.older_format.unwrap_or(crate::schema::FORMAT);
    let mut out = Vec::new();
    for c in table {
        let arrives = c.arrives();
        if running.as_ref().is_some_and(|r| arrives > *r) || seen.as_ref().is_some_and(|s| arrives <= *s) || disk < c.from_format {
            continue;
        }
        for p in (c.find)(ont) {
            out.push(Warning { change: c.id, kind: p.kind, message: c.sentence(&p), name: p.name, file: p.file });
        }
    }
    out
}

/// `ontology.yaml`'s text saying `checked_with: <version>`: its own line changed (a comment after it
/// kept), or one added after `format:`. Every other line stays as written. Set by `lorefile
/// migrate`, `lorefile validate --seen` and the page's "Seen" button (F4).
pub fn seen_text(text: &str, version: &str) -> String {
    let want = format!("checked_with: {}", version);
    let top = |l: &str, k: &str| l.strip_prefix(k).map(|r| r.starts_with(':')).unwrap_or(false);
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    if let Some(i) = lines.iter().position(|l| top(l, "checked_with")) {
        // a comment after the value, with the spaces before it
        let comment = lines[i].find(" #").map(|c| lines[i][lines[i][..c].trim_end().len()..].to_string()).unwrap_or_default();
        lines[i] = format!("{}{}", want, comment);
    } else {
        let at = lines.iter().position(|l| top(l, "format")).map(|i| i + 1).unwrap_or(lines.len());
        lines.insert(at, want);
    }
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

/// What `lorefile migrate --dry-run` prints under "Checks that may answer differently": every place
/// each change's finder names in the space as it will be after the move. Run on that space, so no
/// format and no version is asked.
pub fn dry_run_lines(ont: &Ontology) -> Vec<String> {
    CHANGES.iter().flat_map(|c| (c.find)(ont).into_iter().map(move |p| c.dry_line(&p))).collect()
}

/// A Lorefile version, compared as semver: `1.2.1`, `1.0.0-rc.1`. A pre-release sorts before its
/// release. `1.2` reads as `1.2.0`, a leading `v` is allowed, and a `+build` suffix is ignored.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    /// The pre-release identifiers, `rc.1` as `[rc, 1]`; empty for a release.
    pub pre: Vec<Pre>,
}

/// One pre-release identifier. A number sorts before a word, numbers by value, words as ASCII.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Pre {
    Number(u64),
    Word(String),
}

impl Version {
    /// Read a version; `None` when it is not one.
    pub fn parse(text: &str) -> Option<Version> {
        let t = text.trim();
        let t = t.strip_prefix(['v', 'V']).unwrap_or(t);
        let t = t.split('+').next().unwrap_or("");
        let (core, pre) = match t.split_once('-') {
            Some((c, p)) => (c, Some(p)),
            None => (t, None),
        };
        let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
        let nums: Vec<&str> = core.split('.').collect();
        if nums.len() > 3 || !nums.iter().all(|n| digits(n)) {
            return None;
        }
        let num = |i: usize| -> Option<u64> { nums.get(i).map_or(Some(0), |n| n.parse().ok()) };
        let mut v = Version { major: num(0)?, minor: num(1)?, patch: num(2)?, pre: Vec::new() };
        if let Some(pre) = pre {
            for id in pre.split('.') {
                if id.is_empty() || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
                    return None;
                }
                v.pre.push(match id.parse::<u64>() {
                    Ok(n) if digits(id) => Pre::Number(n),
                    _ => Pre::Word(id.to_string()),
                });
            }
        }
        Some(v)
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.major, self.minor, self.patch).cmp(&(other.major, other.minor, other.patch)).then_with(|| match (self.pre.is_empty(), other.pre.is_empty()) {
            (true, true) => Ordering::Equal,
            (true, false) => Ordering::Greater,
            (false, true) => Ordering::Less,
            (false, false) => self.pre.cmp(&other.pre),
        })
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn space(tag: &str, files: &[(&str, &str)]) -> Ontology {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let d = std::env::temp_dir().join(format!("lorefile-changes-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)));
        let _ = std::fs::remove_dir_all(&d);
        for (rel, text) in files {
            let p = d.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
        let ont = Ontology::from_raw(crate::loader::load(&d).unwrap());
        let _ = std::fs::remove_dir_all(&d);
        assert!(ont.load_problems.is_empty(), "{:?}", ont.load_problems);
        ont
    }

    fn names(places: &[Place]) -> Vec<String> {
        places.iter().map(|p| format!("{} {}", p.kind, p.name)).collect()
    }

    /// A format 5 space with one action whose `does:` picks a limited function.
    fn callers_space(format: u32) -> Ontology {
        let entity = if format >= 5 { "entity" } else { "type" };
        space(
            "callers",
            &[
                ("ontology.yaml", &format!("name: shop\nformat: {}\n", format)),
                ("types/report.yaml", &format!("{}: Report\ndescription: A report.\nproperties:\n  report_id: {{ type: string, key: true }}\n", entity)),
                ("functions/send.yaml", "function: send_report_email\ndescription: Mail a report.\nmay_be_called_by: [reporting-agent]\n"),
                ("actions/send_report.yaml", "action: send_report\ndescription: Send a report.\ninputs: { report: Report }\ndoes: send_report_email\n"),
            ],
        )
    }

    #[test]
    fn function_callers_names_each_action_whose_does_can_pick_a_limited_function() {
        let ont = space(
            "callers-finder",
            &[
                ("ontology.yaml", "name: shop\nformat: 5\n"),
                ("types/report.yaml", "entity: Report\ndescription: A report.\nproperties:\n  report_id: { type: string, key: true }\n  kind: { type: string }\n"),
                ("functions/limited.yaml", "function: send_report_email\ndescription: Mail a report.\nmay_be_called_by: [reporting-agent, ops-agent]\n"),
                ("functions/open.yaml", "function: print_report\ndescription: Print a report.\n"),
                ("actions/send.yaml", "action: send_report\ndescription: Send it.\ninputs: { report: Report }\ndoes: send_report_email\n"),
                ("actions/print.yaml", "action: print_report\ndescription: Print it.\ninputs: { report: Report }\ndoes: print_report\n"),
                ("actions/either.yaml", "action: deliver_report\ndescription: Print or send.\ninputs: { report: Report }\ndoes:\n  - { when: 'report.kind == \"paper\"', function: print_report }\n  - { when: 'report.kind == \"mail\"', function: send_report_email }\n  - { function: send_report_email }\n"),
                ("actions/none.yaml", "action: file_report\ndescription: File it.\ninputs: { report: Report }\n"),
            ],
        );
        let found = function_callers(&ont);
        // in file order, once each however many entries pick it
        assert_eq!(names(&found), vec!["action deliver_report", "action send_report"]);
        assert_eq!(found[0].file, "actions/either.yaml");
        assert_eq!(found[1].what, "send_report does send_report_email, which is limited to [reporting-agent, ops-agent]");
    }

    #[test]
    fn key_escape_names_composite_keys_written_with_a_backslash_or_a_bar() {
        let ont = space(
            "keys",
            &[
                ("ontology.yaml", "name: rota\nformat: 5\n"),
                // an inline row with a `|` inside a part, and one with a `\`
                ("types/shift.yaml", "entity: Shift\ndescription: A shift.\nproperties:\n  day: { type: string, key: true }\n  site: { type: string, key: true }\ninstances:\n  - { day: 2026-11-01, site: \"N|Y\" }\n  - { day: 2026-11-02, site: 'A\\B' }\n  - { day: 2026-11-03, site: LON }\n"),
                // plain rows and plain waivers: nothing reads differently
                ("types/slot.yaml", "entity: Slot\ndescription: A slot.\nproperties:\n  day: { type: string, key: true }\n  gate: { type: string, key: true }\ninstances:\n  - { day: 2026-11-01, gate: A1 }\nwaivers:\n  - { rule: SL-1, row: \"2026-11-01|A1\", by: Ops, at: 2026-11-20, reason: Agreed. }\n"),
                // waivers that read differently: a `\`, and more bars than two parts have
                ("types/stand.yaml", "entity: Stand\ndescription: A stand.\nproperties:\n  day: { type: string, key: true }\n  stand: { type: string, key: true }\nwaivers:\n  - { rule: ST-1, row: '2026-11-01|S\\1', by: Ops, at: 2026-11-20, reason: Agreed. }\n  - { rule: ST-2, row: \"2026-11-01|S|2\", by: Ops, at: 2026-11-20, reason: Agreed. }\n  - { rule: ST-3, row: \"2026-11-01|S3\", by: Ops, at: 2026-11-20, reason: Agreed. }\n"),
                // one key field: a `|` in it was never a separator
                ("types/gate.yaml", "entity: Gate\ndescription: A gate.\nproperties:\n  gate_id: { type: string, key: true }\ninstances:\n  - { gate_id: \"A|B\" }\nwaivers:\n  - { rule: GA-1, row: 'A\\B', by: Ops, at: 2026-11-20, reason: Agreed. }\n"),
                ("actions/swap.yaml", "action: swap_stand\ndescription: Swap a stand.\ninputs: { stand: Stand, gate: Gate }\nwaivers:\n  - { rule: ST-9, row: '2026-11-04|S\\9', input: stand, by: Ops, at: 2026-11-20, reason: Agreed. }\n  - { rule: ST-9, row: \"2026-11-05|S9\", input: stand, by: Ops, at: 2026-11-20, reason: Agreed. }\n  - { rule: GA-9, row: 'G\\9', input: gate, by: Ops, at: 2026-11-20, reason: Agreed. }\n"),
            ],
        );
        let found = key_escape(&ont);
        assert_eq!(names(&found), vec!["entity Shift", "entity Stand", "action swap_stand"]);
        assert_eq!(found[0].what, "Shift's composite key: `\\` and `|` inside a part are written `\\\\` and `\\|` in format 5 (2026-11-01|N|Y, 2026-11-02|A\\B)");
        assert!(found[1].what.ends_with("(2026-11-01|S\\1, 2026-11-01|S|2)"), "{}", found[1].what);
        assert_eq!(found[2].what, "swap_stand's waiver of ST-9 for 2026-11-04|S\\9 reads Stand's composite key, where `\\` and `|` inside a part are written `\\\\` and `\\|` in format 5");
        assert_eq!(found[2].file, "actions/swap.yaml");
    }

    #[test]
    fn w156_names_a_change_newer_than_checked_with() {
        let ont = callers_space(5);
        let w = w156(&ont, Some("0.3.6"), "0.4.0");
        assert_eq!(w.len(), 1, "{:?}", w);
        assert_eq!((w[0].change, w[0].kind, w[0].name.as_str(), w[0].file.as_str()), ("0.4-function-callers", "action", "send_report", "actions/send_report.yaml"));
        assert_eq!(
            w[0].message,
            "Since Lorefile 0.4.0, send_report does send_report_email, which is limited to [reporting-agent]. Its check now wants `caller`, and fails for a caller not on that list. A check that passed may now stop. Pass `caller` with each check. (change 0.4-function-callers; CHANGELOG 0.4.0, \"Checks whose answer changes\")"
        );
    }

    #[test]
    fn w156_is_gone_once_checked_with_is_that_version_or_later() {
        let ont = callers_space(5);
        for seen in ["0.4.0", "0.4.1", "0.4.3", "1.0.0", "0.4.0-rc.1", "0.4.0-dev", "v0.4"] {
            assert!(w156(&ont, Some(seen), "0.4.3").is_empty(), "checked_with {} has seen 0.4.0's changes", seen);
        }
        assert_eq!(w156(&ont, Some("0.3.9"), "0.4.3").len(), 1);
        // a pre-release of 0.4.0 carries its changes; the copy before it does not
        assert_eq!(w156(&ont, Some("0.3.6"), "0.4.0-rc.1").len(), 1);
        assert!(w156(&ont, Some("0.3.6"), "0.3.9").is_empty(), "a change this copy doesn't carry is never named");
    }

    /// A test-only change, newer than 0.4.0's two.
    const NEWER: Change = Change {
        id: "0.4.1-test-only",
        since: "0.4.1",
        direction: Direction::Stricter,
        changelog: "A test-only change.",
        from_format: 0,
        now: "A check that passed may now stop.",
        dry_lead: "stricter",
        dry_tail: "",
        find: guarded_actions,
    };

    /// The test-only change's finder: every guardrail on an action.
    fn guarded_actions(ont: &Ontology) -> Vec<Place> {
        ont.constraints.values().filter(|c| ont.action(&c.applies_to).is_some()).map(|c| Place { kind: "guardrail", name: c.id.clone(), file: c.file.clone(), what: format!("{} on {} reads the test-only way", c.id, c.applies_to) }).collect()
    }

    #[test]
    fn w156_comes_back_for_a_newer_change() {
        let ont = space(
            "newer",
            &[
                ("ontology.yaml", "name: shop\nformat: 5\n"),
                ("types/report.yaml", "entity: Report\ndescription: A report.\nproperties:\n  report_id: { type: string, key: true }\n"),
                ("functions/send.yaml", "function: send_report_email\ndescription: Mail a report.\nmay_be_called_by: [reporting-agent]\n"),
                ("actions/send_report.yaml", "action: send_report\ndescription: Send a report.\ninputs: { report: Report }\ndoes: send_report_email\n"),
                ("constraints/rules.yaml", "constraints:\n  - { id: SR-001, name: Only finished reports, applies_to: send_report, rule: \"true\" }\n"),
            ],
        );
        let table = [CHANGES, &[NEWER]].concat();
        // seen up to 0.4.0, and running 0.4.1: only the newer change is named, guardrail and action
        let w = w156_in(&table, &ont, Some("0.4.0"), "0.4.1");
        assert_eq!(w.len(), 1, "{:?}", w);
        assert_eq!((w[0].change, w[0].kind, w[0].name.as_str()), ("0.4.1-test-only", "guardrail", "SR-001"));
        assert_eq!(w[0].message, "Since Lorefile 0.4.1, SR-001 on send_report reads the test-only way. A check that passed may now stop. (change 0.4.1-test-only; CHANGELOG 0.4.1, \"Checks whose answer changes\")");
        // seen 0.4.1: gone again; a copy that is still 0.4.0 doesn't carry it
        assert!(w156_in(&table, &ont, Some("0.4.1"), "0.4.1").is_empty());
        assert!(w156_in(&table, &ont, Some("0.4.0"), "0.4.0").is_empty());
    }

    #[test]
    fn a_space_without_checked_with_has_seen_nothing() {
        let ont = callers_space(5);
        assert_eq!(ont.manifest.checked_with, None);
        assert_eq!(w156(&ont, ont.manifest.checked_with.as_deref(), "0.4.0").len(), 1);
        assert_eq!(w156(&ont, Some("lately"), "0.4.0").len(), 1, "a checked_with that is no version has seen nothing");
    }

    #[test]
    fn a_format_4_space_gets_no_w156_for_a_change_that_comes_with_format_5() {
        let ont = callers_space(4);
        assert_eq!(ont.older_format, Some(4));
        assert!(w156(&ont, None, "0.4.0").is_empty(), "read in memory, it keeps its verdicts");
        assert_eq!(dry_run_lines(&ont).len(), 1, "the dry run still says what the move changes");
    }

    #[test]
    fn the_dry_run_reads_as_migrate_prints_it() {
        let ont = space(
            "dry",
            &[
                ("ontology.yaml", "name: shop\nformat: 5\n"),
                ("types/report.yaml", "entity: Report\ndescription: A report.\nproperties:\n  report_id: { type: string, key: true }\n"),
                ("types/shift.yaml", "entity: Shift\ndescription: A shift.\nproperties:\n  day: { type: string, key: true }\n  site: { type: string, key: true }\ninstances:\n  - { day: 2026-11-01, site: \"N|Y\" }\n"),
                ("functions/send.yaml", "function: send_report_email\ndescription: Mail a report.\nmay_be_called_by: [reporting-agent]\n"),
                ("actions/send_report.yaml", "action: send_report\ndescription: Send a report.\ninputs: { report: Report }\ndoes: send_report_email\n"),
            ],
        );
        assert_eq!(
            dry_run_lines(&ont),
            vec![
                "stricter  send_report does send_report_email, which is limited to [reporting-agent]. Its check will now want `caller`.".to_string(),
                "a key may read differently  Shift's composite key: `\\` and `|` inside a part are written `\\\\` and `\\|` in format 5 (2026-11-01|N|Y)".to_string(),
            ]
        );
    }

    #[test]
    fn versions_compare_as_semver() {
        let v = |s: &str| Version::parse(s).unwrap_or_else(|| panic!("{} is a version", s));
        let order = ["0.3.6", "1.0.0-0", "1.0.0-alpha", "1.0.0-alpha.1", "1.0.0-alpha.beta", "1.0.0-beta", "1.0.0-beta.2", "1.0.0-beta.11", "1.0.0-rc.1", "1.0.0", "1.0.1", "1.2.1", "1.10.0", "2.0.0"];
        for pair in order.windows(2) {
            assert!(v(pair[0]) < v(pair[1]), "{} < {}", pair[0], pair[1]);
        }
        assert_eq!(v("1.2"), v("1.2.0"));
        assert_eq!(v("v1.2.1"), v("1.2.1"));
        assert_eq!(v("1.2.1+build.7"), v("1.2.1"));
        for bad in ["", "lately", "1.2.3.4", "1..2", "+1.2", "1.2.3-", "1.2.3-rc..1", "1.x"] {
            assert_eq!(Version::parse(bad), None, "{:?} is no version", bad);
        }
    }

    #[test]
    fn every_change_says_a_version_and_its_words() {
        for c in CHANGES {
            assert!(Version::parse(c.since).is_some_and(|v| v.pre.is_empty()), "{}: since {} is a release", c.id, c.since);
            assert!(c.changelog.ends_with('.') && c.now.ends_with('.'), "{}: plain sentences", c.id);
            assert!(!c.changelog.contains('\\'), "{}: the toml line is read without unescaping", c.id);
        }
    }

    /// Each change that `stability/verdict-changes.toml` also lists says the same version,
    /// direction and sentence there.
    #[test]
    fn the_table_agrees_with_verdict_changes_toml() {
        let text = include_str!("../stability/verdict-changes.toml");
        let mut lines: Vec<std::collections::HashMap<String, String>> = Vec::new();
        for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
            if line == "[[change]]" {
                lines.push(Default::default());
            } else if let (Some((k, v)), Some(c)) = (line.split_once('='), lines.last_mut()) {
                c.insert(k.trim().to_string(), v.trim().trim_matches('"').replace("\\\\", "\\"));
            }
        }
        for c in CHANGES {
            let Some(l) = lines.iter().find(|l| l.get("id").map(String::as_str) == Some(c.id)) else { continue };
            assert_eq!(l.get("since").map(String::as_str), Some(c.since), "{}", c.id);
            assert_eq!(l.get("direction").map(String::as_str), Some(c.direction.word()), "{}", c.id);
            assert_eq!(l.get("changelog").map(String::as_str), Some(c.changelog), "{}", c.id);
        }
    }
}
