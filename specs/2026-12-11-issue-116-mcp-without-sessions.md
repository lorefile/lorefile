# AI connections that need no server memory (#116)

Build spec and release notes, 2026-12-11, lane E of 0.4.11, against `release-0-4-11` (0.4.10 at 173e1da). The issue is the contract; this says what was built, and gives the sentences the release step copies into CHANGELOG, README, `docs/index.html`, STABILITY.md and the crate docs.

## What was built

Two settings for `/mcp`, both on by default, so a server started as before answers as before.

| Setting | Program | Library | Off means |
|---|---|---|---|
| sessions | `--no-mcp-sessions` | `ServeOptions::mcp_sessions(false)` | `initialize` hands out no `Mcp-Session-Id`; an id a request still sends is not looked at, so it is answered as if it sent none. No stream either. |
| streams | `--no-mcp-streams` | `ServeOptions::mcp_streams(false)` | `GET /mcp` is 405; sessions stay, with their note in the next tool answer. |

```
BEFORE (two servers at one address)              AFTER (--no-mcp-sessions)
initialize      -> server A: session s1          initialize    -> server A: no session id
tools/call (s1) -> server B: 404 no such session  tools/call    -> server B: answered
                                                  tools/call s1 -> server B: answered (id not looked at)
```

### Each case

| Request | Default | Sessions off | Streams off (sessions on) |
|---|---|---|---|
| `initialize` | 200, `Mcp-Session-Id`, `listChanged: true` | 200, no id, `listChanged: false` | 200, id, `listChanged: false` |
| `POST` with an unknown id | 404 `no such MCP session here` | answered | 404 (as today) |
| `GET /mcp` with `Accept: text/event-stream` | the stream | 405, `Allow: POST, DELETE` | 405, `Allow: POST, DELETE` |
| `GET /mcp` without it | 405, `Allow: GET, POST, DELETE` | 405, `Allow: POST, DELETE` | 405, `Allow: POST, DELETE` |
| `DELETE /mcp` with an unknown id | 404 | 204 (nothing is kept, so it is gone) | 404 (as today) |
| No token, a wrong one, another site's Origin | 401, 401, 403 | the same | the same |

### Decisions

1. **Sessions off means streams off.** A stream follows a session (what it last read, whose it is), so with no session there is nothing to follow. `GET /mcp` then says 405, as MCP says for a server that offers no stream, and `initialize` claims no `listChanged`.
2. **What `initialize` claims is fixed after the hub answers**, in `serve.rs` (`no_list_changed`), for `initialize` alone or inside a batch. `Hub` in `mcp.rs` is unchanged, so no other lane's `Hub { .. }` literal moves.
3. **`DELETE` with sessions off is 204**, never 404 or 405: a client that ends its session on the way out gets no error from a server that keeps none.
4. **With sessions off, what only a session gave goes with it:** the note "this space's files changed on disk since your last call" (there is no last call to compare with), and the name an agent on the agent token gave in `initialize` (its suggestions read `agent via MCP`, as a call without a session id reads today). A named token, an OAuth connection and an app's `identify` caller are named as before: their name comes with every request.
5. **The 405 for the stream is told only to a caller let in**: a request with no token or a wrong one still gets 401 first.
6. **Stored as "off" in `ServeOptions`** (`no_mcp_sessions`, `no_mcp_streams`), so `#[derive(Default)]` keeps both on.

### Out of scope (as the issue says)

- Keeping sessions in a bucket so notifications survive a change of server.
- OAuth on many servers: Lorefile's built-in OAuth keeps its sign-in state in memory, so an app with many servers signs callers in itself and answers `identify`.

## Where

