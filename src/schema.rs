//! The YAML file format. Every struct here maps 1:1 to something a human or an
//! agent writes in the `ontology/` folder. Keep it boring and well-described:
//! the `description` fields are what make the ontology readable to an LLM.

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_yaml::Value as Yaml;

/// `ontology.yaml` — the manifest at the root of the folder.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub name: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub description: String,
    /// The areas entities are grouped in, for the page and the summary (format 5 writes
    /// `areas:`; format 4 wrote `domains:`, which `migrate` renames).
    #[serde(default, rename = "areas")]
    pub domains: Vec<Domain>,
    /// The base every derived IRI starts with: `https://acme.example/ontology#`.
    /// Ends in `#` or `/`. Default `https://lorefile.dev/ns/<space>#`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub namespace: Option<String>,
    /// Short names for IRIs, so `iri: schema:Order` can be written:
    /// `{schema: https://schema.org/}`. Common ones (schema, owl, skos …) are built in.
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    pub prefixes: IndexMap<String, String>,
    /// The file format this space is written in. Absent is format 1; Lorefile writes `2` the
    /// first time a space uses `extends`, `where` or `distinct:`, and `3` the first time it uses
    /// sub-areas, field sets, `sample:`, a file of both metrics and functions, an action's
    /// `skips:` or an area's owner or reviewer, so an older binary refuses it in words instead of
    /// misreading it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<u32>,
    /// The business's own time zone (format 4), an IANA name such as `America/New_York`: what
    /// `today()` reads and what a bare date in a rule means. UTC when it says none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time_zone: Option<String>,
    /// Packs and spaces this one is built on (format 4): their definitions load here, each under a
    /// prefix when asked, and nothing is copied.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub uses: Vec<UseSpec>,
    /// Values `{{name}}` takes in this space's files and in the ones it uses (format 4). A base
    /// declares one as `{ description, values, default }`; a space using it fills it with a value.
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    #[cfg_attr(test, schemars(with = "indexmap::IndexMap<String, crate::surface::shape::Param>"))]
    pub params: IndexMap<String, Yaml>,
    /// The used definitions this space overrides on purpose, each with the fingerprint of the
    /// base's version it was written against (format 4): `validate` says when the base changes
    /// underneath (W151) instead of warning about the override itself.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub overrides: Vec<OverrideNote>,
    /// The previews this space turns on, by name and revision (`approvals@1`): keys a 0.4.x release
    /// is trying out. Only a person turns one on; a copy that lacks one refuses the space (E036).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub preview: Vec<String>,
    /// The Lorefile version whose announced verdict changes a person has read (`1.2.1`): W156 names
    /// only the changes newer than it. It never changes a verdict.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "scalar_opt")]
    #[cfg_attr(test, schemars(with = "Option<crate::surface::shape::Plain>"))]
    pub checked_with: Option<String>,
    /// Plain values no check reads (format 5): text, numbers, true or false, or lists of them, up to
    /// 20 keys and 2,000 characters (E038). Kept, shown and exported; never read by a check.
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    #[cfg_attr(test, schemars(with = "indexmap::IndexMap<String, crate::surface::shape::Extra>"))]
    pub extra: IndexMap<String, Yaml>,
    /// Which changes an Accept may not land, or that need more than one person (preview
    /// `origin-policy@1`, #76): at most 20 entries are read (W169). A policy never accepts
    /// anything by itself and never changes a check's verdict.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub policy: Vec<PolicyRule>,
}

/// One entry of `policy:` (preview `origin-policy@1`): which changes it is about, then `deny: true`
/// (an Accept may not land them) or `approvers: N` (N different people must accept them).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[cfg_attr(test, schemars(inline))]
#[serde(deny_unknown_fields)]
pub struct PolicyRule {
    pub when: PolicyWhen,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub deny: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approvers: Option<u32>,
}

/// What a policy entry matches; every part given must match, and an empty one matches every
/// change an agent proposes.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[cfg_attr(test, schemars(inline))]
#[serde(deny_unknown_fields)]
pub struct PolicyWhen {
    /// Where the change's decided facts came from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<Origin>,
    /// The kind of definition: entity, field, link, guardrail, action, metric, function, source, word.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// The definition's name: `OR-001`, `revenue`, `Supplier.bank_account`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// An entity: the entity itself, its fields, its links and its binding.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entity: Option<String>,
    /// Fields of `entity`, by name: only a change to one of them matches.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<String>,
}

/// Where a decided fact came from (preview `origin-policy@1`, #76): a person's own edit, an agent's
/// report (a run), a web page, or Lorefile itself. A closed set inside the preview; it may change
/// while the preview lasts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[cfg_attr(test, schemars(inline))]
#[serde(rename_all = "lowercase")]
pub enum Origin {
    Person,
    Run,
    Web,
    System,
}

impl Origin {
    /// `person`, `run`, `web`, `system`.
    pub fn word(self) -> &'static str {
        match self {
            Origin::Person => "person",
            Origin::Run => "run",
            Origin::Web => "web",
            Origin::System => "system",
        }
    }

    /// "a web", "a person": as "from a web origin" says it.
    pub fn with_article(self) -> String {
        format!("a {}", self.word())
    }

    /// The word as written, any case; `None` for another word.
    pub fn parse(s: &str) -> Option<Origin> {
        match s.trim().to_ascii_lowercase().as_str() {
            "person" => Some(Origin::Person),
            "run" => Some(Origin::Run),
            "web" => Some(Origin::Web),
            "system" => Some(Origin::System),
            _ => None,
        }
    }
}

/// One override a space records: what it overrides and the base version it read (`base:`, the
/// fingerprint `validate` gives).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct OverrideNote {
    pub kind: String,
    pub name: String,
    pub base: String,
}

/// One base a space uses: a shipped `pack:` or a `space:` beside it, and a prefix for its names.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct UseSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pack: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space: Option<String>,
    /// `Meta`: `Campaign` becomes `MetaCampaign`, `pause_campaign` `meta_pause_campaign`, the
    /// word "ROAS" "Meta ROAS", an area "Meta Measurement".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefix: Option<String>,
    /// Everything this base brings is private here (format 5).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub private: bool,
}

/// The file format this binary reads and writes. Every older format is read through the migrate
/// steps in memory (`migrate`), and a save to such a space is refused until a person runs
/// `lorefile migrate` (W157).
pub const FORMAT: u32 = 5;

/// E019's one sentence: `what` ("This space", "This graph", "The space `base` this one uses")
/// says format `format`, newer than this binary reads. Every read, check, save and import answers
/// with it instead of reading on (STABILITY.md: an older copy never misreads a newer space).
pub fn newer_sentence(what: &str, format: u32) -> String {
    format!(
        "{} needs a newer Lorefile (format {}); this is Lorefile {}, which reads format {}. Upgrade with `npx lorefile@latest` or `cargo install lorefile`.",
        what,
        format,
        env!("CARGO_PKG_VERSION"),
        FORMAT
    )
}

/// W157's sentence: the space says an older format (`format`, 1 when it says none) than this binary
/// writes. It is read as it would be in format 5 and never saved to until a person migrates it.
pub fn older_sentence(format: u32) -> String {
    format!(
        "This space is format {}. Lorefile {} reads it as it would be in format {} and will not save to it. Run `lorefile migrate --dry-run` to see the changes, then `lorefile migrate` to write them as one commit.",
        format,
        env!("CARGO_PKG_VERSION"),
        FORMAT
    )
}

/// E019's sentence for a `format:` that is no whole number (`5.0`, `"5"`, `-1`): this build can't
/// tell which format the space is in, so it reads nothing of it, as for a newer one.
pub fn odd_format_sentence(what: &str, said: &str) -> String {
    format!(
        "{} says `format: {}`, which is not a format this Lorefile can read: a format is a whole number (this is Lorefile {}, which reads up to format {}). Write it as one, such as `format: {}`; if a newer Lorefile wrote it, upgrade with `npx lorefile@latest` or `cargo install lorefile`.",
        what,
        said,
        env!("CARGO_PKG_VERSION"),
        FORMAT,
        FORMAT
    )
}

/// The file format each release line reads and writes (format freeze spec, step 2). A line is the
/// version up to its first non-zero part, the part semver treats as breaking: `0.3` (from 0.3.4 on)
/// is format 4, `0.4` is format 5 (released as 0.4.0, not 1.0: Vinay, 2026-12-03). `FORMAT` is
/// this table's entry for the line in Cargo.toml (a test says so), so npm `^0.3` and Cargo `0.3`
/// never bring a newer format by themselves. A later `1` may keep format 5; nothing promises it.
#[cfg_attr(not(test), allow(dead_code))] // read by the format guard (`surface::format_follows_the_line`)
pub const FORMAT_OF_LINE: [(&str, u32); 2] = [("0.3", 4), ("0.4", 5)];

/// A version's release line, up to its first non-zero part: `0.4.2` is `0.4`, `1.3.0` is `1`.
#[cfg_attr(not(test), allow(dead_code))] // read by the format guard and the preview words
pub fn release_line(version: &str) -> String {
    let mut parts = version.trim_start_matches('v').split(['.', '-', '+']);
    let major = parts.next().unwrap_or("0");
    if major == "0" {
        format!("0.{}", parts.next().unwrap_or("0"))
    } else {
        major.to_string()
    }
}

/// What separates an area from its sub-area in a path: `Airside / Stands`.
pub const AREA_SEP: &str = " / ";

/// One name or several: `extends: Sale`, or the mistake `extends: [A, B]`, which the
/// compiler refuses in words instead of a parse error.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[cfg_attr(test, schemars(inline))]
#[serde(untagged)]
pub enum OneOrMany<T> {
    // a list first: tried the other way round, a YAML value would swallow the whole list as "one"
    Many(Vec<T>),
    One(T),
}

impl<T> Default for OneOrMany<T> {
    fn default() -> Self {
        OneOrMany::Many(Vec::new())
    }
}

