# Library: add, list and revoke named agent tokens (#56)

Status: build spec, written 2026-12-06 against main at a798749 (Lorefile 0.4.3, format 5). Covers issue #56 and its open question. Same lane as #55 (it uses `lorefile::ToolSet`) and #57. Decisions are recommended defaults for the owner to confirm at the pre-tag reviews.

Examples are made up (Sam, a solo consultant, and an assistant app that hosts Lorefile).

## Why

Named tokens work from the command line: `lorefile token add <name> [--level read|propose|direct] [--as CALLER] [--private] [--tools SET]`, `token list`, `token revoke`. A `lorefile::Server` an app starts obeys them (`serve::caller` checks the agent token, then `ctx.tokens.check`, then OAuth). But the library cannot make one: `mod tokens` is private (`src/lib.rs:175`), and the page can only list and revoke (`GET /api/tokens`, `POST /api/tokens/<name>/revoke`). An app that hosts the server has two bad options: ship the `lorefile` program only to run `token add`, or write `.lorefile/tokens.json` itself, an internal file outside the stability promise.

What exists (`src/tokens.rs`, `serve` feature): `add(root, name, level, private, acts_as, tools) -> Result<String, String>` (`:210`), `list(root) -> Result<Vec<Json>, String>` (`:230`), `revoke(root, name)` (`:237`); `Level { Read, Propose, Direct }`; `name_ok` (1 to 40 characters of `a-z 0-9 - _ .`, starting with a letter or digit); `MAX = 100` tokens; the lock `.lorefile/tokens.lock` through `edit::SpaceLock` in `change()`; the file `tokens.json` (version 1, a sha256 hash per token, mode 0600, written through a temp file and rename); last use in `tokens-used.json`; a running server reloads the file when its size or mtime changed, so a change counts from the next request.

Rules kept: the server keeps only its own sign-in under `.lorefile/` (rule 11); a token is shown once and never stored in clear; format 5 unchanged.

## Before and after

Before, Sam clicks "Connect LM Studio" in the assistant app and the app has no way to make the token it needs.

After:

```rust
let t = lorefile::Tokens::open("me/")?;
let secret = t.add("lm-studio", &TokenSpec::read().tools(ToolSet::Core))?;   // shown once
for row in t.list()? { println!("{} {:?} {:?}", row.name, row.level, row.last_used); }
t.revoke("lm-studio")?;
```

```
Connections
  lm-studio (token)   read only    core    never used   [Revoke]
  nightly (token)     may suggest  all     03:00        [Revoke]
  [ + Connect another app ]
```

The server Sam's app started sees the new token on its next request, as it does after `lorefile token add` today.

## 1. The API (all `[experimental]`, `cfg(feature = "serve")`, in `src/api.rs`)

```rust
pub struct Tokens { root: PathBuf }                 // Debug prints the folder only
impl Tokens {
    pub fn open(dir: impl AsRef<Path>) -> Result<Tokens, Error>;        // the space's folder (or folder of spaces); creates nothing
    pub fn add(&self, name: &str, spec: &TokenSpec) -> Result<String, Error>;   // the secret, once
    pub fn list(&self) -> Result<Vec<TokenRow>, Error>;
    pub fn revoke(&self, name: &str) -> Result<(), Error>;
}

#[derive(Debug, Clone)]
pub struct TokenSpec { level, private: bool, acts_as: Option<String>, tools: Option<ToolSet> }   // private fields
impl TokenSpec {
    pub fn read() -> Self; pub fn propose() -> Self; pub fn direct() -> Self;
    pub fn private(self, yes: bool) -> Self;
    pub fn acts_as(self, name: &str) -> Self;
    pub fn tools(self, set: ToolSet) -> Self;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub enum TokenLevel { Read, Propose, Direct }       // serializes as read / propose / direct, the CLI's words

#[derive(Debug, Clone, Serialize)]
#[non_exhaustive]
pub struct TokenRow {
    pub name: String, pub level: TokenLevel, pub private: bool,
    pub acts_as: Option<String>, pub tools: Option<ToolSet>,
    pub created: String,                 // RFC 3339, as the file keeps it
    pub last_used: Option<String>,       // RFC 3339, from tokens-used.json
}
```

