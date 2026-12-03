# Lorefile as a library crate: a small Rust API beside the program

Status: a design, not built; nothing here is decided until the Decisions are answered. It covers issue #8 ("Publish Lorefile as a library crate with a small, stable API") and answers its three open questions.

Every example below is made up: a shop, an agency. The outputs shown are illustrations, not captured from a run.

## Why

Lorefile ships only as a program. `Cargo.toml` has one `[[bin]]` target and there is no `src/lib.rs`; all 37 `mod` lines in `src/main.rs` are private to the binary. A Rust app that wants to ask a space a question has two routes today: run `lorefile` and parse its text, or talk MCP to it. Both mean a second process and a second install for what is really a function call.

The product rules this spec keeps:

- The ontology is not the data.
- Lorefile never executes an action and never holds a credential.
- Agents propose and people accept. Since 0.3.6 an agent can propose and never accept (two tokens).
- An unknown key is an error.
- File format 4 is frozen until 1.0. Nothing here adds a key or a word (see "Format freeze").

## Before and after

Before, the shop's assistant app ships the binary beside itself and parses text:

```rust
let out = std::process::Command::new("lorefile")
    .args(["check", "refund_order", "order=O-1001", "amount=80", "--json", "--dir", "ontology"])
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

    let check = space.check("refund_order", &Inputs::new().set("order", "O-1001").set("amount", 80))?;
    println!("{:?}: {}", check.verdict, check.summary);
    if !check.requires_approval_from.is_empty() {
        println!("ask first: {}", check.requires_approval_from);
    }
    if check.verdict == Verdict::Pass {
        // the app's own code refunds the order. Lorefile never does.
    }
    Ok(())
}
```

What it prints (made up):

```
Fail: refund_order is blocked by 1 rule: RF-002 a refund may not be more than the order's total
ask first: Support lead above $500
```

---

## 1. The API

The whole public surface lives in one new file, `src/api.rs`. Each public function is a thin wrapper over a function that exists today; the wrapper's job is to turn internal types into plain public ones.

### 1a. The functions

```rust
pub const VERSION: &str;   // "0.4.0": also the version of the packs inside
pub const FORMAT: u32;     // 4: the file format this copy reads (schema::FORMAT)

pub struct Space { /* private */ }

impl Space {
    /// Read and compile one space folder.
    pub fn load(dir: impl AsRef<std::path::Path>) -> Result<Space, Error>;

    /// The folder it was read from.
    pub fn dir(&self) -> &std::path::Path;

    /// Every E and W code, as `lorefile validate` gives them.
    pub fn validate(&self) -> &Report;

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
| `Space::load` | `spaces::Loaded::open(dir, true)`, which calls `load_ontology` (`loader::load` → `Ontology::from_raw` → `validate::validate`) | waits for a save in another process to finish, as the server does |
| `Space::validate` | the `validate::Report` kept on `Loaded` | converted once at load |
| `Space::summary` | `task::summary(ont, &task::Ask{..}, mcp::CEILING)`; with no task and no budget, `Ontology::summary_area` or what `mcp::Server::summary_text` does | see 1d |
| `Space::check` | `rules::check_action_full(ont, &loaded.data(), action, inputs, kinds, metrics)` | the one function both `lorefile check` and MCP `validate` call |
| `Space::where_is` | `data::DataLayer::where_is` | |
| `Space::plan` | `patch::plan_many` then `edit::check_many` and `edit::relevant` | reads only |
| `Space::propose` | `patch::plan_many`, then `mcp::Server::propose_many` with `EditConfig::default()` (edits off), which ends in `proposals::store_many` | see 1f |

`Space` is `Send + Sync`: load it once, share it across threads, ask it many times. It is a snapshot. To see a change on disk, call `Space::load` again.

### 1b. Naming: `validate` is the space, `check` is an action

The issue's sketch calls the action check `validate`, after the MCP tool. The CLI uses the two words the other way round: `lorefile validate` checks the whole space, `lorefile check` checks an action. The library follows the CLI:

- `space.validate()` → the space's E and W diagnostics.
- `space.check(action, inputs)` → the verdict for one action.

Why: in Rust, `validate` on a loaded thing reads as "is this thing valid?". And the MCP tool already answers to both names (`"validate" | "check"` in `mcp::Server::call_tool`). The issue's `space.diagnostics()` becomes `space.validate()`.

### 1c. Loading: bases, packs, rows

**`uses:` bases resolve exactly as in the program, with no option to set.** The loader does it (`compose::apply`), not the server:

- `uses: [{ pack: stripe }]` reads the pack compiled into the crate (`spaces::pack_files`, filled by `build.rs`). A library built from Lorefile 0.4.0 carries 0.4.0's packs, the same as the 0.4.0 binary. STABILITY.md's line "a pack is part of the release that ships it" covers it already; `lorefile::VERSION` says which release that is.
- `uses: [{ space: client-base }]` reads the folder beside the space (`root.parent().join("client-base")`), as today.

**One folder, one space.** `load` takes a space folder (the one holding `ontology.yaml`). It does not take a folder of spaces and has no registry (`spaces::Registry` stays internal). It never writes the shipped examples to `.lorefile/examples/`; only the servers do that.

**A space with errors still loads.** `load` gives a `Space` whose `validate().ok()` is false, and the other functions answer as the CLI does on such a space. `load` fails only when there is nothing to read (`Error::NotFound`, `Error::Io`) or the format is newer (`Error::NewerFormat`, section 5).

**The example and pack names are not in the API.** A program that wants a shipped example copies it with the CLI (`lorefile examples add`).

### 1d. Summary

```rust
#[derive(Debug, Clone, Default)]
pub struct SummaryAsk { /* private */ }