impl<T: Clone> OneOrMany<T> {
    pub fn all(&self) -> Vec<T> {
        match self {
            OneOrMany::One(x) => vec![x.clone()],
            OneOrMany::Many(v) => v.clone(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Domain {
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// The entities listed in it (format 5 `entities:`; format 4 wrote `types:`).
    #[serde(default, rename = "entities")]
    pub types: Vec<String>,
    /// One of fourteen named colours (`AREA_COLORS`). Absent: the colour of its position among
    /// the top areas. Lorefile writes it only when deleting or reordering areas would otherwise
    /// recolour this one (format 2). A sub-area has the colour of its area.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// Its sub-areas, one level and no more (format 3): an entity in one says
    /// `area: Airside / Stands`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub areas: Vec<SubArea>,
    /// Who answers for the area, and who reads it and accepts it: a person or a team by name,
    /// never an address (screen-gaps batch 4, format 3). A sub-area without its own has its area's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewer: Option<String>,
    /// A standard identity (format 5); derived from the namespace and the name when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iri: Option<String>,
    /// Hidden from summaries, search, exports and agents unless they ask (format 5). It changes what
    /// is shown, never what a check answers.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub private: bool,
    /// Plain values no check reads (format 5): text, numbers, true or false, or lists of them, up to
    /// 20 keys and 2,000 characters (E038). Kept, shown and exported; never read by a check.
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    #[cfg_attr(test, schemars(with = "indexmap::IndexMap<String, crate::surface::shape::Extra>"))]
    pub extra: IndexMap<String, Yaml>,
    /// When a person should look at it again (preview `review-by@1`): a date, `2026-06-30`. Past
    /// it, `validate` (W166), `summary`, `describe` and `check` say so; it never changes a verdict.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "scalar_opt")]
    #[cfg_attr(test, schemars(with = "Option<crate::surface::shape::Plain>"))]
    pub review_by: Option<String>,
}

/// An area inside an area. It has a name and words; its colour is its area's, and its entities
/// say where they are in their own `domain:` (readiness spec, decisions 6 and 9).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SubArea {
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// Its own owner and reviewer, when they are not its area's (format 3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewer: Option<String>,
    /// A standard identity (format 5); derived from the namespace and the name when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iri: Option<String>,
    /// Hidden from summaries, search, exports and agents unless they ask (format 5). It changes what
    /// is shown, never what a check answers.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub private: bool,
    /// Plain values no check reads (format 5): text, numbers, true or false, or lists of them, up to
    /// 20 keys and 2,000 characters (E038). Kept, shown and exported; never read by a check.
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    #[cfg_attr(test, schemars(with = "indexmap::IndexMap<String, crate::surface::shape::Extra>"))]
    pub extra: IndexMap<String, Yaml>,
    /// When a person should look at it again (preview `review-by@1`): a date, `2026-06-30`. Past
    /// it, `validate` (W166), `summary`, `describe` and `check` say so; it never changes a verdict.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "scalar_opt")]
    #[cfg_attr(test, schemars(with = "Option<crate::surface::shape::Plain>"))]
    pub review_by: Option<String>,
}

/// The fourteen area colours, in palette order (people-areas-graph decision 26; the airport
/// example's decision 4 added the last six). The page draws them as `--area-1` … `--area-14`.
pub const AREA_COLORS: [(&str, &str); 14] = [
    ("blue", "#2b5cff"),
    ("teal", "#0f766e"),
    ("violet", "#7c3aed"),
    ("pink", "#db2777"),
    ("slate", "#475569"),
    ("sky", "#0369a1"),
    ("green", "#4d7c0f"),
    ("rose", "#9f1239"),
    ("rust", "#9a4a12"),
    ("pine", "#2e5e4e"),
    ("grape", "#5b3f92"),
    ("cyan", "#0f6578"),
    ("wine", "#7a2e3f"),
    ("ochre", "#7a5a0a"),
];

/// `people.yaml`: who is who, for what can't be worked out from the space. Written by Lorefile only.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct PeopleFile {
    #[serde(default)]
    pub people: Vec<Person>,
    /// Pairs that look alike but are two people: "Same person?" doesn't come back for them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_same: Vec<[String; 2]>,
}

/// One person or team: a name and other spellings. No email, login or role.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Person {
    pub name: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub also: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team: Option<bool>,
    /// The date they left: not offered as an owner any more; history keeps the name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub left: Option<String>,
}

/// A property can be written long-form (`{type: string, key: true}`) or as a
/// bare type name shorthand (`name: string`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[cfg_attr(test, schemars(inline))]
#[serde(untagged)]
#[allow(clippy::large_enum_variant)] // a field's long form grew with format 5's keys; matched by value everywhere
pub enum PropertySpec {
    Short(String),
    Full(Property),
}

impl PropertySpec {
    pub fn normalize(&self) -> Property {
        match self {
            PropertySpec::Short(kind) => Property {
                kind: kind.clone(),
                ..Property::default()
            },
            PropertySpec::Full(p) => p.clone(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Property {
    /// string | integer | number | boolean | date | datetime | enum | json
    #[serde(rename = "type", default = "default_string")]
    pub kind: String,
    #[serde(default)]
    pub key: bool,
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub description: String,
    /// Allowed values when `type: enum`.
    #[serde(default)]
    #[cfg_attr(test, schemars(with = "Vec<crate::surface::shape::Plain>"))]
    pub values: Vec<Yaml>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    /// A standard identity for this field (absolute, or `prefix:local`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iri: Option<String>,
    /// Who may see this field's values (format 4): public, internal, restricted or personal, as a
    /// source's `sensitivity:` but for one field (an email in a table of otherwise plain rows).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sensitivity: Option<String>,
    /// Who decided this, when and where (format 4): a list, newest last, each with its source.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub decided: Vec<Decision>,
    /// Hidden from summaries, search, exports and agents unless they ask (format 5). It changes what
    /// is shown, never what a check answers.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub private: bool,
    /// Replaced (format 5): since when, what to use instead, why. Kept for reading old reports; it
    /// never changes a verdict.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retired: Option<Retired>,
    /// Plain values no check reads (format 5): text, numbers, true or false, or lists of them, up to
    /// 20 keys and 2,000 characters (E038). Kept, shown and exported; never read by a check.
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    #[cfg_attr(test, schemars(with = "indexmap::IndexMap<String, crate::surface::shape::Extra>"))]
    pub extra: IndexMap<String, Yaml>,
    /// When a person should look at it again (preview `review-by@1`): a date, `2026-06-30`. Past
    /// it, `validate` (W166), `summary`, `describe` and `check` say so; it never changes a verdict.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "scalar_opt")]
    #[cfg_attr(test, schemars(with = "Option<crate::surface::shape::Plain>"))]
    pub review_by: Option<String>,
}

impl Property {
    /// Only some people may see its values: `sensitivity: personal` or `restricted`.
    pub(crate) fn masked(&self) -> bool {
        self.sensitivity.as_deref().map(str::trim).is_some_and(|s| s.eq_ignore_ascii_case("personal") || s.eq_ignore_ascii_case("restricted"))
    }
}

fn default_string() -> String {
    "string".to_string()
}

/// A relationship declared inline inside a type: `supplies: {to: Part, …}`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct RelationshipInline {
    pub to: String,
    #[serde(default)]
    pub cardinality: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub properties: IndexMap<String, PropertySpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<EdgeSource>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iri: Option<String>,
    /// The field that holds the other end's key (format 4): `via: workspace_id` on
    /// `Connection.for_workspace` says a connection's `workspace_id` names its Workspace. A check
    /// decides "linked" by it. It is a field of the link's start, or else of its end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via: Option<String>,
    /// `resolved: elsewhere` (format 4): no field here names the other end (the pairs live in
    /// another system), so a check never decides "not linked" from these rows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved: Option<String>,
    /// Who decided this, when and where (format 4): a list, newest last, each with its source.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub decided: Vec<Decision>,
    /// Plain values no check reads (format 5). `migrate` moves a `cardinality` it can't read here.
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    #[cfg_attr(test, schemars(with = "indexmap::IndexMap<String, crate::surface::shape::Plain>"))]
    pub extra: IndexMap<String, Yaml>,
    /// When a person should look at it again (preview `review-by@1`): a date, `2026-06-30`. Past
    /// it, `validate` (W166), `summary`, `describe` and `check` say so; it never changes a verdict.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "scalar_opt")]
    #[cfg_attr(test, schemars(with = "Option<crate::surface::shape::Plain>"))]
    pub review_by: Option<String>,
    /// Hidden from summaries, search, exports and agents unless they ask (format 5). It changes what
    /// is shown, never what a check answers.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub private: bool,
    /// Replaced (format 5): since when, what to use instead, why. Kept for reading old reports; it
    /// never changes a verdict.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retired: Option<Retired>,
}

/// A relationship declared in its own file under `relationships/`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct RelationshipStandalone {
    #[serde(rename = "relationship")]
    pub name: String,
    pub from: String,
    pub to: String,
    #[serde(default)]
    pub cardinality: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub properties: IndexMap<String, PropertySpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<EdgeSource>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iri: Option<String>,
    /// The field that holds the other end's key (format 4), as on an inline link.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via: Option<String>,
    /// `resolved: elsewhere` (format 4), as on an inline link.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved: Option<String>,
    /// Who decided this, when and where (format 4): a list, newest last, each with its source.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub decided: Vec<Decision>,
    /// Plain values no check reads (format 5), as on an inline link.
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    #[cfg_attr(test, schemars(with = "indexmap::IndexMap<String, crate::surface::shape::Plain>"))]
    pub extra: IndexMap<String, Yaml>,
    /// When a person should look at it again (preview `review-by@1`): a date, `2026-06-30`. Past
    /// it, `validate` (W166), `summary`, `describe` and `check` say so; it never changes a verdict.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "scalar_opt")]
    #[cfg_attr(test, schemars(with = "Option<crate::surface::shape::Plain>"))]
    pub review_by: Option<String>,
    /// Hidden from summaries, search, exports and agents unless they ask (format 5). It changes what
    /// is shown, never what a check answers.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub private: bool,
    /// Replaced (format 5): since when, what to use instead, why. Kept for reading old reports; it
    /// never changes a verdict.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retired: Option<Retired>,
    /// Set by the loader: which file this came from.
    #[serde(skip_deserializing)]
    pub file: String,
}

/// Where the rows for a type live. Phase 1 reads `csv` connections; every
/// other kind is declared so agents can find the data with their own tools.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct TypeSource {
    pub connection: String,
    /// Table, view, or file stem for data kinds. Not used by `kind: mcp` sources.
    #[serde(default)]
    pub table: String,
    /// The key column, or several for a composite key (format 4): `key: [date, location]`,
    /// kept as `date, location`.
    #[serde(default, deserialize_with = "key_columns")]
    #[cfg_attr(test, schemars(with = "OneOrMany<String>"))]
    pub key: String,
    /// property name → column name. Missing entries default to the same name.
    #[serde(default)]
    pub columns: IndexMap<String, String>,
    /// For `kind: mcp` sources: the tool to call on that server, and the parameters to pass it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub tool: String,
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    #[cfg_attr(test, schemars(with = "indexmap::IndexMap<String, crate::surface::shape::Any>"))]
    pub params: IndexMap<String, Yaml>,
    /// Who decided this, when and where (format 4): a list, newest last, each with its source.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub decided: Vec<Decision>,
    /// Only the rows that match (format 4): a column, or a path inside a JSON column
    /// (`metadata.type`), → one value or a list, all to match. The table holds other rows too.
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    #[cfg_attr(test, schemars(with = "indexmap::IndexMap<String, OneOrMany<crate::surface::shape::Plain>>"))]
    pub filter: IndexMap<String, OneOrMany<Yaml>>,
    /// How a column's value becomes the field's (format 4): `cents` (divided by 100),
    /// `unix_seconds` or `unix_millis` (a time), or `{ divide_by: 1000 }`. Field → conversion.
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    #[cfg_attr(test, schemars(with = "indexmap::IndexMap<String, crate::surface::shape::Conversion>"))]
    pub convert: IndexMap<String, Convert>,
}

/// The conversions a binding's `convert:` knows by name.
pub const CONVERT_WORDS: [&str; 3] = ["cents", "unix_seconds", "unix_millis"];

/// One field's conversion (format 4): a word (`cents`, `unix_seconds`, `unix_millis`) or a divisor.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[cfg_attr(test, schemars(inline))]
#[serde(untagged)]
pub enum Convert {
    Word(String),
    Divide { divide_by: f64 },
}

impl Convert {
    /// A divisor a conversion can use: a finite number above 0. Any other (0, below 0, `.inf`,
    /// `.nan`) is refused (E035), and the field reads as null until it is right, never as a value
    /// divided by it (0.3.5: `divide_by: -1` turned a block on `amount < 1000` into a pass).
    pub fn divisor_ok(d: f64) -> bool {
        d.is_finite() && d > 0.0
    }

