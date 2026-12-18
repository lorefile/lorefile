# Spec: A client queries their own data, with the agency's context

Written 2026-12-19 for Vinay to decide on. **Status: proposed. Every decision below is a recommended default, waiting for his answer. Spec only: no code.**

**Base:** read at `claude/release-next` (`9c3be55`, the release in review: access per space, templates, a workspace in a bucket, move, merge and split). Line numbers are that commit's unless a line says otherwise. The hosted app was read at `lorefile-app` `origin/main` `754a1cf`, read only. Nothing in the release in review is changed by this spec.

**Builds on:**
- [Access per space for tokens and AI connections (#78)](2026-12-07-issue-78-access-per-space.md): a token or a connection reaches only the spaces it names (built in 0.4.5).
- [Access per space inside one workspace](2026-12-18-access-per-space-in-workspace.md): roles per space, and its decision 6 (a space that builds on another shows what it gets from it). Arrives with the release in review.
- [A workspace in a bucket](2026-12-18-workspace-in-a-bucket.md): several spaces per workspace in the hosted app. Arrives with the release in review.
- [Known questions](2026-12-16-known-questions.md): a question, its recipe, who checked it, and `can_answer` (built in 0.4.22).
- The `agency-client-starter` pack (`packs/agency-client-starter/`), which already models one client of a measurement agency.

**What Vinay asked for:**
- His agency holds BigQuery access to each client's data. It copies some of it, reads some directly in the client's own project, and makes its own study results: media mix models, multi-touch attribution, experiments. It keeps one Lorefile space per client that says what is there and what isn't.
- Each client's AI (their Claude or ChatGPT) should query that client's data exactly as the agency sees it, with that context.
- The client must never see the agency's own business definitions, another client, or private notes.
- The agency has its own MCP server, and clients will connect to it.

**In one line:** the client connects one thing, the agency's MCP. That server knows which client is calling. It reads that client's context from Lorefile with a read-only key for one space, and runs SQL as a Google account that can read only that client's data.

**Standing rules, unchanged:**
- Lorefile keeps the ontology. It never executes, never holds a credential, and never reads a BigQuery row. The BigQuery login is the agency's.
- Format 5 is unchanged. Nothing here adds a key to a space's YAML.
- Who opens what is never written in a space's files (access spec decision 15). What a space holds can only make things stricter.
- No check's verdict changes with who asks.

Every name here is made up. The agency is **Acme Measurement** (`acme`): Dana owns it, Lee leads accounts, Priya Shah is an analyst. Its clients are **Globex** and **Northwind**. Rosa runs growth at Globex.

---

## The idea in one picture

```
Rosa's Claude ──── one connector, "Acme Measurement"; Rosa signs in ────▶ acme's MCP
                                                                          │
                     who is calling? Rosa → client Globex (from her sign-in, never from the AI)
                                                                          │
                 ┌────────────────────────────────────────────────────────┴─────────────────────────┐
                 ▼                                                                                  ▼
   Lorefile (www.lorefile.dev, workspace acme)                              BigQuery
   key lfk_…  read only · space client-globex only                          service account client-globex@…
              · no private definitions · 10 read tools                      reads one dataset: globex_share
   answers:  summary, can_answer, describe, where_is, …                     (views over acme's copies, acme's
             the context: what each number means, where it                  study results for Globex, and
             lives, the checked SQL, the caveats                            Globex's own tables)
   never:    a row                                                          answers: rows. never: context

   Rosa's Claude can't reach: the space acme (Acme's own business) · client-northwind ·
   private definitions · any dataset but globex_share · Lorefile itself (it never sees the key)
```

---

## Globex's case, before and after

Rosa asks: "What did paid social drive last quarter, and can we say what profit it made?"

**Before (today).** Three ways, each wrong:
1. She emails Lee. Lee asks Priya. Priya runs the query and pastes a chart into a deck. Three days.
2. Globex points its own Claude at BigQuery. Claude finds `mmm_channel_results` and `mta_channel_credit`. It adds the two together (the model's credit plus the attribution credit, so paid social is counted twice). It quotes profit with a 50% margin it guessed.
3. Acme makes Rosa a member of its Lorefile workspace. She costs a seat. On the page she sees Acme's Members list, and every private definition in the spaces she opens (access decision 10: the page shows private definitions to a Reader). Her Claude can read the context, but still has no data.

**After.**

```
Rosa      What did paid social drive last quarter, and can we say what profit it made?

Claude  → can_answer("What did paid social drive last quarter…")
acme    → Lorefile, with Globex's key:
          CHECKED ANSWER. Priya Shah checked this recipe on 2 Dec 2026 against globex_share.
          Known question incremental_revenue_by_channel · basis: modelled (media mix model)
Claude  → run_known_question("incremental_revenue_by_channel", {quarter: "2026-Q3"})
acme    → BigQuery, as client-globex@…: 6 rows
Claude  → validate("client_report_incremental_profit",
                   {settings: "this-client", read: {source_kind: "forward_tested_model", basis: "modelled", …}})
acme    → Lorefile: FAIL ACS-010, no contribution margin signed off by the client

Claude    Checked answer (Priya Shah, 2 Dec 2026): paid social drove $410k of incremental
          revenue in Q3, from Acme's media mix model. I can't give profit yet: Globex hasn't
          signed off a contribution margin. Multi-touch attribution measures something else,
          so I haven't added it.
```

And what Rosa's Claude can't do:

```
describe("Retainer")                   → not found: Retainer lives in the space acme, which
                                         client-globex doesn't build on
describe("Campaign",                   → no space named 'client-northwind'   (the sentence a space
         space: "client-northwind")      that doesn't exist gets)
summary(include_private: true)         → answered without private definitions:
                                         "include_private is not allowed on this connection"
run_sql("select * from acme-warehouse.results.mmm_all_clients")
                                       → BigQuery: Access Denied (client-globex@… reads globex_share only)
run_known_question(…, client: "northwind")
                                       → no such argument: the client comes from Rosa's sign-in
```

---

## What is true today

| Question | Today |
|---|---|
| Can a key reach only one space? | Yes, on a server Lorefile runs itself: `lorefile token add globex-ai --level read --space client-globex` (#78, since 0.4.5; `Grant.spaces`, `src/tokens.rs:96`; `add_in`, `:349`). Another space answers 404 "no space named '…'". With one space, the key gets no `spaces` tool and no `space` argument. |
| Does a key read private definitions? | Only if made with `--private` (`Grant.private`, `src/tokens.rs:88`). Without it, every answer leaves them out (`PRIVATE_TOOLS`, `src/mcp.rs:896`), and so do a base's (`private/` inside `uses/<base>/`, `src/compose.rs:794`). |
| Can a key be held to some tools? | Yes: `--tools summary,can_answer,…` (`ToolSet`, `src/mcp.rs:271`). It is offered only those and can't call the rest. |
| Does Lorefile read rows? | Only rows it can read itself: inline rows, csv, parquet, duckdb, postgres and s3, through `instances`, `query` and `tables` (`src/mcp.rs:578`, `:598`, `:607`). Never BigQuery. `where_is` says: "Lorefile does not fetch the rows; use your own tools". |
| Can it say where a client's numbers live and how to read them? | Yes. A source of `kind: bigquery` with `project` and `dataset`, or `kind: mcp` with its `server`. An entity's binding names the table or the tool. A metric has its recipe and its `basis` (modelled, experimental, attributed). A known question has `run: {connection, sql}` or `{connection, tool, params}`, and `can_answer` finds it (`src/mcp.rs:624`; keys in `src/questions.rs:105`, `private` among them). |
| Is there a shape for a measurement agency's client? | Yes: `packs/agency-client-starter`. The client's warehouse is a `bigquery` source (`sources/client_warehouse.yaml`), the agency's measurement platform an `mcp` source (`sources/measurement.yaml`). Incremental profit comes from a holdout and from a model, shown side by side and never added. Guards refuse profit without a signed-off margin (ACS-010). Its README, step 4, suggests an agency base that each client space is made from. |
| What does a key see of a base its space builds on? | Everything the space gets from the base, as published, except private definitions. That is access decision 6 (accepted 2026-12-18), and it is how `compose` already works for a token limited to the space. |
| Can an app pass a caller that reads one space, without private definitions? | Yes: `HostCaller::new(who, TokenLevel::Read).spaces(["client-globex"]).tools(set)`. Private stays off unless `.private(true)` (`src/api.rs:4508-4564`; on `main` too, `:4330`). |
| Can the hosted app make such a key today? | **No.** `/_app/w/<ws>/mcp` takes two kinds of bearer (`mcp_headers`, `src/oauth.rs:190`). One is the workspace's agent token: the owner's key for every space, which writes and reads private definitions (`token_caller` and `identify`, `src/oauth.rs:345`, `:353`). The other is a member's ChatGPT or Claude sign-in. Any other bearer gets 401, so Lorefile's own named tokens never reach it. And one app workspace still holds one space until the app adopts the release in review. |
| Can it run inside the agency's server instead? | Yes, with the Node or Python package: `Space.load(dir)`, `fromFiles`, `summary`, `whereIs`, `check`, and `tool(name, args)` for the read tools (`bindings/node/src/lib.rs:152`, `:159`, `:333`; Python's `bindings/python/src/lib.rs`). Private definitions stay hidden unless `includePrivate()`. It needs the space's files on the agency's machine. |
| Can anyone see what a key will read before giving it out? | No. `token list` shows a key's level, spaces and tools, not what it will read. |
| Is anyone warned that a key reads a base? | No. The access spec's Part 6 says the base's name shows. Nothing tells whoever makes the key how much of the base it reads. |

---

## Part 1 · The shape: one connection

**The client connects one MCP server: the agency's.** It already signs Globex's people in. It turns each call into "this is Globex", maps Globex to two things, and answers from both:

| For Globex | Context | Data |
|---|---|---|
| Kept by | Lorefile: space `client-globex` in workspace `acme` | BigQuery: dataset `globex_share` |
| Read with | a Lorefile key for that one space, read only, no private definitions | Google service account `client-globex@acme-warehouse…`, which reads that dataset only |
| Gives | what each number means, where it lives, the checked SQL, who checked it, the caveats, what's missing | rows |
| Never gives | a row | a definition |

**What the client's AI is offered:**

```
acme's MCP, for a person of Globex

 Context, from Lorefile, with Lorefile's own descriptions
   summary · can_answer · describe · search · list · where_is
   constraints_for · validate · neighbors · releases

 Data, acme's own
   run_known_question {question, params}   runs a known question's SQL, fetched from Lorefile,
                                           never sent by the AI
   run_sql {sql}                           one read-only query, labelled "not a checked answer"
   acme's study tools it already has       model results, tests, attribution: for Globex only
```

**Why one connection beats two.** The alternative is two connectors on the client's side: Lorefile for context, and a BigQuery MCP for data.

| | One connection (recommended) | Two connections |
|---|---|---|
| Client's setup | one connector, one sign-in | two connectors, two sign-ins |
| Context and data match | yes: the agency's server picks both from the same sign-in | nothing ties them together |
| Lorefile key | stays on the agency's server | in the client's hands, or the client is a Lorefile member (a seat, the page, Members) |
| ChatGPT and Claude on the web | sign in to one server | each needs its own sign-in; a pasted key isn't enough there |
| The agency's study results | its own tools, in the same place | the client needs Google access to the agency's project |
| BigQuery permissions | one service account per client, set up by the agency | Google access per client person, managed by the agency |
| Who builds what | the agency builds more (sign-in, two run tools, caps) | less agency code |
| Lorefile's chat cards and review links | lost unless forwarded | kept |
| Questions clients ask | the agency sees them and the gaps | the agency sees nothing |

The agency's server becomes the one door, so it carries the most rules. Part 5 lists them.

---

## Part 2 · Lorefile gives context only

**What the client space holds.** It is made from `agency-client-starter` through the agency's base (Part 4) and holds:
- **Sources:** `globex_share` (`kind: bigquery`, `project: acme-warehouse`, `dataset: globex_share`) and `measurement` (`kind: mcp`, the agency's own server).
- **Bindings:** which view holds each entity's rows.
- **Metrics:** with `basis` (`modelled` for the mix model, `experimental` for a holdout, `attributed` for multi-touch), and the caveats: never add them.
- **Known questions:** each with its SQL against `globex_share`, and who checked it.
- **What isn't there:** a source with `status: planned` ("store sales feed, not connected"), and open decisions.
- **Guardrails:** "no profit without a signed-off margin", and the rest of the pack's guards.

**One set of views for the agency and the client.** The client space's sources and checked SQL name the views in `globex_share`, and Acme's analysts use the same views for Globex's read-outs. So "exactly as the agency sees it" is literally true, and a recipe Priya checked runs unchanged for Rosa's AI. If the space named Acme's internal tables instead, the agency's server would have to rewrite every name, and the client would learn those names.

**The client reads `main`.** A key reads what is published. An analyst's half-done edit sits on that analyst's branch (My branch) and reaches Rosa's AI only after Publish.

**Private definitions are the agency's notes.** "Globex pays late", or a source the client must not know about, is marked private (`set_private`). The key never reads it, in this space or in a base.

---

## Part 3 · The client key

The key that the agency's server holds for each client:

| | |
|---|---|
| Level | read: no propose tool, never writes |
| Spaces | one: `client-globex` |
| Private definitions | never |
| Tools | `summary`, `can_answer`, `describe`, `search`, `list`, `where_is`, `constraints_for`, `validate`, `neighbors`, `releases` |
| Not | `query`, `tables`, `instances` (Lorefile's own row tools), `needs_you` (the agency's to-do list), any save |

**On a server Lorefile runs itself, this works today:**

```bash
lorefile token add globex-client --level read --space client-globex \
  --tools summary,can_answer,describe,search,list,where_is,constraints_for,validate,neighbors,releases
```

**On www.lorefile.dev it needs the app's key per space** (Part 7, app). The agency's server calls `https://www.lorefile.dev/_app/w/acme/mcp` with `Authorization: Bearer lfk_…`. The app maps that to the same caller: `HostCaller::new(…, Read).spaces(["client-globex"]).tools(…)`.

**Before / after.** Before: the only key the app gives out is the workspace's agent token. Handed to the agency's server, it opens every client's space, reads every private note, and can write. After: the key opens Globex's space, reads it, and nothing else.

---

## Part 4 · Spaces: what a client space builds on

Access decision 6 says: whoever reads a space reads what it gets from its base, even without opening the base. That is right for an analyst. For a client key it means the base must be something the client may read.

```
WORKSPACE acme

  acme              Acme's own business: retainers, fees, staffing, sales.   No client space builds on it.
  client-method     How Acme measures, for every client: the agency-client-starter pack,
                    Acme's study tools, standard caveats.                     Clients may read all of it.
  client-globex     uses: [{ space: client-method }]                          Globex's key
  client-northwind  uses: [{ space: client-method }]                          Northwind's key
```

**The mistake this prevents.** Lee makes `client-globex` from `acme` instead of from `client-method`. Globex's key now reads `Retainer`, `retainer_margin` and the area "Fees" through `client-globex`. None of it is private, because inside Acme nobody needed it to be. Part 6 warns about exactly this, at the moment the key is made.

---

## Part 5 · Data: the agency's server and BigQuery

Lorefile is not involved in this part. It is here because the shape only holds if it is right.

1. **The client comes from the sign-in, never from the AI.** No tool takes a `client` argument. An AI can be talked into passing anything, so the safest argument is the one that doesn't exist.
2. **A service account per client.** `client-globex@…` can read one dataset, `globex_share`, and run jobs. It has no other dataset and no write role. The AI writes SQL, and only BigQuery's own permissions can stop that SQL from reaching Northwind. A check on the SQL's text can't.
3. **`globex_share` holds views only.** They are views over Acme's copies of Globex's data, over Acme's study results for Globex (filtered to Globex where a results table holds every client), and over tables in Globex's own project. The dataset is authorized once on each place it reads from. Where Acme can't authorize on Globex's project, Globex grants `client-globex@…` read access to its own tables directly. A view's SQL text is visible to the client, so the table names inside it are ones Acme doesn't mind showing.
4. **Known questions first.** `run_known_question` fetches the question from Lorefile with Globex's key. It takes the SQL from there, never from the AI. It passes each `{{param}}` as a BigQuery query parameter, never as pasted text. It answers with the rows and Lorefile's `say` sentence ("Checked answer. Priya Shah…").
5. **Free SQL is allowed, and labelled.** `run_sql` does a dry run first and refuses a query over the cap. It returns at most 500 rows and says "Not a checked answer".
6. **Caps.** Each query has a maximum number of bytes billed. Each service account has a daily query quota. Every job carries the label `client=globex`.
7. **The agency's study tools** answer for the signed-in client only. Any tool that takes a client or project today must take it from the sign-in instead.
8. **A log, without rows:** each question, Lorefile's verdict (`checked`, `known`, `covered`, `can't be answered yet`), and which tool ran. "Can't be answered yet" is the agency's list of known questions still to write.

The agency notes (`client-data-agency-notes.md` in the shared notes folder) carry the setup steps and tests.

---

## Part 6 · Missing in Lorefile: "what would this key see?", and the base warning

### 6.1 What would this key see?

**Before.** Dana makes Globex's key and hopes. To find out what it reads, she has to call it herself, tool by tool.

**After.**

```
$ lorefile token add globex-client --level read --space client-globex --tools … --preview
Nothing was made. This key would see:

  Reads        client-globex (Globex) · read only · 10 tools · no private definitions
  Opens        14 entities · 6 metrics · 2 sources · 12 guardrails · 2 actions · 31 words
               8 known questions: 5 checked, 1 check lapsed, 2 accepted
               22 decisions, 14 of them with a link to where they were decided (slack, gmail)
  Sources      globex_share   bigquery   acme-warehouse.globex_share
               measurement    mcp        server: measurement
  From bases   client-method (it can't open it; it reads what client-globex gets from it):
               9 entities · 5 metrics · 12 guardrails · 1 source · areas: Client settings, Modelling inputs
  Left out     private: 4 here, 6 in client-method (counted, never named)
  Names        Dana, Lee, Priya Shah (owners, deciders, checkers)

$ lorefile token preview globex-client          (the same, for a key that exists)
```

```
Settings › Connections                                                 acme · 4 spaces
 globex-client (token)   read only   client-globex   last used 2 min ago   [What it sees] [Revoke]
```

- **Where:** `lorefile token preview <name>`; `--preview` on `token add`, which makes nothing; a "What it sees" link on each token on the page, and on the form that makes one, before Make; `--json` on both commands.
- **In the library**, for an app: `Tokens::preview(name)`, and `Host::preview(workspace, &HostCaller)` for a caller an app builds itself (the app's key per space). Both are experimental.
- **How it is worked out:** it asks, as that key, the calls an AI would make (`summary`, `list` for each kind, `describe` for each source) through the same reach and the same private filter. Then it counts. It never has a second copy of the rules, so it can't show less than the key really gets.
- **What it never shows:** the name of a private definition (only the count), or a row.
- **Who sees it:** whoever may see the list of tokens: the workspace's owner.

### 6.2 The base warning

**Before.** Lee makes `client-globex` build on `acme`. Dana makes Globex's key. Nothing says that the key now reads 41 of Acme's own definitions.

**After.**

```
$ lorefile token add globex-client --level read --space client-globex …
lft_…   (shown once)
Note: client-globex builds on acme, which this key can't open. Through client-globex it reads
      41 of acme's definitions: areas Retainers, Fees, Staffing · 9 entities · 4 metrics
      (retainer_margin, …) · 12 words. 6 private ones stay hidden.
      If any of these are Acme's own business, mark them private, or build client-globex
      on a space meant for clients.
```

The same lines appear in the preview (6.1), on the form that makes a key, and on Settings › Team when a person is given a space without its base: "Priya will also read 41 definitions from acme, through client-globex."

- **When:** a key or a person is given a space that builds on a space they can't open. One line for each such base.
- **It never blocks.** `client-method` is meant to be read, and a key for each client is the normal case.
- **It is not a `validate` warning.** Validate checks the ontology, and who holds a key must never change what a check says.

---

## Part 7 · Missing in the hosted app, and in the agency's MCP

### The app: a key per space

```
Connect AI › Keys for a server                                    (the owner only)
 [ Make a key ]
   Name    [ globex-client        ]
   Space   [ client-globex ▾ ]           one space; reads only; never private definitions
   Tools   (•) For a client's AI: summary, can_answer, describe, … (10)
           ( ) Every read tool
   ── What it sees ── (Part 6.1, with the base warning)
   [ Make the key ]  → lfk_…  shown once

 globex-client   client-globex   made by Dana 19 Dec   last used 2 min ago   [What it sees] [Revoke]
```

- Kept in Firestore as a hash only, with its workspace, space, tools, who made it and when it was last used.
- `/_app/w/<ws>/mcp` accepts `Bearer lfk_…` beside the agent token and OAuth. It checks the hash, the workspace and that the space is still there and not archived. It then passes `HostCaller::new(Verified(name), Read).spaces([space]).tools(set)`, with no private.
- **No seat.** A key is not a member.
- Until the app adopts several spaces per workspace (the release in review), a key's space is the workspace's one space.

The app notes (`client-data-app-notes.md`) carry the order of work and the tests.

### The agency's MCP: a client mapped to a space and to views

```
Firestore (or the agency's own store): clients/globex
  people       rosa@globex.example, …        who signs in as Globex
  lorefile     workspace acme · space client-globex · key lfk_… (secret store, never shown)
  bigquery     service account client-globex@… · dataset globex_share · billing project acme-warehouse
  caps         10 GB a query · 200 GB a day
```

The rules of Part 5, plus forwarding Lorefile's ten tools with their own descriptions, so `can_answer`'s "call this first" reaches the client's AI word for word.

---

## Part 8 · Decisions

Each is a recommended default for Vinay to confirm.

1. **One connection or two.** Chosen: one. The client connects the agency's MCP, which reads Lorefile for context and BigQuery for rows. Alternative: two connectors, Lorefile and a BigQuery MCP. Reason: one sign-in and one connector for the client. Context and data come from the same sign-in, so they can't belong to two clients. The Lorefile key never leaves the agency's server, and no client person becomes a Lorefile member. The cost is more code at the agency (Part 5).

2. **How the agency's server reads Lorefile.** Chosen: over Lorefile's MCP, with a read-only key for one space, the same way on www.lorefile.dev and on a server the agency runs itself. Alternative: inside the agency's server, with the Node or Python package loading the client's folder. Reason: on www.lorefile.dev the files live in a bucket, so the package has nothing to load. The key is a second lock beside the agency's own mapping: a mix-up in the agency's code still can't open another client. A Publish reaches the next call with no copy step. The package stays a good choice later for an agency that runs Lorefile itself and wants no network hop.

3. **What a client key may do.** Chosen: read; one space; never private definitions; ten tools (`summary`, `can_answer`, `describe`, `search`, `list`, `where_is`, `constraints_for`, `validate`, `neighbors`, `releases`). Not Lorefile's row tools, not `needs_you`, no saves. Alternative: every read tool; or Suggest, so a client's corrections reach Acme's Needs you. Reason: `needs_you` is the agency's to-do list (open questions, waiting suggestions). The row tools have nothing to read for BigQuery, and would read files if a space ever held some. A client's correction is better sent to Lee than queued by an AI. A list names its tools, so a tool added to Lorefile later is never offered to a client by itself.

4. **Where the client comes from.** Chosen: the client's sign-in to the agency's server, only. No tool has a `client` argument. Alternative: a `client` argument that the server checks against the sign-in. Reason: an AI can be talked into passing anything. An argument that doesn't exist needs no check, and so can't fail one.

5. **How SQL is kept to one client.** Chosen: a Google service account per client that can read only that client's share dataset, and runs nothing else. Alternative: one agency service account, with the client filter in each query, or row-level security on shared tables. Reason: the client's AI writes its own SQL. Only BigQuery's own permissions stop a query that names Northwind's table. A filter written into a query is one forgotten `where` away from a leak.

6. **Known questions, and free SQL.** Chosen: both. `can_answer` comes first, and a known question runs with the SQL fetched from Lorefile. Free SQL runs too, labelled "not a checked answer", within the caps. Alternative: known questions only. Reason: the client should explore as Acme's analysts do. The label keeps checked and unchecked answers apart. The questions free SQL is used for become the known questions to write next.

7. **Which tables the client space names.** Chosen: the views in the client's share dataset, which Acme's analysts also use for that client's read-outs. Alternative: Acme's internal tables, with the agency's server rewriting names on the way. Reason: "exactly as the agency sees it" then holds by construction. A recipe Priya checked runs unchanged for Rosa's AI, and there is no rewriting to get wrong.

8. **Who pays for queries.** Chosen: queries run in Acme's project. Each query has a byte cap, each client a daily quota, and each job a client label for the monthly bill. Alternative: run in the client's own project, so the client pays. Reason: not every client has a project (Acme copies some clients' data in full). One bill is simpler, and the caps bound it. A big client can move to its own project later without changing anything else.

9. **What a client space builds on.** Chosen: Acme's own business lives in its own space (`acme`), which no client space builds on. A separate base (`client-method`) holds how Acme measures, and clients may read all of it. Alternative: client spaces build on `acme`, with its internal definitions marked private. Reason: access decision 6 makes a base readable through the spaces built on it. With the alternative, one forgotten private mark is a leak. A base meant to be read is easy to keep clean.

10. **The base warning.** Chosen: a note wherever a key or a person is given a space that builds on one they can't open, with counts and area names. It never blocks, and it is not a `validate` warning. Alternative: refuse until the maker confirms; or hide base definitions from such a key. Reason: hiding them breaks the client space, whose metrics use the base's entities. Refusing adds a step to the normal case, a key per client on `client-method`. A team list must never change what a check says.

11. **How the preview is worked out.** Chosen: by asking the real calls as that key, then counting. Alternative: separate code that predicts what the key would see. Reason: with one path, the preview can't show less than the key really gets, now or after a change to the rules.

12. **The app's key.** Chosen: the owner makes a key for one space on Connect AI. It reads, uses the ten tools of decision 3, is shown once and kept as a hash, can be revoked, shows when it was last used, and costs no seat. Alternative: make each client person a member (Reader in that space) with their own ChatGPT or Claude connection; or give out the workspace's agent token. Reason: a member costs a seat, needs a Google sign-in, and sees Members and private definitions on the page. The agent token opens every space, reads private definitions and writes.

13. **People's names and decision links.** Chosen: a key reads them as today (owners, who decided, who checked, links to where a decision was made). The preview lists them, and private hides any that must not go out. Alternative: a key option that leaves out names and links (the "guest" idea, set aside on 18 Dec). Reason: Rosa works with Lee and Priya. "Checked by Priya Shah" is what makes a checked answer worth trusting. A link to Acme's internal Slack is a decision to mark private, and the preview shows how many there are.

14. **When.** Chosen: Lorefile's two pieces (Part 6) go in the open-source release after the one in review. The app's key comes after the app moves onto that release. The agency starts now, against a Lorefile it runs itself, where the key of Part 3 already works. Alternative: add Lorefile's pieces to the release in review. Reason: that release is under three reviews. Adding to it re-opens them, and nothing in it blocks the agency's work.

---

## Tests

**Lorefile** (`tests/tokens.rs`, `tests/mcp_http.rs`, `tests/host.rs`):
1. A workspace of `acme`, `client-method`, `client-globex` and `client-northwind`. A key for `client-globex` (read, ten tools). Its preview lists only `client-globex`, with `client-method` under "From bases".
2. **The canary.** A word only in `client-northwind`, a private word in `client-globex` and a private word in `client-method` never appear in the preview's text or JSON, or in any answer of the ten tools with that key. Their counts do appear.
3. **The preview is the truth.** For each kind, the names the preview counts are exactly what `list` gives that key over HTTP.
4. `token add … --preview` makes nothing: `tokens.json` is byte for byte the same.
5. The base warning: given when `client-globex` builds on `acme` and the key can't open `acme`; not given when the key opens the base too, or when the space builds on packs only.
6. `Host::preview` with `HostCaller::spaces(["client-globex"]).tools(…)` gives the same answer as the command line for the same folder.
7. Settings › Team shows the base line when Priya is given `client-globex` without `client-method`.

**The app and the agency:** in their notes.

## Docs

- README, "One token per tool": the client key's command line, and "What it sees".
- README, "Who opens which space": a base is read through the spaces built on it, so check the preview.
- STABILITY.md: `token preview`, `--preview`, `Tokens::preview` and `Host::preview` as experimental.
- `docs/` (or the README's agency section): "Give a client's AI your context", Parts 1 to 5 in short, with the agency's server as the example.

## Build steps (Lorefile)

1. `preview` in `src/tokens.rs` on the reach and private filter that a call uses. The command line, `--json`, tests 1 to 4.
2. The base warning, in the preview and on `token add`. Test 5.
3. `Tokens::preview` and `Host::preview` in the library. Test 6.
4. The page: "What it sees" on Settings › Connections and on the form; the line on Settings › Team. Test 7.
5. Docs.

## Not in this spec

- The agency's MCP code, and the app's code (their notes say what each must do).
- A "guest" member, who would sign in to the page without seeing team names or private notes (set aside on 18 Dec).
- A client's AI that saves to Lorefile (decision 3 keeps the key read only).
- Lorefile reading BigQuery. It never will: the agency's server runs every query.
- Finer limits inside a space, such as one area for a key: the access spec's "Later: finer than a space".
