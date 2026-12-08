# A caller the host verified (#73)

Status: build spec, written 2026-12-07 against main at a798749 (Lorefile 0.4.3, format 5). Covers issue #73 and its two open questions. Lane I with #78 (both edit `serve::caller`, the tokens' `Grant` and the library's option types), built after lane T, whose `ToolSet`, `TokenLevel` and `TokenSpec` it reuses. Decisions are recommended defaults for the owner to confirm at the pre-tag reviews.

Examples are made up (Acme Shop's host app with its own sign-in).

## Why

The server binds a caller to a connection (a token's `--as`, OAuth's "Acts as") and a check then says `known_by: connection`. The library cannot: `Inputs::caller` is "taken as said" (`src/api.rs:834-837`), `Space::check` sends it as the agent's own word through MCP `validate` with `connection: None` (`:194-202`, `:615-627`, `src/mcp.rs:2019-2021` → `Asker { said, connection, unnamed }`), so the answer is always `known_by: said`. `Decider` records a name it cannot verify (`:1370`). A `lorefile::Server` knows only its own tokens and OAuth; a host that signs people in itself has no way to hand the server a person or agent it verified. Acme's app calls `Space::check` with `caller("support-agent")` and an auditor cannot tell it from an agent's claim.

What is closed in 0.4.x: `approvals::KNOWN_BY = ["said", "connection"]` with the comment "closed for 0.4.x" (`src/approvals.rs:18-23`), `KnownBy` (`:212`), its test `known_by_is_one_of_two_closed_words` (`:1282`), STABILITY.md lines 223-230 ("known_by one of: said, connection"), and rule 7: a field with a fixed set of words does not grow in 0.4.x. `api::Caller.known_by` is a `String` (`api.rs:971-978`), so a new word would compile, but the promise says no.

Rules kept: rule 7 (the word `host` waits for 0.5, decision 1); rule 11 (the library reads no credential: a `Verified` is a fact the host hands over, never a token Lorefile checks); Lorefile never signs anyone in; answers grow (new fields are allowed).

## Before and after

```
check refund_order → pass                       (before, from the library)
  caller: support-agent   known_by: said

check refund_order → pass                       (after)
  caller: support-agent   known_by: connection   issuer: acme-sign-in   verified_at: 2026-12-07T14:02:11Z
```

```rust
let who = Verified::new("support-agent", "acme-sign-in")?;          // after the host checked its own token
space.check("refund_order", &Inputs::new().set("amount", 300).verified(&who))?;
space.accept(&w, &Decider::verified(&who_person))?;
ServeOptions::new().identify(|req| host_check(req.header("Authorization")));
```

## 1. The API (all `[experimental]`, in `src/api.rs`)

```rust
#[derive(Debug, Clone)]
pub struct Verified { name: String, issuer: String, at: String }    // private fields; Debug prints name and issuer
impl Verified {
    pub fn new(name: &str, issuer: &str) -> Result<Verified, Error>;   // name through approvals::acts_as_flag; issuer 1-60 chars of [a-z0-9-_.]; `at` = now
    pub fn name(&self) -> &str; pub fn issuer(&self) -> &str;
}
impl Inputs { pub fn verified(self, who: &Verified) -> Self; }         // sets the connection, never the said caller
impl Decider { pub fn verified(who: &Verified) -> Decider; }           // a person the host signed in
impl ServeOptions { pub fn identify<F>(self, f: F) -> Self where F: Fn(&HostRequest) -> Option<HostCaller> + Send + Sync + 'static; }

pub struct HostRequest<'a> { .. }                                     // header(name) -> Option<&str>, path() -> &str, method() -> &str; nothing else
#[derive(Debug, Clone)]
pub struct HostCaller { pub who: Verified, pub level: TokenLevel, pub private: bool, pub tools: Option<ToolSet> }   // #56's and #55's types
```

- `Inputs::verified` fills `Asker.connection` with the name (so `check_caller` answers `known_by: connection` and ignores a different `caller` argument with the usual note) and adds `issuer` and `verified_at` to the answer's `caller` object (`CallerAnswer` gains two optional fields; `stability/answers.txt` grows).
- `Decider::verified` records `by` = "<name> via library (<app>), verified by <issuer>" and the proposal record gains `verified_by: Option<String>` (`#[serde(default)]`); the activity line says "(verified by acme-sign-in)".
- `ServeOptions::identify`: `serve::caller` runs the hook first (before the agent token, named tokens and OAuth); `Some(HostCaller)` makes the request a `Caller::Host` with that level, private and tools and `connection = who.name`, labelled `agent via MCP (host "acme-sign-in") as <name>` (the #68 form; `review::agent_label`, `plane::activity_agent` and #68's tail strip learn the `host "X"` form beside the token form, or the agent card reads "An agent") for an agent level, or a person's name for a `Decider`-like accept over the page API (only through the library's own surfaces, never a bearer Lorefile stores). `None` falls through to today's order. The hook sees three header names at most and never the body.

## 2. Decisions

1. **`known_by: host` now, as a preview, or in 0.5?** (Issue question 1.) Chosen: the word waits for 0.5; in 0.4.x a verified caller answers `known_by: connection` (true: a connection the host bound) and the new `issuer` and `verified_at` fields say the rest. Alternative: a preview. Reason: previews cover file keys, not answer words (rule 7 has no preview clause), and `KNOWN_BY` is promised closed in STABILITY.md; the fields carry the audit fact today without breaking the promise.
2. **Is a plain `Decider::person` still allowed when a host uses `verified`?** (Issue question 2.) Chosen: yes; the host decides which paths it signs. Alternative: a server option that refuses unverified deciders. Reason: an app may have one screen behind sign-in and a script that is not; refusing would make the library less useful than the page. A later `ServeOptions::require_verified(true)` is a one-line follow-up if asked.
3. **What the hook may see.** Chosen: headers by name, path and method; never the body, never Lorefile's own tokens. Reason: the hook is the host's code, but Lorefile should not hand it more than it needs.
4. **Issuer is a plain label.** No JWT, no keys, no token format (out of scope in the issue).

## 3. Tests

- `tests/library_alone.rs`: `check` with `verified` answers `known_by: connection`, `issuer`, `verified_at`, and ignores a `caller` argument with the note; `Verified::new("nobody", …)` and a bad issuer are refused; `Decider::verified` records `verified_by` and the activity line; a plain `Decider::person` still works.
- `tests/serve_inprocess.rs`: a `Server` with `identify` that accepts header `X-Acme-User: sam` makes `validate` answer as that caller with the host label; `None` falls through to the agent token; the hook never sees a body.
- `approvals.rs` unit test `known_by_is_one_of_two_closed_words` unchanged.
- `stability/api.txt` and `answers.txt` regenerated (additions only).

## 4. Docs

README "Use it from Rust" (a "Who is asking" paragraph) and "Who may ask" (the two new fields), STABILITY.md lines 223-230 (the stable definition of `known_by: connection` gains the host hook as a fourth way a person or host binds a name) and its Experimental list, CHANGELOG ("Added", library; a note that `host` as a `known_by` word comes with 0.5).

## 5. Build steps

1. `Verified`, `Inputs::verified`, the two answer fields; tests.
2. `Decider::verified`, the record field, the activity words; tests.
3. `HostRequest`, `HostCaller`, `ServeOptions::identify`, `Caller::Host` in `serve::caller`; tests.
4. Docs.

## 6. Watch out

1. `Space::check` goes through MCP's `validate` with `with_via(LIBRARY_VIA)` and `connection: None`; `verified` must set `connection` on that `Server` (`with_connection`, as `mcp_http` does), not the `caller` argument.
2. The private wrapper re-enters `call_tool_inner` (`mcp.rs:1723-1741`); the two new fields must survive the scrub (they are not private words).
3. `Caller::Host` must not be able to read `/api/activity` or the page unless the host says a person: keep the host path to `/mcp` for an agent level, as tokens are.

## 7. Out of scope

Token formats, JWT parsing, key storage; groups, roles and access per space (#78); the `host` word before 0.5.