    /// "divided by 100", "Unix seconds to a time".
    pub fn words(&self) -> String {
        match self {
            Convert::Word(w) if w == "cents" => "cents, divided by 100".into(),
            Convert::Word(w) if w == "unix_seconds" => "Unix seconds, read as a time".into(),
            Convert::Word(w) if w == "unix_millis" => "Unix milliseconds, read as a time".into(),
            Convert::Word(w) => w.clone(),
            Convert::Divide { divide_by } => format!("divided by {}", divide_by),
        }
    }
}

/// A binding's `key:`: one column, or a list of them kept as `a, b`.
fn key_columns<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    match Option::<OneOrMany<Yaml>>::deserialize(d)? {
        None => Ok(String::new()),
        Some(k) => Ok(k
            .all()
            .iter()
            .map(|v| match v {
                Yaml::String(s) => s.trim().to_string(),
                Yaml::Number(n) => n.to_string(),
                other => serde_yaml::to_string(other).unwrap_or_default().trim().to_string(),
            })
            .collect::<Vec<_>>()
            .join(", ")),
    }
}

impl TypeSource {
    /// The key's columns: one, or several for a composite key.
    pub fn key_columns(&self) -> Vec<String> {
        self.key.split(',').map(|c| c.trim().to_string()).filter(|c| !c.is_empty()).collect()
    }
    /// A column written as a path inside a JSON column (`metadata.plan`): the column and the path.
    pub fn path_of(col: &str) -> Option<(&str, &str)> {
        col.split_once('.').filter(|(c, p)| !c.is_empty() && !p.is_empty())
    }
}

/// What holds a field's value a second time, where it is read from inside a JSON column (`email: metadata.contact.email`):
/// that column as the rows carry it, and each of these fields read from it whole or from a part the value is in
/// (`contact: metadata.contact`). Who may not see the field may not see those.
pub(crate) fn json_around<'a>(columns: &IndexMap<String, String>, fields: impl Iterator<Item = &'a String> + Clone, field: &str) -> Vec<String> {
    let Some(col) = columns.get(field) else { return Vec::new() };
    let mut out = Vec::new();
    for (i, _) in col.match_indices('.') {
        let part = &col[..i];
        if !fields.clone().any(|f| f.eq_ignore_ascii_case(part)) {
            out.push(part.to_string());
        }
        out.extend(fields.clone().filter(|f| columns.get(*f).unwrap_or(f).eq_ignore_ascii_case(part)).cloned());
    }
    out
}

/// Another binding of an entity's rows (format 4): a copy elsewhere (`authority: copy`, how far
/// behind it is) that analysts read, while `source:` stays the record and wins when they disagree.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct CopyBinding {
    pub connection: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub table: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub key: String,
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    pub columns: IndexMap<String, String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub tool: String,
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    #[cfg_attr(test, schemars(with = "indexmap::IndexMap<String, crate::surface::shape::Any>"))]
    pub params: IndexMap<String, Yaml>,
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    #[cfg_attr(test, schemars(with = "indexmap::IndexMap<String, OneOrMany<crate::surface::shape::Plain>>"))]
    pub filter: IndexMap<String, OneOrMany<Yaml>>,
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    #[cfg_attr(test, schemars(with = "indexmap::IndexMap<String, crate::surface::shape::Conversion>"))]
    pub convert: IndexMap<String, Convert>,
    /// How far behind the record it can be: `1h`, `1d`.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "scalar_opt")]
    #[cfg_attr(test, schemars(with = "Option<crate::surface::shape::Plain>"))]
    pub lag: Option<String>,
    /// `copy`, said or not: a copy never outranks the record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authority: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
}

impl CopyBinding {
    /// The copy as a binding, for the recipes `where_is` gives.
    pub fn binding(&self) -> TypeSource {
        TypeSource { connection: self.connection.clone(), table: self.table.clone(), key: self.key.clone(), columns: self.columns.clone(), tool: self.tool.clone(), params: self.params.clone(), filter: self.filter.clone(), convert: self.convert.clone(), decided: Vec::new() }
    }
}

/// Where the rows for a relationship (an edge table) live.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct EdgeSource {
    pub connection: String,
    pub table: String,
    pub from_key: String,
    pub to_key: String,
    #[serde(default)]
    pub columns: IndexMap<String, String>,
}

/// `types/*.yaml`
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct TypeDef {
    /// Its name (format 5 `entity:`; format 4 wrote `type:`, which also named a field's kind).
    #[serde(rename = "entity")]
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// The area (or `Area / Sub-area`) it is in (format 5 `area:`; format 4 wrote `domain:`).
    #[serde(default, rename = "area", skip_serializing_if = "Option::is_none")]
    pub domain: Option<String>,
    #[serde(default)]
    pub properties: IndexMap<String, PropertySpec>,
    #[serde(default)]
    pub relationships: IndexMap<String, RelationshipInline>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<TypeSource>,
    #[serde(default)]
    pub owner: String,
    #[serde(default)]
    pub tags: Vec<String>,
    /// Small inline reference data (regions, tiers, a handful of named things).
    #[serde(default)]
    #[cfg_attr(test, schemars(with = "Vec<indexmap::IndexMap<String, crate::surface::shape::Any>>"))]
    pub instances: Vec<IndexMap<String, Yaml>>,
    /// A standard identity (`schema:Order`, `https://…`); derived from the
    /// namespace and the name when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iri: Option<String>,
    /// This entity is a kind of another: every field, link and guardrail of that one applies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extends: Option<OneOrMany<String>>,
    /// Which of the parent's rows are this kind's: a parent field → one value or a list of
    /// values, all to match. Only with `extends`, never with an own `source`.
    #[serde(default, rename = "where", skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, schemars(with = "Option<indexmap::IndexMap<String, OneOrMany<crate::surface::shape::Plain>>>"))]
    pub where_: Option<IndexMap<String, OneOrMany<Yaml>>>,
    /// Field sets this entity includes (format 3): their fields are copied in, each marked with
    /// the set it came from. `[validity, { set: planned_actual, prefix: off_block }]`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub includes: Vec<Include>,
    /// Sample rows beside the real ones (format 3): `source:` says where the truth is, and
    /// `instances` and `validate` read these rows instead, saying so.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample: Option<TypeSource>,
    /// Who decided this, when and where (format 4): a list, newest last, each with its source.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub decided: Vec<Decision>,
    /// Fields this entity must never carry (format 4): `[subject, body, snippet]` on a pointer to a
    /// thread. Declaring one is an error (E034), and a row passed with one is refused by a check.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub forbidden: Vec<String>,
    /// Approved exceptions to a rule for one row of this entity (format 4): unlike a skip, which
    /// turns a rule off for every row an action takes, a waiver lets one row through one rule.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub waivers: Vec<Waiver>,
    /// Copies of these rows elsewhere (format 4): further bindings, each with `authority: copy`
    /// and its lag; `source:` is the record and wins when they disagree.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub copies: Vec<CopyBinding>,
    /// `rows: kinds` (format 4): this parent's rows are its kinds' rows, each kind bound on its
    /// own and found by its own key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rows: Option<String>,
    /// Hidden from summaries, search, exports and agents unless they ask (format 5). It changes what
    /// is shown, never what a check answers.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub private: bool,
    /// Replaced (format 5): since when, what to use instead, why. Kept for reading old reports; it
    /// never changes a verdict.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retired: Option<Retired>,
    /// Plain values no check reads (format 5): text, numbers, true or false, or lists of them, up to
    /// 20 keys and 2,000 characters (E038). Kept, shown and exported; never read by a check.
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    #[cfg_attr(test, schemars(with = "indexmap::IndexMap<String, crate::surface::shape::Extra>"))]
    pub extra: IndexMap<String, Yaml>,
    /// When a person should look at it again (preview `review-by@1`): a date, `2026-06-30`. Past
    /// it, `validate` (W166), `summary`, `describe` and `check` say so; it never changes a verdict.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "scalar_opt")]
    #[cfg_attr(test, schemars(with = "Option<crate::surface::shape::Plain>"))]
    pub review_by: Option<String>,
    /// The key of preview `extend@1` (#71): this file adds fields and rows to the entity of the same
    /// name a used pack or space defines, instead of replacing it. Only `properties:` and
    /// `instances:` may sit beside it. Gated before parsing by `preview::gate` (E037).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub extend: bool,
    /// Set by the loader: which file this came from.
    #[serde(skip_deserializing)]
    pub file: String,
    /// Set by `compose` for a used entity this space extends (`extend: true`): the space's file
    /// that adds to it, where its added fields and rows live and where `set_row` writes.
    #[serde(skip)]
    pub extension: Option<String>,
    /// Set by `compose`: each field an extension added → the file it is written in, in order.
    #[serde(skip)]
    pub added: IndexMap<String, String>,
    /// Set by `compose` for an extended entity: the file each of `instances` comes from, in order
    /// (the base's label for its own rows, the extension's file for each added one). Empty for
    /// every other entity.
    #[serde(skip)]
    pub row_from: Vec<String>,
    /// Set by the compiler: each field copied in from a field set → the set's name.
    /// Never written to a file; writers use own fields and `includes:` only.
    #[serde(skip)]
    pub from_set: IndexMap<String, String>,
    /// Set by the compiler: the parent's real name, when `extends` resolves.
    #[serde(skip)]
    pub parent: Option<String>,
    /// Set by the compiler: each field copied from an ancestor → the entity it comes from.
    /// Never written to a file; writers and exporters use own fields only.
    #[serde(skip)]
    pub inherited: IndexMap<String, String>,
    /// Set by the compiler: every `where` from this kind up its chain, combined (all must match).
    #[serde(skip)]
    pub where_all: IndexMap<String, Vec<Yaml>>,
    /// Set by the compiler for a `where` kind: the ancestor whose rows it picks from.
    #[serde(skip)]
    pub rows_of: Option<String>,
    /// Set by the compiler: `domain` was taken from the parent (the file says no area of its own).
    #[serde(skip)]
    pub domain_follows: bool,
    /// Set by the compiler: the space is format 5 on disk, so a `|` inside a composite key's part
    /// is written `\|` and a `\` as `\\` (format 5 spec, D3). A format 4 space read in memory joins
    /// the parts as before.
    #[serde(skip)]
    pub escaped_keys: bool,
}

