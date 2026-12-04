# Lorefile as a library crate: a small Rust API beside the program

Status: refreshed on 2026-12-04 for Lorefile 0.4.1 on file format 5, and built in the same pull request. It covers issue #8 ("Publish Lorefile as a library crate with a small, stable API") and answers its three open questions. The owner chose decision 9 (it ships in 0.4.1, on format 5), and on 2026-12-04, after the three pre-tag reviews, confirmed every other decision below with the default built.

What changed since the first draft (written against 0.3.6, format 4):

- **Format 5 and 0.4.1.** `lorefile::FORMAT` is 5 and a library user writes `lorefile = "0.4"`. Format 5 is frozen for every 0.4.x release, and this spec adds no key, value word, kind of file or rule function (section 10).
- **`approvals:`.** A check's answer now says which `approvals:` entry applies and who is asking: `Check::approval` and `Check::caller`, and `Inputs::caller` to say who asks.
- **Private definitions.** A space can keep definitions private (format 5, `private: true`, `private/`, a `uses:` line). The library answers a caller who doesn't ask with `include_private` from the public view, exactly as MCP does (section 1i).
- **STABILITY.md's 0.4.x levels.** STABILITY.md now has stable, experimental and internal levels and ten rules for 0.4.x, and its "Not covered" section says a library "will have its own page and start as experimental". The library gets a short section on that page instead, with the same levels (section 7).
- **How the library reaches the internals.** Through the same tool path MCP's answers take (`mcp::Server::call_tool`), with answers never cut to MCP's size ceiling, so a private definition is held back by the same code (decision 18). The first draft's build step 2 ("pull `propose` out of the server") is no longer needed.
- **An older space.** 0.4.x reads a format 4 space in memory and never saves to it (W157). `propose` on one is refused with W157's sentence.

Every example below is made up: a shop, an agency. The outputs shown are illustrations, not captured from a run.

## Why

Lorefile ships only as a program. `Cargo.toml` has one `[[bin]]` target and there is no `src/lib.rs`; every `mod` line in `src/main.rs` is private to the binary. A Rust app that wants to ask a space a question has two routes today: run `lorefile` and parse its text, or talk MCP to it. Both mean a second process and a second install for what is really a function call.

The product rules this spec keeps:

- The ontology is not the data.
- Lorefile never executes an action and never holds a credential.
- Agents propose and people accept. Since 0.3.6 an agent can propose and never accept (two tokens).
- An unknown key is an error.
- File format 5 is frozen for every 0.4.x release. Nothing here adds a key or a word (see "Format freeze").
- Private changes what is shown, never what a check answers (STABILITY.md, rule 10).

## Before and after

Before, the shop's assistant app ships the binary beside itself and parses text:

```rust
let out = std::process::Command::new("lorefile")
    .args(["check", "refund_order", "order=O-1001", "customer=CUS-0107", "--json", "--dir", "ontology"])
    .output()?;
let answer: serde_json::Value = serde_json::from_slice(&out.stdout)?;
if answer["verdict"] == "pass" { /* ... */ }      // a typo here compiles
```

After, one dependency line and typed answers:

```toml
[dependencies]
lorefile = { version = "0.4", default-features = false }
```

```rust
use lorefile::{Inputs, Space, Verdict};

fn main() -> Result<(), lorefile::Error> {
    let space = Space::load("ontology")?;

    let check = space.check("refund_order", &Inputs::new().set("order", "O-1001").set("customer", "CUS-0107"))?;
    println!("{:?}: {}", check.verdict, check.summary);
    if !check.requires_approval_from.is_empty() {
        println!("ask first: {}", check.requires_approval_from);
    }
    if check.verdict == Verdict::Pass && check.requires_approval_from.is_empty() {
        // nobody has to approve: the app's own code refunds the order. Lorefile never does.
    }
    Ok(())
}
```

What it prints (made up):

```
Fail: refund_order is blocked by 1 rule: RT-005 the customer must be the order's customer
ask first: Risk
```

---

## 1. The API

The whole public surface lives in one new file, `src/api.rs`. Each public function is a thin wrapper over what the program does today; the wrapper's job is to turn internal answers into plain public types.

### 1a. The functions

```rust
pub const VERSION: &str;   // "0.4.1": also the version of the packs inside
pub const FORMAT: u32;     // 5: the file format this copy reads and writes (schema::FORMAT)

#[derive(Clone)]
pub struct Space { /* private */ }

impl Space {
    /// Read and compile one space folder.
    pub fn load(dir: impl AsRef<std::path::Path>) -> Result<Space, Error>;

    /// The same space, read with its private definitions shown and tagged, as MCP answers a
    /// caller who asks with `include_private: true`.
    pub fn include_private(&self) -> Space;
    pub fn includes_private(&self) -> bool;

    /// The folder it was read from.
    pub fn dir(&self) -> &std::path::Path;

    /// Every E and W code, as `lorefile validate` gives them.
    pub fn validate(&self) -> Report;

    /// The Markdown an agent loads into its context, as MCP `summary` answers.
    pub fn summary(&self, ask: &SummaryAsk) -> Result<String, Error>;

    /// May this action run with these inputs? As `lorefile check` and MCP `validate` answer.
    pub fn check(&self, action: &str, inputs: &Inputs) -> Result<Check, Error>;

    /// Where an entity's rows live, as `lorefile where` and MCP `where_is` answer.
    pub fn where_is(&self, entity: &str) -> Result<WhereIs, Error>;

    /// What a change would write, compiled and checked. Writes nothing.
    pub fn plan(&self, change: &Change) -> Result<Plan, Error>;

    /// Queue the change for a person to accept. Writes one proposal under `.lorefile/`.
    pub fn propose(&self, change: &Change, note: &Note) -> Result<Queued, Error>;
}
```

What each one wraps:

