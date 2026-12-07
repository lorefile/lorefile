# `--tools core` leaves the built-in examples out by default (#57)

Status: build spec, written 2026-12-06 against main at a798749 (Lorefile 0.4.3, format 5). Covers issue #57 and its open question. Same lane as #55 and #56 (it edits `Hub::tools_for` and `instructions()` in `src/mcp.rs`). Decisions are recommended defaults for the owner to confirm at the pre-tag reviews.

Examples are made up (Sam runs an 8B model in LM Studio).

## Why

`--tools core` keeps a small model's context small, but only together with `--no-examples`. Without it, the `space` argument of each core tool lists every built-in example space and pack (`src/mcp.rs:2802-2805` builds the enum from `r.spaces.keys()`, which holds the builtins), and the connect text tells the model to "pass `space` to look at a shipped example". Measured on 0.4.3 with one space of the person's own:

| | `tools/list` size |
|---|---|
| `--tools core` | 5,834 characters |
| `--tools core --no-examples` | 2,944 characters |

The example names double the size, and they tempt a small model: Sam's model calls `summary(space: "@supply-chain")` and answers about brake parts instead of Sam's clients.

How it is wired today: examples are a registry-wide decision made at `Registry::discover(root, with_examples, with_db)` (`src/cli.rs:916`, `src/spaces.rs:541`), before any tool set is known; `Cli.no_examples` turns them off for everything. `instructions()` counts `shipped = spaces.len() - user_spaces().len()`. A named token made with `--tools core` on an `all` server gets the core tools but the full `space` enum, because the filtering happens at discover, not in the hub.

Rules kept: format 5 unchanged; same space, same verdict; `all` and `stable` keep their defaults (out of scope in the issue).

## Before and after

```
lorefile mcp --tools core                 (before)
  tools: summary, where_is, constraints_for, validate, propose_patch
  space: one of me, @ecommerce, @stripe, @supply-chain, @agency, … (about 20)
  "…pass `space` to look at a shipped example."           5,834 characters

lorefile mcp --tools core                 (after)
  tools: the same five
  space: one of me                                         about 2,900 characters

lorefile mcp --tools core --examples      (after)  = today's behaviour
```

Sam's model now has one space to ask about.

## 1. The change

- In the hub, not at discover: `Hub::tools_for` and `instructions()` take the set into account. For `Core` (whether from `--tools core`, `serve --tools core`, a token made with `core`, `McpOptions::tools(Core)` or `ServeOptions::tools(Core)`), the `space` enum holds the person's own spaces only (`user_spaces()`), and the connect text drops the shipped-examples sentence and count. Core carries no `spaces` tool today (`core_tool_definitions()`) and still carries none. When one own space remains, `space` is left out of the schema as today for a single space.
- A new global flag `--examples` puts the builtins back for `Core`; experimental, listed beside `--tools` in STABILITY.md's CLI lines. `--no-examples` is unchanged (it removes them for every set, at discover, as today). The two together are refused by clap.
- A core call that names an example by hand (`summary(space: "@ecommerce")`) still works: nothing is refused, it is only not advertised.
- `stable` and `all` are unchanged (decision 2).
- The stdio start-up line on stderr and `Facts` on the page keep counting the loaded examples; they say what is loaded, not what is offered.

## 2. Decisions

1. **Hide in the hub or at discover?** Chosen: in the hub, per connection. Alternative: skip `extract_builtin` when the CLI set is core. Reason: a token with `core` on a server that serves `all` must see the same short list, and the page and other callers still need the examples loaded.
2. **Does `stable` leave examples out too?** (Issue question 1.) Chosen: no; `stable` is unchanged. Alternative: yes, for both. Reason: the issue puts `all` and `stable` out of scope, `stable` is for clients that handle 11 tools and a long enum, and existing stable callers would lose the examples silently.
3. **Hidden or refused?** Chosen: hidden, not refused. Alternative: refuse a core call to a builtin. Reason: nothing a 0.4.3 client could do stops working (rule 7's spirit); the goal is context size and temptation, not access.
4. **Flag name.** `--examples`, global, beside `--no-examples`; `stability/cli.txt` gains one line.

## 3. Tests

- `tests/mcp_loop.rs`: `tools_core_sends_five_short_tools` gains a twin that runs without `--no-examples` and asserts the `space` enum (or its absence for one space) and the missing sentence; `--examples` restores the enum; `--tools stable` without `--no-examples` still lists the examples (decision 2); a core call naming `@ecommerce` is answered.
- `tests/mcp_http.rs`: a token made with `--tools core` on an `all` server gets the short enum; the owner on the same server gets the full one.
- `tests/library_alone.rs`: `McpOptions::tools(Core)` text names no example (the library never loads them; the sentence must not read "plus 0 shipped examples").
- `tests/cli.rs`: `--examples --no-examples` exits 2 with clap's sentence.
- The PR records the measured `tools/list` sizes before and after on a one-space folder.

## 4. Docs

README "Connect your AI tool" (the small-model part: `--tools core` alone is enough now; `--examples` to see the examples), README ~2024 ("the examples are listed as `@` spaces" gets "except with `--tools core`"), the CLI synopsis, STABILITY.md's `--tools` lines, CHANGELOG ("Sentences agents read that changed": the core connect text).

## 5. Build steps (after #55 and #56 on the same branch)

1. `Hub::tools_for` and `instructions()` filter by set; unit tests in `src/mcp.rs` beside `core_stays_small`.
2. `--examples` in `cli.rs`, carried into `Hub` (a `show_examples` switch), `stability/cli.txt`.
3. Integration tests above; the size measurement.
4. Docs; then the lane's single PR for #55, #56 and #57.

## 6. Watch out

1. `user_spaces()` is what the connect text already uses for the count; use it for the enum too, so "own" means the same thing in both places.
2. The single-space rule (`space` left out of the schema when one space is offered, `tool_definitions_for`, `mcp.rs:62-81`) must apply to the filtered count, or a core caller with one own space gets an enum of one. `stable` and `all` keep inserting the `spaces` tool as today.
3. Almost every existing test passes `--no-examples`; the new tests must not, or they prove nothing.
4. The CHANGELOG's "Sentences agents read that changed" is the right heading: the core connect text is read by agents.

## 7. Out of scope

Changing `all` or `stable`; removing examples from the page or the CLI; a per-token examples switch.