impl TypeDef {
    /// The name `extends` gives, as written (the first of several).
    pub fn extends_name(&self) -> Option<String> {
        self.extends.as_ref().and_then(|e| e.all().into_iter().next())
    }
    /// The fields written in this entity's own file, not copied from a parent or a field set.
    pub fn own_properties(&self) -> impl Iterator<Item = (&String, &PropertySpec)> {
        self.properties.iter().filter(|(n, _)| !self.inherited.contains_key(*n) && !self.from_set.contains_key(*n))
    }
    /// Its own fields and those its field sets give it: every field but a parent's, what an export
    /// writes on the entity itself.
    pub fn local_properties(&self) -> impl Iterator<Item = (&String, &PropertySpec)> {
        self.properties.iter().filter(|(n, _)| !self.inherited.contains_key(*n))
    }
    /// The binding rows are read through: the sample when there is one, else the source.
    pub fn rows_binding(&self) -> Option<&TypeSource> {
        self.sample.as_ref().or(self.source.as_ref())
    }
    /// The fields whose values only some people may see (format 4): `sensitivity: personal` or
    /// `restricted`. `instances`, the SQL door and exports show them masked.
    pub fn masked_fields(&self) -> Vec<String> {
        self.properties
            .iter()
            .filter(|(_, p)| matches!(p, PropertySpec::Full(p) if p.masked()))
            .map(|(n, _)| n.clone())
            .collect()
    }
    /// Its inline rows as an export writes them: the value of each field in `masked` (`data::masked_in`: a personal or
    /// restricted one, a kind's mark on it too) left out (null), so an export never carries one (format 4).
    pub(crate) fn instances_for_export(&self, masked: &[String]) -> Vec<IndexMap<String, Yaml>> {
        self.instances
            .iter()
            .map(|row| row.iter().map(|(k, v)| (k.clone(), if masked.iter().any(|f| f.eq_ignore_ascii_case(k)) && !v.is_null() { Yaml::Null } else { v.clone() })).collect())
            .collect()
    }
    /// `rows: kinds`: its rows are its kinds'.
    pub fn rows_are_kinds(&self) -> bool {
        self.rows.as_deref().map(|r| r.trim().eq_ignore_ascii_case(ROWS_WORDS[0])).unwrap_or(false)
    }
    /// Its `where:` as an export writes it: none when its reader may not see all of it (`private::public_view`).
    pub fn where_written(&self) -> Option<&IndexMap<String, OneOrMany<Yaml>>> {
        self.where_.as_ref().filter(|w| !w.contains_key(crate::private::PLACEHOLDER))
    }
    /// A `where` kind: its rows are its parent's that match.
    pub fn is_where_kind(&self) -> bool {
        self.where_.as_ref().map(|w| !w.is_empty()).unwrap_or(false)
    }
    pub fn key_property(&self) -> Option<String> {
        self.properties
            .iter()
            .find(|(_, p)| p.normalize().key)
            .map(|(n, _)| n.clone())
    }
    /// Every field marked `key: true`, in order: several make a composite key (format 4), whose
    /// row key is their values joined with `|` (`2026-11-01|NYC`); in format 5 a `|` inside a part
    /// is written `\|` (`row_key`).
    pub fn key_properties(&self) -> Vec<String> {
        self.properties.iter().filter(|(_, p)| p.normalize().key).map(|(n, _)| n.clone()).collect()
    }
    /// A composite key: more than one field marked `key: true`.
    pub fn composite_key(&self) -> bool {
        self.key_properties().len() > 1
    }
}

/// A composite row key from its parts: joined with `|`; with `escaped` (format 5), a `\` in a part
/// written `\\` and a `|` written `\|` first, so two rows can no longer share one key by accident.
pub fn row_key(parts: &[String], escaped: bool) -> String {
    if !escaped {
        return parts.join("|");
    }
    parts.iter().map(|p| p.replace('\\', "\\\\").replace('|', "\\|")).collect::<Vec<_>>().join("|")
}

/// One field set an entity includes: by name, or with a prefix for its fields
/// (`{ set: planned_actual, prefix: off_block }` gives `off_block_scheduled_at`, …).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[cfg_attr(test, schemars(inline))]
#[serde(untagged)]
pub enum Include {
    Set(String),
    Prefixed(PrefixedInclude),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct PrefixedInclude {
    pub set: String,
    pub prefix: String,
}

impl Include {
    pub fn set(&self) -> &str {
        match self {
            Include::Set(s) => s,
            Include::Prefixed(p) => &p.set,
        }
    }
    pub fn prefix(&self) -> Option<&str> {
        match self {
            Include::Set(_) => None,
            Include::Prefixed(p) => Some(p.prefix.as_str()),
        }
    }
    /// The name a set's field gets on the entity: `off_block_scheduled_at`, or the field's own.
    pub fn field_name(&self, field: &str) -> String {
        match self.prefix() {
            Some(p) if !p.trim().is_empty() => format!("{}_{}", p.trim(), field),
            _ => field.to_string(),
        }
    }
}

/// `fields/*.yaml`: a named group of fields entities include (readiness spec, decision 7). Fields
/// only: no rows, no links, which is what keeps it from being a second kind of parent. A guardrail
/// may apply to it (format 4): it then runs on every entity that includes it.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct FieldSet {
    #[serde(rename = "field_set")]
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub properties: IndexMap<String, PropertySpec>,
    /// A standard identity (format 5); derived from the namespace and the name when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iri: Option<String>,
    /// Hidden from summaries, search, exports and agents unless they ask (format 5). It changes what
    /// is shown, never what a check answers.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub private: bool,
    /// Plain values no check reads (format 5): text, numbers, true or false, or lists of them, up to
    /// 20 keys and 2,000 characters (E038). Kept, shown and exported; never read by a check.
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    #[cfg_attr(test, schemars(with = "indexmap::IndexMap<String, crate::surface::shape::Extra>"))]
    pub extra: IndexMap<String, Yaml>,
    /// When a person should look at it again (preview `review-by@1`): a date, `2026-06-30`. Past
    /// it, `validate` (W166), `summary`, `describe` and `check` say so; it never changes a verdict.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "scalar_opt")]
    #[cfg_attr(test, schemars(with = "Option<crate::surface::shape::Plain>"))]
    pub review_by: Option<String>,
    #[serde(skip_deserializing)]
    pub file: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Default)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[cfg_attr(test, schemars(inline))]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Info,
    #[default]
    Warn,
    Block,
}

impl std::fmt::Display for Severity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Severity::Info => write!(f, "info"),
            Severity::Warn => write!(f, "warn"),
            Severity::Block => write!(f, "block"),
        }
    }
}

/// `constraints/**/*.yaml` — each file holds a `constraints:` list.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Constraint {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// A type name, a relationship name, or an action name.
    pub applies_to: String,
    /// CEL expression. `A implies B` is accepted as sugar for `!(A) || (B)`.
    pub rule: String,
    /// Optional SQL predicate for data-level checks (Phase 2, DuckDB).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sql: Option<String>,
    #[serde(default)]
    pub severity: Severity,
    #[serde(default)]
    pub rationale: String,
    #[serde(default)]
    pub owner: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iri: Option<String>,
    /// Who decided this, when and where (format 4): a list, newest last, each with its source.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub decided: Vec<Decision>,
    /// Hidden from summaries, search, exports and agents unless they ask (format 5). It changes what
    /// is shown, never what a check answers.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub private: bool,
    /// Plain values no check reads (format 5): text, numbers, true or false, or lists of them, up to
    /// 20 keys and 2,000 characters (E038). Kept, shown and exported; never read by a check.
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    #[cfg_attr(test, schemars(with = "indexmap::IndexMap<String, crate::surface::shape::Extra>"))]
    pub extra: IndexMap<String, Yaml>,
    /// When a person should look at it again (preview `review-by@1`): a date, `2026-06-30`. Past
    /// it, `validate` (W166), `summary`, `describe` and `check` say so; it never changes a verdict.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "scalar_opt")]
    #[cfg_attr(test, schemars(with = "Option<crate::surface::shape::Plain>"))]
    pub review_by: Option<String>,
    #[serde(skip_deserializing)]
    pub file: String,
}

/// Which edge an action creates or removes, in terms of its inputs.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct EdgeRef {
    pub relationship: String,
    /// Name of the action input that is the `from` side.
    pub from: String,
    /// Name of the action input that is the `to` side.
    pub to: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Effect {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub create: Option<EdgeRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remove: Option<EdgeRef>,
}

/// A rule an action's check leaves out, and why. A skip with no reason is an error (E028).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Skip {
    /// The guardrail's id.
    pub id: String,
    #[serde(default)]
    pub reason: String,
    /// Who decided the exception and when (format 4; BACKLOG #23): a name or a role, and a date.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "scalar_opt")]
    #[cfg_attr(test, schemars(with = "Option<crate::surface::shape::Plain>"))]
    pub at: Option<String>,
    /// Where it was decided: one source, as a decision's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<DecisionSource>,
}

/// `actions/*.yaml` — the things an agent is allowed to do.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ActionDef {
    #[serde(rename = "action")]
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// input name → what it takes, as written: an entity (`Gate`), one of several
    /// (`EmailThread | SlackThread`), optional (`Client?`), or a value (`string`, `integer`,
    /// `number`, `boolean`, `date`, `datetime`, `enum[open, won]`). Format 4 also takes
    /// `{ type, optional, values }` and keeps it in that short form. `ActionDef::input` reads it.
    #[serde(default, deserialize_with = "action_inputs")]
    #[cfg_attr(test, schemars(with = "indexmap::IndexMap<String, crate::surface::shape::Input>"))]
    pub inputs: IndexMap<String, String>,
    #[serde(default)]
    pub effects: Vec<Effect>,
    /// Constraint IDs to evaluate besides those its check runs by itself (the rules on the
    /// action, on each input's entity, its parents and its links): a rule on something that is
    /// not an input, say.
    #[serde(default)]
    pub checks: Vec<String>,
    /// Rules its check would run that it leaves out, each with the written reason
    /// (`skips: [{ id: BAG-020, reason: "offloading happens before screening" }]`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skips: Vec<Skip>,
    /// Who approves it, by its inputs (format 5): a list of `{ when, by }`, the first entry whose
    /// `when` holds applies, and an entry with no `when` is "otherwise". Format 4 wrote one line of
    /// text, `requires_approval_from:`, which `migrate` writes as one entry.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub approvals: Vec<Approval>,
    /// The approvals in words, set by the loader (`Approval::words`): one entry with no `when` is
    /// its `by` as written, byte for byte, so a moved action answers as it did in format 4.
    #[serde(skip)]
    pub requires_approval_from: String,
    /// The callers (agents, by name) that may ask for it (format 5); `[nobody]` is no agent. Absent:
    /// any caller.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub may_be_called_by: Vec<String>,
    /// The key of `test-flag@1`, the preview that exists only in test builds (format freeze spec
    /// F2): a real, strict key, gated before parsing by `preview::gate`. No preview ships in 0.4.0.
    #[cfg(test)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub test_flag: Option<bool>,
    #[serde(default)]
    pub side_effects: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iri: Option<String>,
    /// Who decided this, when and where (format 4): a list, newest last, each with its source.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub decided: Vec<Decision>,
    /// Approved exceptions to a rule for one row an input carries, in this action only (format 4).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub waivers: Vec<Waiver>,
    /// The function that does it (format 4): an action is the gate, a function the operation.
    /// `does: send_report`, `does: { function: send_report, with: { to: "{{client.email}}" } }`, or a
    /// list of `{ when: 'run.kind == "train"', function: train_model }`. Lorefile never calls it.
    /// Kept as written and read by `does_steps`, so a mistake is said in words (E031).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, schemars(with = "Option<crate::surface::shape::Does>"))]
    pub does: Option<Yaml>,
    /// Hidden from summaries, search, exports and agents unless they ask (format 5). It changes what
    /// is shown, never what a check answers.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub private: bool,
    /// Replaced (format 5): since when, what to use instead, why. Kept for reading old reports; it
    /// never changes a verdict.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retired: Option<Retired>,
    /// Plain values no check reads (format 5): text, numbers, true or false, or lists of them, up to
    /// 20 keys and 2,000 characters (E038). Kept, shown and exported; never read by a check.
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    #[cfg_attr(test, schemars(with = "indexmap::IndexMap<String, crate::surface::shape::Extra>"))]
    pub extra: IndexMap<String, Yaml>,
    /// When a person should look at it again (preview `review-by@1`): a date, `2026-06-30`. Past
    /// it, `validate` (W166), `summary`, `describe` and `check` say so; it never changes a verdict.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "scalar_opt")]
    #[cfg_attr(test, schemars(with = "Option<crate::surface::shape::Plain>"))]
    pub review_by: Option<String>,
    #[serde(skip_deserializing)]
    pub file: String,
}