| Public | Wraps today's | Notes |
|---|---|---|
| `Space::load` | `spaces::Loaded::open(dir, false)`, which calls `load_ontology` (`loader::load` → `Ontology::from_raw` → `validate::validate`) | waits for a save in another process to finish, as the server does; rows through the data path `lorefile check` takes (no shared DuckDB, which warns on stderr when it won't open) |
| `Space::validate` | the `validate::Report` kept on `Loaded` | private definitions' words held back unless `include_private` (1i) |
| `Space::summary` | MCP `summary` through `mcp::Server::call_tool`: `task::summary(ont, &task::Ask{..}, mcp::CEILING)`; with no task and no budget, `Ontology::summary_area` or `mcp::Server::summary_text` | see 1d |
| `Space::check` | MCP `validate` through `call_tool`, which calls `rules::check_action_full(ont, &loaded.data(), action, inputs, kinds, metrics, asker)` | the one function both `lorefile check` and MCP `validate` call |
| `Space::where_is` | MCP `where_is` through `call_tool`: `data::DataLayer::where_is` | |
| `Space::plan` | `patch::plan_many` then `edit::check_many` | reads only; never `.lorefile/` |
| `Space::propose` | MCP `propose_patch` through `call_tool`, with edits off (`EditConfig::default()`), which ends in `proposals::store_many` | see 1g |

`Space` is `Send + Sync` and cheap to clone (it holds the compiled space behind an `Arc`): load it once, share it across threads, ask it many times. It is a snapshot. To see a change on disk, call `Space::load` again.

### 1b. Naming: `validate` is the space, `check` is an action

The issue's sketch calls the action check `validate`, after the MCP tool. The CLI uses the two words the other way round: `lorefile validate` checks the whole space, `lorefile check` checks an action. The library follows the CLI:

- `space.validate()` → the space's E and W diagnostics.
- `space.check(action, inputs)` → the verdict for one action.

Why: in Rust, `validate` on a loaded thing reads as "is this thing valid?". And the MCP tool already answers to both names (`"validate" | "check"` in `mcp::Server::call_tool`). The issue's `space.diagnostics()` becomes `space.validate()`.

### 1c. Loading: bases, packs, rows, older spaces

**`uses:` bases resolve exactly as in the program, with no option to set.** The loader does it (`compose::apply`), not the server:

- `uses: [{ pack: stripe }]` reads the pack compiled into the crate (`spaces::pack_files`, filled by `build.rs`). A library built from Lorefile 0.4.1 carries 0.4.1's packs, the same as the 0.4.1 binary. STABILITY.md's rule 9 ("a pack is part of the release that ships it") covers it already; `lorefile::VERSION` says which release that is.
- `uses: [{ space: client-base }]` reads the folder beside the space (`root.parent().join("client-base")`), as today. A `uses:` line that says `private: true` makes the base's definitions private here (1i).

**One folder, one space.** `load` takes a space folder (the one holding `ontology.yaml`). It does not take a folder of spaces and has no registry (`spaces::Registry` stays internal). It never writes the shipped examples to `.lorefile/examples/`; only the servers do that.

**A space with errors still loads.** `load` gives a `Space` whose `validate().ok()` is false, and the other functions answer as the CLI does on such a space. `load` fails only when there is nothing to read (`Error::NotFound`, `Error::Io`) or the format is newer (`Error::NewerFormat`, section 5).

**An older space loads too.** A format 4 (or older) space is read as `lorefile migrate` would move it, in memory, and keeps its verdicts (STABILITY.md, rule 8), as in the program. `validate()` has W157 for it. `plan` and `propose` are refused with W157's sentence (`Error::Refused`), as MCP `propose_patch` is: 0.4.x never saves to an older space until a person runs `lorefile migrate`.

**The example and pack names are not in the API.** A program that wants a shipped example copies it with the CLI (`lorefile examples add`).

### 1d. Summary

```rust
#[derive(Debug, Clone, Default)]
pub struct SummaryAsk { /* private */ }

impl SummaryAsk {
    pub fn new() -> SummaryAsk;
    pub fn area(self, area: &str) -> SummaryAsk;          // "Billing"
    pub fn task(self, task: &str) -> SummaryAsk;          // "refund an order"
    pub fn max_words(self, words: usize) -> SummaryAsk;   // 300
}
```

```rust
let text = space.summary(&SummaryAsk::new().task("refund an order").max_words(300))?;
```

- With `task` or `max_words`: the same text as MCP `summary` and `lorefile summary --task`, word for word. All three call `task::summary` with the same ceiling.
- With neither: the same text as MCP `summary` without its last "History:" line. That line names a folder on the machine and asks git for the history; the library leaves it out. (The library runs git only where `validate` does, to say W161: see "Watch out" 8.) With no History line the summary is cut to the whole ceiling, as MCP does on a server started without history (so "Watch out" 7 of the first draft is gone).
- A refusal is an `Error::Refused` carrying the sentence the CLI and MCP say: `max_words` under 100, an empty task, an area that isn't there.

`task` and `max_words` were experimental in 0.3.6; 0.4.0 made them stable (`stability/mcp.txt`). They are stable here too.

### 1e. Checking an action

```rust
#[derive(Debug, Clone, Default)]
pub struct Inputs { /* private */ }

impl Inputs {
    pub fn new() -> Inputs;
    /// A row's key ("O-1001"), a value (80, "won"), or a whole row as a JSON object.
    pub fn set(self, input: &str, value: impl Into<serde_json::Value>) -> Inputs;
    /// Which kind of entity an input is: `lorefile check --kind order=WholesaleOrder`.
    pub fn kind(self, input: &str, entity: &str) -> Inputs;
    /// A metric's value the caller read: `--metric managed_starts=7`.
    pub fn metric(self, name: &str, value: impl Into<serde_json::Value>) -> Inputs;
    /// Who is asking: `--caller support-agent`, taken as said, as over stdio.
    pub fn caller(self, name: &str) -> Inputs;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Verdict { Pass, Warn, Fail, Unknown }

#[derive(Debug, Clone, Serialize)]
#[non_exhaustive]
pub struct Check {
    pub action: String,
    pub verdict: Verdict,
    pub summary: String,
    pub requires_approval_from: String,
    pub approval: Option<Approval>,     // by[], entry, of, when
    pub caller: Option<Caller>,         // name, known_by, allowed
    pub side_effects: String,
    pub results: Vec<RuleResult>,       // id, name, severity, passed, message, rule, rationale, because, error, private, ...
    pub suggestions: Vec<Suggestion>,   // input, replace_with, label
    pub inputs: Vec<CheckedInput>,      // name, type, key, resolved, record, value
    pub notes: Vec<String>,
    pub unverified: Vec<String>,
    pub skipped: Vec<SkippedRule>,      // id, name, severity, reason
}
```

These mirror `rules::CheckReport`, `RuleResult`, `Suggestion`, `ResolvedInput`, `SkippedRule`, `approvals::ApprovalAnswer` and `approvals::CallerAnswer` field for field, with two differences: `verdict` is an enum (inside it is the text `pass`, `warn`, `fail`, `unknown`), and the types are the library's own copies so the internal ones can keep changing. They are filled from the JSON MCP `validate` answers, so a field MCP holds back for a private guardrail is held back here too. Serialized, a `Check` has the names and values MCP `validate` answers for these fields; a field MCP adds later reaches the library only when the library adds it.

`Verdict` has four words and no "others may come" marker; STABILITY.md says the word set of `verdict` does not grow in 0.4.x. A caller writes `match` over four cases and the compiler tells them if a fifth ever arrives. Any text the library doesn't know reads as `Unknown`, never as `Pass`.

**Issue question 2: does a check read real rows?** Yes, where the rows are readable on this machine, exactly as the CLI and MCP do. The promise "same input, same answer as `lorefile check`" depends on it.

| The input's rows are | Library, default features | Library, no `duckdb` feature |
|---|---|---|
| passed inline (`.set("payment_method", json!({...}))`) | used as given | used as given |
| inline `instances:` in the YAML | read | read |
| a csv file in the space | read (pure Rust) | read |
| a parquet or duckdb file in the space | read through DuckDB, opened on the first check that needs it | not readable: the verdict is `Unknown` with a note saying so, as the slim binary answers |
| in a remote system (a warehouse, an API, any MCP) | never read. The caller fetches the row and passes it inline | same |

The library never connects to a system and never reads a credential. There is no "inline only" switch in the first release: it would be a mode the CLI and MCP don't have, so the answers could differ.

Files outside the space folder (`--data-dir`) are not readable through the library in the first release. See "Watch out" 4.

### 1f. Where rows live

```rust
#[derive(Debug, Clone, Serialize)]
#[non_exhaustive]
pub struct WhereIs {
    pub entity: String,
    pub connection: Option<String>,   // "warehouse"
    pub source_kind: Option<String>,  // "postgres", "csv", "website"
    pub table: Option<String>,
    pub readable_here: Option<bool>,
    pub hint: Option<String>,
    /// The whole answer, as MCP `where_is` gives it. Its fields may change.
    pub detail: serde_json::Value,
}
```

`where_is` answers with a wide, open JSON object today (filters, conversions, copies, recipes, kinds). The library types the six fields most callers branch on and hands over the rest as it is. `where_is` by web address (`url`, stable in MCP since 0.4.0) is left out of the first release: it answers a different question (which page of which website), and can come as its own function.

### 1g. Proposing a change

```rust
pub struct Change { /* private */ }
impl Change {
    /// The same op objects MCP `propose_patch` takes.
    pub fn ops(ops: impl IntoIterator<Item = serde_json::Value>) -> Change;
}

pub struct Note { /* private */ }
impl Note {
    pub fn new(reason: &str) -> Note;              // one sentence for the person who reviews
    pub fn from_agent(self, name: &str) -> Note;   // "shop-assistant": shown on the proposal
}

#[derive(Debug, Clone, Serialize)]
#[non_exhaustive]
pub struct Plan {
    pub ok: bool,                      // the space compiles with the change
    pub summary: String,               // "added word chargeback"
    pub files: Vec<PlannedFile>,       // path, before, after, held_back
    pub diagnostics: Vec<Diagnostic>,  // what the change adds or leaves, as the page shows
}

#[derive(Debug, Clone, Serialize)]
#[non_exhaustive]
pub struct Queued {
    pub id: String,        // "p-20261204-101502-3"
    pub summary: String,
    pub files: Vec<String>,
    pub note: String,      // what happened, in MCP's words
    pub path: std::path::PathBuf,  // .lorefile/proposals/<id>.json
}
```

```rust
let change = Change::ops([serde_json::json!({
    "op": "add_term", "term": "chargeback", "means": "Dispute",
    "description": "A payment the card network took back after a dispute."
})]);

let plan = space.plan(&change)?;                 // writes nothing
println!("{} ({} file)", plan.summary, plan.files.len());

let queued = space.propose(&change, &Note::new("Support asked what this means").from_agent("shop-assistant"))?;
println!("waiting for a person: {}", queued.id);
```

Made-up output:

```
added word chargeback (1 file)
waiting for a person: p-20261204-101502-3
```

Then a person opens the page (`lorefile serve --allow-edit`), sees the proposal in the review queue with its diff, and presses Accept. No server has to be running when the library queues it.

**Issue question 1: can `propose` write, or only plan?** Both exist, as two functions, and neither writes the ontology:

- `plan` is the dry run. It reads, compiles the space with the change laid over it in memory, and returns the files and diagnostics. The folder is byte-for-byte the same after it, and no `.lorefile/` appears.
- `propose` does the same and then writes the proposal: one JSON file under `.lorefile/proposals/`, one line in `.lorefile/activity.jsonl`, and `.lorefile/.gitignore` when `.lorefile/` is new. It is what MCP `propose_patch` does on a server started without `--allow-edit`.

**What the library can never do.** There is no function for any of these, and no option that turns one on:

| Never | How the design holds it |
|---|---|
| accept a proposal | no accept function. Accept lives in the server (`/api/proposals/accept`), behind the person's sign-in |
| write the ontology's YAML files | `propose` always passes `EditConfig::default()` (`allow: false`); the caller cannot pass another. `trust.yaml` and `people.yaml` are refused as today |
| run git | no branch is opened for the proposal (the server it builds has no history folder), nothing is committed |
| execute an action | `check` answers; nothing in Lorefile runs an action |
| hold a credential | the library reads no token and no `auth.toml`; built without the `cli` feature the code that does isn't compiled at all (section 4) |

A change that compiles with errors is not queued (as today: nobody could fix it in the queue). `propose` then returns `Error::Invalid` with the diagnostics.

The proposal says who made it as `agent via library` or `agent via library (shop-assistant)`. The caller picks only the name in brackets (letters, digits, spaces and `. - _ +`, at most 40 characters, the rule `mcp::client_name` uses, and never the word "connection"). It cannot pick the words before it. See "Watch out" 1 for why that matters.

One honest limit: a Rust program that can call the library can also write files in the folder with `std::fs`. The library's promise is about what its functions do, not about what a process with file access could do. The two-token rule guards the network; file permissions guard the folder.

Left out of the first release: whole-file changes (MCP `propose_change`, experimental), bundles (`propose_bundle`), `learn_file`, `learn_run`, and typed ops. Ops stay JSON: `stability/mcp.txt` lists each `propose_patch` op with its level, and a stable op is stable here too.

### 1h. Diagnostics

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Level { Error, Warning }

#[derive(Debug, Clone, Serialize)]
#[non_exhaustive]
pub struct Diagnostic {
    pub level: Level,
    pub code: String,       // "E019", "W118"
    pub message: String,
    pub file: String,
    pub subject: Option<Subject>,   // kind + name of the one item it is about
}

#[derive(Debug, Clone, Serialize)]
pub struct Report { /* private */ }
impl Report {
    pub fn ok(&self) -> bool;                       // no errors
    pub fn diagnostics(&self) -> &[Diagnostic];
    pub fn errors(&self) -> impl Iterator<Item = &Diagnostic>;
    pub fn warnings(&self) -> impl Iterator<Item = &Diagnostic>;
}
```

It is `lorefile validate` with no flags. `--layout`, `--rows`, `--area`, `--path` and `--seen` are not in the first release.

### 1i. Private definitions

A space in format 5 can keep definitions private: `private: true` on one, a file under `private/`, or a `uses:` line that says `private: true`. STABILITY.md's rule 10: private changes what is shown, never what a check answers.

The library is a local caller, like stdio, the CLI and the agent token: it may ask to see private definitions, and nothing shows them unless it asks.

```rust
let space = Space::load("ontology")?;            // what an agent reads: the public view
let owner = space.include_private();              // the same space, private definitions shown and tagged
```

Without `include_private`, every function answers as MCP answers a caller who doesn't pass `include_private: true`, because it is the same code (`mcp::Server::call_tool`, `call_hidden`, `scrubbed`):

| Function | A caller who doesn't ask |
|---|---|
| `summary` | the public view, with MCP's "not shown" footer; a task summary leaves private definitions out |
| `check` | the whole space is checked (private guardrails run); a private guardrail's line keeps its id and result and holds back its name and words (`private: true`). A private action is refused: "X is private here. Ask with include_private" |
| `where_is` | the public view; a private entity is refused in the same words |
| `plan`, `propose` | an op that touches a private definition is refused before anything is planned; diagnostics about private definitions hold back their words; a planned file that holds or names a private definition (a comment, an input's type) shows no text (`PlannedFile::held_back`); `plan`'s refusals and summary read `(private)` as `propose`'s do (review of PR #30, B1) |
| `validate` | the space's own report, with the words of a diagnostic about a private definition held back (`private::hold_back_diags`, as every write answer does), and of a diagnostic about a file under `private/` (one that doesn't parse names no definition); the held-back line says "A private definition has an error; ask the owner.", with no change in it |

Asked either way, no answer carries a value W130 flags: `plan` shows a source setting that could be a secret as `(not shown)` and an address with `***` for its password, and holds back a file whose flagged setting is a list or a map (its keys can say the secret), or whose secret it can't mask by its written value (re-check of PR #30).

And the last guard MCP keeps: no private name in any answer to such a caller, but the caller's own words said back.

With `include_private()`, every answer reads the whole space, and a summary ends with MCP's line naming what is private there. A space that keeps nothing private answers the same either way.

---

## 2. What stays private

Everything that is not in `src/api.rs`. In `src/lib.rs` every module is declared with plain `mod`, never `pub mod`, so nothing inside can be named from outside the crate, whatever `pub` its items carry:

`approvals, areas, branch, bundle, changes, compose, data, decisions, duck, edit, examples, extra, format4, iri, learn, loader, mcp, migrate, oauth, ontology, ossie, page, patch, people, plainyaml, plane, preview, private, proposals, rdf, reach, retired, review, rules, run, schema, serve, sheets, site, sources, spaces, surface (tests only), task, trust, validate`, and the new `cli` (what `main.rs` holds today).

`src/lib.rs` has exactly three public things:

```rust
mod api;
pub use api::*;                       // the API

#[cfg(feature = "cli")]
#[doc(hidden)]
pub fn __cli_main() -> anyhow::Result<()> { cli::main() }   // for src/main.rs only; promised to nobody
```

Two rules keep internal types from leaking through the API by accident:

- A public signature may name only: types defined in `api.rs`, `std`, and `serde_json::Value`. No `anyhow`, no `indexmap`, no `serde_yaml`, no internal type. (`__cli_main` is hidden and outside the API; the guard leaves it out.)
- Public types are the library's own copies (`api::Check`, not `rules::CheckReport`), filled by a conversion in `api.rs`. An internal struct can gain or lose a field without the API moving.

The guard in section 8 checks both.

---

## 3. Crate layout: one crate, a library and a program

```toml
[lib]
name = "lorefile"
path = "src/lib.rs"

[[bin]]
name = "lorefile"
path = "src/main.rs"
required-features = ["cli"]
```

`src/main.rs` becomes:

```rust
fn main() -> anyhow::Result<()> { lorefile::__cli_main() }
```

Everything `main.rs` holds today (the clap `Cli`, the command handlers, `load_ontology`, `print_report`) moves into the library as the private module `src/cli.rs`. That is how the program reaches the internals the library keeps private: it doesn't reach in; it is inside. The one door between the two targets is `__cli_main`, hidden from the docs.

Why one crate and not two (`lorefile-core` + `lorefile`):

| | One crate, lib + bin (recommended) | Two crates |
|---|---|---|
| `cargo install lorefile`, npm, install script, Docker | unchanged | unchanged, if the program keeps the name |
| `cargo add lorefile` gives the library | yes | no: `cargo add lorefile-core`, unless the names are swapped |
| `cargo publish` | one, as today | two, in order; the second fails if the first hasn't landed on the index yet |
| `build.rs`, `packs/`, `examples/` | stay where they are | `packs/` must move inside the core crate's folder (a crate can only package its own folder); `examples/` inside the program's |
| `include` list, RELEASING.md, release.yml | one line each | a workspace, two versions to bump, two publish steps on the path that took five tries in 0.3.4 |
| Compile time | every module compiles once | the same |
| Unit tests (`#[cfg(test)]` in each module, `cargo test surface`) | stay in one crate | split across two; `surface.rs` reads both clap and the core |

The third way, a `main.rs` that `mod`-includes the same files the library does, compiles every module twice and makes two copies of every type. Not considered further.

What moves and what doesn't:

- **`build.rs` stays as it is.** It writes `builtin.rs`, which `spaces.rs` includes; `spaces.rs` is now a library module. The library needs the packs (for `uses: [{ pack: … }]`). It doesn't need the examples; `build.rs` may skip the `example` group when the `cli` feature is off, a small saving the builder can take or leave.
- **crates.io `include`** gains `/demos/**` (section 6). `/src/**`, `/examples/**`, `/packs/**` and `/build.rs` are there already.
- **The publish flow is the same.** `cargo package --locked` then `cargo publish --locked --no-verify` in release.yml publish one crate holding both targets. RELEASING.md gains one review question (section 7).
- **Unit tests keep working.** They live in the modules, which now belong to the library target. `crate::load_ontology` and `crate::Cli` (used by tests in `bundle.rs`, `learn.rs`, `branch.rs`, `surface.rs`) are re-exported at the library root as `pub(crate)`.
- **Integration tests keep working.** `tests/*.rs` run the real binary through `CARGO_BIN_EXE_lorefile`; with default features the binary is built as before.

---

## 4. Features

```toml
[features]
default = ["cli", "duckdb", "rdf", "xlsx"]
# The program: command line, MCP server, web page, OAuth sign-in, example downloads.
cli = ["dep:clap", "dep:tiny_http", "dep:getrandom", "dep:flate2", "dep:tar"]
duckdb = ["dep:duckdb"]
# Export and import are commands of the program, so these two turn the program on.
rdf = ["cli", "dep:oxrdf", "dep:oxttl", "dep:oxrdfxml", "dep:oxjsonld"]
xlsx = ["cli", "dep:calamine", "dep:zip"]
```

| Who | Writes | Gets |
|---|---|---|
| A person installing the program | `cargo install lorefile` | everything, as today. No new flag |
| The release's slim build | `--no-default-features --features rdf` | the slim program, as today: `rdf` turns `cli` on |
| A Rust app, small | `lorefile = { version = "0.4", default-features = false }` | the library only. No clap, no HTTP server, no OAuth code, no DuckDB |
| A Rust app that reads parquet rows | `default-features = false, features = ["duckdb"]` | the library plus DuckDB (compiled from source, 5 to 10 minutes) |

A library user will write `default-features = false` anyway, to skip the DuckDB compile. The same line then leaves the program out.

**The cost, stated plainly.** Cargo features can only add. So a bare `cargo build --no-default-features` now builds the library and skips the program. Two CI steps use that bare command to get a slim binary ("the CSV-only build still compiles" and the `launcher` job in ci.yml) and become `--no-default-features --features cli`. README's and PRODUCTION.md's sentences about `--no-default-features` get the same two words. The release workflow's slim build and the npm README's `cargo install … --no-default-features --features rdf` don't change.

Which modules are the program's: `cli`, `serve` (tiny_http), `oauth` (getrandom), `examples` (flate2, tar), and the parts of `mcp` (the stdio and HTTP sessions) and `spaces` (downloaded examples) that call them. `page` reads `serve::metric_json`; that function moves to `page`. `sha2` stays a plain dependency (`review.rs` hashes with it).

The alternative is no `cli` feature: the library always compiles clap, tiny_http and the OAuth code, and nothing in CI changes. It costs every library user compile time for code they can't call, and the sentence "the library holds no credential code" stops being literally true. Decision 3.

`rdf` and `xlsx` do nothing for the library's API; the crate docs say so.

New CI steps (each cheap, none compiles DuckDB):

- `cargo build --lib --locked --no-default-features`: the library alone compiles, on 1.87 and stable.
- `cargo tree --no-default-features -e normal` names none of `clap`, `tiny_http`, `getrandom`, `flate2`, `tar`, `duckdb`.

---

## 5. Errors and serde

**One error type of the crate's own, no `anyhow` in the API.** Inside, Lorefile uses `anyhow` and plain sentences; they stay inside.

```rust
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// No space at this folder.
    NotFound { dir: std::path::PathBuf },
    /// A file could not be read or written.
    Io { message: String },
    /// The space (or a base it uses) needs a newer Lorefile: E019's one sentence.
    NewerFormat { message: String },
    /// The ask was wrong or not allowed: an unknown action, entity or area; max_words under 100;
    /// an op that doesn't plan; a private name asked without include_private; a change to an
    /// older space (W157). `message` is the sentence the CLI and MCP say.
    Refused { message: String },
    /// `propose` only: the change compiles with errors, so nothing was queued.
    Invalid { diagnostics: Vec<Diagnostic> },
}

impl std::fmt::Display for Error { /* the sentence */ }
impl std::error::Error for Error {}
impl Error {
    /// "E019" for NewerFormat; the first error's code for Invalid; otherwise None.
    pub fn code(&self) -> Option<&str>;
}
```

It is `Send + Sync + 'static`, so `?` carries it into `anyhow`, `Box<dyn Error>` or the app's own error.

**How E019 shows up.** `Space::load` on a space this copy can't read (a newer `format:`, a base with a newer format, a `format:` that is no whole number) returns `Err(Error::NewerFormat { message })`, with the sentence `Ontology::newer_refusal` gives today. No `Space` exists for such a folder, so no function can answer from a half-read space. That is STABILITY.md's rule 3 ("an older copy never misreads"), held by the type system instead of by a check on every path.

```rust
match Space::load("ontology") {
    Err(lorefile::Error::NewerFormat { message }) => eprintln!("{message}"),
    // "This space needs a newer Lorefile (format 6); this copy of Lorefile reads format 5. Upgrade with ..."
    other => { /* ... */ }
}
```

**Serde.**

- Answers (`Check`, `RuleResult`, `Suggestion`, `CheckedInput`, `SkippedRule`, `Approval`, `Caller`, `WhereIs`, `Plan`, `PlannedFile`, `Queued`, `Report`, `Diagnostic`, `Subject`, `Verdict`, `Level`, `Severity`) derive `Serialize`, with the field names the CLI's `--json` and MCP use. An app can log an answer or hand it to its agent as JSON, and a Python or TypeScript wrapper (BACKLOG, readers for the format) can be a thin layer over that JSON.
- Nothing derives `Deserialize` in the first release. Reading an answer back is a second promise (old JSON must keep parsing); it can be added later without breaking anyone.
- Inputs (`Inputs`, `SummaryAsk`, `Change`, `Note`) are built with functions, not parsed.

**`#[non_exhaustive]`.** On every answer struct with public fields and on `Error`, so a field or an error case can be added in a patch release. The cost: a caller can read the fields and cannot build the struct by hand; they never need to. `Verdict`, `Level` and `Severity` are closed on purpose: their word sets don't grow in 0.4.x.

---

## 6. Docs

**docs.rs.** The crate-level docs (`//!` at the top of `src/lib.rs`) hold: what Lorefile is in three sentences, the dependency line with `default-features = false`, the example from "Before and after", the four nevers, private definitions in two sentences, the feature table, and links to README.md and STABILITY.md. `#![warn(missing_docs)]` covers `api.rs`.

```toml
[package.metadata.docs.rs]
no-default-features = true
```

Every public item exists with no feature on, so the docs are complete, and docs.rs never has to compile DuckDB (which can time out there). No nightly-only doc attributes are needed.

What the page shows:

```
lorefile 0.4.1                                                    docs.rs
---------------------------------------------------------------------------
Lorefile: a team's business knowledge in plain YAML files, for AI agents.
This crate is the library. The program is `cargo install lorefile`.

    lorefile = { version = "0.4", default-features = false }

    let space = Space::load("ontology")?;
    let check = space.check("refund_order", &Inputs::new().set("order", "O-1001"))?;

The library never accepts a proposal, never writes your YAML, never runs an
action and never holds a credential. Private definitions stay out of every
answer unless you ask with include_private().

Structs
  Space        A compiled space. Load once, ask many times.
  Check        The answer to "may this action run?"
  Inputs       What an action is checked with: keys, values, rows, the caller.
  SummaryAsk   An area, a task, a word budget.
  WhereIs      Where an entity's rows live.
  Change       Ops for a person to accept, as MCP propose_patch takes them.
  Plan         What a change would write. Nothing is written.
  Queued       A proposal waiting for a person.
  Report, Diagnostic, Note, PlannedFile, RuleResult, Approval, Caller, ...
Enums
  Verdict      Pass | Warn | Fail | Unknown
  Level        Error | Warning
  Severity     Block | Warn | Info
  Error        NotFound | Io | NewerFormat | Refused | Invalid
Constants
  VERSION, FORMAT

Feature flags
  cli      (default) the program. Leave it off for the library alone.
  duckdb   (default) read parquet and duckdb rows in a check.
  rdf, xlsx  (default) commands of the program; nothing for the library.
```

**Runnable examples.**

- **Doc tests.** One at the crate level and one on each of `load`, `check` and `propose`, each run against a shipped example: `concat!(env!("CARGO_MANIFEST_DIR"), "/examples/ecommerce")`. `examples/` is in the crates.io package already, so the doc tests also pass from the packaged crate. The `propose` doc test copies the example to a temporary folder first. `cargo test` runs them with no new CI step. (The first draft had seven; four keep the link count down, "Watch out" 9.)
- **One Rust example program**, `demos/check_refund.rs`, run with `cargo run --example check_refund`.

The repo's `examples/` folder holds ontology spaces, and Cargo looks there for Rust examples by default. So:

```toml
[package]
autoexamples = false        # examples/ holds spaces, never Rust programs

[[example]]
name = "check_refund"
path = "demos/check_refund.rs"
```

Rust examples go in `demos/`. `examples/` keeps meaning what it means in the README.

---

## 7. The promise

STABILITY.md now speaks for 0.4.x: format 5 frozen, ten rules, and three levels (stable, experimental, internal). Its "Not covered" section says a Rust library "will have its own page and start as experimental". This spec gives the library a short section on that same page instead (decision 17), with the same levels.

**Issue question 3: which version starts the promise?** 0.4.1, the first release with `[lib]`:

- **Stable from 0.4.1**: the four nevers, "same answers as the program", and every public item `stability/api.txt` lists that its docs don't call experimental. A stable item is not removed, renamed or changed in meaning in any 0.4.x release (rule 6's "stable things leave only with the next breaking version" applies to it as to the MCP tools). Things may be added beside it.
- **Experimental**: the fields inside `WhereIs::detail`; what `Change::ops` takes beyond the stable `propose_patch` ops (`stability/mcp.txt` says each op's level).
- **Internal**: `__cli_main` and everything else `api.txt` doesn't list.

**Cargo's rule, and what it asks of the version number.** `lorefile = "0.4"` in someone's `Cargo.toml` means "any 0.4.x". Cargo will hand them 0.4.2 on its own. So a release that breaks a program using the library must move the middle number (0.4 → 0.5), the same boundary where the format may change. Additions (a new function, a new field on a `#[non_exhaustive]` struct, a new error case) are not breaks and fit any release. Decision 8.

**What is not promised in 0.4.x**: the wording of any message or summary (STABILITY.md: internal), the fields inside `WhereIs::detail`, what `Check` says for a given space beyond what rule 2 ("same space, same verdict") already promises, and the minimum Rust version staying at 1.87 (a raise takes a minor and a CHANGELOG line).

### The text to add to STABILITY.md

A new rule after rule 10:

```markdown
11. **The library does less than the program, on purpose.** The `lorefile`
   crate's Rust API (since 0.4.1) never accepts a proposal, never writes a
   space's YAML files, never runs an action and never reads a credential, in
   any release. `propose` writes one proposal under `.lorefile/` for a person
   to accept on the page. For the same space and the same input, `check`
   gives the verdict `lorefile check` gives, and `summary` the text MCP
   `summary` gives (without its History line). A caller who doesn't ask with
   `include_private()` reads the space as an MCP caller who doesn't pass
   `include_private` does. No 0.4.x release breaks a program that uses the
   library: a change that would stop one from compiling, or change what a
   public function means, waits for 0.5, as Cargo's `lorefile = "0.4"`
   expects.
```

Under "## Stable", a new block:

```markdown
Rust library
  Every item in `stability/api.txt` its docs don't call experimental:
  Space (load, include_private, dir, validate, summary, check, where_is,
  plan, propose), Inputs, SummaryAsk, Change, Note, the answer types and
  their fields, Verdict, Level, Severity, Error, VERSION, FORMAT. An answer
  struct may gain fields and Error may gain cases in any 0.4.x release.
```

Under "## Experimental", a new line:

```markdown
Rust library the fields inside `WhereIs::detail`; an op `Change::ops`
             takes that `stability/mcp.txt` marks experimental
```

Under "## Internal", added to the list: "`lorefile::__cli_main`, hidden from the docs."

"## Not covered" loses its library paragraph.

RELEASING.md, step 3, gains a question for the reviews: "Does `stability/api.txt` change? A line gone or changed needs the next 0.x minor (0.5) and a line under 'Library API changes'."

---

## 8. A guard: `stability/api.txt`

A checked-in list of every public item, generated from the code and checked by a test, the way `stability/mcp.txt` and `stability/cli.txt` are (`surface::mcp_lines`, `surface::cli_lines`, `surface::same_as_checked_in`). `LOREFILE_BLESS=1 cargo test surface` writes it; without that, any difference fails the test and prints the lines that differ.

**How it is generated: parse `src/api.rs` with `syn`, in test builds only.** The whole API is in that one file by rule (section 2), so reading one file reads the whole surface. `syn` becomes a dev-dependency (features `full` and `visit`). It is in `Cargo.lock` already, because serde's and clap's derives use it; nothing new is downloaded, the shipped program and library don't link it, and it works on stable Rust 1.87. This is the pattern `schemars` set for `format-4.txt` and `format-5.txt`.

Why not the other ways. rustdoc's JSON output (`cargo public-api`, `cargo-semver-checks`) needs nightly Rust, and CI runs 1.87 and stable. A hand-kept list can't notice a new `pub fn` nobody added to it, which is the exact mistake the guard is for. Scanning for lines that start with `pub` breaks on a signature that wraps over two lines.

`surface::api_lines()` walks the parsed file and writes one sorted line per: constant, struct (with its derives and whether it is `#[non_exhaustive]`), public field, enum variant, public function with its full signature (and `[experimental]` when its doc comment starts so), and `impl Trait for Type`.

```
# The library's public API, as it stands. Generated by `LOREFILE_BLESS=1 cargo test surface`.
# Within 0.4.x a stable line is never removed or changed (STABILITY.md, rule 11): a release that must waits for 0.5.
const FORMAT: u32
const VERSION: &str
enum Error [non_exhaustive] Debug
enum Error::Invalid { diagnostics: Vec<Diagnostic> }
enum Verdict Clone, Copy, Debug, Eq, PartialEq, Serialize
enum Verdict::Fail
fn Inputs::set(self, input: &str, value: impl Into<serde_json::Value>) -> Inputs
fn Space::check(&self, action: &str, inputs: &Inputs) -> Result<Check, Error>
fn Space::load(dir: impl AsRef<std::path::Path>) -> Result<Space, Error>
impl std::error::Error for Error
struct Check [non_exhaustive] Clone, Debug, Serialize
struct Check.verdict: Verdict
...
```

Three more tests close the gaps a list of one file leaves:

1. **`lib.rs` exports nothing else.** Parsed the same way: its only `pub` items are `pub use api::*;` and the hidden `__cli_main`; no `pub mod`.
2. **No internal type leaks.** Every type named in a listed signature or public field is defined in `api.rs`, or starts with `std::`, or is `serde_json::Value`, or is on a short list of built-ins (`String`, `Vec`, `Option`, `Result`, `bool`, `u32`, `usize`, `str`, `Self`). The compiler doesn't catch this: the internal types are `pub` inside private modules.
3. **`Space` and `Error` are `Send + Sync`.** A one-line compile check; `syn` can't see auto traits.

From 0.4.1 the list is also the baseline: `stability/api-0.4.txt` is the list as 0.4.1 ships it, and a test fails if a later 0.4.x list loses or changes one of its stable lines (`surface::lost`'s rule, as `mcp-0.4.txt` does for MCP). A new line is allowed.

---

## 9. Tests

A new `tests/library.rs`: the first integration test that links the library instead of running the binary. The fixtures are the spaces already in the repo: every folder in `examples/` and `packs/`, `tests/fixtures/format4-everything` (a format 4 space, read in memory), `tests/fixtures/verdicts/` (the pinned checks), and a private space made in the test from `ecommerce`.

**One test per public function**

| Function | The test |
|---|---|
| `load` | every folder in `examples/` and `packs/` loads; a missing folder is `Error::NotFound`; a copy of `ecommerce` with `format: 6` is `Error::NewerFormat` and its message is the sentence `lorefile validate` prints for E019; a space with `uses: [{ pack: stripe }]` and one with `uses: [{ space: … }]` beside it load the base's definitions |
| `validate` | for each example and pack, codes, files and messages equal `lorefile validate --json`'s `diagnostics` |
| `summary` | see below |
| `check` | see below |
| `where_is` | `detail` equals `lorefile where Order` (JSON), and the typed fields equal the same keys in it |
| `plan` | the files equal what MCP `propose_patch` queues for the same op; afterwards every file in the folder has the same bytes and there is no `.lorefile/` |
| `propose` | see below |

**The library answers what the program answers.** Each test runs the real binary (`CARGO_BIN_EXE_lorefile`, as every other test does) and compares:

- `summary`: for `ecommerce` and `supply-chain`, with no arguments, the text equals MCP `summary` with its History line removed (the helper in `tests/summary_task.rs`). With `task("refund an order")` and `max_words(300)` it equals MCP's answer and `lorefile summary --task … --max-words …` character for character.
- `check`: every pinned check in `tests/fixtures/verdicts/*.yaml` is run through the library, on the pin's fixed clock. The verdict and the rules it ran, failed, could not evaluate, skipped and found waived equal the pin. A verdict change can't reach the library without passing the pins.

**Private definitions stay private.** On a copy of `ecommerce` with a private guardrail, a private action and a private entity:

- `summary` names none of them and ends with the footer; `include_private().summary` names them and ends with MCP's "Private here" line.
- `check` of an action the private guardrail applies to gives the same verdict either way; without `include_private` its line has `private: true` and no name, words or rule.
- `check` of the private action and `where_is` of the private entity are `Error::Refused` with MCP's sentence; with `include_private` they answer.
- `plan` and `propose` of an op touching a private definition are refused; nothing is written.
- No answer without `include_private` (serialized to JSON) contains a private name.

**A queued proposal reaches a person, and only a person accepts it.** In a scratch copy of `ecommerce`:

1. `space.propose(…)` returns a `Queued`; no YAML file in the folder changed; `.lorefile/proposals/<id>.json` exists.
2. Start `lorefile serve --allow-edit` on the folder (as `tests/http.rs` does). `GET /api/proposals` lists the id as pending, with `via` reading `agent via library (shop-assistant)`.
3. `POST /api/proposals/accept` with the agent token: refused (the 0.3.6 two-token rule).
4. The same with the page's cookie from the login token: accepted; the YAML file now has the change.
5. `propose` with an op that compiles with errors: `Error::Invalid`, nothing queued.
6. A `Note::from_agent` name outside `mcp::client_name`'s rule is refused; a name that reads like a person (`"person via page"`) still gives `agent via library (person via page)`: nothing the caller passes moves the words "agent via library" from the start of `via`.
7. `plan` and `propose` on a format 4 space: `Error::Refused` with W157's sentence, the one MCP gives, nothing written.

**The builds.** The two CI steps in section 4, the three guard tests in section 8, and the doc tests. `demos/check_refund.rs` is built by `cargo test` (Cargo builds examples) and run once by a test that also checks it printed nothing on stderr.

---

## 10. Format freeze

Nothing in this spec adds a YAML key, a value word, a kind of file or a rule function. `stability/format-5.txt` (frozen since 0.4.0, `f02fedc`) and `stability/format-4.txt` do not change, and neither do `mcp.txt`, `cli.txt`, `codes.txt` or `answers.txt`.

The design doesn't need one because the library is a third way to ask the same questions, not a new thing to say in a file. It reads the same files with the same loader, runs the same check, and queues the same proposal file the MCP server queues. Who made a proposal is the `via` text Lorefile already writes under `.lorefile/` (which STABILITY.md lists as internal, and which is not part of the format). No new E or W code is taken: the library's errors are a Rust type, and E019 and W157 keep their meanings.

---

## 11. Build steps

In order; each leaves `cargo test` green.

1. **Move, don't change.** `src/main.rs` → `src/cli.rs` (a module); new `src/lib.rs` with the `mod` lines; new 3-line `src/main.rs`; `[lib]` in `Cargo.toml`. No feature change yet. Every existing test passes untouched, and `stability/*.txt` are byte-for-byte the same. A pure move in a commit of its own, so git follows the rename.
2. **The library's door into MCP's path.** `mcp::Server` gains a switch that keeps an answer whole (the library never cuts to MCP's ceiling), and `mcp::VIA`'s neighbour `LIBRARY_VIA` ("agent via library"); `review::agent_label` strips either prefix.
3. **`src/api.rs`**, the conversions, the doc comments and doc tests.
4. **The guard**: `syn` dev-dependency, `surface::api_lines`, `stability/api.txt` and `api-0.4.txt`, the three extra tests.
5. **`tests/library.rs`** and `demos/check_refund.rs`.
6. **The `cli` feature**: optional dependencies, `required-features`, the modules that only the program needs behind `#[cfg(feature = "cli")]`, the two CI steps, the two changed CI lines, the docs.rs metadata. Measure and write down `cargo build --lib --no-default-features` time.
7. **Docs**: STABILITY.md, RELEASING.md, README (a short "Use it from Rust" section), CHANGELOG, ARCHITECTURE.md.
8. A dry run of release.yml, as RELEASING.md asks, before any tag.

Steps 1 to 5 are useful without step 6. If step 6 turns out tangled (see "Watch out" 2), it can ship one release later without breaking anyone.

## Watch out (for the builder)

1. **"agent" in `via` is what makes a change an agent's.** `trust::Who::of` reads any `via` without the word "agent" as a person. The library must build the `via` itself and never take it from the caller, or a program could queue a proposal that history shows as a person's. `review::agent_label` strips the prefix `mcp::VIA` to show an agent's name; it needs to know the library's prefix too.
2. **The modules are not cleanly split into "core" and "program".** `review.rs` uses `sha2`; `page.rs` calls `serve::metric_json`; `spaces.rs` lists downloaded examples through `examples`; `mcp.rs`'s session answers a read-only connection with `oauth::read_only_refusal`. The `cli` feature needs these untangled. Without `cli`, much internal code is unused: expect `#![cfg_attr(not(feature = "cli"), allow(dead_code))]`.
3. **The library must print nothing.** `data.rs`, `edit.rs`, `proposals.rs` and `spaces.rs` have `eprintln!` calls (for example "DuckDB could not open"). On a library path each becomes a note on the answer, or is dropped. The ones left are on paths the library doesn't take (a server's reload, the downloaded examples).
4. **Process-wide state.** `sources::DATA_DIRS` is a set-once global (`--data-dir`), which is why the first release has no data-dir option: two spaces in one process couldn't differ. `rules.rs` keeps the time zone, the metric values and the space folder in thread-locals set at the start of each check (fine: one check runs on one thread). `rules::clock_now` reads the `LOREFILE_NOW` environment variable; the library does too, and the docs say so.
5. **A read can create `.lorefile/`.** `spaces::lorefile_dir` creates the folder whenever it is asked for the path, and `proposals::activity` asks. `load`, `validate`, `summary`, `check`, `where_is` and `plan` must not go through it; the "no `.lorefile/` after `plan`" test catches it.
6. **`load` can wait.** `Loaded::open` waits up to 10 seconds while another process is saving, and reads up to four times. Say so in the docs.
7. **Private views are worked out once.** `Loaded::public()` builds the public view (with its own data layer) the first time a caller who doesn't see private asks, and keeps it; `include_private()` shares the same `Loaded`. A clone of a `Space` shares both.
8. **No proposal branch.** The server opens a git branch for a queued proposal when the space has its own history (`mcp::Server::branch_for`). The library's server has no history folder, so its proposals have none, like proposals queued with `--no-commit-edits`. Step 4 of the queue test must pass on a space with history on. The one git the library does run is `validate`'s, for W161: when a private definition sits in a file Share pushes, loading, planning and proposing run `git rev-parse --show-toplevel` and `git remote get-url origin`, both read-only (review of PR #30, S2). STABILITY.md rule 11 and the crate's docs say so.
9. **Doc tests link the whole library**, with DuckDB under default features, once per doc test (edition 2021 builds each separately). Four is enough; don't grow them. Behaviour tests belong in `tests/library.rs`. CI has run out of disk before.
10. **There is no CLI command that accepts a proposal.** `lorefile trust accept` grades a definition; a proposal is accepted on the page only. The docs for `propose` should say "on the page", not "in the page or CLI".
11. **E019's sentence says how to upgrade the program** ("`npx lorefile@latest` or `cargo install lorefile`", `schema::newer_sentence`). A library user upgrades the dependency instead. The message stays the same sentence in the first release; the docs for `Error::NewerFormat` say what a library user does.
12. **`check_action` (no `_full`) is `#[cfg(test)]`.** The library goes through MCP `validate`, which calls `check_action_full`. The pins run on a fixed clock through `LOREFILE_NOW`, an environment variable: in-process tests that set it must not run beside tests that read the real clock (one test process per clock, or one test that runs every pin).
13. **MCP `validate` answers nearest names for an unknown action in a large space; the CLI lists all.** `Error::Refused` carries the MCP sentence (short), and the equality tests compare verdicts and reports, not refusal wording.
14. **The library's server is a local caller.** It may ask for private definitions (like stdio), takes `caller` as said (no OAuth connection), is no guest (paths are not hidden), and never holds a change for a person because of private (`private_held` is for connections that may not read private definitions).

---

## Decisions (confirmed)

Each is the recommended option, built as such in 0.4.1, with the alternative. The owner confirmed all of them on 2026-12-04 ("Yes, both", answering whether to keep every decision as built and send the reviews' fix list).

1. **Is the API this size?** Chosen: one type, `Space`, with `load`, `validate`, `summary`, `check`, `where_is`, `plan`, `propose` (and `include_private` for the view), and nothing else (no search, describe, instances, query, export). Alternative: add `describe` and `search` now. Reason: every function added is a function promised; these seven cover the issue.
2. **What do `validate` and `check` mean?** Chosen: as in the CLI: `validate` is the whole space's E and W codes, `check` is one action's verdict. Alternative: the issue's sketch (`validate` is the action, `diagnostics` is the space), matching the MCP tool's name. Reason: it reads naturally in Rust, and MCP already accepts `check` as a second name.
3. **A `cli` feature that keeps the program's dependencies out of the library?** Chosen: yes, on by default, and `rdf` and `xlsx` turn it on, so `cargo install lorefile` and the release's slim build need no new flag; the bare `cargo build --no-default-features` in two CI steps gains `--features cli`. Alternative: no feature; the library always compiles clap, the HTTP server and the OAuth code. Reason: a library user gets a small build and no credential code with the one line they would write anyway.
4. **One crate or two?** Chosen: one crate with `[lib]` and `[[bin]]`; `main.rs` is three lines. Alternative: `lorefile-core` plus `lorefile`. Reason: one `cargo publish`, `build.rs` and `packs/` stay put, and `cargo add lorefile` is the library.
5. **Can `propose` write?** (Issue question 1.) Chosen: two functions. `plan` writes nothing; `propose` writes one proposal file under `.lorefile/` and never the ontology. Alternative: `plan` only, and queuing stays with the MCP server. Reason: "no server running" is the point of the issue, and a queued proposal is still a person's decision.
6. **Does `check` read real rows?** (Issue question 2.) Chosen: yes, wherever the CLI reads them: inline, csv, and parquet or duckdb files with the `duckdb` feature; never a remote system. `load` resolves `uses:` packs and spaces exactly as the program does. Alternative: inline rows only by default, with a switch. Reason: the same input must give the same verdict as `lorefile check`.
7. **When does the promise start?** (Issue question 3.) Chosen: at 0.4.1, with STABILITY.md's 0.4.x levels: the four nevers, same answers as the program, and every item in `api.txt` stable within 0.4.x unless its docs say experimental. Alternative: the whole library experimental in 0.4.x (STABILITY.md's old "start as experimental"), stable from a later release. Reason: nobody builds on a library that may break on any `cargo update`, and 0.4.x already has the levels to say it.
8. **Follow Cargo's version rule?** Chosen: yes. A change that breaks the Rust API moves the middle number (0.4 → 0.5), the same boundary STABILITY.md's rule 6 already uses for stable things; everything else may still ship as 0.4.x. Alternative: keep moving only the last number, and tell library users to pin an exact version (`=0.4.1`). Reason: `lorefile = "0.4"` is what people will write, and Cargo upgrades within 0.4.x by itself.
9. **Which release carries it?** Answered by the owner: **0.4.1, on format 5.** `lorefile::FORMAT` is 5, a library user writes `lorefile = "0.4"`.
10. **How is a newer format reported?** Chosen: `Space::load` fails with `Error::NewerFormat` carrying E019's sentence; there is no `Space` for such a folder. Alternative: load it and show E019 in `validate()`, as `lorefile validate` does, with every other function refusing. Reason: a space that can't be read can't be asked by mistake.
11. **The error type.** Chosen: the crate's own `Error` enum with five cases, marked so cases can be added; no `anyhow` in public signatures. Alternative: return `anyhow::Result`. Reason: a caller can match on "newer format" or "nothing queued" instead of reading a sentence.
12. **Serde on public types.** Chosen: answers are `Serialize` with the CLI's and MCP's field names; nothing is `Deserialize` yet. Alternative: both from the start. Reason: writing JSON is free; reading it back is a second promise that can wait.
13. **How is `stability/api.txt` generated?** Chosen: parse `src/api.rs` with `syn` as a test-only dependency (already in `Cargo.lock`), plus three small tests and the 0.4 baseline. Alternative: a hand-kept list checked by a test that uses every item. Reason: only a generated list notices a public item nobody listed.
14. **Where do Rust examples live?** Chosen: four doc tests and one program in `demos/`, with `autoexamples = false` so `examples/` keeps holding spaces. Alternative: doc tests only. Reason: one file a person can copy and run.
15. **What does a change look like?** Chosen: `Change::ops` takes the JSON op objects `propose_patch` takes; typed ops wait. Whole-file changes (`propose_change`) are left out. Alternative: typed Rust ops now. Reason: the op list may still grow in 0.4.x, and a second typed copy would have to grow with it.
16. **Rows outside the space folder (`--data-dir`).** Chosen: not in the first release; rows are read inside the space folder only. Alternative: a load option now, after making the data-dir list per space instead of process-wide. Reason: today's list is one global, and a library can load two spaces.
17. **One page for the promise.** STABILITY.md said a library "will have its own page and start as experimental". Chosen: the library gets rule 11 and a block in each level on that page. Alternative: a separate `STABILITY-LIBRARY.md`. Reason: one page to read for "what can I rely on".
18. **How the library reaches the internals.** Chosen: `check`, `summary`, `where_is` and `propose` go through MCP's own tool path (`mcp::Server::call_tool`, edits off, no history, never cut to the size ceiling) and the library types its JSON answer; `plan` and `validate` call the internals with the same private guards. Alternative: call the internals directly everywhere, as the first draft did, and repeat MCP's private handling in `api.rs`. Reason: a private definition is then held back by the one piece of code that holds it back for MCP, so the two can't drift apart.
19. **How a caller asks for private definitions.** Chosen: `space.include_private()` gives the same space (shared, not read again) answering with private definitions shown and tagged; without it, every function reads the public view. Alternative: an `include_private` switch on each ask (`Inputs`, `SummaryAsk`, …), as MCP takes it per call. Reason: one switch, one place, and an app that should never see private definitions just never calls it.
20. **What `validate()` shows a caller who doesn't ask.** Chosen: the space's own report, with the words of a diagnostic about a private definition held back, as every write answer holds them back for MCP. Alternative: the whole report, as `lorefile validate` shows its owner. Reason: the library is how an app reads a space, not how its owner reads it, and the owner has `include_private()`.
