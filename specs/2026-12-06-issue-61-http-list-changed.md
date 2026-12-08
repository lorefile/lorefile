# Tell HTTP clients when a space's files change (#61)

Status: build spec, written 2026-12-06 against main at a798749 (Lorefile 0.4.3, format 5). Covers issue #61 and its open question. Its own lane (`src/serve.rs` and the HTTP side of `src/mcp.rs`). Decisions are recommended defaults for the owner to confirm at the pre-tag reviews.

Examples are made up (Acme Shop's owner, a notes app that syncs the folder, Open WebUI over HTTP).

## Why

Since 0.4.2 (#39) a stdio session notices when the space's files change outside it and adds a `Note:` content item to its next answer. The mechanism: `Hub.changed: Option<bool>` (`src/mcp.rs:2702`) is `Some(false)` on stdio and in the library's `McpSession`, and `Hub::with_space` sets it to `Some(true)` when `Slot::read` reports a reread (the fingerprint of the YAML files' paths, sizes and mtimes changed, `src/spaces.rs:374-406`) or the writer's state is a different `Arc`. The note is appended at `mcp.rs:3032-3041`, with `CHANGED_OUTSIDE`'s wording, which names no file on purpose (a file name can be a private definition's).

Over HTTP nothing happens: `mcp_http` (`src/serve.rs:3321`) builds a fresh `Hub` per request with `changed: None`; the one `Slot` is shared by every request and the page, so whichever request triggers the reread would see the flag; a session id is issued only to the owner, only on `initialize`, only when `clientInfo.name` was given, and kept as `(sid, name)` in `Ctx.mcp_clients` (capped at 10,000); `GET /mcp` answers 405 "this MCP server sends no event stream"; `initialize` advertises `{"tools":{"listChanged":false},"resources":{"subscribe":false,"listChanged":false}}` (`mcp.rs:2984`).

So a client that loads `summary` or the `ontology://` resources at the start of a chat keeps using them after the owner edits a file. Acme's owner changes the meaning of "drop" in the glossary from a notes app; Open WebUI's model answers with the old meaning for the rest of the chat.

Rules kept: private (the note names no file, as stdio's does); format 5 and verdicts unchanged; the server keeps no new state on disk.

## Before and after

```
                      stdio (0.4.2)                 HTTP (0.4.3)        HTTP (after)
files edited outside  Note: on the next answer      nothing             Note: on the next answer, per session
resources changed     listChanged: false            listChanged: false  listChanged: true + notification on the stream
token's tool set      -                             nothing             notifications/tools/list_changed
```

```
summary → # shop  (Note: this space's files changed on disk since your last call;
                   they were edited outside this session. … call `summary` again if you rely on it.)
```

## 1. The change

### 1a. A session for every client

- `initialize` over HTTP issues an `Mcp-Session-Id` to every caller (owner, named token, OAuth connection), not only the owner with a `clientInfo.name`. `Ctx.mcp_clients` keeps, per id: the caller's identity (owner, the token's name, or the OAuth client's id; never the bearer bytes, since an OAuth access token refreshes mid-session) so a session id presented by a different caller is 404, as the MCP spec says for an unknown session, the client name if given, the space's fingerprint last seen by that session, the token name if any, and the time of the last request. Still capped at 10,000, oldest dropped; `DELETE /mcp` drops one.
- A request that carries a known session id compares the space's current fingerprint (the `Slot` has it; no file is read) with the session's last-seen one; if different, the `Hub` for that request gets `changed: Some(true)` and the same `Note:` item is appended, after which the session's fingerprint is updated. A request without a session id (a client that never sent `initialize`, or does not echo the header) gets no note: there is no "last call" to compare with.
- A folder of spaces: the fingerprint is per space; a session's `/s/<id>/mcp` requests compare against that space's.

### 1b. The notification stream

- `GET /mcp` with `Accept: text/event-stream` and a valid session id opens a stream (`text/event-stream`, one `:` keep-alive comment every 15 seconds). It carries one JSON-RPC notification and nothing else: `notifications/resources/list_changed`, sent once per change of the space's fingerprint. No thread watches files (the issue puts that out of scope): the change is noticed when any request for that space, from any session or the page, rereads the slot, and the stream sends it on its next keep-alive tick at the latest. Decision 3 names the alternative that needs the owner's yes.
- A named token's tool set cannot change in place (`tokens.rs` has add, list and revoke only; revoke-and-add makes a new secret), so there is no `tools/list_changed` event to send: `tools.listChanged` stays `false`, and when a session's token is revoked its stream closes and its next POST is refused as today. The issue's sentence about a token's tool set is answered this way in the CHANGELOG.
- `initialize` advertises `{"tools":{"listChanged":false},"resources":{"subscribe":false,"listChanged":true}}`.
- At most 32 open streams per server (one thread each; `accept_loop` gives every request a thread); the 33rd gets 503 with "this server holds 32 notification streams; close one, or ask without a stream: every answer carries a note when files changed". A stream closes when the client goes away, on `DELETE /mcp`, or after 24 hours.
- `POST /mcp` keeps answering plain JSON (no SSE responses to a POST). A client that sends `Accept: application/json, text/event-stream` on POST gets JSON, as today.

### 1c. The library's server

`lorefile::Server` serves the same code; nothing to add. `McpSession` (no transport) is unchanged: it already notes changes.

## 2. Decisions

1. **Name the changed file in the note?** (Issue question 1.) Chosen: no; the same sentence as stdio, no file name. Alternative: "glossary.yaml was edited". Reason: the file name can be a private definition's (the 0.4.2 doc comment says so), and a token that may not read private definitions gets the same note.
2. **Per-session state: in memory only.** Chosen: `Ctx.mcp_clients` grows three fields and keeps its cap; nothing on disk; a restart forgets sessions and clients re-`initialize`, as the MCP spec allows (404 → start again). Alternative: persist. Reason: it is a cache of "what this client last saw".
3. **How a stream learns of a change.** Chosen: from requests only, as the issue asks: a POST (any session's, or the page's) that rereads the slot marks the change, and every open stream for that space sends `list_changed` on its next keep-alive tick (15 seconds) or at once when the stream thread is woken. No file watcher and no polling thread. Alternative, only with the owner's explicit yes because the issue rules it out: the stream's own thread stats the YAML tree every 2 seconds (`fingerprint_all`, no reads) so a change is seen with nobody asking. Reason: an idle server with one quiet stream would otherwise wake every 2 seconds for nothing; and an edit nobody has asked about yet is an edit nobody is reading stale.
4. **Session ids for tokens and OAuth.** Chosen: yes, bound to the bearer that initialized; a session id sent with a different bearer is 404. Alternative: owner only, as today. Reason: the clients the issue is about (Open WebUI, LM Studio) connect with a token.
5. **Cap.** 32 streams; a sentence that says how to go on without one.

## 3. Tests

- `tests/reload.rs`: `http_answers_fresh_and_says_nothing_more` becomes two tests: a request with a session id gets the note once after an outside edit and not on the following call; a request without a session id gets no note. `says_no_list_changes` asserts `listChanged: true` for resources and `false` for tools.
- `tests/mcp_http.rs`: `GET /mcp` with a stream opens and gets `resources/list_changed` after an outside edit followed by any POST for that space; a `DELETE` closes it; the 33rd stream is refused with the sentence; a session id reused with another bearer is 404; two sessions each get their own note after one edit; `initialize` as a token and as an OAuth connection both get a session id; `GET /mcp` without `Accept: text/event-stream` still answers 405 (so an old client's probe reads the same sentence, now pointing at the stream).
- `tests/tokens.rs`: a session on token `t` has its stream closed and its next POST refused after `token revoke t`; an unrelated token's revoke changes nothing for it.
- `tests/serve_inprocess.rs`: the library's `Server` sends the note.
- The note's text equals `CHANGED_OUTSIDE` byte for byte (one constant, two transports).

## 4. Docs

README "Connect your AI tool" (`/mcp` paragraph: the note and the optional stream), "Let other AI apps in" (`is_stale()` paragraph), DEPLOY.md ("POST /mcp speaks Streamable HTTP" gains the GET stream), CHANGELOG ("Sentences agents read that changed": the note now over HTTP; "Added": the stream), ARCHITECTURE.md (a short §23.12 on sessions and the stream).

## 5. Build steps

1. Sessions for every caller, bound to the bearer; the per-session fingerprint; the note on POST; tests.
2. Capabilities `resources.listChanged: true`; the stream (GET), keep-alive, the wake from requests, the cap, DELETE, closing on revoke; tests.
3. Docs.

## 6. Watch out

1. `mcp_http` builds a fresh `Hub` per request; set `changed` from the session before the call, and update the session's fingerprint after the answer is built, not before (or the note is lost when the call fails).
2. The `Slot` is shared with the page; never use `Slot::read`'s `reread` flag for a session (it belongs to whoever triggered it); compare fingerprints.
3. Keep-alive comments every 15 seconds keep proxies from closing the stream; the `tiny_http` response must be written with chunked or streaming writes and flushed per event.
4. `REQUEST_STACK` is sized for short requests; a stream thread lives for hours: check the stack size is enough for the loop and nothing else runs on it.
5. Waking a stream thread from a request thread needs a per-space `Condvar` or channel in `Ctx`; the 15-second keep-alive is the fallback when the wake is missed.
6. A revoked token is seen on `tokens.json` reload (size or mtime): close the streams of sessions whose token name is gone.

## 7. Later lanes

Later: #74 (events for a host, lane E, after wave 1) emits `token_used` once per `Mcp-Session-Id` from 1a and `space_changed` from the same per-space wake the stream uses; name the wake primitive in `Ctx` so #74 can subscribe to it.

## 8. Out of scope

A file watcher when no stream is open. SSE answers to POST. Naming the changed file. `resources/subscribe` per resource.