impl ActionDef {
    /// The action as an answer shows it: its keys as written, and `requires_approval_from` (the
    /// approvals in words), which is no key of the file.
    pub fn answer_json(&self) -> serde_json::Value {
        let mut j = serde_json::to_value(self).unwrap_or(serde_json::Value::Null);
        if let Some(o) = j.as_object_mut() {
            o.insert("requires_approval_from".into(), serde_json::Value::String(self.requires_approval_from.clone()));
        }
        j
    }
}

/// One entry of an action's `approvals:` (format 5): who approves (`by`: a name, a list of names
/// that each approve, or `nobody`) when its rule over the action's inputs holds (`when`; none is
/// "otherwise").
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Approval {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<String>,
    pub by: OneOrMany<String>,
}

/// The kept word for "no one approves" in an approval's `by`, and "no agent" in `may_be_called_by`.
pub const NOBODY: &str = "nobody";

impl Approval {
    /// The names in `by`, trimmed, without `nobody`.
    pub fn names(&self) -> Vec<String> {
        self.by.all().into_iter().map(|n| n.trim().to_string()).filter(|n| !n.is_empty() && !n.eq_ignore_ascii_case(NOBODY)).collect()
    }

    /// The whole list in words, as `requires_approval_from` said it in format 4: one entry with no
    /// `when` is its names joined with " and " (one name is kept exactly as written); `nobody` or no
    /// entry is empty; several entries read "Store manager when amount <= 500; Owner otherwise".
    pub fn words(list: &[Approval]) -> String {
        match list {
            [] => String::new(),
            [one] if one.when.as_deref().is_none_or(|w| w.trim().is_empty()) => match one.by.all().as_slice() {
                [n] if !n.trim().eq_ignore_ascii_case(NOBODY) => n.clone(),
                _ => one.names().join(" and "),
            },
            many => many
                .iter()
                .map(|a| {
                    let who = if a.names().is_empty() { NOBODY.to_string() } else { a.names().join(" and ") };
                    match a.when.as_deref().map(str::trim).filter(|w| !w.is_empty()) {
                        Some(w) => format!("{} when {}", who, w),
                        None => format!("{} otherwise", who),
                    }
                })
                .collect::<Vec<_>>()
                .join("; "),
        }
    }

    /// `words` as a format 4 space read in memory answers it: one entry with no `when` and one name
    /// is that name exactly as written, the word `Nobody` (in any capitals) too, as 0.3.x answered
    /// `requires_approval_from: Nobody` (0.4.0 review, E7). In format 5 `nobody` is the kept word,
    /// and `words` says no one.
    /// What a format 4 space answers for an action's approver (0.4.0 review E7, re-check R3):
    /// `words_as_written`, except a shipped pack's one entry `by: nobody`, which reads `none`, the
    /// word every 0.3.x pack wrote for its read-only guards: a format 4 space on a pack answers as
    /// 0.3.6 did. `from_pack` is true for an action read from a pack (`uses/pack-…`).
    pub fn words_for_format_4(list: &[Approval], from_pack: bool) -> String {
        if from_pack {
            if let [one] = list {
                let no_when = one.when.as_deref().is_none_or(|w| w.trim().is_empty());
                if no_when && matches!(one.by.all().as_slice(), [n] if n.trim().eq_ignore_ascii_case("nobody")) {
                    return "none".to_string();
                }
            }
        }
        Approval::words_as_written(list)
    }

    pub fn words_as_written(list: &[Approval]) -> String {
        match list {
            [one] if one.when.as_deref().is_none_or(|w| w.trim().is_empty()) => match one.by.all().as_slice() {
                [n] => n.clone(),
                _ => Approval::words(list),
            },
            _ => Approval::words(list),
        }
    }
}

/// `retired:` on a definition (format 5): replaced, with a successor. `use` and `reason` are optional.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Retired {
    /// The day it was retired, `2026-11-03`.
    #[serde(deserialize_with = "scalar")]
    #[cfg_attr(test, schemars(with = "crate::surface::shape::Plain"))]
    pub since: String,
    /// The definition to use instead.
    #[serde(default, rename = "use", skip_serializing_if = "Option::is_none")]
    pub successor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// One function an action's `does:` names: when (a rule over the action's inputs; empty is
/// always), which function, and how its inputs are filled (`{{input}}` or `{{input.field}}`).
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct DoesStep {
    pub when: String,
    pub function: String,
    pub with: IndexMap<String, Yaml>,
}

/// The values an action input may take instead of an entity (format 4, item 9).
pub const INPUT_VALUES: [&str; 6] = ["string", "integer", "number", "boolean", "date", "datetime"];

/// What one action input takes, read from what is written (format 4, item 9).
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct InputSpec {
    /// The entities it may be, in the order written: one, or several for `A | B`; empty for a value.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub entities: Vec<String>,
    /// The value it takes when it is no entity: string, integer, number, boolean, date, datetime or enum.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    /// For `enum[…]`: the values it may take.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub values: Vec<String>,
    /// It may be left out (`Client?`).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub optional: bool,
}

impl InputSpec {
    /// `Gate`, `A | B`, `Client?`, `string`, `enum[open, won]?`; a word that names no value is
    /// taken as an entity (`validate` says when there is none: E005).
    pub fn parse(s: &str) -> InputSpec {
        let mut t = s.trim();
        let mut spec = InputSpec::default();
        if let Some(x) = t.strip_suffix('?') {
            spec.optional = true;
            t = x.trim();
        }
        if t.len() >= 4 && t[..4].eq_ignore_ascii_case("enum") {
            let rest = t[4..].trim();
            if let Some(inner) = rest.strip_prefix('[').and_then(|x| x.strip_suffix(']')) {
                spec.value = Some("enum".into());
                spec.values = inner.split([',', '|']).map(|v| v.trim().trim_matches(|c| c == '"' || c == '\'').to_string()).filter(|v| !v.is_empty()).collect();
                return spec;
            }
        }
        let alts: Vec<String> = t.split('|').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect();
        if let [one] = alts.as_slice() {
            if let Some(v) = INPUT_VALUES.iter().find(|v| v.eq_ignore_ascii_case(one)) {
                spec.value = Some(v.to_string());
                return spec;
            }
        }
        spec.entities = alts;
        spec
    }

    /// Written back in its short form: `A | B`, `Client?`, `enum[open, won]`.
    pub fn text(&self) -> String {
        let base = match &self.value {
            Some(v) if v == "enum" => format!("enum[{}]", self.values.join(", ")),
            Some(v) => v.clone(),
            None => self.entities.join(" | "),
        };
        if self.optional { format!("{}?", base) } else { base }
    }

    /// A value, not a row.
    pub fn is_value(&self) -> bool {
        self.value.is_some()
    }

    /// One of several entities.
    pub fn is_either(&self) -> bool {
        self.entities.len() > 1
    }

    /// Written with format 4's spellings: optional, either-or, or a value.
    pub fn is_format_4(&self) -> bool {
        self.optional || self.is_either() || self.is_value()
    }

    /// "a Gate", "an EmailThread, a SlackThread or a CallNote", "a date", "one of open, won"; with
    /// ", optional" when it may be left out.
    pub fn words(&self) -> String {
        let a = |w: &str| if w.starts_with(|c: char| "AEIOUaeiou".contains(c)) { format!("an {}", w) } else { format!("a {}", w) };
        let base = match (&self.value, self.entities.as_slice()) {
            (Some(v), _) if v == "enum" => format!("one of {}", self.values.join(", ")),
            (Some(v), _) => a(v),
            (None, []) => "nothing".into(),
            (None, [one]) => a(one),
            (None, many) => {
                let words: Vec<String> = many.iter().map(|e| a(e)).collect();
                format!("{} or {}", words[..words.len() - 1].join(", "), words[words.len() - 1])
            }
        };
        if self.optional { format!("{}, optional", base) } else { base }
    }
}

/// An action's `inputs:`, each kept in its short form: `{ type: Client, optional: true }` is
/// `Client?`, `{ type: enum, values: [a, b] }` is `enum[a, b]`, `{ type: [A, B] }` is `A | B`.
fn action_inputs<'de, D: serde::Deserializer<'de>>(d: D) -> Result<IndexMap<String, String>, D::Error> {
    let raw: Option<IndexMap<String, Yaml>> = Option::deserialize(d)?;
    let mut out = IndexMap::new();
    for (name, v) in raw.unwrap_or_default() {
        let text = input_text(&v).map_err(|e| serde::de::Error::custom(format!("input `{}`: {}", name, e)))?;
        out.insert(name, text);
    }
    Ok(out)
}

/// The word `rows:` takes on a parent (format 4): its rows are its kinds'.
pub const ROWS_WORDS: [&str; 1] = ["kinds"];

/// The word a link's `resolved:` takes (format 4): no field here names the other end.
pub const RESOLVED_WORDS: [&str; 1] = ["elsewhere"];

/// What a derived metric's `op:` does (format 4); another word is refused (E033).
pub const DERIVED_OPS: [&str; 5] = ["add", "subtract", "multiply", "divide", "ratio"];

/// How a function runs (`runs.kind`); another word is refused (E014).
pub const RUNS_KINDS: [&str; 3] = ["mcp", "http", "manual"];

/// A decision's `status:` (format 4); another word is refused.
pub const DECISION_STATUS: [&str; 3] = ["decided", "open", "conflict"];

/// The keys an action input's long form takes (`input_text`): every other is refused.
pub const INPUT_KEYS: [&str; 4] = ["type", "one_of", "values", "optional"];

/// The keys a step of an action's `does:` takes (`ActionDef::does_steps`): every other is refused.
pub const DOES_KEYS: [&str; 3] = ["function", "when", "with"];