impl SummaryAsk {
    pub fn new() -> SummaryAsk;
    pub fn area(self, area: &str) -> SummaryAsk;          // "Billing"
    pub fn task(self, task: &str) -> SummaryAsk;          // experimental, as in MCP
    pub fn max_words(self, words: usize) -> SummaryAsk;   // experimental, as in MCP
}
```

```rust
let text = space.summary(&SummaryAsk::new().task("refund an order").max_words(300))?;
```

- With `task` or `max_words`: the same text as MCP `summary` and `lorefile summary --task`, word for word. All three call `task::summary` with the same ceiling.
- With neither: the same text as MCP `summary` without its last "History:" line. That line names a folder on the machine and asks git; the library runs no git. (The tests already compare summaries without that line: `tests/summary_task.rs`.)
- A refusal is an `Error::Refused` carrying the sentence the CLI and MCP say: `max_words` under 100, an empty task, an area that isn't there.

`task` and `max_words` are marked experimental in 0.3.6. They are experimental here too.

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
    pub side_effects: String,
    pub results: Vec<RuleResult>,      // id, name, severity, passed, message, rule, rationale, ...
    pub suggestions: Vec<Suggestion>,  // input, replace_with, label
    pub inputs: Vec<CheckedInput>,     // name, type, key, resolved, record, value
    pub notes: Vec<String>,
    pub unverified: Vec<String>,
    pub skipped: Vec<SkippedRule>,
}
```

These mirror `rules::CheckReport`, `RuleResult`, `Suggestion`, `ResolvedInput` and `SkippedRule`, field for field, with two differences: `verdict` is an enum (inside it is the text `pass`, `warn`, `fail`, `unknown`), and the types are the library's own copies so the internal ones can keep changing. Serialized, a `Check` is the same JSON MCP `validate` answers.

`Verdict` has four words and no "others may come" marker. A caller writes `match` over four cases and the compiler tells them if a fifth ever arrives. Any text the library doesn't know reads as `Unknown`, never as `Pass`.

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

`where_is` answers with a wide, open JSON object today (filters, conversions, copies, recipes, kinds). The library types the six fields most callers branch on and hands over the rest as it is. `where_is` by web address (`url`, experimental in 0.3.6) is left out of the first release.

### 1g. Proposing a change

```rust
pub struct Change { /* private */ }
impl Change {
    /// The same op objects MCP `propose_patch` takes.
    pub fn ops(ops: impl IntoIterator<Item = serde_json::Value>) -> Change;
}

pub struct Note { /* private */ }
impl Note {
    pub fn new(reason: &str) -> Note;        // one sentence for the person who reviews
    pub fn from_agent(self, name: &str) -> Note;   // "shop-assistant": shown on the proposal
}

#[derive(Debug, Clone, Serialize)]
#[non_exhaustive]
pub struct Plan {
    pub ok: bool,                      // the space compiles with the change
    pub summary: String,               // "added word chargeback"
    pub files: Vec<PlannedFile>,       // path, before, after
    pub diagnostics: Vec<Diagnostic>,  // what the change adds or leaves, as the page shows
}

#[derive(Debug, Clone, Serialize)]
#[non_exhaustive]
pub struct Queued {
    pub id: String,        // "p-20261203-101502-3"
    pub summary: String,
    pub files: Vec<String>,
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
waiting for a person: p-20261203-101502-3
```

Then a person opens the page (`lorefile serve --allow-edit`), sees the proposal in the review queue with its diff, and presses Accept. No server has to be running when the library queues it.

**Issue question 1: can `propose` write, or only plan?** Both exist, as two functions, and neither writes the ontology:

- `plan` is the dry run. It reads, compiles the space with the change laid over it in memory (`loader::Overrides`), and returns the files and diagnostics. The folder is byte-for-byte the same after it, and no `.lorefile/` appears.
- `propose` does the same and then writes the proposal: one JSON file under `.lorefile/proposals/`, one line in `.lorefile/activity.jsonl`, and `.lorefile/.gitignore` when `.lorefile/` is new. It is what MCP `propose_patch` does on a server started without `--allow-edit`.

