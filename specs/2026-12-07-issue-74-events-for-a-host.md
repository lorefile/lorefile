# Events for a host: proposals, checks, space changes and token use (#74)

Status: build spec, written 2026-12-07 against main at a798749 (Lorefile 0.4.3, format 5). Covers issue #74 and its two open questions. Its own lane (lane E), after wave 1 has merged (it touches every place that writes the activity log, which lanes N, P and H also edit). Decisions are recommended defaults for the owner to confirm at the pre-tag reviews.

Examples are made up (a 40-person company's host app with an audit log).

## Why

Lorefile keeps `.lorefile/activity.jsonl`: `proposals::log(root, who, text, file)` appends `{at, who, text, file}` (`src/proposals.rs:634-643`) from about 25 places: queued proposals (`src/mcp.rs:868`, `:933`, `src/bundle.rs:170`, a reported check `:979`), accepts (`src/decide.rs:258`, `:68`, `src/serve.rs:1530`), set aside / reopened / taken back / signed (`decide.rs:275`, `serve.rs:1313`, `:1589`, `:1368`), direct writes (`mcp.rs:843`, `:900`, `serve.rs:977-981`, `:878`, `:801`, `:1246`, `:2673`, `:2699`, `:2585`) and drafts (`serve.rs:1168`, `:1261`). The `text` is a sentence for a person, and several readers parse it (`areas.rs:326` matches "accepted ", `review.rs:1825`, the people and plane pages), so it cannot change. A check writes no line; a named token's use only updates `tokens-used.json` at most every 300 s (`src/tokens.rs:34`); the library has no callback. The host parses words and misses every check.

Network: the crate has no HTTP client (`tiny_http` serves only; the one outbound path is `examples.rs:344`, which runs the `curl` program), and README line 110 promises "Lorefile calls nothing on the network by itself". The server has one thread per request and no channel or background worker (`Ctx`, `serve.rs:2065-2101`).

Rules kept: `activity.jsonl` and its sentences are unchanged (an event is a second, typed record, never a replacement); a check's event carries what the caller was allowed to see (private rule names held back, as the answer holds them back); rule 11 (the callback is the host's code in the host's process; the server writes a file the owner named); the "nothing on the network by itself" promise stays unless the owner turns the webhook feature on (decision 3).

## Before and after

```
# before: the host tails activity.jsonl and parses sentences
{"at":"…","who":"support-agent via MCP (token \"nightly\")","text":"proposed a note on Order (waiting for review)","file":"types/order.yaml"}

# after: events.jsonl, one typed line per event
{"kind":"proposal_created","space":"acme-shop","id":"p-20261207-1402-1","actor":{"name":"support-agent","via":"token \"nightly\"","known_by":"connection"},"files":["types/order.yaml"],"at":"2026-12-07T14:02:11Z"}
{"kind":"check_blocked","space":"acme-shop","action":"refund_order","caller":"support-agent","known_by":"connection","rules":["RT-002"],"at":"2026-12-07T14:02:11Z"}
```

```rust
let space = Space::load(dir)?.on_event(Arc::new(|e: &Event| queue.send(e.clone())));
```

```
lorefile serve --events-log events.jsonl                                  # always available
lorefile serve --events-webhook https://host.example/hook --events-secret-file ./hook.secret   # with the `webhook` feature
```

## 1. The change

### 1a. The events (`[experimental]`, `src/api.rs`, `Serialize`, `#[non_exhaustive]`)

| kind | when | fields beyond `space`, `at` |
|---|---|---|
| `proposal_created` | a proposal is queued (the four queue sites) | `id`, `actor`, `files`, `summary` |
| `proposal_accepted` | `decide::accept` and `accept_group` | `id`, `by`, `commit`, `files`, `partial: bool` |
| `proposal_dismissed` | `set_aside`, `take_back` (`reopened: bool`) | `id`, `by` |
| `check_blocked` / `check_passed` | once per `check_action_full` on the MCP/library/page path (`src/mcp.rs:1999-2025`), after the private scrub; `check_blocked` for a `fail` or `unknown` verdict, `check_passed` for `pass` or `warn`, the `verdict` word carried either way | `action`, `caller`, `known_by`, `verdict`, `rules` (ids that blocked or warned; names only when the caller could see them), `requires_approval_from` |
| `space_changed` | an outside edit noticed (`Slot::reread` publishes a new `Loaded`) and every internal save (`apply_files` written) | `files` (for a save), `by` (for a save), `outside: bool` |
| `token_used` | a named token's or OAuth connection's first request of a session, then at most once per 300 s per name (decision 2) | `token`, `kind: token \| connection`, `level` |

An `actor` is `{ name, via, known_by }` built from the `via` string and `Hub.connection` (#68's record field once it lands).

### 1b. Delivery

- **Library:** `Space::on_event(Arc<dyn Fn(&Event) + Send + Sync>) -> Space`, kept on `Space` like `private` and carried through `refresh`; called on the caller's thread after the write or answer is complete, never before; the host queues. `Server` and `McpSession` take the same through `ServeOptions::on_event` / `McpOptions::on_event`.
- **`lorefile serve --events-log <file>`:** one JSON line per event, appended with `OpenOptions::append` like `activity.jsonl`; the path is the owner's, outside the space unless they put it inside (then under `.lorefile/`, never a space file).
- **`--events-webhook <url>`** (Cargo feature `webhook`, off by default, decision 3): a dedicated thread fed by a bounded channel (1,000 events; when full the oldest is dropped and one `events_dropped` event says how many), POSTing each event as JSON with `Content-Type: application/json` and, when `--events-secret-file` is given, `X-Lorefile-Signature: sha256=<hmac of the body>` (decision 4). No retries, no queue on disk (out of scope in the issue). The feature pulls in one small HTTPS client (`ureq` with rustls); the README's "nothing on the network" sentence gains "unless you start it with `--events-webhook`".
- Every one of the 25 `proposals::log` sites keeps its line; the typed event is emitted beside it from one function, `events::emit(ctx, Event)`, so a new site cannot forget one without failing a test that counts both.

## 2. Decisions

1. **Shape.** A `kind` word per event with a fixed field set; new kinds and fields may be added (answers grow, rule 7); the `kind` words are listed in STABILITY.md as experimental.
2. **`token_used` once per request or per session?** (Issue question 2.) Chosen: the first request of a session (an `Mcp-Session-Id` from #61, or the first use of a bearer in this process), then at most once per 300 s per token, matching `USE_SAVE_EVERY`. Alternative: every request. Reason: a chat with a small model makes dozens of calls a minute; the audit question is "which tokens were in use when", not a request log.
3. **A webhook at all, given "nothing on the network by itself"?** Chosen: behind a Cargo feature that the default build does not enable, so the promise holds for `cargo install lorefile` and the release binaries unless the owner builds with it; the JSONL file and the callback cover every host that can read a file or link the library. Alternative: ship the webhook in the default build. Reason: the sentence in the README is a promise people chose Lorefile for; the owner can decide at the pre-tag review to put the feature in `default`.
4. **Sign each body?** (Issue question 1.) Chosen: HMAC-SHA256 when a secret file is given (`sha2` is already a dependency; `hmac` is small), header `X-Lorefile-Signature`; never a secret on the command line or in the environment. Reason: a receiver should be able to tell Lorefile's posts from anyone's.
5. **Checks on the CLI** (`lorefile check`) emit nothing: no server, no host; the library and the server are the audiences.

## 3. Tests

- A test counting `proposals::log` sites and `events::emit` sites (grep over `src/`) keeps them in step.
- `tests/library_alone.rs`: `on_event` receives `proposal_created`, `proposal_accepted` (with `commit` when history is on), `proposal_dismissed`, `check_blocked` with ids only for a caller without `include_private`, `check_passed`, `space_changed` (outside edit after `refresh`, and a save); the callback is called after the write (the file already has the change when it fires).
- `tests/serve_inprocess.rs` / `tests/mcp_http.rs`: `--events-log` gets one line per event; `token_used` once per session then throttled; the line's JSON matches the `Event` serialization.
- With `--features webhook`: a local receiver gets the POST and the signature verifies; a dead receiver drops nothing else (the channel keeps serving) and `events_dropped` appears after 1,000 unsent.
- `stability/api.txt` and `cli.txt` regenerated.

## 4. Docs

README "Proposals from agents" (events beside the activity log), "Let other AI apps in" (`on_event`), DEPLOY.md and PRODUCTION.md (the audit row gains `events.jsonl` and the webhook), STABILITY.md Experimental list (the `kind` words), CHANGELOG ("Added").

## 5. Build steps (after wave 1 merges)

1. `Event`, `events::emit`, the site-count test; `on_event` on `Space` and the two option types; library tests.
2. `--events-log`; `token_used` with its throttle; server tests.
3. The `webhook` feature, thread and channel, signature; its tests.
4. Docs.

## 6. Watch out

1. The check event must be emitted after the private scrub (`mcp.rs:1723-1741` re-enters `call_tool_inner` and then scrubs); emitted inside, it would carry private rule names to a host callback that a caller without `include_private` triggered.
2. `Loaded` is rebuilt on every save; the callback lives on `Space` (and in `Ctx` for the server), never on `Loaded`.
3. The `space_changed` event for an outside edit fires once per detection, not once per request: tie it to `Slot::reread` publishing a new `Loaded`.
4. `accept_group` (`serve.rs:1406-1545`) accepts part of an import; its event is `proposal_accepted` with `partial: true`, and the final group gets `partial: false`.

## 7. Out of scope

Retries, queues or delivery promises for the webhook; analytics on the page; changing `activity.jsonl` or its sentences.