fn input_text(v: &Yaml) -> Result<String, String> {
    let list = |x: &Yaml| -> Result<Vec<String>, String> {
        match x {
            Yaml::String(s) => Ok(vec![s.trim().to_string()]),
            Yaml::Sequence(items) => items.iter().map(|i| match i {
                Yaml::String(s) => Ok(s.trim().to_string()),
                Yaml::Number(n) => Ok(n.to_string()),
                Yaml::Bool(b) => Ok(b.to_string()),
                _ => Err("each one is a name".to_string()),
            }).collect(),
            _ => Err("a name or a list of names".into()),
        }
    };
    match v {
        Yaml::String(s) => Ok(s.trim().to_string()),
        Yaml::Mapping(m) => {
            let (mut types, mut values, mut optional) = (Vec::new(), Vec::new(), false);
            for (k, x) in m {
                let k = k.as_str().unwrap_or("");
                // the keys it reads are a list the format guard compares with its own (`surface`)
                if !INPUT_KEYS.contains(&k) {
                    return Err(format!("an input takes type (an entity, several, or a value), one_of, values (for an enum) and optional, not `{}`", k));
                }
                match k {
                    "type" | "one_of" => types = list(x)?,
                    "values" => values = list(x)?,
                    _ => optional = x.as_bool().ok_or("`optional` is true or false")?,
                }
            }
            let mut text = if !values.is_empty() {
                if !(types.is_empty() || types.len() == 1 && types[0].eq_ignore_ascii_case("enum")) {
                    return Err("`values` goes with `type: enum`".into());
                }
                format!("enum[{}]", values.join(", "))
            } else if types.is_empty() {
                return Err("say its `type`: an entity, several (`[EmailThread, SlackThread]`), or a value (string, integer, number, boolean, date, datetime, enum)".into());
            } else {
                types.join(" | ")
            };
            if optional {
                text.push('?');
            }
            Ok(text)
        }
        _ => Err("an entity's name, `A | B`, `Name?`, a value (string, integer, number, boolean, date, datetime, enum[a, b]), or `{ type, optional, values }`".into()),
    }
}

impl ActionDef {
    /// What one input takes, read from what is written.
    pub fn input(&self, name: &str) -> Option<InputSpec> {
        self.inputs.get(name).map(|s| InputSpec::parse(s))
    }

    /// Each input with each entity it may be: an either-or input once per entity, a value input
    /// never. What the check, `describe` and the views read as "the entities this action takes".
    pub fn input_entities(&self) -> Vec<(String, String)> {
        self.inputs.iter().flat_map(|(n, s)| InputSpec::parse(s).entities.into_iter().map(move |e| (n.clone(), e))).collect()
    }

    /// The entities it takes, once each, in the order written.
    pub fn entities_taken(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for (_, e) in self.input_entities() {
            if !out.contains(&e) {
                out.push(e);
            }
        }
        out
    }

    /// The functions `does:` names, read from what is written; an error in words when it is not
    /// a name, a `{function, when, with}` or a list of them.
    pub fn does_steps(&self) -> Result<Vec<DoesStep>, String> {
        let Some(v) = &self.does else { return Ok(Vec::new()) };
        let one = |v: &Yaml| -> Result<DoesStep, String> {
            match v {
                Yaml::String(name) => Ok(DoesStep { function: name.trim().to_string(), ..Default::default() }),
                Yaml::Mapping(m) => {
                    let mut step = DoesStep::default();
                    for (k, x) in m {
                        let k = k.as_str().unwrap_or("");
                        if !DOES_KEYS.contains(&k) {
                            return Err(format!("a `does:` entry takes function, when and with, not `{}`", k));
                        }
                        match k {
                            "function" => step.function = x.as_str().map(|s| s.trim().to_string()).ok_or("`function` is the function's name")?,
                            "when" => step.when = x.as_str().map(|s| s.trim().to_string()).ok_or("`when` is a rule over the action's inputs, in quotes")?,
                            _ => step.with = serde_yaml::from_value(x.clone()).map_err(|_| "`with` maps each of the function's inputs to a value, `{{input}}` or `{{input.field}}`".to_string())?,
                        }
                    }
                    if step.function.is_empty() {
                        return Err("a `does:` entry names its `function`".into());
                    }
                    Ok(step)
                }
                _ => Err("`does:` is a function's name, `{function, when, with}`, or a list of them".into()),
            }
        };
        match v {
            Yaml::Null => Ok(Vec::new()),
            Yaml::Sequence(l) => l.iter().map(one).collect(),
            other => Ok(vec![one(other)?]),
        }
    }
}

/// `sources/*.yaml`
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct SourceDef {
    pub connection: String,
    /// csv | parquet | postgres | mysql | snowflake | bigquery | duckdb | s3 | mcp | …
    pub kind: String,
    #[serde(default)]
    pub description: String,
    /// For `kind: mcp`: the MCP server name as the agent has it configured (e.g. `meta-ads`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server: Option<String>,
    /// For file kinds: folder (relative to the ontology root) holding the tables.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Who answers for the system: a person or a team, written as owners are elsewhere.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    /// How far its rows are the truth: `system_of_record`, `copy`, `feed` or `model_output`
    /// (`SOURCE_AUTHORITY`). Another word is kept and warned about (W129).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authority: Option<String>,
    /// Who may see its rows: `public`, `internal`, `restricted` or `personal`
    /// (`SOURCE_SENSITIVITY`). Another word is kept and warned about (W129).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sensitivity: Option<String>,
    /// How long it keeps rows, in words: `90 days`, `7 years`, `until the flight closes`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retention: Option<String>,
    /// Whether the system exists yet: `live` (absent is live), `planned` (decided, being built) or
    /// `proposed` (an idea). Every binding on a source that isn't live says so (0.3.4 item 12). Not
    /// a format change: an older Lorefile reads it as a plain setting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    /// Who decided this, when and where (format 4): a list, newest last, each with its source.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub decided: Vec<Decision>,
    /// A standard identity (format 5); derived from the namespace and the name when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iri: Option<String>,
    /// Hidden from summaries, search, exports and agents unless they ask (format 5). It changes what
    /// is shown, never what a check answers.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub private: bool,
    /// Replaced (format 5): since when, what to use instead, why. Kept for reading old reports; it
    /// never changes a verdict.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retired: Option<Retired>,
    /// Plain values no check reads (format 5): text, numbers, true or false, or lists of them, up to
    /// 20 keys and 2,000 characters (E038). Kept, shown and exported; never read by a check.
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    #[cfg_attr(test, schemars(with = "indexmap::IndexMap<String, crate::surface::shape::Extra>"))]
    pub extra: IndexMap<String, Yaml>,
    /// Everything else (account, database, host…). Secrets stay in env vars.
    #[serde(flatten)]
    #[cfg_attr(test, schemars(with = "indexmap::IndexMap<String, crate::surface::shape::Any>"))]
    pub config: IndexMap<String, Yaml>,
    #[serde(skip_deserializing)]
    pub file: String,
}

/// A source's `authority:` words, each with how the page says it. Optional and not a format
/// change: an older Lorefile reads these four fields as plain settings (`config`).
pub const SOURCE_AUTHORITY: [(&str, &str); 4] = [
    ("system_of_record", "System of record"),
    ("copy", "A copy"),
    ("feed", "A feed"),
    ("model_output", "Model output"),
];

/// A source's `sensitivity:` words (`personal` as fields are tagged), each with the page's words.
pub const SOURCE_SENSITIVITY: [(&str, &str); 4] = [("public", "Public"), ("internal", "Internal"), ("restricted", "Restricted"), ("personal", "Personal data")];

/// `glossary.yaml`
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Glossary {
    #[serde(default)]
    pub terms: Vec<GlossaryTerm>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct GlossaryTerm {
    pub term: String,
    /// The canonical type, relationship, or action this word refers to.
    pub means: String,
    /// Where the word means this (format 4): an area, or a pack's prefix. One word may mean one
    /// thing in each, and W117 stays quiet about it.
    #[serde(default, rename = "in", skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    #[serde(default)]
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iri: Option<String>,
    /// Who decided this, when and where (format 4): a list, newest last, each with its source.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub decided: Vec<Decision>,
    /// Set by the loader: which file the word is written in (`glossary.yaml`, `glossary/sales.yaml`).
    /// Never written to a file.
    #[serde(skip)]
    pub file: String,
    /// Hidden from summaries, search, exports and agents unless they ask (format 5). It changes what
    /// is shown, never what a check answers.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub private: bool,
    /// Replaced (format 5): since when, what to use instead, why. Kept for reading old reports; it
    /// never changes a verdict.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retired: Option<Retired>,
    /// Plain values no check reads (format 5): text, numbers, true or false, or lists of them, up to
    /// 20 keys and 2,000 characters (E038). Kept, shown and exported; never read by a check.
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    #[cfg_attr(test, schemars(with = "indexmap::IndexMap<String, crate::surface::shape::Extra>"))]
    pub extra: IndexMap<String, Yaml>,
    /// When a person should look at it again (preview `review-by@1`): a date, `2026-06-30`. Past
    /// it, `validate` (W166), `summary`, `describe` and `check` say so; it never changes a verdict.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "scalar_opt")]
    #[cfg_attr(test, schemars(with = "Option<crate::surface::shape::Plain>"))]
    pub review_by: Option<String>,
}

impl GlossaryTerm {
    /// The file it is written in, or `glossary.yaml` for a word made in memory.
    pub fn file_or_default(&self) -> &str {
        if self.file.is_empty() { "glossary.yaml" } else { &self.file }
    }
}

// ---- list wrappers so a file can hold several objects ----

/// A named number: what it means, where it comes from, who owns it. Lives in
/// `logic/*.yaml` under `metrics:`. `success` is the conventional name for the
/// one number a business is run on, so packs and prompts can ask for it anywhere.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct MetricDef {
    #[serde(rename = "metric")]
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// Where the number comes from when it has one definition.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<MetricSource>,
    /// Several definitions chosen by a condition: one per product line, market, channel.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub variants: Vec<MetricVariant>,
    /// day | week | month | campaign …: the level the number is meaningful at; or, format 4,
    /// `{ per: [date, channel], table: [order_id, line_id] }`.
    #[serde(default, skip_serializing_if = "Grain::is_empty")]
    pub grain: Grain,
    /// Format 4: which timestamp it is booked on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time: Option<TimeSpec>,
    /// Format 4: the table's dimensions a sum must pin to one value (a model, a window).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub must_fix: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<WindowSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<UnitSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub events: Option<EventsSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cohort: Option<CohortSpec>,
    /// A segment read as of the period (`Plan.tier`): the plan the customer had then, not now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub as_of: Option<String>,
    /// How long until a period's number stops changing (`7d`), and how often it is refreshed (`15m`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settles_after: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refreshed: Option<String>,
    /// Format 4: made from other metrics.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub derived: Option<DerivedSpec>,
    /// Format 4: bases this metric adds on purpose (with the decision behind it in `decided:`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub combines: Vec<Basis>,
    /// Set by the loader: the `when` of each variant this space's params rule out (format 4).
    #[serde(skip)]
    pub not_here: Vec<String>,
    /// A full SQL definition when a source recipe is not enough.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sql: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub owner: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub caveats: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// What kind of number this is: counted, attributed, modelled or read from a test.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub basis: Option<Basis>,
    /// Who decided this, when and where (format 4): a list, newest last, each with its source.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub decided: Vec<Decision>,
    /// A standard identity (format 5); derived from the namespace and the name when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iri: Option<String>,
    /// Hidden from summaries, search, exports and agents unless they ask (format 5). It changes what
    /// is shown, never what a check answers.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub private: bool,
    /// Replaced (format 5): since when, what to use instead, why. Kept for reading old reports; it
    /// never changes a verdict.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retired: Option<Retired>,
    /// Plain values no check reads (format 5): text, numbers, true or false, or lists of them, up to
    /// 20 keys and 2,000 characters (E038). Kept, shown and exported; never read by a check.
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    #[cfg_attr(test, schemars(with = "indexmap::IndexMap<String, crate::surface::shape::Extra>"))]
    pub extra: IndexMap<String, Yaml>,
    /// When a person should look at it again (preview `review-by@1`): a date, `2026-06-30`. Past
    /// it, `validate` (W166), `summary`, `describe` and `check` say so; it never changes a verdict.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "scalar_opt")]
    #[cfg_attr(test, schemars(with = "Option<crate::surface::shape::Plain>"))]
    pub review_by: Option<String>,
    #[serde(skip_deserializing)]
    pub file: String,
}

