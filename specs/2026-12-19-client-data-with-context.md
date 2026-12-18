# Spec: A client queries their own data, with the agency's context

Written 2026-12-19 for Vinay to decide on. **Status: the connection model is decided (Vinay, 2026-12-18; decisions 1 and 2). The other decisions are recommended defaults, waiting for his answer. Spec only: no code.**

**Base:** read at `claude/release-next` (`9c3be55`, the release in review: access per space, templates, a workspace in a bucket, move, merge and split). Line numbers are that commit's unless a line says otherwise. The hosted app was read at `lorefile-app` `origin/main` `754a1cf`, read only. Nothing in the release in review is changed by this spec.

**Builds on:**
- [Access per space for tokens and AI connections (#78)](2026-12-07-issue-78-access-per-space.md): a token or a connection reaches only the spaces it names (built in 0.4.5).
- [Access per space inside one workspace](2026-12-18-access-per-space-in-workspace.md): roles per space, its decision 6 (a space that builds on another shows what it gets from it) and its decision 15 (access is never in a space's files). Arrives with the release in review.
- [A workspace in a bucket](2026-12-18-workspace-in-a-bucket.md): several spaces per workspace in the hosted app, and the workspace's list of spaces (`spaces.json`). Arrives with the release in review.
- [Known questions](2026-12-16-known-questions.md): a question, its recipe, who checked it, and `can_answer` (built in 0.4.22).
- The `agency-client-starter` pack (`packs/agency-client-starter/`), which already models one client of a measurement agency.

**What Vinay asked for:**
- His agency holds BigQuery access to each client's data. It copies some of it, reads some directly in the client's own project, and makes its own study results: media mix models, multi-touch attribution, experiments. It keeps one Lorefile space per client that says what is there and what isn't.
- Each client's AI (their Claude or ChatGPT) should query that client's data exactly as the agency sees it, with that context.
- The client must never see the agency's own business definitions, another client, or private notes.

**What Vinay decided (2026-12-18):**
- **The client connects to the agency's MCP only.** One connector, with the client's own key for the agency's MCP.
- **The agency makes one Lorefile read-only key per client, for that client's one space,** and keeps it in its own database. The client never sees it and never knows Lorefile is there. Only the agency's MCP and Lorefile use it, server to server.
- **Two connections (Lorefile plus a BigQuery MCP) is rejected.** The client would have two things to set up, and the agency would no longer control everything in one place.

**In one line:** the agency's code makes a client key in Lorefile when it takes on a client, and keeps it. Its MCP then answers that client from two places: context from Lorefile with that key, and rows from BigQuery as a Google account that reads only that client's data.

**Standing rules, unchanged:**
- Lorefile keeps the ontology. It never executes, never holds a credential, and never reads a BigQuery row. The BigQuery login is the agency's.
- Format 5 is unchanged. Nothing here adds a key to a space's YAML.
- Who opens what is never written in a space's files (access decision 15). What a space holds can only make things stricter.
- No check's verdict changes with who asks.

Every name here is made up. The agency is **Acme Measurement** (`acme`): Dana owns it, Lee leads accounts, Priya Shah is an analyst. Its clients are **Globex** and **Northwind**. Rosa runs growth at Globex.

---

## The idea in one picture

```
ONCE, when Acme takes on Globex (Acme's own code)
  1  a person makes the space client-globex from client-method            (on the page)
  2  acme's code ── POST /api/keys {name: globex-client, space: client-globex}
                    Bearer: Acme's key-making key ──────────────────────▶ Lorefile
                 ◀── the client key (shown once) · what it will see · any warning
  3  acme's code keeps the client key in Acme's own database, beside Globex's BigQuery account
  4  Acme gives Globex its key for Acme's MCP

EVERY CALL
  Rosa's Claude ── one connector, Globex's key for Acme's MCP ──▶ acme's MCP
                                                                  │  Globex's key → client Globex
                ┌─────────────────────────────────────────────────┴───────────────────────────┐
                ▼                                                                             ▼
  Lorefile, with Globex's client key                                     BigQuery, as client-globex@…
    one space (client-globex) · read only · no private definitions          one dataset: globex_share
    ten read tools · answers never say "Lorefile"                           (views over Acme's copies,
    → context: what each number means, where it lives,                      Acme's results for Globex,
      the checked SQL, who checked it, the caveats                          Globex's own tables)
    → never a row                                                           → rows, never context

WHEN GLOBEX LEAVES
  acme's code ── POST /api/keys/globex-client/revoke ──▶ Lorefile      (the next call is refused)

Rosa's Claude never reaches: the space acme (Acme's own business) · client-northwind ·
private definitions · any dataset but globex_share · Lorefile itself, its key, its name or its address
```

`/api/keys` is at `https://www.lorefile.dev/_app/w/acme/api/keys` on the hosted app, or on the agency's own Lorefile server. It is the same API in both places.

---

## Globex's case, before and after

Rosa asks: "What did paid social drive last quarter, and can we say what profit it made?"

**Before (today).** Three ways, each wrong:
1. She emails Lee. Lee asks Priya. Priya runs the query and pastes a chart into a deck. Three days.
2. Globex points its own Claude at BigQuery. Claude finds `mmm_channel_results` and `mta_channel_credit`. It adds the two together, so paid social is counted twice. It quotes profit with a 50% margin it guessed.
3. Acme makes Rosa a member of its Lorefile workspace. She costs a seat. On the page she sees Acme's Members list, and every private definition in the spaces she opens (access decision 10). And she knows about Lorefile, which Acme doesn't want.

**After.**

```
Rosa      What did paid social drive last quarter, and can we say what profit it made?

Claude  → can_answer("What did paid social drive last quarter…")
acme    → (Lorefile, Globex's client key)
          CHECKED ANSWER. Priya Shah checked this recipe on 2 Dec 2026 against globex_share.
          Known question incremental_revenue_by_channel · basis: modelled (media mix model)
Claude  → run_known_question("incremental_revenue_by_channel", {quarter: "2026-Q3"})
acme    → (BigQuery, as client-globex@…) 6 rows
Claude  → validate("client_report_incremental_profit",
                   {settings: "this-client", read: {source_kind: "forward_tested_model", basis: "modelled", …}})
acme    → (Lorefile) FAIL ACS-010: no contribution margin signed off by the client

Claude    Checked answer (Priya Shah, 2 Dec 2026): paid social drove $410k of incremental
          revenue in Q3, from Acme's media mix model. I can't give profit yet: Globex hasn't
          signed off a contribution margin. Multi-touch attribution measures something else,
          so I haven't added it.
```

Rosa sees Acme's tools and Acme's answers. The word "Lorefile", its address and its page never reach her.

What Rosa's Claude can't do:

```
describe("Retainer")                   → not found: Retainer lives in the space acme, which
                                         client-globex doesn't build on
describe("Campaign",                   → no space named 'client-northwind'   (the sentence a space
         space: "client-northwind")      that doesn't exist gets)
summary(include_private: true)         → answered without private definitions
run_sql("select * from acme-warehouse.results.mmm_all_clients")
                                       → BigQuery: Access Denied (client-globex@… reads globex_share only)
run_known_question(…, client: "northwind")
                                       → no such argument: the client comes from Globex's key
```

---

## What is true today

**Lorefile:**

| Question | Today |
|---|---|
| Can a key reach only one space? | Yes: `lorefile token add globex-ai --level read --space client-globex` (#78, since 0.4.5; `Grant.spaces`, `src/tokens.rs:96`; `add_in`, `:349`). Another space answers 404 "no space named '…'". With one space, the key gets no `spaces` tool and no `space` argument. |
| Does a key read private definitions? | Only if made with `--private` (`Grant.private`, `src/tokens.rs:88`). Without it, every answer leaves them out (`PRIVATE_TOOLS`, `src/mcp.rs:896`), and so do a base's (`private/` inside `uses/<base>/`, `src/compose.rs:794`). |
| Can a key be held to some tools? | Yes: `--tools summary,can_answer,…` (`ToolSet`, `src/mcp.rs:271`). It is offered only those and can't call the rest. |
| **Can a key be made or revoked over the network?** | **No.** The command line (`lorefile token add`, `revoke`) and the library (`Tokens::add` with `TokenSpec::read().spaces([…]).tools(…)`, `Tokens::revoke`, `src/api.rs:4728-4792`) work only on the machine that holds the folder. Over HTTP, `POST /api/tokens` makes only "Connect my AI" tokens for one of the people (every space, `src/serve.rs:4672`), and every page write refuses a request that carries a bearer token (`write_allowed`, the 0.3.6 review's M5). An app's people can't make one at all (`HOST_NO_TOKENS`, `src/serve.rs:557`, `:576`). |
| Do answers name Lorefile? | Yes, in places: tool descriptions ("Lorefile does not fetch the rows", "Lorefile never runs a recipe"), the server's instructions ("This Lorefile server holds…", `src/mcp.rs:4932-4938`), `can_answer`'s note ("Lorefile keeps this recipe. It never runs it.", `src/questions.rs:37`), and links to the page ("Open it in Lorefile"). About 30 sentences. |
| Does Lorefile read rows? | Only rows it can read itself: inline rows, csv, parquet, duckdb, postgres and s3, through `instances`, `query` and `tables` (`src/mcp.rs:578`, `:598`, `:607`). Never BigQuery. |
| Can it say where a client's numbers live and how to read them? | Yes. A source of `kind: bigquery` with `project` and `dataset`, or `kind: mcp` with its `server`. Bindings, metrics with their `basis` (modelled, experimental, attributed), known questions with `run: {connection, sql}` or `{connection, tool, params}`, and `can_answer` (`src/mcp.rs:624`; keys in `src/questions.rs:105`, `private` among them). |
| Is there a shape for a measurement agency's client? | Yes: `packs/agency-client-starter`. The client's warehouse is a `bigquery` source, the agency's platform an `mcp` source. Incremental profit comes from a holdout and from a model, never added. Guards refuse profit without a signed-off margin (ACS-010). Its README, step 4, suggests an agency base that each client space is made from. |
| What does a key see of a base its space builds on? | Everything the space gets from the base, as published, except private definitions (access decision 6, and how `compose` already works). |
| Can anyone see what a key will read before giving it out? | No. `token list` shows a key's level, spaces and tools, not what it reads. |
| Is anyone warned that a key reads a base? | No. |

**The hosted app (`lorefile-app` `754a1cf`): it can't make a key by API, or at all.**

| Question | Today |
|---|---|
| Is there an API a server can call to make or revoke a key? | No. Every write under `/_app/` (members, connections, settings) must come from the app's own pages: a Google sign-in cookie, the same site, and the `x-lf` header (`same_origin`, `src/lib.rs:261-282`). The only doors a server can use are a workspace's `/mcp`, the OAuth endpoints and Stripe's webhook. |
| Is there a key for one space? | No. `/_app/w/<ws>/mcp` takes two kinds of bearer (`mcp_headers`, `src/oauth.rs:190`). One is the workspace's agent token: the owner's key for every space, which writes and reads private definitions (`token_caller`, `:345`; `identify`, `:353`). The other is a member's ChatGPT or Claude sign-in. Any other bearer gets 401. |
| Could a Lorefile token made into the workspace still be used? | Not today, because the app refuses it at the door. Lorefile itself would take it: when the app's `identify` names nobody, `serve::caller` checks the workspace's own token list next (`src/serve.rs:4622-4637`). |
| One space per workspace? | Yes, until the app adopts the release in review (slice B). |

---

## Part 1 · The connection, as decided

**The client connects one MCP server: Acme's.** Globex's key for it tells Acme's server "this is Globex". The server maps Globex to two things, and answers from both:

| For Globex | Context | Data |
|---|---|---|
| Kept by | Lorefile: space `client-globex` in workspace `acme` | BigQuery: dataset `globex_share` |
| Read with | Globex's client key (Part 3), kept in Acme's database | Google service account `client-globex@acme-warehouse…`, which reads that dataset only |
| Gives | what each number means, where it lives, the checked SQL, who checked it, the caveats, what's missing | rows |
| Never gives | a row | a definition |

**What the client's AI is offered:**

```
Acme's MCP, for Globex

 Context, from Lorefile, as Globex's client key gives them (no "Lorefile" in any of it)
   summary · can_answer · describe · search · list · where_is
   constraints_for · validate · neighbors · releases

 Data, Acme's own
   run_known_question {question, params}   runs a known question's SQL, fetched from Lorefile,
                                           never sent by the AI
   run_sql {sql}                           one read-only query, labelled "not a checked answer"
   Acme's study tools it already has       model results, tests, attribution: for Globex only
```

**Rejected: two connections** (Lorefile for context, plus a BigQuery MCP for data). The client would set up two connectors and two sign-ins. Nothing would tie the context to the data. The client would need Google access to Acme's project for the study results. And Acme would no longer control everything in one place. Decided 2026-12-18.

**The cost of one connection:** Acme's server is the one door, so it carries the most rules (Part 5). Lorefile's chat cards and review links don't reach the client, which is right here.

---

## Part 2 · Lorefile gives context only

**What the client space holds.** It is made from `agency-client-starter` through Acme's base (Part 4) and holds:
- **Sources:** `globex_share` (`kind: bigquery`, `project: acme-warehouse`, `dataset: globex_share`) and `measurement` (`kind: mcp`, Acme's own server).
- **Bindings:** which view holds each entity's rows.
- **Metrics:** with their `basis` (`modelled` for the mix model, `experimental` for a holdout, `attributed` for multi-touch), and the caveat "never add them".
- **Known questions:** each with its SQL against `globex_share`, and who checked it.
- **What isn't there:** a source with `status: planned` ("store sales feed, not connected"), and open decisions.
- **Guardrails:** "no profit without a signed-off margin", and the rest of the pack's guards.

**One set of views for Acme and the client.** The client space's sources and checked SQL name the views in `globex_share`, and Acme's analysts use the same views for Globex's read-outs. So "exactly as the agency sees it" is literally true, and a recipe Priya checked runs unchanged for Rosa's AI.

**The client reads `main`.** A key reads what is published. An analyst's half-done edit stays on their own branch until Publish.

**Private definitions are Acme's notes.** "Globex pays late", or a source the client must not know about, is marked private (`set_private`). A client key never reads it, in this space or in a base.

---

## Part 3 · Missing in Lorefile: the client key, made and revoked by API

### 3.1 A client key

A new kind of named token, with fixed limits. Nobody can loosen them, by API or on the page.

| | A client key |
|---|---|
| Level | read: no propose tool, never writes |
| Spaces | exactly one |
| Private definitions | never (`include_private` is answered without them) |
| Tools | `summary`, `can_answer`, `describe`, `search`, `list`, `where_is`, `constraints_for`, `validate`, `neighbors`, `releases`, or fewer of them. Never `query`, `tables`, `instances` (Lorefile's own row tools), `needs_you` (the agency's to-do list), or a save. |
| Its answers | never name Lorefile, and carry no link to Lorefile's page (3.4) |
| Where it may not go | a space marked internal, or a space that builds on one (Part 4) |
| Seat | none |

```bash
lorefile token add globex-client --client client-globex          # on the command line, too
```

```rust
let key = tokens.add("globex-client", &TokenSpec::client("client-globex"))?;   // in the library
```

`tokens.json` is written as a new version once it holds a client key or a key-making key. An older Lorefile then turns every named token off, rather than reading a client key without its limits. That is #78's decision 5, again.

### 3.2 The key-making key, and `/api/keys`

**Before.** Acme's onboarding code can't make a key. It would need a shell on Lorefile's machine, or a person clicking on a page.

**After.**

```
$ lorefile token add acme-onboarding --makes-keys          (or on the page: Settings › Connections, the owner only)
lft_…   (shown once)
Note: this key can make, list, show and revoke client keys, for every space that isn't internal.
      It can't read any space itself.
```

```
POST /api/keys                     Bearer <key-making key>
  {"name": "globex-client", "space": "client-globex"}                  "tools": [...] to narrow, optional
→ 200 {"name": "globex-client", "space": "client-globex", "key": "lft_…",     the key, only here, once
       "tools": [...], "sees": { …the preview of 3.3… }, "warnings": [ … ]}
→ 404 no space named 'client-northwnd'                  (also for a space the key-making key may not reach)
→ 409 a key named globex-client exists
→ 409 client-globex builds on acme, which is internal: a client key can't read it

GET  /api/keys                     every client key: name, space, tools, made by, made at, last used. Never a key
GET  /api/keys/globex-client       what it sees now (3.3)
POST /api/keys/preview             {"space": …, "tools": …}: what a key would see, making nothing
POST /api/keys/globex-client/revoke  → 200; the key's next call is 401
```

- **The key-making key can do only this.** It is refused on `/mcp`, on the page and on every other `/api/` route. It can't make anything but a client key, so it can't make a key that writes, reads private definitions, or opens two spaces.
- **Its own reach.** Like any token (#78), it may be given `--space` ids, and then makes keys for those only. With none, it makes keys for every space that isn't internal (Part 4).
- **The one exception to "a bearer never writes."** The 0.3.6 review's M5 refused every page write that carries a bearer token, so that an AI holding its token can never accept. `/api/keys` takes a bearer, but only a key-making key's, and a key-making key is not an AI's: it can't propose, accept or read. Every other route keeps M5 as it is.
- **The owner** can do the same from the page (Settings › Connections › Client keys), and from the command line.
- **Every make and revoke** is a line in the team log (who, when, which key, which space) and an event, `key_made` or `key_revoked`.
- **Revoking the key-making key** doesn't revoke the client keys it made, so changing Acme's onboarding secret never cuts a client off.

### 3.3 What would this key see?

**Before.** Dana makes Globex's key and hopes. To find out what it reads, she has to call it herself, tool by tool.

**After.** Every make answers with it (`sees`), and so do `GET /api/keys/<name>`, `POST /api/keys/preview`, `lorefile token preview <name>` and the page.

```
globex-client would see                                                       (made by acme-onboarding)
  Reads        client-globex (Globex) · read only · 10 tools · no private definitions · never says "Lorefile"
  Opens        14 entities · 6 metrics · 2 sources · 12 guardrails · 2 actions · 31 words
               8 known questions: 5 checked, 1 check lapsed, 2 accepted
               22 decisions, 14 of them with a link to where they were decided (slack, gmail)
  Sources      globex_share   bigquery   acme-warehouse.globex_share
               measurement    mcp        server: measurement
  From bases   client-method (the key can't open it; it reads what client-globex gets from it):
               9 entities · 5 metrics · 12 guardrails · 1 source · areas: Client settings, Modelling inputs
  Left out     private: 4 here, 6 in client-method (counted, never named)
  Names        Dana, Lee, Priya Shah (owners, deciders, checkers)
```

- **How it is worked out:** it asks, as that key, the calls an AI would make (`summary`, `list` for each kind, `describe` for each source), through the same reach and private filter. Then it counts. There is no second copy of the rules, so it can't show less than the key really gets.
- **It never shows** a private definition's name (only the count), or a row.

### 3.4 Answers that never name Lorefile

**Before.** Acme forwards `can_answer` to Rosa's Claude, and its answer ends "Lorefile keeps this recipe. It never runs it." Rosa now knows about Lorefile, against Vinay's decision. Acme could rewrite the sentences on the way, but about 30 of them change from release to release.

**After.** For a client key, every sentence Lorefile writes has a form without its name, and links to its page are left out:

| Where | Today | To a client key |
|---|---|---|
| `can_answer` | "Lorefile keeps this recipe. It never runs it." | "This recipe is kept with the definitions; it is never run here." |
| `where_is`, described | "Lorefile does not fetch the rows; use your own tools." | "These definitions don't fetch rows: use the tools that run queries." |
| Instructions | "This Lorefile server holds the ontology space 'client-globex'." | "These are the definitions for client-globex." |
| Any answer's link to the page | "Open it in Lorefile: https://…" | left out |

Tool names (`can_answer`, `where_is`) stay as they are: they don't name anyone. What the space's own people wrote, such as descriptions and caveats, is never changed.

---

## Part 4 · Missing in Lorefile: internal spaces, and the base warning

Access decision 6 says: whoever reads a space reads what it gets from its base, even without opening the base. That is right for an analyst. For a client key it means the base must be something the client may read.

```
WORKSPACE acme

  acme              Acme's own business: retainers, fees, staffing.  INTERNAL: never given to a key
  client-method     How Acme measures, for every client: the agency-client-starter pack, Acme's
                    study tools, standard caveats.                    Clients may read all of it.
  client-globex     uses: [{ space: client-method }]                  Globex's client key
  client-northwind  uses: [{ space: client-method }]                  Northwind's client key
```

### 4.1 Internal: never given to a key

The owner marks a space internal: Settings › Workspace › Spaces, `lorefile space internal acme`, or `Workspace::set_internal` in the library.

- **No client key can be made for an internal space, or for a space that builds on one,** directly or through another base. The page, the command line and `/api/keys` all refuse, with the sentence in 3.2.
- **A key whose space later comes to build on one is paused.** Say an Editor publishes `uses: [{ space: acme }]` into `client-globex`. Globex's key then answers 403 to every call, saying why, until that changes. The Publish card says it first: "2 client keys read client-globex. This change would pause them: it builds on acme, which is internal."
- **Kept in the workspace's list of spaces** (`.lorefile/spaces.json`, beside who opens what), never in a space's YAML. It only makes things stricter, as decision 15 allows. A space's own people can't unmark it: only the workspace's owner can.
- **People are not affected.** The mark is about keys. An analyst still reads a base through their space, as decision 6 says.

### 4.2 The base warning

For a base that isn't marked internal, the key may read it. Lorefile says so wherever the key is made, and never refuses:

```
POST /api/keys {"name": "globex-client", "space": "client-globex"}
→ "warnings": [{ "kind": "reads_base", "base": "client-method",
     "says": "client-globex builds on client-method, which this key can't open. Through client-globex it reads
              36 of client-method's definitions: areas Client settings, Modelling inputs · 9 entities · 5 metrics
              · 12 guardrails. 6 private ones stay hidden. If any of these must not reach a client, mark them
              private, or mark client-method internal." }]
```

The same lines appear in the preview (3.3), on the page's form that makes a key, and on Settings › Team when a person is given a space without its base: "Priya will also read 36 definitions from client-method, through client-globex."

- **It is not a `validate` warning.** Validate checks the ontology, and who holds a key must never change what a check says.
- **Acme's code can refuse to go on** when `warnings` names a base it doesn't expect. The agency notes say to.

---

## Part 5 · Data: Acme's server and BigQuery

Lorefile is not involved in this part. It is here because the shape only holds if it is right. The agency notes (`client-data-agency-notes.md` in the shared notes folder) carry the setup steps and the tests.

1. **The client comes from Globex's key for Acme's MCP, never from the AI.** No tool takes a `client`, `project` or `dataset` argument.
2. **A service account per client.** `client-globex@…` can read one dataset, `globex_share`, and run jobs. It has no other dataset and no write role. The AI writes SQL, and only BigQuery's own permissions can stop that SQL from reaching Northwind.
3. **`globex_share` holds views only.** They are views over Acme's copies of Globex's data, over Acme's study results for Globex (filtered to Globex where a results table holds every client), and over tables in Globex's own project.
4. **Known questions first.** `run_known_question` fetches the question from Lorefile with Globex's client key. It takes the SQL from there, never from the AI. It passes each `{{param}}` as a BigQuery query parameter, never as pasted text.
5. **Free SQL is allowed, and labelled.** `run_sql` does a dry run first and refuses a query over the cap. It returns at most 500 rows and says "Not a checked answer".
6. **Caps:** a maximum number of bytes billed per query, a daily quota per service account, and a `client=globex` label on every job.
7. **Acme's study tools** answer for the client the key names, only.
8. **The Lorefile key and Lorefile's errors stay inside.** A 401, 403 or 404 from Lorefile becomes Acme's own sentence ("Globex's definitions are unavailable right now"), never Lorefile's text or address.
9. **A log, without rows:** each question, Lorefile's verdict, and which tool ran. "Can't be answered yet" is Acme's list of known questions still to write.

---

## Part 6 · Missing in the hosted app

**Today the app can't make a key by API, or at all** (see "What is true today"). With the client key living in Lorefile's own token list (decision 12), the app's part is small:

1. **Let client keys through.** On `/_app/w/<ws>/mcp`, a bearer that isn't the agent token or an OAuth token goes to that workspace's Lorefile unchanged, with no caller header. Lorefile checks it against the workspace's own token list (`serve::caller`), which slice B keeps once per workspace in the bucket. Only a client key gets through: a key that names nobody is 401, as today.
2. **A server door for `/api/keys`.** `/_app/w/<ws>/api/keys…` with a bearer goes to that workspace's Lorefile `/api/keys…`. No cookie path, no `x-lf` header. It is the only `/_app/` write a server can make.
3. **The page.** Connect AI shows the client keys (from Lorefile's `GET /api/keys`) with what each sees, and Revoke. The owner makes and revokes the key-making key there. Settings shows the "internal" mark on each space.
4. **No seat.** A key is not a member: `seat_count` and Stripe don't change.
5. **Order:** after the app moves onto the release that carries Parts 3 and 4, which includes slice B.

The app notes (`client-data-app-notes.md`) carry the details and the tests.

---

## Part 7 · Decisions

1. **One connection or two.** **Decided (Vinay, 2026-12-18): one.** The client connects only Acme's MCP, with its own key for it. Two connections (Lorefile plus a BigQuery MCP) is rejected: two setups for the client, and Acme no longer controls everything in one place.

2. **How Acme's server reads Lorefile.** **Decided (Vinay, 2026-12-18): server to server, with one read-only key per client for that client's one space, kept in Acme's own database.** The client never sees it, or Lorefile. This spec reads that as: over Lorefile's MCP, with the key, the same way on www.lorefile.dev and on Acme's own server. Not chosen: running Lorefile inside Acme's server with the Node or Python package. On www.lorefile.dev the files live in a bucket, so the package has nothing to load, and there is no key to revoke.

3. **What a client key may do.** Chosen: a new kind of key with fixed limits. It reads; one space; never private definitions; ten tools at most (`summary`, `can_answer`, `describe`, `search`, `list`, `where_is`, `constraints_for`, `validate`, `neighbors`, `releases`); never Lorefile's name. Alternative: an ordinary named token, given `--level read --space … --tools …` each time. Reason: one wrong flag in an onboarding script would give a client private definitions or a second space. A kind that can't be widened can't be got wrong. `needs_you` is Acme's to-do list, and the row tools have nothing to read for BigQuery.

4. **Making keys by API: with what credential.** Chosen: a key-making key, made by the owner. It can only make, list, show and revoke client keys, and can't read a space itself. Alternative: let the owner's login token or the workspace's agent token call `/api/keys`. Reason: Acme's onboarding code is one more place a secret can leak from. A leaked key-making key makes read-only keys and never reaches an internal space. A leaked login token is the whole workspace.

5. **What the key-making key may reach.** Chosen: every space that isn't internal, unless it is given its own `--space` list. Alternative: only the spaces listed on it, with each new client space added by the owner. Reason: a new client should be onboarded by Acme's code alone, and the internal mark (decision 10) already keeps Acme's own business out of reach.

6. **The one exception to "a bearer never writes."** Chosen: `/api/keys` takes a key-making key as a bearer. Every other page write keeps refusing bearers (the 0.3.6 review's M5). Alternative: no exception, and keys are made only by a person on the page or on the command line. Reason: Vinay asked for keys by API. M5 exists so that an AI holding its token can't accept a change, and a key-making key is not an AI's: it can't propose, accept or read.

7. **Answers that never name Lorefile.** Chosen: for a client key, Lorefile writes each of its sentences without its own name and leaves out links to its page. Alternative: Acme rewrites Lorefile's sentences on the way. Reason: Vinay decided the client never knows Lorefile is there. About 30 sentences mention it and they change between releases. Only Lorefile can keep that promise in every release.

8. **Where the client comes from.** Chosen: from the client's key for Acme's MCP, only. No tool has a `client` argument. Alternative: a `client` argument that the server checks against the key. Reason: an AI can be talked into passing anything. An argument that doesn't exist needs no check, and so can't fail one.

9. **How SQL is kept to one client.** Chosen: a Google service account per client that can read only that client's share dataset. Alternative: one Acme service account, with the client filter in each query, or row-level security. Reason: the client's AI writes its own SQL. Only BigQuery's own permissions stop a query that names Northwind's table.

10. **What a client space builds on, and the internal mark.** Chosen: Acme's own business lives in its own space, `acme`, marked internal. Clients read a separate base, `client-method`. A client key can't be made for a space that is internal or builds on one, and a key whose space comes to build on one is paused. Alternative: client spaces may build on `acme`, with its internal definitions marked private, and a warning only. Reason: access decision 6 makes a base readable through the spaces built on it. With the alternative, one forgotten private mark is a leak. So is one Editor's `uses:` change, published months after the key was made. The mark only makes things stricter and lives beside the lists, never in a space's files.

11. **The base warning, for bases that aren't internal.** Chosen: a note wherever a key or a person is given a space that builds on one they can't open. It has counts and area names, never blocks, and is not a `validate` warning. Alternative: refuse until confirmed. Reason: `client-method` is meant to be read, and a key per client is the normal case. A team list must never change what a check says.

12. **Where client keys live in the hosted app.** Chosen: in Lorefile's own token list, kept with the workspace in the bucket. The app lets client keys through on `/mcp`, and lets the key-making key through to `/api/keys`. Alternative: the app keeps its own keys in Firestore, with its own API. Reason: one API and one set of rules, the same on www.lorefile.dev and on a server Acme runs. Acme's code is then the same against both. The preview, the internal mark and revocation live in one place, and the app adds routing, not a second key system. The cost is that the app's door lets through one kind of bearer it didn't check itself. Lorefile checks it, as it does on any server.

13. **Known questions, and free SQL.** Chosen: both. `can_answer` comes first, and a known question runs with the SQL fetched from Lorefile. Free SQL runs too, labelled "not a checked answer", within the caps. Alternative: known questions only. Reason: the client should explore as Acme's analysts do. The label keeps checked and unchecked answers apart.

14. **Which tables the client space names.** Chosen: the views in the client's share dataset, which Acme's analysts also use. Alternative: Acme's internal tables, with Acme's server rewriting names on the way. Reason: "exactly as the agency sees it" then holds by construction, and a checked recipe runs unchanged.

15. **Who pays for queries.** Chosen: queries run in Acme's project. Each query has a byte cap, each client a daily quota, and each job a client label. Alternative: run in the client's own project, so the client pays. Reason: not every client has a project, one bill is simpler, and the caps bound it.

16. **People's names and decision links.** Chosen: a client key reads them as today (owners, who decided, who checked, links to where a decision was made). The preview counts them, and private hides any that must not go out. Links to Lorefile's own page are always left out (decision 7). Alternative: a client key also leaves out people and links. Reason: "Checked by Priya Shah" is what makes a checked answer worth trusting, and Rosa works with Priya. A link to Acme's internal Slack is a decision to mark private, and the preview shows how many there are.

17. **When.** Chosen: Lorefile's pieces (Parts 3 and 4) go in the open-source release after the one in review. The app's part comes after the app moves onto it. Acme can build its server and BigQuery setup now, against a Lorefile it runs itself, with today's read-only `--space` token as a stand-in. Alternative: add Lorefile's pieces to the release in review. Reason: that release is under three reviews, and adding to it re-opens them.

---

## Tests

**Lorefile** (`tests/tokens.rs`, `tests/keys_http.rs` new, `tests/mcp_http.rs`, `tests/host.rs`), on a workspace of `acme` (internal), `client-method`, `client-globex` and `client-northwind`:
1. **The key-making key** makes `globex-client` through `POST /api/keys`. The answer holds the key once, `sees` and the `client-method` warning. `GET /api/keys` lists it without the key.
2. **The key-making key does nothing else:** `/mcp`, `GET /api/spaces`, `POST /api/tokens` and a page edit are all refused. A bearer on any other write is still refused (M5).
3. **A client key can't be widened:** a request for `query`, `needs_you`, `propose_patch`, two spaces, or private is refused, and so is the same on `token add --client`.
4. **Internal:** a key for `acme` is refused, and so is one for a space that builds on `acme`, directly or through another base. Publishing `uses: [{ space: acme }]` into `client-globex` pauses Globex's key (403, with why), and the Publish card says so first. Unmarking brings it back.
5. **The canary:** a word only in `client-northwind`, one only in `acme`, a private word in `client-globex` and one in `client-method` never appear in any answer to Globex's key, nor in its preview. Their counts do appear.
6. **No name:** no answer, description or instruction to a client key contains "Lorefile" (outside the space's own text) or a link to the server's page.
7. **The preview is the truth:** for each kind, the names the preview counts are exactly what `list` gives that key.
8. **Revoke:** the next call with the key is 401; a key-making key with a `--space` list gets 404 for another space; revoking the key-making key leaves the keys it made working.
9. `tokens.json` with a client key: an older Lorefile turns every named token off.
10. **In a host on a bucket:** a client key in the workspace's token list answers on `/mcp` when `identify` names nobody, and a revoke on one server holds on another within seconds.

**The app and Acme:** in their notes.

## Docs

- README, "One token per tool": client keys, the key-making key, `/api/keys`, "What it sees".
- README, "Who opens which space": a base is read through the spaces built on it; internal spaces.
- STABILITY.md: `token add --client`, `--makes-keys`, `token preview`, `space internal`, `/api/keys`, `TokenSpec::client`, `Tokens::preview`, `Workspace::set_internal`, all experimental.
- A short guide, "Give a client's AI your context, server to server", Parts 1 to 5 in brief.

## Build steps (Lorefile)

1. The client key: `TokenSpec::client`, `token add --client`, the fixed limits, the new `tokens.json` version. Tests 3 and 9.
2. Answers without Lorefile's name for a client key: one list of the sentences, each with its plain form, and no page links. Test 6.
3. Internal spaces: the mark in `spaces.json`, the refusals, the pause and the Publish card line. Test 4.
4. The preview and the base warning (`Tokens::preview`, `token preview`). Tests 5 and 7.
5. The key-making key and `/api/keys`, with the log lines and events. Tests 1, 2 and 8.
6. The page: client keys and the key-making key on Settings › Connections, the internal mark on Settings › Workspace › Spaces, the base line on Settings › Team.
7. A host on a bucket: test 10.
8. Docs.

## Not in this spec

- Acme's MCP and its BigQuery setup (the agency notes), and the app's code (the app notes).
- Making the client's space by API. A person makes it from `client-method` today; that can follow.
- A "guest" member who signs in to the page without seeing team names or private notes (set aside on 18 Dec).
- A client's AI that saves to Lorefile: a client key only reads.
- Lorefile reading BigQuery. It never will: Acme's server runs every query.
- Finer limits inside a space for a key: the access spec's "Later: finer than a space".