**What the library can never do.** There is no function for any of these, and no option that turns one on:

| Never | How the design holds it |
|---|---|
| accept a proposal | no accept function. Accept lives in the server (`/api/proposals/accept`), behind the person's sign-in |
| write the ontology's YAML files | `propose` always passes `EditConfig::default()` (`allow: false`); the caller cannot pass another. `trust.yaml` and `people.yaml` are refused as today |
| run git | no branch is opened for the proposal, nothing is committed |
| execute an action | `check` answers; nothing in Lorefile runs an action |
| hold a credential | the library reads no token and no `auth.toml`; built without the `cli` feature the code that does isn't compiled at all (section 4) |

A change that compiles with errors is not queued (as today: nobody could fix it in the queue). `propose` then returns `Error::Invalid` with the diagnostics.

The proposal says who made it as `agent via library` or `agent via library (shop-assistant)`. The caller picks only the name in brackets (letters, digits, spaces and `. - _ +`, at most 40 characters, the rule `mcp::client_name` uses). It cannot pick the words before it. See "Watch out" 1 for why that matters.

One honest limit: a Rust program that can call the library can also write files in the folder with `std::fs`. The library's promise is about what its functions do, not about what a process with file access could do. The two-token rule guards the network; file permissions guard the folder.

Left out of the first release: whole-file changes (MCP `propose_change`, experimental), bundles (`propose_bundle`), `learn_file`, and typed ops. Ops stay JSON until 1.0, where the freeze spec moves them into a table (its decision 18).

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

It is `lorefile validate` with no flags. `--layout`, `--rows`, `--area` and `--path` are not in the first release.

---

## 2. What stays private

Everything that is not in `src/api.rs`. In `src/lib.rs` every module is declared with plain `mod`, never `pub mod`, so nothing inside can be named from outside the crate, whatever `pub` its items carry:

`areas, branch, bundle, compose, data, decisions, duck, edit, examples, format4, iri, learn, loader, mcp, oauth, ontology, ossie, page, patch, people, plane, proposals, rdf, reach, review, rules, run, schema, serve, sheets, site, sources, spaces, surface (tests only), task, trust, validate`, and the new `cli` (what `main.rs` holds today).

`src/lib.rs` has exactly three public things:

```rust
mod api;
pub use api::*;                       // the API

#[cfg(feature = "cli")]
#[doc(hidden)]
pub fn __cli_main() -> std::process::ExitCode { cli::main() }   // for src/main.rs only; promised to nobody
```

Two rules keep internal types from leaking through the API by accident:

- A public signature may name only: types defined in `api.rs`, `std`, and `serde_json::Value`. No `anyhow`, no `indexmap`, no `serde_yaml`, no internal type.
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
fn main() -> std::process::ExitCode { lorefile::__cli_main() }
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

- **`build.rs` stays as it is.** It writes `builtin.rs`, which `spaces.rs` includes; `spaces.rs` is now a library module. The library needs the packs (for `uses: [{ pack: … }]`). It doesn't need the examples; `build.rs` may skip the `example` group when the `cli` feature is off (about 0.7 MB of the 1.6 MB), a small saving the builder can take or leave.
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
    /// The ask was wrong: an unknown action, entity or area; max_words under 100; an op that
    /// doesn't plan; a path outside the space. `message` is the sentence the CLI and MCP say.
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

**How E019 shows up.** `Space::load` on a space this copy can't read (a newer `format:`, a base with a newer format, a `format:` that is no whole number) returns `Err(Error::NewerFormat { message })`, with the sentence `Ontology::newer_refusal` gives today. No `Space` exists for such a folder, so no function can answer from a half-read space. That is STABILITY.md's "an older copy never misreads a newer space", held by the type system instead of by a check on every path.

```rust
match Space::load("ontology") {
    Err(lorefile::Error::NewerFormat { message }) => eprintln!("{message}"),
    // "This space needs a newer Lorefile (format 5); this copy of Lorefile reads format 4. Upgrade with ..."
    other => { /* ... */ }
}
```

`plan` and `propose` return the same error when the change itself would make the space a newer format than this copy reads.

**Serde.**

- Answers (`Check`, `RuleResult`, `Suggestion`, `CheckedInput`, `SkippedRule`, `WhereIs`, `Plan`, `PlannedFile`, `Queued`, `Report`, `Diagnostic`, `Subject`, `Verdict`, `Level`) derive `Serialize`, with the field names the CLI's `--json` and MCP use. An app can log an answer or hand it to its agent as JSON, and a Python or TypeScript wrapper (BACKLOG, readers for the format) can be a thin layer over that JSON.
- Nothing derives `Deserialize` in the first release. Reading an answer back is a second promise (old JSON must keep parsing); it can be added later without breaking anyone.
- Inputs (`Inputs`, `SummaryAsk`, `Change`, `Note`) are built with functions, not parsed.