/// What kind of number a metric is. The grade in `trust.yaml` says who stands
/// behind the definition; `basis` says what the number is made of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[cfg_attr(test, schemars(inline))]
#[serde(rename_all = "snake_case")]
pub enum Basis {
    /// Counted from the business's own records: what happened.
    Transactional,
    /// Credit a platform or an attribution rule assigns to a channel.
    Attributed,
    /// An estimate from a statistical model.
    Modelled,
    /// Read from a controlled test, for that test's cells and dates only.
    Experimental,
    /// What people say (a survey's answers): format 4.
    SelfReported,
    /// What a contract says will be paid (recurring revenue, an exposure): format 4.
    Contracted,
    /// What a schedule says will happen (the next bill): format 4.
    Scheduled,
    /// A shared amount split by a rule (a cloud bill across customers): format 4.
    Allocated,
    /// A price offered and not yet agreed (an open pipeline's value): format 4.
    Quoted,
    /// A budget, a target, a forecast a person set: format 5.
    Planned,
    /// Counted figures multiplied by an assumed factor (emissions from fuel burnt): format 5.
    Calculated,
}

impl Basis {
    /// Every basis word, the first four as format 3 had them.
    pub const ALL: [Basis; 11] = [Basis::Transactional, Basis::Attributed, Basis::Modelled, Basis::Experimental, Basis::SelfReported, Basis::Contracted, Basis::Scheduled, Basis::Allocated, Basis::Quoted, Basis::Planned, Basis::Calculated];

    pub fn word(&self) -> &'static str {
        match self {
            Basis::Transactional => "transactional",
            Basis::Attributed => "attributed",
            Basis::Modelled => "modelled",
            Basis::Experimental => "experimental",
            Basis::SelfReported => "self_reported",
            Basis::Contracted => "contracted",
            Basis::Scheduled => "scheduled",
            Basis::Allocated => "allocated",
            Basis::Quoted => "quoted",
            Basis::Planned => "planned",
            Basis::Calculated => "calculated",
        }
    }

    pub fn parse(s: &str) -> Option<Basis> {
        let w = s.trim().to_ascii_lowercase().replace([' ', '-'], "_");
        Basis::ALL.into_iter().find(|b| b.word() == w)
    }

    /// The words, joined: "transactional, attributed, …, quoted".
    pub fn words() -> String {
        Basis::ALL.iter().map(|b| b.word()).collect::<Vec<_>>().join(", ")
    }

    /// Added in format 4.
    pub fn is_format_4(&self) -> bool {
        matches!(self, Basis::SelfReported | Basis::Contracted | Basis::Scheduled | Basis::Allocated | Basis::Quoted)
    }
}

/// A metric's grain: the old words (`day`, `campaign`), or as structure (format 4): what one
/// number is per, and what one row of its table is.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[cfg_attr(test, schemars(inline))]
#[serde(untagged)]
pub enum Grain {
    Words(String),
    Spec(GrainSpec),
}

impl Default for Grain {
    fn default() -> Self {
        Grain::Words(String::new())
    }
}

impl Grain {
    /// "day", or "per attribution_date, channel" for a structured grain.
    pub fn words(&self) -> String {
        match self {
            Grain::Words(w) => w.trim().to_string(),
            Grain::Spec(g) => g.per.join(", "),
        }
    }
    pub fn is_empty(&self) -> bool {
        self.words().is_empty()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct GrainSpec {
    /// What one number is per: `[attribution_date, channel]`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub per: Vec<String>,
    /// What one row of the table is: `[purchase_event_id, touchpoint_event_id, credit_model, window_days]`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub table: Vec<String>,
}

/// Which timestamp a number is booked on, of which entity, in which zone (format 4).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct TimeSpec {
    pub field: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub of: Option<String>,
    /// `UTC`, an IANA name, `{{time_zone}}` (the space's), or `Entity.field` (a row's own zone).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zone: Option<String>,
}

/// A lookback or attribution window a number depends on (format 4): which parameter picks it,
/// the values it may take, the default, what it counts from and which way.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct WindowSpec {
    pub param: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(test, schemars(with = "Vec<crate::surface::shape::Plain>"))]
    pub values: Vec<Yaml>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, schemars(with = "Option<crate::surface::shape::Plain>"))]
    pub default: Option<Yaml>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor: Option<String>,
    /// `before` or `after` the anchor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direction: Option<String>,
}

/// What a number is counted in (format 4): a word (`USD`, `MAR`, `credits`, `orders`), or the
/// field each row's currency is in (`{currency_from: currency}`, never converted).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[cfg_attr(test, schemars(inline))]
#[serde(untagged)]
pub enum UnitSpec {
    Word(String),
    From(UnitFrom),
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct UnitFrom {
    pub currency_from: String,
}

impl UnitSpec {
    /// "USD", or "the currency in `currency`".
    pub fn words(&self) -> String {
        match self {
            UnitSpec::Word(w) => w.trim().to_string(),
            UnitSpec::From(f) => format!("the currency in `{}`", f.currency_from),
        }
    }
}

/// Which events count (format 4): names or patterns ending in `*`, and the ones left out.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct EventsSpec {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub include: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exclude: Vec<String>,
}

/// A cohort number (format 4): rows grouped by one date, the outcome counted within a window.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct CohortSpec {
    pub field: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome_within: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome_field: Option<String>,
}

/// A metric made from other metrics (format 4): `revenue[collected]` names a variant by its
/// `name:`. The basis rule applies to the inputs: never add numbers of different basis, unless the
/// metric says `combines:` those bases with the decision behind it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct DerivedSpec {
    pub from: Vec<String>,
    /// add, subtract, multiply, divide (or ratio).
    pub op: String,
}

/// A recipe for fetching a metric: a connection plus a table or an MCP tool,
/// an optional filter, and what to measure in the rows that come back.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct MetricSource {
    pub connection: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub table: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub tool: String,
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    #[cfg_attr(test, schemars(with = "indexmap::IndexMap<String, crate::surface::shape::Any>"))]
    pub params: IndexMap<String, Yaml>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub filter: String,
    /// `count distinct order_id`, `sum(revenue)` …
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub measure: String,
}

impl MetricSource {
    /// No recipe at all (a derived variant's).
    pub fn is_empty(&self) -> bool {
        self.connection.is_empty() && self.table.is_empty() && self.tool.is_empty() && self.filter.is_empty() && self.measure.is_empty() && self.params.is_empty()
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct MetricVariant {
    /// A condition in plain words or CEL: `product_line == "saas"`.
    pub when: String,
    /// A short name, so a derived metric can say `revenue[collected]` (format 4).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default)]
    pub description: String,
    /// Where it comes from; empty for a variant `derived:` from other metrics.
    #[serde(default, skip_serializing_if = "MetricSource::is_empty")]
    pub source: MetricSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub derived: Option<DerivedSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<UnitSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time: Option<TimeSpec>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub must_fix: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<WindowSpec>,
    /// When variants differ (store orders are transactional, Meta's count is attributed); wins over the metric's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub basis: Option<Basis>,
    /// Who decided this, when and where (format 4): a list, newest last, each with its source.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub decided: Vec<Decision>,
    /// Plain values no check reads (format 5): text, numbers, true or false, or lists of them, up to
    /// 20 keys and 2,000 characters (E038). Kept, shown and exported; never read by a check.
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    #[cfg_attr(test, schemars(with = "indexmap::IndexMap<String, crate::surface::shape::Extra>"))]
    pub extra: IndexMap<String, Yaml>,
    /// When a person should look at it again (preview `review-by@1`): a date, `2026-06-30`. Past
    /// it, `validate` (W166), `summary`, `describe` and `check` say so; it never changes a verdict.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "scalar_opt")]
    #[cfg_attr(test, schemars(with = "Option<crate::surface::shape::Plain>"))]
    pub review_by: Option<String>,
}

/// An operation agents can run: a contract (typed inputs and outputs) and a
/// pointer to where it runs. The ontology never runs it. The agent reads the
/// contract, gathers the inputs, and calls the tool or endpoint named here,
/// which authenticates the call itself.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct FunctionDef {
    #[serde(rename = "function")]
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// input name → an entity name, or string | integer | number | boolean | date | datetime | json.
    #[serde(default)]
    pub inputs: IndexMap<String, String>,
    #[serde(default)]
    pub outputs: IndexMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runs: Option<Runs>,
    /// Where the result lands, if the agent is expected to store it: one entity, or several
    /// (format 4) when it changes one and the agent records another.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub writes_back: Option<OneOrMany<WritesBack>>,
    /// Who can make the call (format 4): `session_only` (only a person signed in, in a browser),
    /// `api_key`, `oauth` or `none`. Lorefile holds no credential either way.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth: Option<String>,
    /// Agent roles that may call it (matched against the agent's declared name).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub may_be_called_by: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub owner: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub caveats: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// Who decided this, when and where (format 4): a list, newest last, each with its source.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub decided: Vec<Decision>,
    /// A standard identity (format 5); derived from the namespace and the name when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iri: Option<String>,
    /// Hidden from summaries, search, exports and agents unless they ask (format 5). It changes what
    /// is shown, never what a check answers.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub private: bool,
    /// Replaced (format 5): since when, what to use instead, why. Kept for reading old reports; it
    /// never changes a verdict.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retired: Option<Retired>,
    /// Plain values no check reads (format 5): text, numbers, true or false, or lists of them, up to
    /// 20 keys and 2,000 characters (E038). Kept, shown and exported; never read by a check.
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    #[cfg_attr(test, schemars(with = "indexmap::IndexMap<String, crate::surface::shape::Extra>"))]
    pub extra: IndexMap<String, Yaml>,
    /// When a person should look at it again (preview `review-by@1`): a date, `2026-06-30`. Past
    /// it, `validate` (W166), `summary`, `describe` and `check` say so; it never changes a verdict.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "scalar_opt")]
    #[cfg_attr(test, schemars(with = "Option<crate::surface::shape::Plain>"))]
    pub review_by: Option<String>,
    #[serde(skip_deserializing)]
    pub file: String,
}

/// Where a function runs. `mcp`: a tool on an MCP server declared under
/// sources/ with `kind: mcp`. `http`: an endpoint your engineers own.
/// `manual`: a person does it; the ontology just records the contract.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Runs {
    pub kind: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub server: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub tool: String,
    /// Arguments to pass; `{{input}}` takes the value of that input.
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    #[cfg_attr(test, schemars(with = "indexmap::IndexMap<String, crate::surface::shape::Any>"))]
    pub args: IndexMap<String, Yaml>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub url: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub method: String,
    /// Several calls, in order, for one operation (format 4): each a tool (and its args) on the
    /// same server, or another `server` when it says one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<RunStep>,
}