- `src/serve.rs`: `McpHttp` (the two settings), `Ctx::mcp`, `NO_STREAMS`, `mcp_http` (session lookup, `initialize`'s claim, no new session), `no_list_changed`, `answer`'s `/mcp` GET, DELETE and `Allow`, `mcp_stream` (405).
- `src/api.rs`: `ServeOptions::mcp_sessions`, `ServeOptions::mcp_streams`, in their own `impl` block; two fields; two Debug lines.
- `src/cli.rs`: `--no-mcp-sessions`, `--no-mcp-streams`.
- Plumbing: through the seam's `Setup` (`// lane E: mcp`).
- `tests/mcp_stateless.rs`: two servers on one folder and on one bucket (stand-in): `initialize` on one, `tools/list`, a read and a suggestion on the other, then 40 tool calls over both, half with a stale id, all answered. A stale id, a batch, `DELETE`, `GET`, and the security checks with sessions off; streams off with sessions on; the default unchanged (session, 404 for an unknown id, the stream opens); the library's two options.

## Sentences for the release step

### CHANGELOG (under 0.4.11, a "New" section)

```markdown
### New: AI connections that need no server memory (experimental, #116)

`/mcp` hands each AI app a session after `initialize` and keeps it in that one server's memory. When several servers answer one address (a load balancer, serverless functions, a restart), the app's next call can reach a server that never saw the session, and it was refused with "no such MCP session here".

- **Before:** Maya connects ChatGPT to a Lorefile that runs on several servers. Her first call reaches server A and her second reaches server B, which answers 404, and ChatGPT stops working. **After:** with `lorefile serve --no-mcp-sessions`, `initialize` hands out no session, and any server answers any call.
- **A call that still sends an old session id is answered**, as if it sent none, never refused for it.
- **Every tool answers the same**, suggestions and checks too. Who is calling is read from each request's token (or from your app's own sign-in, `identify`).
- **What needs a session goes with it:** the notification stream on `GET /mcp`, and the note in a tool answer that the files changed since the last call. `initialize` doesn't claim notifications then.
- **`--no-mcp-streams`** keeps sessions and turns the notification stream off, so no thread is held for one: `GET /mcp` says 405.
- An app that starts the server itself uses `ServeOptions::mcp_sessions(false)` and `ServeOptions::mcp_streams(false)`. Without these, nothing changes.
```

### README (after the paragraph on sessions and the notification stream, "Edit the files with anything…", line ~222)

```markdown
**Several servers at one address** (a load balancer, serverless functions): start each with `--no-mcp-sessions`. Then `initialize` hands out no `Mcp-Session-Id`, every request stands on its own, and a request that still sends an id, another server's or one from before a restart, is answered as if it sent none. There is no notification stream and no note about a change made outside then, and `initialize` doesn't claim `listChanged`; every tool answers as before. `--no-mcp-streams` keeps sessions and their note but opens no stream (`GET /mcp` says 405), so no thread is held for one. Both are on by default.
```

README synopsis (`lorefile serve …`, line ~2427), add to the second line: `[--no-mcp-sessions] [--no-mcp-streams]`.

README library section (near "`ServeOptions::require_review(true)` is `--require-review`", line ~2713):

```markdown
`ServeOptions::mcp_sessions(false)` is `--no-mcp-sessions`, and `ServeOptions::mcp_streams(false)` is `--no-mcp-streams`: for an app that runs the server on several machines at one address, or can't hold a thread for each notification stream.
```

### docs/index.html

The same three, as HTML, at the matching places (line ~ after the sessions paragraph, the synopsis at ~1595, and ~1759).

### STABILITY.md (the experimental list for the library and the program)

```markdown
- `ServeOptions::mcp_sessions`, `ServeOptions::mcp_streams`, and `lorefile serve --no-mcp-sessions`, `--no-mcp-streams` (#116): experimental.
```

### Crate docs (`lib.rs`, the `Server` / `ServeOptions` part, if it lists options)

```markdown
On several servers at one address, turn `/mcp`'s sessions off with [`ServeOptions::mcp_sessions`]`(false)`, so any server answers any request.
```
