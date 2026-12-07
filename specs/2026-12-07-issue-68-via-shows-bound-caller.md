# Show the bound caller in a proposal's author (`via`) (#68)

Status: build spec, written 2026-12-07 against main at a798749 (Lorefile 0.4.3, format 5). Covers issue #68 and its two open questions. Joins lane T (#55, #56, #57), built after them on the same branch, because it edits the same hub code in `src/mcp.rs`, `src/tokens.rs` and `src/oauth.rs`. Decisions are recommended defaults for the owner to confirm at the pre-tag reviews.

Examples are made up (Acme Shop runs two agents through one MCP client).

## Why

A person can bind a caller to a connection (`lorefile mcp --as`, `token add --as`, "Acts as" at Allow) and checks use it, but a proposal's author does not show it:

- stdio starts with `via: VIA` ("agent via MCP") and keeps the bound name only in `Hub.connection` (`src/mcp.rs:3150`); at `initialize` `via` becomes `named_via(clientInfo.name)` = "agent via MCP (Claude Code)" (`:2972-2978`, `:2723-2725`).
- A token's label is `agent via MCP (token "nightly", made 5 Dec)` (`src/tokens.rs:90-93`) and an OAuth label `agent via MCP (connection "ChatGPT", approved 27 Nov)` (`src/oauth.rs:691-694`); neither carries `acts_as`.
- `via` is stored on the proposal (`proposals::Proposal.via`), written to `activity.jsonl`, and is the commit author: `edit::identity` (`src/edit.rs:2570-2575`) makes the name `via` and the email `<slug(via)>@localhost`, so today `agent-via-mcp@localhost`.

Seen on 0.4.3: `lorefile mcp --as Assistant` plus `add_term` gave a proposal "by agent via MCP (test-client)". Acme's two agents, `--as Assistant` and `--as Restock bot`, both show "agent via MCP (Claude Code)"; the owner cannot tell which asked.

What must not break: `trust::Who::of` (`src/trust.rs:882-888`) grades any `via` containing the word "agent" as an agent's write (proposed, never accepted); `trust::by_words` refuses a person's name containing "agent" or "via"; `review::agent_label` (`src/review.rs:942-957`) reads the token form first, then `connection "X"`, then the bracketed suffix after `VIA`; `plane::activity_agent` parses the token form; two tests pin `agent via MCP <agent-via-mcp@localhost>` as the commit author.

Rules kept: an agent's change is graded as an agent's whatever its name (the word "agent" stays first in every agent `via`, decision 1); only a name a person bound counts (never the agent's own `caller` argument); format 5 and verdicts untouched.

## Before and after

```
Agents › To review                                   (before)
  p-20261207-0902-1   Add a note to Order     pending
  by: agent via MCP (Claude Code)

Agents › To review                                   (after)
  p-20261207-0902-1   Add a note to Order     pending
  by: agent via MCP (Claude Code) as Assistant
  checks ran as: Assistant
```

The activity feed shows the same text; the commit author stays `agent via MCP <agent-via-mcp@localhost>`.

## 1. The change

- One helper, `mcp::via_for(label: &str, acts_as: Option<&str>) -> String`: the existing label (`agent via MCP (Claude Code)`, the token label, the OAuth label, `agent via library (app)`) plus `" as <name>"` when a caller is bound. Used by stdio (`run_stdio` and `initialize`), `mcp_http` for tokens and connections, and `McpSession` with #55's `acts_as`.
- The proposal record gains `caller: Option<String>` (`#[serde(default)]`), the bound name, so the page's "checks ran as" line reads a field, not the text. `Waiting` (library) gains `caller: Option<String>`, experimental.
- `edit::identity` slugs only the part before `" as "`, so the author email stays `agent-via-mcp@localhost` (decision 2).
- `review::agent_label` and `plane::activity_agent` strip the `" as <name>"` tail before their existing parsing, and the page shows the tail as "checks ran as".
- `trust::by_words` additionally refuses a person's name containing " as " so a person cannot be mistaken for the tail.

## 2. Decisions

1. **Where the name goes in `via`.** Chosen: a tail, `agent via MCP (Claude Code) as Assistant`. This changes the issue's After ("via names it first, then the client"), so it is for the owner to confirm, not a default to assume. Alternative: the issue's `Assistant via MCP (Claude Code)`. Reason: `trust::Who::of` decides agent-or-person by the word "agent" in `via`; the issue's form would grade an agent's write as a person's (accepted, not proposed), the one thing that must never flip. Teaching `Who::of` a new form is possible but touches every grading path; the tail is safe today.
2. **Does the commit author email change?** (Issue question 1.) Chosen: no, `agent-via-mcp@localhost` stays; the author name carries the tail. Alternative: `assistant-via-mcp@localhost`. Reason: `git log --author` and the two pinned tests stay stable, and the name already says it.
3. **Old proposals.** (Issue question 2.) Chosen: unchanged; a record without `caller` shows as today. Reason: the record never kept the bound name.
4. **Only a bound name counts.** The agent's `caller` argument never reaches `via` (out of scope in the issue; `Hub.connection` is the only source).

## 3. Tests

- `tests/mcp_loop.rs`: `mcp --as Assistant` + `add_term` → the proposal's `via` ends " as Assistant", `caller: Assistant`, the activity line too; without `--as` nothing changes (`mcp_as_binds…` gains the assertion).
- `tests/tokens.rs` `a_proposal_names_its_token` (:277): a token made `--as "Restock bot"` → `agent via MCP (token "nightly", made 5 Dec) as Restock bot`; `an_agent_cannot_name_itself_as_a_token` still holds.
- `tests/oauth_http.rs` (:720): an OAuth connection with "Acts as" → the tail.
- `src/edit.rs:4318` and `tests/http.rs:257`: the author email is unchanged with a tail.
- `src/trust.rs`: `Who::of` on every new form is Agent; `by_words("Sam as Bob")` refused.
- `tests/library_alone.rs`: `McpOptions::acts_as` (#55) → `Waiting.caller`.

## 4. Docs

README "Proposals from agents" and "One token per tool" (the label form), STABILITY.md Experimental list (`Waiting.caller`), CHANGELOG ("Changed": the author line; "Sentences agents read that changed": none, `via` is read by people).

## 5. Build steps (after #55, #56, #57 on the lane T branch)

1. `via_for`, the three label sites, `identity`'s slug, `agent_label`/`activity_agent`; the author tests.
2. `Proposal.caller`, `Waiting.caller`, the page line; tests.
3. Docs.

## 6. Watch out

1. `review::agent_label` refuses a bracketed suffix containing `"`; the token form has quotes inside its parenthesis and is parsed first; the tail must be stripped before either step.
2. `plane::activity_agent` (`src/plane.rs:444-445`) parses the token form for the agent card; it needs the same strip, or the card splits one agent into two.
3. `client_name` (`mcp.rs:2716-2720`) limits the client's name to 40 characters; a bound name goes through `approvals::acts_as_flag` (no "agent", no "via"); the tail adds at most 60 characters to the author name, which git accepts.

## 7. Out of scope

A caller the agent names itself; changes to `may_be_called_by` or to checks; rewriting old records.