/// One call of a function that is several (format 4).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct RunStep {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub tool: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub server: String,
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    #[cfg_attr(test, schemars(with = "indexmap::IndexMap<String, crate::surface::shape::Any>"))]
    pub args: IndexMap<String, Yaml>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub url: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub method: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
}

impl FunctionDef {
    /// Every entity it writes back, whether `writes_back:` says one or a list.
    pub fn writes_back_all(&self) -> Vec<WritesBack> {
        self.writes_back.as_ref().map(|w| w.all()).unwrap_or_default()
    }
}

/// The words a function's `auth:` takes.
pub const FUNCTION_AUTH: [&str; 4] = ["session_only", "api_key", "oauth", "none"];

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct WritesBack {
    pub entity: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub connection: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub table: String,
}

// ---- trust.yaml: who stands behind what ----

/// How well a definition is backed, lowest first. No entry at all is "ungraded".
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[cfg_attr(test, schemars(inline))]
#[serde(rename_all = "lowercase")]
pub enum Grade {
    /// An agent wrote it and no person has looked.
    Proposed,
    /// A person stands behind the words.
    Accepted,
    /// A person ran it against real rows and it was right.
    Checked,
}

impl Grade {
    pub fn word(&self) -> &'static str {
        match self {
            Grade::Proposed => "proposed",
            Grade::Accepted => "accepted",
            Grade::Checked => "checked",
        }
    }
}

/// One line of `trust.yaml`: the grade, who gave it, when, and a fingerprint
/// of what was graded, so a change behind the grade's back stops it counting.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct TrustRecord {
    pub grade: Grade,
    #[serde(default)]
    pub by: String,
    /// The UTC date, `2026-11-28`.
    #[serde(default)]
    pub at: String,
    /// A short stable hash of the thing as compiled when it was graded.
    #[serde(default)]
    pub of: String,
    /// For `checked`: the source under `sources/` whose rows were used.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub against: Option<String>,
    /// For `checked`: what was compared with what.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Who first accepted it, and when, kept when a check replaces the record (format 5).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accepted_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accepted_at: Option<String>,
}

/// The kinds that carry a grade, one mapping each, keyed by name: four since the first version and
/// five more in format 5.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct TrustBook {
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    pub metrics: IndexMap<String, TrustRecord>,
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    pub bindings: IndexMap<String, TrustRecord>,
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    pub terms: IndexMap<String, TrustRecord>,
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    pub guardrails: IndexMap<String, TrustRecord>,
    /// The five kinds format 5 grades too: an entity (its fields with it), a link, an action, a
    /// function and a source (a website's pages and notes with it).
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    pub entities: IndexMap<String, TrustRecord>,
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    pub links: IndexMap<String, TrustRecord>,
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    pub actions: IndexMap<String, TrustRecord>,
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    pub functions: IndexMap<String, TrustRecord>,
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    pub sources: IndexMap<String, TrustRecord>,
    /// Known questions' grades (preview `known-questions@1`, 0.4.22): the preview table lists this
    /// section, not the frozen format (`preview::is_preview_line`), and the loader refuses it while the space
    /// doesn't turn the preview on.
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    pub questions: IndexMap<String, TrustRecord>,
    /// Pairs a person said are different on purpose, so W115–W117 stay quiet about them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub distinct: Vec<Distinct>,
}

/// "These two are different on purpose": `a` and `b` are `metric:name`, `entity:Name` or
/// `term:word`, with both fingerprints, so a change in meaning brings the warning back.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Distinct {
    pub a: String,
    pub b: String,
    #[serde(default)]
    pub by: String,
    #[serde(default)]
    pub at: String,
    #[serde(default)]
    pub of_a: String,
    #[serde(default)]
    pub of_b: String,
    #[serde(default)]
    pub why: String,
}

/// `trust.yaml` at the root of a space. Written by Lorefile only.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct TrustFile {
    #[serde(default)]
    pub trust: TrustBook,
}

#[derive(Debug, Default, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct FunctionsFile {
    pub functions: Vec<FunctionDef>,
}

#[derive(Debug, Default, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct MetricsFile {
    pub metrics: Vec<MetricDef>,
}

/// One file with both `metrics:` and `functions:` (format 3): `logic/<area>.yaml`.
#[derive(Debug, Default, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct LogicFile {
    #[serde(default)]
    pub metrics: Vec<MetricDef>,
    #[serde(default)]
    pub functions: Vec<FunctionDef>,
}

#[derive(Debug, Default, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct FieldSetsFile {
    pub field_sets: Vec<FieldSet>,
}

#[derive(Debug, Default, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct TypesFile {
    /// Several entities in one file (format 5 `entities:`; format 4 wrote `types:`).
    #[serde(rename = "entities")]
    pub types: Vec<TypeDef>,
}
#[derive(Debug, Default, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct RelationshipsFile {
    pub relationships: Vec<RelationshipStandalone>,
}
#[derive(Debug, Default, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ConstraintsFile {
    pub constraints: Vec<Constraint>,
}
#[derive(Debug, Default, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ActionsFile {
    pub actions: Vec<ActionDef>,
}
#[derive(Debug, Default, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SourcesFile {
    pub sources: Vec<SourceDef>,
}

// ---- decisions (format 4): who decided a definition, when and where ----

/// One decision behind a definition: who decided it (a name or a role, as owners are), the date
/// it was decided (not the date a person accepted it), where (a pointer, never the thread's text),
/// and the decision in our own words. Kept on every rewrite, shown with its link, never fetched.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Decision {
    /// A short id another decision can name in `supersedes` (`D-3`); optional.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default)]
    pub by: String,
    /// The decision's date, `2026-11-20`.
    #[serde(default, deserialize_with = "scalar")]
    #[cfg_attr(test, schemars(with = "crate::surface::shape::Plain"))]
    pub at: String,
    /// Where it was decided: one source, or two or more (a conflict names each side).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<OneOrMany<DecisionSource>>,
    /// Our words, never a quote from the thread: capped and checked (W139).
    #[serde(default)]
    pub statement: String,
    /// `decided` (absent means decided), `open` (asked, not settled) or `conflict` (two sources disagree).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    /// The id of the earlier decision on the same definition this one replaces.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "scalar_opt")]
    #[cfg_attr(test, schemars(with = "Option<crate::surface::shape::Plain>"))]
    pub supersedes: Option<String>,
    /// Hidden from summaries, search, exports and agents unless they ask (format 5). It changes what
    /// is shown, never what a check answers.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub private: bool,
    /// Plain values no check reads (format 5): text, numbers, true or false, or lists of them, up to
    /// 20 keys and 2,000 characters (E038). Kept, shown and exported; never read by a check.
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    #[cfg_attr(test, schemars(with = "indexmap::IndexMap<String, crate::surface::shape::Extra>"))]
    pub extra: IndexMap<String, Yaml>,
    /// When a person should look at it again (preview `review-by@1`): a date, `2026-06-30`. Past
    /// it, `validate` (W166), `summary`, `describe` and `check` say so; it never changes a verdict.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "scalar_opt")]
    #[cfg_attr(test, schemars(with = "Option<crate::surface::shape::Plain>"))]
    pub review_by: Option<String>,
    /// Where the fact came from (preview `origin-policy@1`, #76): `person`, `run`, `web` or
    /// `system`, filled by Lorefile from who proposed it; an agent can't write `person` or
    /// `system`. What the space's `policy:` matches.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<Origin>,
}

impl Decision {
    /// `decided`, `open` or `conflict`, as written (lower case); absent is decided.
    pub fn status_word(&self) -> String {
        self.status.as_deref().map(|s| s.trim().to_ascii_lowercase()).filter(|s| !s.is_empty()).unwrap_or_else(|| "decided".into())
    }
    pub fn sources(&self) -> Vec<DecisionSource> {
        self.source.as_ref().map(|s| s.all()).unwrap_or_default()
    }
}

/// Where a decision was made: the kind of place (`gmail`, `slack`, `call`, `document`, `contract`,
/// `meeting`, `url`, `file`), the place's own id for it, and a link a person can open.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct DecisionSource {
    #[serde(default)]
    pub kind: String,
    #[serde(default, rename = "ref", skip_serializing_if = "Option::is_none", deserialize_with = "scalar_opt")]
    #[cfg_attr(test, schemars(with = "Option<crate::surface::shape::Plain>"))]
    pub reference: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
}

/// The kinds of place a decision is pointed at, known by name. Not part of the file format (amendment
/// M5): `stability/decision-source-kinds.txt` lists them, the list may grow in a 0.4.x release, and
/// another word is kept as written with W139. `file` (0.4.17): a plain file kept in the user's own
/// storage (a screenshot, a PDF, a saved email), its path in `ref` and its https address in `link`. `schema` (0.4.22): a
/// warehouse's table list an AI read with its own login (`learn_schema`), its place in `ref` (`acme-data.acme_ads`).
pub const DECISION_SOURCES: [&str; 10] = ["gmail", "slack", "call", "document", "contract", "meeting", "url", "run", "file", "schema"];

/// An approved exception to one rule, for one row (format 4): on an entity, for that row in every
/// action; on an action, for that row in this action only (`input` names which input's row).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Waiver {
    /// The guardrail's id.
    pub rule: String,
    /// The row's key.
    #[serde(deserialize_with = "scalar")]
    #[cfg_attr(test, schemars(with = "crate::surface::shape::Plain"))]
    pub row: String,
    /// On an action: the input whose row it is; absent, any input's row with that key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<String>,
    #[serde(default)]
    pub by: String,
    #[serde(default, deserialize_with = "scalar")]
    #[cfg_attr(test, schemars(with = "crate::surface::shape::Plain"))]
    pub at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<DecisionSource>,
    #[serde(default)]
    pub reason: String,
}

/// A YAML scalar (a date, a number, a word) read as text: `at: 2026-11-20` and `row: 42` both work.
fn scalar<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let v = Yaml::deserialize(d)?;
    Ok(match v {
        Yaml::Null => String::new(),
        Yaml::String(s) => s,
        Yaml::Bool(b) => b.to_string(),
        Yaml::Number(n) => n.to_string(),
        other => return Err(serde::de::Error::custom(format!("expected a date, a number or words, not {:?}", other))),
    })
}

pub(crate) fn scalar_opt<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let s = scalar(d)?;
    Ok(if s.is_empty() { None } else { Some(s) })
}