- `add` goes through `tokens::add` (same `name_ok`, same `MAX`, same lock, same file). Refusals come back as `Error::Refused` with the CLI's sentences (a name already in use, a bad name, the 100-token ceiling, a bad `acts_as`). The secret is returned and never logged; `TokenSpec` and `Tokens` print no secret in `Debug`.
- `list` types the JSON rows `tokens::list` returns today; nothing new is read.
- `revoke` through `tokens::revoke`, same lock; an unknown name is `Error::Refused`.

## 2. Decisions

1. **Name clash.** Chosen: the public type is `lorefile::Tokens` as the issue sketches; the internal `tokens::Tokens` (the server's live view) is renamed `tokens::Live` in the same PR. Alternative: call the public one `TokenStore`. Reason: the issue's name reads right in an app, and the internal rename is private.
2. **Feature.** Chosen: `serve`, as the issue says: tokens only mean something to a server. Alternative: no feature. Reason: `tokens.rs` already sits behind `serve`, and the library alone stays free of `getrandom`.
3. **Make a token from the page too?** (Issue question 1.) Chosen: not in this change; the page keeps list and revoke. Alternative: a "+ Connect another app" form on the page. Reason: this issue is about apps that have their own screens; a page form is its own issue (it needs a secret shown once in the browser, and the page's write header rules).
4. **Direct level.** Chosen: allowed from the library, as from the CLI, and as today it writes straight in only on a server started with `allow_edit(true)`. Alternative: refuse `direct` from the library. Reason: nothing changes in what a token may do; the library only makes the same token.
5. **One space on a many-space server.** Out of scope here; #78 (lane I, after this lane) adds `TokenSpec::spaces(..)` and `Grant.spaces`, and #73 reuses `TokenLevel` in `HostCaller`. Keep `TokenSpec`'s fields private and its builders additive so both land without a breaking change.

## 3. Tests

- `tests/serve_inprocess.rs` (`serve`): add, list, revoke round trip; an in-process `Server` started before the `add` accepts the new token on its next request and refuses it after `revoke`; a `read` token with `Core` gets four tools (the propose tool stripped); `TokenSpec::direct()` on a server with edits off still cannot write.
- Two `add`s at once from two threads both land (the lock), and the 101st is refused with the ceiling's sentence.
- `name_ok` cases through the library; `acts_as("nobody")` refused.
- `format!("{:?}", tokens)` and the row's `Debug` contain no secret and no hash.
- `tests/cli.rs`: a token made by the library is listed by `lorefile token list` and the other way round (same file).
- `stability/api.txt` regenerated.

## 4. Docs

README "Let other AI apps in, and review in your app" (a `Tokens` paragraph beside the `token` command), STABILITY.md rule 11 (today it says the library "reads no credential but the sign-in of a server it starts"; add: "`Tokens` reads and writes that same file, `.lorefile/tokens.json`, for a server an app will start, and nothing else") and its Experimental list (`Tokens`, `TokenSpec`, `TokenLevel`, `TokenRow`), ARCHITECTURE.md §24, CHANGELOG.

## 5. Build steps (after #55 on the same branch)

1. Rename `tokens::Tokens` → `tokens::Live`; no behaviour change; tests green.
2. `TokenLevel`, `TokenSpec`, `TokenRow`, `Tokens` in `api.rs`; conversions; doc tests; `api.txt`.
3. In-process and concurrency tests; the CLI cross-check.
4. Docs.

## 6. Watch out

1. `tokens::list` returns JSON built for the page; type it once in `tokens.rs` (a `Row` struct) and have both the page and the library read that, so the two cannot drift.
2. `tokens::add` prints nothing, but `cli::token_cmd` does; keep printing in `cli.rs` only.
3. A stored `tools` string that no longer parses turns that token off with a warning (`tokens.rs:117-125`); `TokenRow.tools` must then be `None` and the row still listed, as the page shows it.
4. `Tokens::open` must not create `.lorefile/` (the library's "no folder after a read" rule); `add` may, as `token add` does.

## 7. Out of scope

A page form to make a token; tokens scoped to one space on a many-space server; changing the `tokens.json` format.
