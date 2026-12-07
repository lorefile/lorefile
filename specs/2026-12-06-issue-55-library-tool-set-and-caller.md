# Library: the tool set and the caller in `ServeOptions` and `McpOptions` (#55)

Status: build spec, written 2026-12-06 against main at a798749 (Lorefile 0.4.3, format 5). Covers issue #55 and answers its open question. Built in the same lane as #56 and #57 (one branch, one PR), because the three share `ToolSet` and `src/mcp.rs`. Decisions are recommended defaults for the owner to confirm at the pre-tag reviews.

Examples are made up (Acme Shop's desktop assistant). Outputs are illustrations.

## Why

The command line can pick a tool set (`lorefile mcp --tools core`, `lorefile serve --tools core`) and bind a caller (`lorefile mcp --as support-agent`). The library cannot:

- `ServeOptions` (`src/api.rs:1618`) has host, port, edits, OAuth and the two sign-in tokens. `Server::start` hard-codes `ToolSet::All` when it calls `serve::start` (`api.rs:1773`), though `serve::start` already takes a tool set.
- `McpOptions` (`api.rs:1824`) has `allow_private` and `read_only`. `McpSession::hub()` (`api.rs:1902`) hard-codes `tools: ToolSet::All`, `connection: None`.

So an app that hosts Lorefile in its own process for a small local model sends all 18 or 19 tools (about 46,700 characters of `tools/list` on 0.4.3), and a stdio helper it starts for Claude Desktop cannot act as one named agent: the caller name each agent gives itself is taken as said.

The set itself exists: `mcp::ToolSet { All, Stable, Core, Only(Vec<String>) }` (`src/mcp.rs:182`) with `parse` (`:197`), which takes exactly the `--tools` strings, and `Hub::tools_for` and `instructions()` already filter by it. `Hub.connection` is what `mcp --as`, a token's `--as` and OAuth's "Acts as" set (`mcp.rs:2693-2695`); `approvals::check_caller` then answers `known_by: connection` and ignores a different `caller` argument with a note.

Rules kept: the library runs no action and holds no credential (STABILITY.md rule 11); format 5 unchanged; same space, same verdict.

## Before and after

Before, Acme's assistant hosts Lorefile for Open WebUI and must bundle the program to get five tools:

```
Open WebUI (8B model) ──HTTP──▶ lorefile::Server ──▶ 18 tools, 46,700 characters
Claude Desktop ──stdio──▶ McpSession ──▶ caller "support-agent" is only what the agent said
```

After:

```rust
let server = lorefile::Server::start("me/", &ServeOptions::new().tools(ToolSet::Core))?;
let mut s = McpSession::open("me/", &McpOptions::new().tools(ToolSet::Core).acts_as("support-agent"))?;
```

```
Open WebUI ──▶ 5 tools, about 2,900 characters (with #57)
Claude Desktop ──▶ every check answers caller: support-agent, known_by: connection
```

```
Connect other AI apps
  Tools offered: (•) Core, for small models  ( ) Stable  ( ) All
  Claude Desktop helper acts as: [ support-agent  v ]
```

## 1. The API (all `[experimental]`, in `src/api.rs`)

```rust
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]   // serializes as the `--tools` string: "core", "summary,validate"
#[non_exhaustive]
pub enum ToolSet { All, Stable, Core, Only(Vec<String>) }

impl ToolSet {
    /// The same words `--tools` takes: `all`, `stable`, `core`, or tool names joined by commas.
    pub fn parse(s: &str) -> Result<ToolSet, Error>;
    /// The names this set offers, in `tools/list` order.
    pub fn names(&self) -> Vec<String>;
}
impl Default for ToolSet { fn default() -> Self { ToolSet::All } }

impl ServeOptions { pub fn tools(self, set: ToolSet) -> Self; }          // the server's default set
impl McpOptions {
    pub fn tools(self, set: ToolSet) -> Self;                             // this session's set
    pub fn acts_as(self, name: &str) -> Self;                             // known_by: connection
}
```

- `ToolSet` is the library's own type (the API guard forbids leaking `mcp::ToolSet`); a private `From` converts it. `parse` delegates to `mcp::ToolSet::parse` and rewords the errors without the `--tools` prefix: "tools: `summaryy` is not a tool. The tools are: …".
- `ServeOptions::tools` becomes `ctx.tools` ("this server was started with"). A named token made with its own `--tools` keeps its own set, as on `lorefile serve` today; a read-only caller still loses the propose tools (`tools_for` narrows, never widens).
- `McpOptions::tools` sets `Hub.tools` and `tools_by = "this session was opened with"`. `McpOptions::acts_as` sets `Hub.connection` after `approvals::acts_as_flag`'s check (no empty name, not `nobody`, not an agent's or a stand-in's name); a bad name makes `McpSession::open` fail with `Error::Refused { message }` carrying that sentence (`Error::Invalid` carries diagnostics, not a sentence). With `acts_as`, a `caller` an agent passes is ignored with the same note the CLI gives ("caller \"X\" ignored: this connection is support-agent").

## 2. Decisions

1. **Does `ToolSet::parse` take the `--tools` strings?** (Issue question 1.) Chosen: yes, the same grammar and the same refusals (`all` mixed into a list is "a whole set"; an unknown name is refused with the list), errors reworded for a library and returned as `Error::Refused { message }`. Alternative: variants only, no parsing. Reason: an app's settings screen stores one string, and `tokens.json` already stores the same string (`ToolSet::flag`).
2. **Which type is public?** Chosen: a new `lorefile::ToolSet` in `api.rs`, `#[non_exhaustive]`, converted privately. Alternative: `pub use mcp::ToolSet`. Reason: `no_internal_type_leaks_through_the_api` is a rule, and the internal enum may grow fields.
3. **A token's set versus the server's default.** Chosen: unchanged from `lorefile serve --tools`: the token's own set wins when it has one. Alternative: the server's set caps every token. Reason: one behaviour for the program and the library, and today's tests cover it.
4. **Where `acts_as` is validated.** Chosen: at `McpSession::open`, with the CLI's check. Alternative: at first call. Reason: fail early, with the same words `mcp --as` gives.
5. **Level.** Experimental, like every other library item added since 0.4.1; the Experimental section of STABILITY.md lists `ToolSet` with `ServeOptions::tools`, `McpOptions::tools` and `McpOptions::acts_as`.

## 3. Tests

- `tests/library_alone.rs` (no default features): a session opened with `Core` answers `tools/list` with the five core names and the core connect text; a tool outside the set is refused by name with "this session was opened with"; `Only(["summary","validate"])` sends exactly those; `parse` refuses `"core,summary"` and `"summaryy"` with the reworded sentences.
- `acts_as`: a `check` through the session answers `caller: support-agent`, `known_by: connection`, and ignores `caller: someone-else` with the note; `acts_as("nobody")` and an agent-like name fail at `open`.
- `tests/serve_inprocess.rs` (`serve` feature): a `Server` started with `Core` gives the owner five tools; a token made with `--tools all` on it still gets all (decision 3); a read-only token on `Core` gets four.
- The surface test regenerates `stability/api.txt`; `tests/library.rs` compares the session against `lorefile mcp --tools core --as support-agent` on the same space (same `tools/list`, same caller line).

## 4. Docs

- README "Use it from Rust" and "Let other AI apps in": the two options with a three-line example; the line at README ~965 that says core is "summary, where_is, validate and propose_patch" names the fifth tool, `constraints_for`.
- STABILITY.md Experimental list; ARCHITECTURE.md §24; CHANGELOG ("Added", library).

## 5. Build steps

1. `ToolSet` in `api.rs` with `parse`, `names`, the private conversion, doc tests; `stability/api.txt`.
2. `ServeOptions::tools` → `Server::start` passes it to `serve::start`; in-process test.
3. `McpOptions::tools` and `acts_as` → `McpSession::hub()`; the check at `open`; library_alone tests.
4. Docs. Then #56 and #57 on the same branch (their specs), then #68 (`specs/2026-12-07-issue-68-via-shows-bound-caller.md`: the bound caller in a proposal's `via`, which `McpOptions::acts_as` must feed), then one PR. Lane I (#73, #78) later reuses `ToolSet` in `HostCaller` and `TokenSpec`; keep `ToolSet` `Serialize` and `Clone`.

## 6. Watch out

1. `McpSession::hub()` sets `unnamed: None` and `embedded: true`; `acts_as` must set `connection` only, never `unnamed`, or every `caller` would be refused outright instead of noted.
2. `tools_by` is quoted inside the refusal sentence; keep it a phrase that reads after "is not offered here:".
3. `instructions()` for `Core` mentions shipped examples (`shipped = spaces.len() - user_spaces().len()`); the library never loads examples, so the count is 0 and the sentence must not say "plus 0 shipped examples" (#57 reworks this text).

## 7. Out of scope

New tool sets beyond all, stable, core and a list. A per-space tool set. Changing what any tool answers.