**`#[non_exhaustive]`.** On every answer struct with public fields and on `Error`, so a field or an error case can be added in a patch release. The cost: a caller can read the fields and cannot build the struct by hand; they never need to. `Verdict` and `Level` are closed on purpose.

---

## 6. Docs

**docs.rs.** The crate-level docs (`//!` at the top of `src/lib.rs`) hold: what Lorefile is in three sentences, the dependency line with `default-features = false`, the example from "Before and after", the four nevers, the feature table, and links to README.md and STABILITY.md. `#![warn(missing_docs)]` covers `api.rs`.

```toml
[package.metadata.docs.rs]
no-default-features = true
```

Every public item exists with no feature on, so the docs are complete, and docs.rs never has to compile DuckDB (which can time out there). No nightly-only doc attributes are needed.

What the page shows:

```
lorefile 0.4.0                                                    docs.rs
---------------------------------------------------------------------------
Lorefile: a team's business knowledge in plain YAML files, for AI agents.
This crate is the library. The program is `cargo install lorefile`.

    lorefile = { version = "0.4", default-features = false }

    let space = Space::load("ontology")?;
    let check = space.check("refund_order", &Inputs::new().set("order", "O-1001"))?;

The library never accepts a proposal, never writes your YAML, never runs an
action and never holds a credential.

Structs
  Space        A compiled space. Load once, ask many times.
  Check        The answer to "may this action run?"
  Inputs       What an action is checked with: keys, values, rows.
  SummaryAsk   An area, a task, a word budget.
  WhereIs      Where an entity's rows live.
  Change       Ops for a person to accept, as MCP propose_patch takes them.
  Plan         What a change would write. Nothing is written.
  Queued       A proposal waiting for a person.
  Report, Diagnostic, Note, PlannedFile, RuleResult, ...
Enums
  Verdict      Pass | Warn | Fail | Unknown
  Level        Error | Warning
  Error        NotFound | Io | NewerFormat | Refused | Invalid
Constants
  VERSION, FORMAT

Feature flags
  cli      (default) the program. Leave it off for the library alone.
  duckdb   (default) read parquet and duckdb rows in a check.
  rdf, xlsx  (default) commands of the program; nothing for the library.
```

**Runnable examples.**

- **Doc tests.** One on each of the six `Space` functions and one at the crate level, each run against a shipped example: `concat!(env!("CARGO_MANIFEST_DIR"), "/examples/ecommerce")`. `examples/` is in the crates.io package already, so the doc tests also pass from the packaged crate. The `propose` doc test copies the example to a temporary folder first. `cargo test` runs them with no new CI step.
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

Today STABILITY.md promises the file format and little else before 1.0; MCP tools and the CLI "may still change". The freeze spec's decision 4 said a library crate is "not covered; its own page if one is ever published". This spec gives it a short section on the same page instead.

**Issue question 3: which version starts the promise?** Two steps, like everything else in STABILITY.md:

- **The first release with `[lib]` starts a small 0.x promise** (below): what the library never does, same answers as the program, and Cargo's own version rule.
- **1.0 (format 5) starts the full one**: each public item marked stable or experimental; a stable item is never removed and never changes meaning in 1.x.

**Cargo's rule, and what it asks of the version number.** `lorefile = "0.4"` in someone's `Cargo.toml` means "any 0.4.x". Cargo will hand them 0.4.1 on its own. So a release that breaks a program using the library must move the middle number (0.4 → 0.5). Lorefile's habit so far is to move the last number for everything (0.3.4, 0.3.5, 0.3.6). With a library published, that habit has one new rule: **a change that breaks the Rust API takes the next 0.x minor.** Additions (a new function, a new field on a `#[non_exhaustive]` struct, a new error case) are not breaks and fit any release. Decision 8.

