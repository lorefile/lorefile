# Access per space: a token or an OAuth client reaches only the spaces it names (#78)

Status: build spec, written 2026-12-07 against main at a798749 (Lorefile 0.4.3, format 5). Covers issue #78 and its two open questions. Lane I with #73, after lane T (it extends #56's `TokenSpec`). Decisions are recommended defaults for the owner to confirm at the pre-tag reviews.

Examples are made up (Sam runs one server with five client spaces).

## Why

An OAuth connection is bound to one address, `/mcp` (every space) or `/s/<id>/mcp` (one), stored as a `Resource` (`src/oauth.rs:429-444`, checked at `:1044`). A named token has no space list: `Grant { name, level, private, acts_as, created, tools }` (`src/tokens.rs:74-85`), one `tokens.json` at the server root (`src/serve.rs:1914`), and `serve::caller` (`:2135-2152`) takes a named token before it looks at the space, so a token reaches every space. The agent token is the owner everywhere. Sam gives a nightly script a token for `acme-shop`; the script can read and suggest in the other four client spaces.

Rules kept: format 5 (nothing here is in a space's files); `tokens.json` stays version 1 with an optional field (watch-out 1); a token still never widens what the server allows.

## Before and after

```
lorefile token add nightly --level propose --space acme-shop
lorefile token add reports --level read --space acme-shop --space acme-blog
```

```
Connections            Level        Spaces                 Last used
  nightly (token)      may suggest  acme-shop              03:00    [Revoke]
  reports (token)      read only    acme-shop, acme-blog   never    [Revoke]
  ChatGPT (OAuth)      read only    acme-shop, acme-blog   2 min    [Revoke]
```

Before: `nightly` lists five spaces and can propose in each. After: `spaces` lists one; `/s/acme-blog/mcp` with that token is 404 "no space named 'acme-blog'" (the sentence a guest already gets for an unknown space, so nothing is revealed).

## 1. The change

- **Tokens:** `Grant.spaces: Option<Vec<String>>` and `Stored.spaces` (optional, skipped when absent); `token add --space <id>` repeatable; `TokenSpec::spaces(impl IntoIterator<Item=&str>)` in the library (#56); `token list` and `GET /api/tokens` show the list. A space id that the registry does not know at `add` time is refused with the registry's sentence (a typo should not make a dead token).
- **In `caller()`:** it already receives `space: Option<&str>` (`src/serve.rs:2135`); no restructuring. After `ctx.tokens.check` finds a token, compare `Grant.spaces` with it: a token with a list and a space not in it is refused as 404 (the guest's sentence); on `/mcp` a listed token answers only its spaces. The agent token stays the owner everywhere (decision 1); OAuth follows.
- **What a listed token sees:** `Hub::spaces_text` and the `space` enum filter to the list (the same path `only` and #57's core filter use); `pick()` refuses a space outside the list with the same 404 sentence.
- **OAuth:** the Allow page shows one checkbox per space when the client asked for `/mcp` (every space ticked by default, as today's meaning); the grant stores `spaces: Option<Vec<String>>`; `Resource` stays `/mcp` (decision 2); `check` allows `/s/<id>/mcp` for a listed space and refuses others with the 404; `connections_json` lists the spaces; Settings › Connections shows them.
- The agent token is unchanged (decision 1).

## 2. Decisions

1. **Does the agent token get a space list?** (Issue question 1.) Chosen: no; it stays the owner's own key for every space. Alternative: a list. Reason: it is the owner's key, created with the server; a scoped key is what named tokens are for, and #56 lets an app make them.
2. **Does a space list on an OAuth client change its address?** (Issue question 2.) Chosen: no; the address stays `/mcp` and the grant carries the list. Alternative: a new resource form. Reason: clients store the address; a list is a property of the grant a person can change on the Connections card later without re-pairing.
3. **An unknown or removed space in a list.** Chosen: at `add`, refused; later, the token keeps working for the spaces that still exist and `token list` marks the missing one. Reason: deleting a space must not lock out a script for the others.
4. **No list means every space, as today.**
5. **The file's version.** Chosen: `tokens.json` is written as `version: 2` once any token carries a space list (and stays 1 otherwise), so an older Lorefile, which refuses a version it does not know and turns every named token off, fails closed instead of widening a scoped token. Alternative: keep version 1 and a CHANGELOG line. Reason: a token that reaches more after a downgrade is the one failure this issue exists to prevent. The CHANGELOG's "Upgrading" says it.

## 3. Tests

- `tests/tokens.rs`: a token with one space answers `spaces` with one, 404 on another, and cannot propose there; a two-space token; `token add --space nope` refused; an old `tokens.json` without the field still works and a new file with it is read by the page list.
- `tests/oauth_http.rs`: the Allow page with two of five ticked → the grant lists two, `/s/<id>/mcp` for a third is 404, `connections_json` shows the two.
- `tests/mcp_http.rs`: the `space` enum for a listed token holds only its spaces.
- `tests/serve_inprocess.rs` (`serve`): `TokenSpec::spaces` through the library.

## 4. Docs

README "One token per tool" and "Spaces: one server, many ontologies" (the `--space` flag, the Allow page checkboxes), STABILITY.md Experimental lines (`token add --space`), CHANGELOG ("Added").

## 5. Build steps (after #73 on the lane I branch)

1. `Grant.spaces`, `Stored.spaces`, `--space`, `TokenSpec::spaces`, the page list; tests.
2. `caller()` order and the 404; `spaces_text`/enum filter; tests.
3. OAuth checkboxes, grant field, `check`, Connections card; tests.
4. Docs.

## 6. Watch out

1. **`Stored` and older readers.** `Stored` (`src/tokens.rs:97-98`) derives plain `Deserialize` with no `deny_unknown_fields`, so a 0.4.3 reading a 0.4.4 `tokens.json` *ignores* `spaces`: a downgrade would silently widen a scoped token to every space. Decision 5 below closes that.
2. The 404 wording differs for the owner (the registry error) and a guest ("no space named"); a listed token is a guest and gets the guest's sentence, so nothing about other spaces is revealed.
3. The `spaces` tool is inserted only when more than one space is offered (`tool_definitions_for`); a one-space token gets no `spaces` tool and no enum, like a one-space server.

## 7. Out of scope

Groups, teams, company sign-in (#73 covers a host's own sign-in); rights per area or entity; a list on the agent token.