**What is not promised in 0.x**: the wording of any message or summary, the fields inside `WhereIs::detail`, the op objects `Change::ops` takes (they are `propose_patch`'s, which may change), what `Check` says for a given space beyond what "Checks whose answer changes" already promises, and the minimum Rust version staying at 1.87 (a raise takes a minor and a CHANGELOG line).

### The text to add to STABILITY.md

Under "Promised until 1.0", a new bullet:

```markdown
- **The library does less than the program, on purpose.** The `lorefile`
  crate's Rust API never accepts a proposal, never writes a space's YAML
  files, never runs an action and never reads a credential, in any release.
  `propose` writes one proposal under `.lorefile/` for a person to accept on
  the page. For the same space and the same input, `check` gives the verdict
  `lorefile check` gives, and `summary` the text MCP `summary` gives (without
  its History line).
- **A patch release never breaks a program that uses the library.** A change
  that would stop a program built against 0.N.x from compiling, or change
  what a public function means, takes the next 0.x minor (0.N+1.0) and is in
  the CHANGELOG under "Library API changes". A new function, field or error
  case is not such a change.
```

Under "May still change before 1.0", a new bullet:

```markdown
- The Rust API (`stability/api.txt` is the list as it stands), in a minor
  release only, as above. Experimental parts say so in their docs:
  `SummaryAsk::task` and `max_words`, as in MCP. What `Change::ops` takes is
  `propose_patch`'s op list and changes with it. The fields inside
  `WhereIs::detail` and the wording of every message are not promised. A
  function hidden from the docs (`__cli_main`) is not part of the API.
```

Under "What 1.0 will bring", one sentence added:

```markdown
The Rust API gets the same three levels: a stable item is never removed and
never changes meaning in 1.x, and `stability/api-1.0.txt` is the list a
later release is compared with.
```

RELEASING.md, step 3, gains a third question for the reviews: "Does `stability/api.txt` change? A line gone or changed needs a minor release and a line under 'Library API changes'."

---

## 8. A guard: `stability/api.txt`

A checked-in list of every public item, generated from the code and checked by a test, the way `stability/mcp.txt` and `stability/cli.txt` are (`surface::mcp_lines`, `surface::cli_lines`, `surface::same_as_checked_in`). `LOREFILE_BLESS=1 cargo test surface` writes it; without that, any difference fails the test and prints the lines that differ.

**How it is generated: parse `src/api.rs` with `syn`, in test builds only.** The whole API is in that one file by rule (section 2), so reading one file reads the whole surface. `syn` becomes a dev-dependency (features `full` and `visit`). It is in `Cargo.lock` already at 2.0.119, because serde's and clap's derives use it; nothing new is downloaded, the shipped program and library don't link it, and it works on stable Rust 1.87. This is the pattern `schemars` set for `format-4.txt`.

Why not the other ways. rustdoc's JSON output (`cargo public-api`, `cargo-semver-checks`) needs nightly Rust, and CI runs 1.87 and stable. A hand-kept list can't notice a new `pub fn` nobody added to it, which is the exact mistake the guard is for. Scanning for lines that start with `pub` breaks on a signature that wraps over two lines.

`surface::api_lines()` walks the parsed file and writes one sorted line per: constant, struct (with its derives and whether it is `#[non_exhaustive]`), public field, enum variant, public function with its full signature, and `impl Trait for Type`.

```
# The library's public API, as it stands. Generated by `LOREFILE_BLESS=1 cargo test surface`.
# Before 1.0 a line may change in a minor release (STABILITY.md): this list makes every change show in review.
const FORMAT: u32
const VERSION: &str
enum Error [non_exhaustive] Debug
enum Error::Invalid { diagnostics: Vec<Diagnostic> }
enum Verdict Clone, Copy, Debug, Eq, PartialEq, Serialize
enum Verdict::Fail
fn Inputs::set(self, input: &str, value: impl Into<serde_json::Value>) -> Inputs
fn Space::check(&self, action: &str, inputs: &Inputs) -> Result<Check, Error>
fn Space::load(dir: impl AsRef<std::path::Path>) -> Result<Space, Error>
fn SummaryAsk::task(self, task: &str) -> SummaryAsk          [experimental]
impl std::error::Error for Error
struct Check [non_exhaustive] Clone, Debug, Serialize
struct Check.verdict: Verdict
...
```

Three more tests close the gaps a list of one file leaves:

1. **`lib.rs` exports nothing else.** Parsed the same way: its only `pub` items are `pub use api::*;` and the hidden `__cli_main`; no `pub mod`.
2. **No internal type leaks.** Every type named in a listed signature or public field is defined in `api.rs`, or starts with `std::`, or is `serde_json::Value`, or is on a short list of built-ins (`String`, `Vec`, `Option`, `Result`, `bool`, `u32`, `usize`, `str`). The compiler doesn't catch this: the internal types are `pub` inside private modules.
3. **`Space` and `Error` are `Send + Sync`.** A one-line compile check; `syn` can't see auto traits.

In 0.x the list is a review aid, like `mcp.txt`. At 1.0, `surface::lost` (which already compares two lists for "nothing stable is lost") runs against `stability/api-1.0.txt`.

---

## 9. Tests

A new `tests/library.rs`: the first integration test that links the library instead of running the binary. The fixtures are the spaces already in the repo: `examples/ecommerce`, `examples/supply-chain`, `examples/b2b-sales`, `packs/stripe`, `tests/fixtures/format4-everything` (it has value inputs: `close_project`'s `rating`) and the pinned checks in `tests/fixtures/verdicts/`.

**One test per public function**

| Function | The test |
|---|---|
| `load` | every folder in `examples/` and `packs/` loads; a missing folder is `Error::NotFound`; a copy of `ecommerce` with `format: 5` is `Error::NewerFormat` and its message is the sentence `lorefile validate` prints for E019; a space with `uses: [{ pack: stripe }]` and one with `uses: [{ space: … }]` beside it load the base's definitions |
| `validate` | for each example and pack, codes, files and messages equal `lorefile validate --json`'s `diagnostics` |
| `summary` | see below |
| `check` | see below |
| `where_is` | `detail` equals `lorefile where Order` (JSON), and the typed fields equal the same keys in it |
| `plan` | the files equal what MCP `propose_patch` queues for the same op; afterwards every file in the folder has the same bytes and there is no `.lorefile/` |
| `propose` | see below |

**The library answers what the program answers.** Each test runs the real binary (`CARGO_BIN_EXE_lorefile`, as every other test does) and compares:

- `summary`: for `ecommerce` and `supply-chain`, with no arguments, the text equals MCP `summary` with its History line removed (the helper in `tests/summary_task.rs`), and so equals `tests/fixtures/summary-0.3.5/*.md`. With `task("refund an order")` and `max_words(300)` it equals MCP's answer and `lorefile summary --task … --max-words …` character for character.
- `check`: every pinned check in `tests/fixtures/verdicts/*.yaml` is run through the library, on the pin's fixed clock. The verdict equals the pin, and `serde_json::to_value(&check)` equals the JSON `lorefile check --json` prints. A verdict change can't reach the library without passing the pins.
- A value input given as a number (`.set("amount", 80)`) and as text (`.set("amount", "80")`, what the CLI's `amount=80` sends) give the same verdict.

**A queued proposal reaches a person, and only a person accepts it.** In a scratch copy of `ecommerce`:

1. `space.propose(…)` returns a `Queued`; no YAML file in the folder changed; `.lorefile/proposals/<id>.json` exists.
2. Start `lorefile serve --allow-edit` on the folder (as `tests/http.rs` does). `GET /api/proposals` lists the id as pending, with `via` reading `agent via library (shop-assistant)`.
3. `POST /api/proposals/accept` with the agent token: refused (the 0.3.6 two-token rule).
4. The same with the page's cookie from the login token: accepted; the YAML file now has the change, and history shows the agent as its author and the person as the one who accepted.
5. `propose` with an op that compiles with errors: `Error::Invalid`, nothing queued.
6. A `Note::from_agent` name that tries to say it is a person (`"person via page"`) is refused, and nothing the caller passes makes `via` lose the word "agent".

**The builds.** The two CI steps in section 4, the three guard tests in section 8, and the doc tests. `demos/check_refund.rs` is built by `cargo test` (Cargo builds examples) and run once by a test that also checks it printed nothing on stderr.

---

## 10. Format freeze

Nothing in this spec adds a YAML key, a value word, a kind of file or a rule function. `stability/format-4.txt` does not change, and neither do `mcp.txt`, `cli.txt`, `codes.txt` or `answers.txt`.

The design doesn't need one because the library is a third way to ask the same questions, not a new thing to say in a file. It reads the same files with the same loader, runs the same check, and queues the same proposal file the MCP server queues. Who made a proposal is the `via` text Lorefile already writes under `.lorefile/` (which STABILITY.md lists as free to change, and which is not part of the format). No new E or W code is taken: the library's errors are a Rust type, and E019 keeps its meaning.

---

## 11. Build steps

In order; each leaves `cargo test` green.

1. **Move, don't change.** `src/main.rs` → `src/cli.rs` (a module); new `src/lib.rs` with the `mod` lines; new 3-line `src/main.rs`; `[lib]` in `Cargo.toml`. No feature change yet. Every existing test passes untouched, and `stability/*.txt` are byte-for-byte the same.
2. **Pull `propose` out of the server.** `mcp::Server::propose` and `propose_many_titled` move to a core module (they take no `Server`), so the library can call them without the MCP module.
3. **`src/api.rs`**, the conversions, the doc comments and doc tests.
4. **The guard**: `syn` dev-dependency, `surface::api_lines`, `stability/api.txt`, the three extra tests.
5. **`tests/library.rs`** and `demos/check_refund.rs`.
6. **The `cli` feature**: optional dependencies, `required-features`, the modules that only the program needs behind `#[cfg(feature = "cli")]`, the two CI steps, the two changed CI lines, the docs.rs metadata. Measure and write down `cargo build --lib --no-default-features` time.
7. **Docs**: STABILITY.md, RELEASING.md, README (a short "Use it from Rust" section), CHANGELOG, ARCHITECTURE.md.
8. A dry run of release.yml, as RELEASING.md asks, before any tag.

Steps 1 to 5 are useful without step 6. If step 6 turns out tangled (see "Watch out" 2), it can ship one release later without breaking anyone.

**Meeting PR #24 (format 5).** PR lorefile/lorefile#24, a draft, changes about 380 files, `src/main.rs` among them. Step 1 moves `main.rs` into `src/cli.rs`, so whichever of the two lands second has a large rebase. Ways to keep it small:

- Build step 1 on the branch the library will land on (decision 9): `main` for 0.3.7, or #24's line for 0.4.0.
- Keep step 1 a pure move (a rename plus the new `lib.rs` and three-line `main.rs`) in a commit of its own. Git follows a rename, and if the other side lands first, the move is cheap to redo on top of it instead of merging through 380 changed files.
- Keep `api.rs`, the guard and `tests/library.rs` (steps 3 to 5) in new files, which don't conflict with #24 at all. Only steps 2 and 6 touch files #24 also changes (`mcp.rs`, `Cargo.toml`, `ci.yml`).

## Watch out (for the builder)

1. **"agent" in `via` is what makes a change an agent's.** `trust::Who::of` reads any `via` without the word "agent" as a person. The library must build the `via` itself and never take it from the caller, or a program could queue a proposal that history shows as a person's. `review::agent_label` strips the prefix `mcp::VIA` to show an agent's name; it needs to know the library's prefix too.
2. **The modules are not cleanly split into "core" and "program".** `review.rs` uses `sha2` and `mcp::VIA`; `plane.rs` calls `page::`; `page.rs` calls `serve::metric_json`; `propose` lives in `mcp.rs`. The `cli` feature needs these untangled, or `sha2` kept as a plain dependency. Without `cli`, much internal code is unused: expect to add `#![cfg_attr(not(feature = "cli"), allow(dead_code))]`.
3. **The library must print nothing.** `data.rs`, `edit.rs`, `proposals.rs` and `spaces.rs` have `eprintln!` calls (for example "DuckDB could not open"). On a library path each becomes a note on the answer, or is dropped.
4. **Process-wide state.** `sources::DATA_DIRS` is a set-once global (`--data-dir`), which is why the first release has no data-dir option: two spaces in one process couldn't differ. `rules.rs` keeps the time zone, the metric values and the space folder in thread-locals set at the start of each check (fine: one check runs on one thread). `rules::clock_now` reads the `LOREFILE_NOW` environment variable; the library does too, and the docs say so.
5. **A read can create `.lorefile/`.** `spaces::lorefile_dir` creates the folder whenever it is asked for the path, and `proposals::activity` asks. `load`, `validate`, `summary`, `check`, `where_is` and `plan` must not go through it; the "no `.lorefile/` after `plan`" test catches it.
6. **`load` can wait.** `Loaded::open` waits up to 10 seconds while another process is saving, and reads up to four times. Say so in the docs.
7. **The summary's ceiling.** MCP cuts the plain summary to `CEILING` minus the History line's length; the library has no History line and cuts to `CEILING`. The texts are equal whenever the summary fits, which every shipped example does. A space right at the ceiling could differ by a line. Either accept that in the docs or cut to the same budget.
8. **No proposal branch.** The server opens a git branch for a queued proposal when the space has its own history (`mcp::Server::branch_for`). The library doesn't run git, so its proposals have none, like proposals queued with `--no-commit-edits`. Step 4 of the queue test must pass on a space with history on.
9. **Doc tests link the whole library**, with DuckDB under default features, once per doc test (edition 2021 builds each separately). Seven is fine; don't grow them. Behaviour tests belong in `tests/library.rs`. CI has run out of disk before.
10. **There is no CLI command that accepts a proposal.** `lorefile trust accept` grades a definition; a proposal is accepted on the page only. The docs for `propose` should say "on the page", not "in the page or CLI".
11. **E019's sentence says how to upgrade the program** ("`npx lorefile@latest` or `cargo install lorefile`", `schema::newer_sentence`). A library user upgrades the dependency instead. The message stays the same sentence in the first release; the docs for `Error::NewerFormat` say what a library user does.
12. **`check_action` (no `_full`) is `#[cfg(test)]`.** The library wraps `check_action_full`. The pins run on a fixed clock through `LOREFILE_NOW`, an environment variable: in-process tests that set it must not run beside tests that read the real clock.
13. **MCP `validate` answers nearest names for an unknown action in a large space; the CLI lists all.** `Error::Refused` should carry the MCP sentence (short), and the equality tests should compare verdicts and reports, not refusal wording.

---

## Decisions to confirm

Each is the recommended option, with the alternative.

1. **Is the API this size?** Chosen: one type, `Space`, with `load`, `validate`, `summary`, `check`, `where_is`, `plan`, `propose`, and nothing else (no search, describe, instances, query, export). Alternative: add `describe` and `search` now. Reason: every function added is a function promised; these seven cover the issue.
2. **What do `validate` and `check` mean?** Chosen: as in the CLI: `validate` is the whole space's E and W codes, `check` is one action's verdict. Alternative: the issue's sketch (`validate` is the action, `diagnostics` is the space), matching the MCP tool's name. Reason: it reads naturally in Rust, and MCP already accepts `check` as a second name.
3. **A `cli` feature that keeps the program's dependencies out of the library?** Chosen: yes, on by default, and `rdf` and `xlsx` turn it on, so `cargo install lorefile` and the release's slim build need no new flag; the bare `cargo build --no-default-features` in two CI steps gains `--features cli`. Alternative: no feature; the library always compiles clap, the HTTP server and the OAuth code. Reason: a library user gets a small build and no credential code with the one line they would write anyway.
4. **One crate or two?** Chosen: one crate with `[lib]` and `[[bin]]`; `main.rs` is three lines. Alternative: `lorefile-core` plus `lorefile`. Reason: one `cargo publish`, `build.rs` and `packs/` stay put, and `cargo add lorefile` is the library.
5. **Can `propose` write?** (Issue question 1.) Chosen: two functions. `plan` writes nothing; `propose` writes one proposal file under `.lorefile/` and never the ontology. Alternative: `plan` only, and queuing stays with the MCP server. Reason: "no server running" is the point of the issue, and a queued proposal is still a person's decision.
6. **Does `check` read real rows?** (Issue question 2.) Chosen: yes, wherever the CLI reads them: inline, csv, and parquet or duckdb files with the `duckdb` feature; never a remote system. `load` resolves `uses:` packs and spaces exactly as the program does. Alternative: inline rows only by default, with a switch. Reason: the same input must give the same verdict as `lorefile check`.
7. **When does the promise start?** (Issue question 3.) Chosen: a small 0.x promise from the first release with the library (the four nevers, same answers as the program, no breaks in a patch release); the full stable-or-experimental promise at 1.0 with format 5. Alternative: nothing promised until 1.0. Reason: nobody builds on a library that may break on any `cargo update`.
8. **Follow Cargo's version rule?** Chosen: yes. From the first library release, a change that breaks the Rust API moves the middle number (0.4 → 0.5); everything else may still ship as 0.4.x. Alternative: keep moving only the last number, and tell library users to pin an exact version (`=0.4.0`). Reason: `lorefile = "0.4"` is what people will write, and Cargo upgrades within 0.4.x by itself.
9. **Which release carries it?** Open, for Vinay to choose; this spec recommends neither. 0.4.0 is now file format 5 (Vinay, 2026-12-03: "keep it 0.4.0 for format 5"; PR lorefile/lorefile#24, a draft), so the earlier pick of "0.4.0 on its own" no longer fits. The two options:
   - (a) **0.3.7, on format 4**, after 0.3.6 is tagged. `lorefile::FORMAT` is 4, a library user writes `lorefile = "0.3"`, and 0.4.0 later carries the library to format 5.
   - (b) **Inside 0.4.0, together with format 5.** `lorefile::FORMAT` is 5, a library user writes `lorefile = "0.4"`, and section 7's "1.0 (format 5)" reads "0.4.0 (format 5)". The packaging change and the format change share one release and one dry run.

   Either way: the version numbers in this spec's examples (`"0.4"`, `0.4.0`) stand for whichever release it is. And decision 8 meets #24's rule that the format changes only when the version's middle number does: a break in the Rust API can ship only at a middle-number release, the same boundary where a format may change (it need not).
10. **How is a newer format reported?** Chosen: `Space::load` fails with `Error::NewerFormat` carrying E019's sentence; there is no `Space` for such a folder. Alternative: load it and show E019 in `validate()`, as `lorefile validate` does, with every other function refusing. Reason: a space that can't be read can't be asked by mistake.
11. **The error type.** Chosen: the crate's own `Error` enum with five cases, marked so cases can be added; no `anyhow` in public signatures. Alternative: return `anyhow::Result`. Reason: a caller can match on "newer format" or "nothing queued" instead of reading a sentence.
12. **Serde on public types.** Chosen: answers are `Serialize` with the CLI's and MCP's field names; nothing is `Deserialize` yet. Alternative: both from the start. Reason: writing JSON is free; reading it back is a second promise that can wait.
13. **How is `stability/api.txt` generated?** Chosen: parse `src/api.rs` with `syn` as a test-only dependency (already in `Cargo.lock`), plus three small tests. Alternative: a hand-kept list checked by a test that uses every item. Reason: only a generated list notices a public item nobody listed.
14. **Where do Rust examples live?** Chosen: doc tests on every function and one program in `demos/`, with `autoexamples = false` so `examples/` keeps holding spaces. Alternative: doc tests only. Reason: one file a person can copy and run.
15. **What does a change look like?** Chosen: `Change::ops` takes the JSON op objects `propose_patch` takes; typed ops wait for 1.0, when the freeze spec moves ops into a table. Whole-file changes (`propose_change`) are left out. Alternative: typed Rust ops now. Reason: the op list may still change in 0.x, and a second typed copy would have to change with it.
16. **Rows outside the space folder (`--data-dir`).** Chosen: not in the first release; rows are read inside the space folder only. Alternative: a load option now, after making the data-dir list per space instead of process-wide. Reason: today's list is one global, and a library can load two spaces.
17. **The freeze spec's decision 4 is replaced.** It said a library crate is outside STABILITY.md. Chosen: the library gets the three short paragraphs in section 7 on that page. Alternative: a separate `STABILITY-LIBRARY.md`. Reason: one page to read for "what can I rely on".
