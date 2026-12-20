# Spec: A customer queries their own data, with the operator's context

Written 2026-12-19 and made general on 2026-12-20. **Status: decided.**
- **Vinay, 2026-12-18:** the connection model (decisions 1 and 2).
- **Vinay, 2026-12-20:** decisions 3 to 17, as recommended. He also asked that the spec not be about one kind of business. Lorefile is for every kind of business, and the measurement agency was one example.

Lorefile's part (Parts 3 and 4) is built for 0.4.29 (2026-12-20, "Yes, build it next"), with the fixes its three release reviews asked for; the hosted app's part (Part 6) comes after that release.

**Base:** read at `main` `1ea6fc8` (0.4.27, tagged on `5382fb8`, plus one change to RELEASING.md). Line numbers are that commit's. 0.4.28 (being tagged now, `claude/release-0-4-28`) adds only the Entities fold (`src/page.rs`, `src/ui/index.html`) and moves none of the lines cited here. The hosted app was read at `lorefile-app` `origin/main` `71853ff`, which is on Lorefile 0.4.27 since lorefile-app PR #56. It was read only.

**Builds on:**
- [Access per space for tokens and AI connections (#78)](2026-12-07-issue-78-access-per-space.md): a token or a connection reaches only the spaces it names (built in 0.4.5).
- [Access per space inside one workspace](2026-12-18-access-per-space-in-workspace.md), built in 0.4.27:
  - roles per space;
  - its decision 6: a space that builds on another shows what it gets from it;
  - its decision 15: access is never in a space's files.
- [A workspace in a bucket](2026-12-18-workspace-in-a-bucket.md), built in 0.4.27: several spaces per workspace in the hosted app, and the workspace's list of spaces (`spaces.json`).
- [Starting templates](2026-12-18-starting-templates.md), built in 0.4.27: a new space made from a template.
- [Known questions](2026-12-16-known-questions.md), built in 0.4.22: a question, its recipe, who checked it, and `can_answer`.

---

## The case, in general

A business keeps its context in Lorefile: what its numbers mean, where they live, the checked queries and the caveats. It serves customers, and each customer has their own data. This spec calls the business that runs Lorefile the **operator**. Each **customer** should be able to ask their own AI about their own data and get the operator's context with it, exactly as the operator's own people read it. A customer must never see:
- the operator's own business;
- another customer;
- the operator's private notes.

**Words used here:**
- **Operator:** the business that runs Lorefile, on www.lorefile.dev or on its own server.
- **Customer:** one of the businesses it serves, with their own data.
- **The operator's server:** the operator's own code that the customer's AI talks to. It is either an MCP server the customer connects their AI to, or the AI feature inside the operator's own app. Lorefile can't tell the two apart, and doesn't need to.
- **Customer space:** the one Lorefile space that says what is in one customer's data.
- **Customer key:** the Lorefile key that reads one customer space (Part 3).
- **Warehouse:** wherever the rows are, such as BigQuery, Snowflake, Databricks, Postgres or another database. Lorefile never reads it.

### One mechanism, many kinds of business

| Operator and customer | The operator's server | Internal: never given to a key | Shared base: customers read it | The customer's space | Rows the server reads, as that customer |
|---|---|---|---|---|---|
| An agency and its clients | its MCP server | fees, staffing, its pipeline of new clients | how it measures: methods, standard caveats (for example the `agency-client-starter` pack) | the client's sources, metrics and checked questions | the client's data, and the agency's results for that client |
| A software company and its customer accounts | the assistant inside its product, or its MCP | pricing rules, account health scores, sales notes | the product's data model: what an order, a seat and an event are | the account's own fields, plan and integrations | the account's share of the product's database |
| A franchisor and its franchisees | the assistant in its franchisee portal | royalty terms, how it rates franchisees | the brand's standards: the menu, store KPIs, how food cost is counted | the franchisee's stores and local suppliers | the franchisee's own stores' sales and stock |
| A data provider and its subscribers | its data API's MCP | where the data comes from, costs, licence terms | the dataset's definitions: fields, coverage, refresh times | the subscriber's licensed part of the data | the subscriber's licensed tables |

Every row works the same way:
- one customer key per customer, for one space;
- the operator's server answers from two places: context from Lorefile with that key, and rows from the warehouse with a login that reads only that customer's data;
- the operator's own business sits in a space marked internal, which no key can ever reach.

The rest of this spec follows one row, the agency, because a pack for it ships with Lorefile and its checks can be tried today. Nothing in Lorefile's part is about agencies.

**What Vinay decided (2026-12-18):**
- **The customer connects to the operator's server only.** There is one connector, with the customer's own key for that server.
- **The operator makes one Lorefile read-only key per customer, for that customer's one space,** and keeps it in its own database. The customer never sees it and never knows Lorefile is there. Only the operator's server and Lorefile use it, server to server.
- **Two connections are rejected** (Lorefile, plus a second connector for the warehouse). The customer would have two things to set up, and the operator would no longer control everything in one place.

**In one line:** the operator's code makes a customer key in Lorefile when it takes on a customer, and keeps it. Its server then answers that customer from two places: context from Lorefile with that key, and rows from the warehouse with a login that reads only that customer's data.

**Standing rules, unchanged:**
- Lorefile keeps the ontology. It never executes, never holds a credential, and never reads a warehouse row. The warehouse login is the operator's.
- Format 5 is unchanged. Nothing here adds a key to a space's YAML.
- Who opens what is never written in a space's files (access decision 15). What a space holds can only make things stricter.
- No check's verdict changes with who asks.

**Every name here is made up:**
- **The operator:** **Acme** (`acme`), a marketing agency. Dana owns it, Lee leads accounts, and Priya Shah is an analyst.
- **Its customers:** **Globex** and **Northwind**. Rosa runs growth at Globex.
- **The warehouse:** Acme's is Snowflake here. Part 5 gives the same steps for BigQuery, Databricks and Postgres.

---

## The idea in one picture

```
ONCE, when Acme takes on Globex (Acme's own code)
  1  a person makes the space customer-globex from customer-base               (on the page)
  2  Acme's code ── POST /api/keys {name: globex, space: customer-globex}
                    Bearer: Acme's key-making key ─────────────────────────▶ Lorefile
                 ◀── the customer key (shown once) · what it will see · any warning
  3  Acme's code keeps the customer key in Acme's own database, beside Globex's warehouse login
  4  Acme gives Globex its key for Acme's server

EVERY CALL
  Rosa's AI ── one connector, Globex's key for Acme's server ──▶ Acme's server
                                                                 │  Globex's key → customer Globex
               ┌─────────────────────────────────────────────────┴──────────────────────────┐
               ▼                                                                            ▼
  Lorefile, with Globex's customer key                               Acme's warehouse, as globex_reader
    one space (customer-globex) · read only · no private definitions   one schema of views: globex_share
    ten read tools · answers never say "Lorefile"                      (Globex's data as Acme keeps it,
    → context: what each number means, where it lives,                  Acme's results for Globex)
      the checked SQL, who checked it, the caveats                     → rows, never context
    → never a row

WHEN GLOBEX LEAVES
  Acme's code ── POST /api/keys/globex/revoke ──▶ Lorefile             (the next call is refused)

Rosa's AI never reaches: the space acme (Acme's own business) · customer-northwind ·
private definitions · any table outside globex_share · Lorefile itself, its key, its name or its address
```

`/api/keys` is at `https://www.lorefile.dev/_app/w/acme/api/keys` on the hosted app, or on the operator's own Lorefile server. It is the same API in both places.

---

## Globex's case, before and after

Rosa asks: "What did paid social drive last quarter, and can we say what profit it made?"

**Before (today).** There are three ways, and each is wrong:
1. **She emails Lee.** Lee asks Priya. Priya runs the query and pastes a chart into a deck. It takes three days.
2. **Globex points its own AI at the warehouse.** The AI finds two tables that measure the same thing in different ways. It adds them together, so paid social is counted twice. It quotes profit with a 50% margin it guessed.
3. **Acme makes Rosa a member of its Lorefile workspace.** She costs a seat. On the page she sees Acme's Members list, and every private definition in the spaces she opens (access decision 10). And she knows about Lorefile, which Acme doesn't want.

**After.**

```
Rosa      What did paid social drive last quarter, and can we say what profit it made?

AI      → can_answer("What did paid social drive last quarter…")
Acme    → (Lorefile, Globex's customer key)
          CHECKED ANSWER. Priya Shah checked this recipe on 2 Dec 2026 against globex_share.
          Known question incremental_revenue_by_channel · basis: modelled
AI      → run_known_question("incremental_revenue_by_channel", {quarter: "2026-Q3"})
Acme    → (the warehouse, as globex_reader) 6 rows
AI      → validate("client_report_incremental_profit",
                   {settings: "this-client", read: {source_kind: "forward_tested_model", basis: "modelled", …}})
Acme    → (Lorefile) FAIL ACS-010: no contribution margin signed off by the client

AI        Checked answer (Priya Shah, 2 Dec 2026): paid social drove $410k of incremental
          revenue in Q3, from Acme's model. I can't give profit yet: Globex hasn't signed off
          a contribution margin. The other table measures something else, so I haven't added it.
```

Rosa sees Acme's tools and Acme's answers. The word "Lorefile", its address and its page never reach her.

What Rosa's AI can't do:

```
describe("Retainer")                   → not found: Retainer lives in the space acme, which
                                         customer-globex doesn't build on
describe("Campaign",                   → no space named 'customer-northwind'   (the sentence a space
         space: "customer-northwind")    that doesn't exist gets)
summary(include_private: true)         → answered without private definitions
run_sql("select * from acme_db.results.all_customers")
                                       → the warehouse: not authorized (globex_reader reads globex_share only)
run_known_question(…, customer: "northwind")
                                       → no such argument: the customer comes from Globex's key
```

**The same call in another business.** A franchisee asks: "What was my food cost last month, the way the brand counts it?" The franchisor's portal asks `can_answer` with that franchisee's customer key. The known question comes from the brand's shared base, and the SQL runs as that franchisee's warehouse login, over their own stores only. Nothing in the call changes but the names.

---

## What is true today

**Lorefile (`main` `1ea6fc8`):**

| Question | Today |
|---|---|
| Can a key reach only one space? | Yes: `lorefile token add globex-ai --level read --space customer-globex`. This is access per space (#78), since 0.4.5: `Grant.spaces`, `src/tokens.rs:96`; `add_in`, `:349`. Another space answers 404 "no space named '…'". With one space, the key gets no `spaces` tool and no `space` argument. |
| Does a key read private definitions? | Only if made with `--private` (`Grant.private`, `src/tokens.rs:88`). Without it, every answer leaves them out (`PRIVATE_TOOLS`, `src/mcp.rs:899`), and so do a base's (`private/` inside `uses/<base>/`, `src/compose.rs:795`). |
| Can a key be held to some tools? | Yes: `--tools summary,can_answer,…` (`ToolSet`, `src/mcp.rs:274`). It is offered only those and can't call the rest. |
| **Can a key be made or revoked over the network?** | **No.** The command line (`lorefile token add`, `revoke`) and the library (`Tokens::add` with `TokenSpec::read().spaces([…]).tools(…)`, `Tokens::revoke`, `src/api.rs:4732-4796`) work only on the machine that holds the folder. Over HTTP, `POST /api/tokens` makes only "Connect my AI" tokens for one of the people, which reach every space (`src/serve.rs:4677`). Every page write refuses a request that carries a bearer token (`write_allowed`, `src/serve.rs:1481`, from the 0.3.6 review's M5). An app's people can't make a token at all (`HOST_NO_TOKENS`, `src/serve.rs:559`, `:578`). |
| Do answers name Lorefile? | Yes, in about 30 sentences, for example:<br>• tool descriptions ("Lorefile does not fetch the rows", "Lorefile never runs a recipe");<br>• the server's instructions ("This Lorefile server holds…", `src/mcp.rs:4961-4967`);<br>• `can_answer`'s note ("Lorefile keeps this recipe. It never runs it.", `src/questions.rs:37`);<br>• links to the page ("Open it in Lorefile"). |
| Does it know where a customer's numbers live, in any warehouse? | Yes. A source's `kind` names the system: BigQuery, Snowflake, Databricks, Postgres, Redshift and about a dozen more SQL kinds (`SQL_KINDS`, `src/data.rs:620`; `KNOWN_KINDS`, `src/sources.rs:716`). Each has its own location keys: `project` and `dataset`, or `account`, `database`, `schema` and `warehouse` (`SourceIn`, `src/warehouse.rs:49`). Known questions carry the SQL, in that warehouse's own SQL, as `run: {connection, sql}`, or a tool as `{connection, tool, params}`. `can_answer` returns the verdict (`src/mcp.rs:627`; the question's keys are in `src/questions.rs:105`, `private` among them). |
| Does Lorefile read rows? | Only rows it can read itself: inline rows, csv, parquet, duckdb, postgres and s3, through `instances`, `query` and `tables` (`src/mcp.rs:581`, `:601`, `:610`). Never BigQuery, Snowflake or Databricks. A customer key never gets these tools anyway (Part 3). |
| Is there a starting shape for an operator's customer? | One so far: `packs/agency-client-starter`, for an agency's client. Its README (step 4) already suggests a base that every client space is made from, and calls it `client-base`. For other kinds of business, the base is the operator's own space or a starting template (0.4.27). The mechanism needs no pack. |
| What does a key see of a base its space builds on? | Everything the space gets from the base, as published, except private definitions. That is access decision 6, and how `compose` already works. |
| Can anyone see what a key will read before giving it out? | No. `token list` shows a key's level, spaces and tools, not what it reads. |
| Is anyone warned that a key reads a base? | No. |

**The hosted app (`lorefile-app` `71853ff`): it can't make a key, by API or at all.**

| Question | Today |
|---|---|
| Is there an API a server can call to make or revoke a key? | No. Every write under `/_app/` (members, connections, settings, spaces) must come from the app's own pages, with a Google sign-in cookie, from the same site, and with the `x-lf` header (`same_origin`, `src/lib.rs:262`; the check, `:280-282`; the routes, `:306-310`). A server can use only three doors: a workspace's `/mcp`, the OAuth endpoints, and Stripe's webhook. A page address called with a bearer and no sign-in answers 401 "sign in at /_app/". |
| Is there a key for one space? | No. `/_app/w/<ws>/mcp` takes two kinds of bearer (`mcp_headers`, `src/oauth.rs:191`):<br>• the workspace's agent token: the owner's key for every space, which writes and reads private definitions (`token_caller`, `:348`; `identify`, `:356`);<br>• a member's ChatGPT or Claude sign-in.<br>Any other bearer gets 401. |
| Could a Lorefile token made into the workspace still be used? | Not today, because the app refuses it at the door. Lorefile itself would take it: when the app's `identify` names nobody, `serve::caller` checks the workspace's own token list next (`src/serve.rs:4627-4642`). |
| Several spaces per workspace? | Yes, since the app moved onto 0.4.27 (lorefile-app PR #56), with roles per space. |

---

## Part 1 · The connection, as decided

**The customer connects one server: the operator's.** Globex's key for Acme's server tells it "this is Globex". The server maps Globex to two things, and answers from both:

| For Globex | Context | Data |
|---|---|---|
| Kept by | Lorefile: the space `customer-globex` in the workspace `acme` | Acme's warehouse: the schema of views `globex_share` |
| Read with | Globex's customer key (Part 3), kept in Acme's database | Globex's own warehouse login, `globex_reader`, which reads that schema only (Part 5) |
| Gives | what each number means, where it lives, the checked SQL, who checked it, the caveats, what's missing | rows |
| Never gives | a row | a definition |

**What the customer's AI is offered:**

```
The operator's server, for one customer

 Context, from Lorefile, as that customer's key gives them (no "Lorefile" in any of it)
   summary · can_answer · describe · search · list · where_is
   constraints_for · validate · neighbors · releases

 Data, the operator's own
   run_known_question {question, params}   runs a known question's SQL, fetched from Lorefile,
                                           never sent by the AI
   run_sql {sql}                           one read-only query, labelled "not a checked answer"
   the operator's own tools                an agency's study results, a software company's product API,
                                           a provider's data API: for this customer only
```

**MCP server or app, the same.** If the operator's server is the AI feature inside its own app, the app calls the same tools on the customer's behalf. Lorefile sees the same thing either way: a customer key.

**Rejected: two connections** (Lorefile for context, plus a second connector for the warehouse):
- The customer would set up two connectors and two sign-ins.
- Nothing would tie the context to the data.
- The customer would need warehouse access to the operator's account to read anything the operator makes for them.
- The operator would no longer control everything in one place.

Decided 2026-12-18.

**The cost of one connection:** the operator's server is the one door, so it carries the most rules (Part 5). Lorefile's chat cards and review links don't reach the customer, which is right here.

---

## Part 2 · Lorefile gives context only

**What a customer space holds.** It is made from the operator's shared base (Part 4) and holds:
- **Sources:** the customer's share (`globex_share`), with `kind:` set to the operator's warehouse (`snowflake` here) and its location keys. Also any of the operator's own tools the customer may use, as `kind: mcp` or `kind: api` sources.
- **Bindings:** which view holds each entity's rows.
- **Metrics:** with their `basis` and caveats. In the agency's pack these are `modelled`, `experimental` and `attributed`, with the caveat "never add them".
- **Known questions:** each with its SQL against the share, and who checked it.
- **What isn't there:** a source with `status: planned` ("store sales feed, not connected"), and open decisions.
- **Guardrails:** the agency's pack, for example, refuses profit without a signed-off margin.

**One set of views for the operator and the customer.** The customer space's sources and checked SQL name the views in the customer's share, and the operator's own people use the same views for that customer. So "exactly as the operator sees it" is literally true, and a recipe Priya checked runs unchanged for Rosa's AI.

**The customer reads `main`.** A key reads what is published. An analyst's half-done edit stays on their own branch until Publish.

**Private definitions are the operator's notes.** Notes like "Globex pays late", or a source the customer must not know about, are marked private (`set_private`). A customer key never reads them, in this space or in a base.

---

## Part 3 · Missing in Lorefile: the customer key, made and revoked by API

### 3.1 A customer key

A customer key is a new kind of named token with fixed limits. Nobody can loosen them, by API or on the page.

| | A customer key |
|---|---|
| Level | read: no propose tool, never writes |
| Spaces | exactly one |
| Private definitions | never (`include_private` is answered without them) |
| Tools | `summary`, `can_answer`, `describe`, `search`, `list`, `where_is`, `constraints_for`, `validate`, `neighbors`, `releases`, or fewer of them. Never `query`, `tables` or `instances` (Lorefile's own row tools), `needs_you` (the operator's to-do list), or a save. |
| Its answers | never name Lorefile, and carry no link to Lorefile's page (3.4) |
| Where it may not go | a space marked internal, or a space that builds on one (Part 4) |
| Seat | none |

```bash
lorefile token add globex --customer customer-globex          # on the command line, too
```

```rust
let key = tokens.add("globex", &TokenSpec::customer("customer-globex"))?;   // in the library
```

`tokens.json` is written as a new version once it holds a customer key or a key-making key. An older Lorefile then turns every named token off, rather than reading a customer key without its limits. That repeats decision 5 of the access-per-space spec (#78).

### 3.2 The key-making key, and `/api/keys`

**Before.** The operator's onboarding code can't make a key. It would need a shell on Lorefile's machine, or a person clicking on a page.

**After.**

```
$ lorefile token add acme-onboarding --makes-keys          (or on the page: Settings › Connections, the owner only)
lft_…   (shown once)
Note: this key can make, list, show and revoke customer keys, for every space that isn't internal.
      It can't read any space itself.
```

```
POST /api/keys                     Bearer <key-making key>
  {"name": "globex", "space": "customer-globex"}                        "tools": [...] to narrow, optional
→ 200 {"name": "globex", "space": "customer-globex", "key": "lft_…",       the key, only here, once
       "tools": [...], "sees": { …the preview of 3.3… }, "warnings": [ … ]}
→ 404 no space named 'customer-globx'                  (also for a space the key-making key may not reach)
→ 409 a key named globex exists
→ 409 customer-globex builds on a space marked internal: a customer key can't read it     the owner is told which:
                                                       "customer-globex builds on acme, which is internal"

GET  /api/keys                     every customer key: name, space, tools, made by, made at, last used. Never a key
GET  /api/keys/globex              what it sees now (3.3)
POST /api/keys/preview             {"space": …, "tools": …}: what a key would see, making nothing
POST /api/keys/globex/revoke       → 200; the key's next call is 401
```

The page's part, built in 0.4.30 for an owner with no command line (an app that runs Lorefile on a host without one): the owner alone, with the page's cookie and write header, never a bearer, a key-making key's own included.

```
POST /api/keys/makers              {"name": "acme-onboarding"}, optional "spaces": [...]  → the key, once
POST /api/keys/makers/acme-onboarding/revoke                                              → 200; its next call is 401
GET  /api/keys                     gains "makers" for the owner: name, spaces, made at, last used. Never a key
```

- **The key-making key can do only this.** It is refused on `/mcp`, on the page and on every other `/api/` route. It can make nothing but a customer key, so it can't make a key that writes, reads private definitions, or opens two spaces.
- **Its own reach.** Like any token (access per space, #78), it may be given `--space` ids, and then it makes keys for those spaces only. With none, it makes keys for every space that isn't internal (Part 4).
- **The one exception to "a bearer never writes."** The 0.3.6 review's M5 refused every page write that carries a bearer token, so that an AI holding its token can never accept a change. `/api/keys` takes a bearer, but only a key-making key's, and a key-making key is not an AI's: it can't propose, accept or read. Every other route keeps M5 as it is.
- **The owner** can do the same from the page (Settings › Connections › Customer keys), and from the command line.
- **Every make and revoke** is a line in the team log (who, when, which key, which space) and, through a running server, an event: `key_made` or `key_revoked`, and for a key-making key (0.4.30) `key_maker_made` or `key_maker_revoked`.
- **Revoking the key-making key** doesn't revoke the customer keys it made, so changing the operator's onboarding secret never cuts a customer off.

### 3.3 What would this key see?

**Before.** Dana makes Globex's key and hopes. To find out what it reads, she has to call it herself, tool by tool.

**After.** Every make answers with it (`sees`). So do `GET /api/keys/<name>`, `POST /api/keys/preview`, `lorefile token preview <name>` and the page.

```
globex would see                                                              (made by acme-onboarding)
  Reads        customer-globex (Globex) · read only · 10 tools · no private definitions · never says "Lorefile"
  Opens        14 entities · 6 metrics · 2 sources · 12 guardrails · 2 actions · 31 words
               8 known questions: 5 checked, 1 check lapsed, 2 accepted
               22 decisions, 14 of them with a link to where they were decided (slack, gmail)
  Sources      globex_share   snowflake   ACME_DB.GLOBEX_SHARE
               measurement    mcp         server: measurement
  From bases   customer-base (the key can't open it; it reads what customer-globex gets from it):
               9 entities · 5 metrics · 12 guardrails · 1 source · areas: Client settings, Modelling inputs
  Left out     private: 4 here, 6 in customer-base (counted, never named)
  Names        Dana, Lee, Priya Shah (owners, deciders, checkers)
```

- **How it is worked out:** it asks, as that key, the calls an AI would make (`summary`, `list` for each kind, `describe` for each source), through the same reach and the same private filter. Then it counts. There is no second copy of the rules, so it can't show less than the key really gets.
- **It never shows** a private definition's name (only the count), or a row.

### 3.4 Answers that never name Lorefile

**Before.** The operator forwards `can_answer` to the customer's AI, and its answer ends "Lorefile keeps this recipe. It never runs it." The customer now knows about Lorefile, against Vinay's decision. The operator could rewrite the sentences on the way, but about 30 of them change from release to release.

**After.** For a customer key, every sentence Lorefile writes has a form without its name, and links to its page are left out:

| Where | Today | To a customer key |
|---|---|---|
| `can_answer` | "Lorefile keeps this recipe. It never runs it." | "This recipe is kept with the definitions; it is never run here." |
| `where_is`, described | "Lorefile does not fetch the rows; use your own tools." | "These definitions don't fetch rows: use the tools that run queries." |
| Instructions | "This Lorefile server holds the ontology space 'customer-globex'." | "These are the definitions for customer-globex." |
| Any answer's link to the page | "Open it in Lorefile: https://…" | left out |

Tool names (`can_answer`, `where_is`) stay as they are, because they don't name anyone. What the space's own people wrote, such as descriptions, caveats, entity names, table names and recipes, is sent as written, even where it names Lorefile: rewriting it broke names (`LorefileSync` became one `describe` couldn't find) and SQL (`from lorefile.orders`), so the operator changes such words in the space if a customer mustn't read them. (Built this way after the 0.4.29 reviews: the space's own texts that name Lorefile are kept aside, and only Lorefile's own words lose the name; a tool's answer is read as JSON, so nothing taken out breaks its quoting.)

---

## Part 4 · Missing in Lorefile: internal spaces, and the base warning

Access decision 6 says that whoever reads a space reads what it gets from its base, even without opening the base. That is right for the operator's own people. For a customer key it means the base must be something every customer may read.

```
WORKSPACE acme

  acme                 Acme's own business: retainers, fees, staffing.   INTERNAL: never given to a key
  customer-base        How Acme works for every customer: for an agency, the agency-client-starter
                       pack, Acme's study tools, standard caveats.        Every customer may read all of it.
  customer-globex      uses: [{ space: customer-base }]                   Globex's customer key
  customer-northwind   uses: [{ space: customer-base }]                   Northwind's customer key
```

The other kinds of business have the same layout. For a software company, `acme` holds pricing and account health, and `customer-base` holds the product's data model. For a franchisor, `acme` holds royalty terms, and `customer-base` holds the brand's standards.

### 4.1 Internal: never given to a key

The owner marks a space internal, in one of three ways: Settings › Workspace › Spaces on the page, `lorefile space internal acme`, or `Workspace::set_internal` in the library.

- **No customer key can be made for an internal space, or for a space that builds on one,** directly or through another base. The page, the command line and `/api/keys` all refuse, with the sentence in 3.2.
- **A key whose space later comes to build on an internal space is paused.** Say an Editor publishes `uses: [{ space: acme }]` into `customer-globex`. Globex's key then answers 403 to every call, saying why, until that changes. The Publish card says so first: "2 customer keys read customer-globex. This change would pause them: it builds on acme, which is internal."
- **The mark is kept in the workspace's list of spaces** (`.lorefile/spaces.json`, beside who opens what), never in a space's YAML. It only makes things stricter, as decision 15 allows. A space's own people can't unmark it: only the workspace's owner can.
- **People are not affected.** The mark is about keys. An analyst still reads a base through their space, as decision 6 says.

### 4.2 The base warning

A key may read a base that isn't marked internal. Lorefile says so wherever the key is made, and never refuses:

```
POST /api/keys {"name": "globex", "space": "customer-globex"}
→ "warnings": [{ "kind": "reads_base", "base": "customer-base",
     "says": "customer-globex builds on customer-base, which this key can't open. Through customer-globex it reads
              36 of customer-base's definitions: areas Client settings, Modelling inputs · 9 entities · 5 metrics
              · 12 guardrails. 6 private ones stay hidden. If any of these must not reach a customer, mark them
              private, or mark customer-base internal." }]
```

The same lines appear in three other places:
- in the preview (3.3);
- on the page's form that makes a key;
- on Settings › Team, when a person is given a space without its base: "Priya will also read 36 definitions from customer-base, through customer-globex."

Two more rules:
- **It is not a `validate` warning.** Validate checks the ontology, and who holds a key must never change what a check says.
- **The operator's code can refuse to go on** when `warnings` names a base it doesn't expect. The operator notes say to.

---

## Part 5 · Data: the operator's server and its warehouse

Lorefile is not involved in this part. It never reads a row and never holds a warehouse login. The part is here because the whole design only holds if this is right. It is the operator's guidance, the same for any warehouse. The operator notes (`client-data-operator-notes.md` in the shared notes folder) carry the setup steps and the tests.

**The nine rules:**
1. **The customer comes from the customer's key for the operator's server, never from the AI.** No tool takes a `customer`, `account`, `project`, `database` or `schema` argument.
2. **One warehouse login per customer.** It can read the customer's share and run queries, and nothing else: no other schema and no write role. The AI writes SQL, and only the warehouse's own permissions can stop that SQL from reaching another customer.
3. **The share holds views only.** They are views over the operator's copy of the customer's data, over the operator's own results for that customer (filtered to that customer where one table holds every customer), and over tables in the customer's own warehouse, where the operator reads them.
4. **Known questions first.** `run_known_question` fetches the question from Lorefile with the customer key. It takes the SQL from there, never from the AI. It passes each `{{param}}` as the warehouse's own query parameter, never as pasted text.
5. **Free SQL is allowed, and labelled.** `run_sql` checks a query first (a dry run, or `EXPLAIN`) and refuses one over the cap. It returns at most 500 rows and says "Not a checked answer".
6. **Caps:** a limit per query, a limit per customer per day, and a tag on every query that names the customer.
7. **The operator's own tools** answer only for the customer the key names.
8. **The Lorefile key and Lorefile's errors stay inside.** A 401, 403 or 404 from Lorefile becomes the operator's own sentence ("Globex's definitions are unavailable right now"), never Lorefile's text or address.
9. **A log, without rows:** each question, Lorefile's verdict, and which tool ran. Each "can't be answered yet" is a known question still to write.

**The same rules in four warehouses.** These are examples. Check the warehouse's own documentation before relying on any of them.

| Rule | BigQuery | Snowflake | Databricks | Postgres |
|---|---|---|---|---|
| 2 · one login per customer | a service account | a role, and a user with a key pair | a service principal | a role |
| 3 · reads only the share | a dataset of authorized views, Data Viewer on that dataset only, and Job User to run queries | a schema of secure views, `SELECT` on that schema only, and usage on one warehouse | a schema of views in Unity Catalog, `SELECT` on that schema only | a schema of views, `SELECT` on that schema only (a view reads its tables with its owner's rights). Row-level security keyed on the login also works. |
| 4 · query parameters | `@name` | bind variables | named parameters (`:name`) | `$1`, `$2` |
| 5 · checked first | a dry run | `EXPLAIN` | `EXPLAIN` | `EXPLAIN` |
| 6 · limit per query | the most bytes a query may bill | a statement timeout on the user | a statement timeout (`STATEMENT_TIMEOUT`) | `statement_timeout` on the role |
| 6 · limit per day | a daily quota per user | a resource monitor on the customer's warehouse | a SQL warehouse per customer, with its own limits | the operator's own count (a connection limit on the role caps how many run at once) |
| 6 · tag | job labels | `QUERY_TAG` | the service principal itself, in the query history | `application_name` |

- **One database per customer** (common in software products) is the same thing in another form: the customer's login is that database's read-only login, and rules 1 to 9 stand.
- **Rows in the customer's own warehouse.** Some operators read data the customer keeps in their own account, as an agency reads a client's project or a data provider shares into a subscriber's account. The operator's login for that customer reads it there, and the share's views may point at it. The customer gives that login read access to those tables. It is their own data.
- **A view's SQL may be visible to the customer.** Keep the table names inside views to ones the operator doesn't mind showing.

---

## Part 6 · Missing in the hosted app

**Today the app can't make a key, by API or at all** (see "What is true today"). With the customer key living in Lorefile's own token list (decision 12), the app's part is small:

1. **Let customer keys through.** On `/_app/w/<ws>/mcp`, a bearer that isn't the agent token or an OAuth token goes to that workspace's Lorefile unchanged, with no caller header. Lorefile checks it against the workspace's own token list (`serve::caller`), which the bucket keeps once per workspace. Only a customer key gets through. Any other key that names nobody gets 401, as today.
2. **A server door for `/api/keys`.** `/_app/w/<ws>/api/keys…` with a bearer goes to that workspace's Lorefile `/api/keys…`. There is no cookie path and no `x-lf` header. It is the only `/_app/` write a server can make.
3. **The page.** Connect AI shows the customer keys (from Lorefile's `GET /api/keys`), with what each one sees and a Revoke button. The owner makes and revokes the key-making key there. Settings shows the "internal" mark on each space.
4. **No seat.** A key is not a member: `seat_count` and Stripe don't change.
5. **Order:** after the app moves onto the release that carries Parts 3 and 4. A workspace of several spaces is already there (0.4.27).

The app notes (`client-data-app-notes.md`) carry the details and the tests.

---

## Part 7 · Decisions

All seventeen are decided.

1. **One connection or two.** **Decided (Vinay, 2026-12-18): one.** The customer connects only to the operator's server, with its own key for it. Two connections (Lorefile, plus a second connector for the warehouse) are rejected: two setups for the customer, and the operator no longer controls everything in one place.

2. **How the operator's server reads Lorefile.** **Decided (Vinay, 2026-12-18): server to server, with one read-only key per customer for that customer's one space, kept in the operator's own database.** The customer never sees the key, or Lorefile. This spec reads that as over Lorefile's MCP, with the key, the same way on www.lorefile.dev and on the operator's own server.
   - Not chosen: running Lorefile inside the operator's server with the Node or Python package. On www.lorefile.dev the files live in a bucket, so the package has nothing to load, and there is no key to revoke.

3. **What a customer key may do.** **Decided (Vinay, 2026-12-20): as recommended.**
   - **Chosen:** a new kind of key with fixed limits. It reads one space, never private definitions, with ten tools at most (`summary`, `can_answer`, `describe`, `search`, `list`, `where_is`, `constraints_for`, `validate`, `neighbors`, `releases`), and never names Lorefile.
   - **Alternative:** an ordinary named token, given `--level read --space … --tools …` each time.
   - **Reason:** one wrong flag in an onboarding script would give a customer private definitions or a second space. A kind that can't be widened can't be got wrong. `needs_you` is the operator's to-do list, and the row tools have nothing to read in a warehouse.

4. **Making keys by API: with what credential.** **Decided (Vinay, 2026-12-20): as recommended.**
   - **Chosen:** a key-making key, made by the owner. It can only make, list, show and revoke customer keys, and can't read a space itself.
   - **Alternative:** let the owner's login token or the workspace's agent token call `/api/keys`.
   - **Reason:** the operator's onboarding code is one more place a secret can leak from. A leaked key-making key makes read-only keys and never reaches an internal space. A leaked login token is the whole workspace.

5. **What the key-making key may reach.** **Decided (Vinay, 2026-12-20): as recommended.**
   - **Chosen:** every space that isn't internal, unless it is given its own `--space` list.
   - **Alternative:** only the spaces listed on it, with each new customer space added by the owner.
   - **Reason:** a new customer should be onboarded by the operator's code alone, and the internal mark (decision 10) already keeps the operator's own business out of reach.

6. **The one exception to "a bearer never writes."** **Decided (Vinay, 2026-12-20): as recommended.**
   - **Chosen:** `/api/keys` takes a key-making key as a bearer. Every other page write keeps refusing bearers (the 0.3.6 review's M5).
   - **Alternative:** no exception, so keys are made only by a person, on the page or on the command line.
   - **Reason:** Vinay asked for keys by API. M5 exists so that an AI holding its token can't accept a change, and a key-making key is not an AI's: it can't propose, accept or read.

7. **Answers that never name Lorefile.** **Decided (Vinay, 2026-12-20): as recommended.**
   - **Chosen:** for a customer key, Lorefile writes each of its sentences without its own name and leaves out links to its page.
   - **Alternative:** the operator rewrites Lorefile's sentences on the way.
   - **Reason:** Vinay decided the customer never knows Lorefile is there. About 30 sentences mention it, and they change between releases. Only Lorefile can keep that promise in every release.

8. **Where the customer comes from.** **Decided (Vinay, 2026-12-20): as recommended.**
   - **Chosen:** from the customer's key for the operator's server, only. No tool has a `customer` argument.
   - **Alternative:** a `customer` argument that the server checks against the key.
   - **Reason:** an AI can be talked into passing anything. An argument that doesn't exist needs no check, and so can't fail one.

9. **How SQL is kept to one customer.** **Decided (Vinay, 2026-12-20): as recommended.** This is the operator's guidance, for any warehouse (Part 5).
   - **Chosen:** one warehouse login per customer, which can read only that customer's share: a BigQuery service account, a Snowflake role, a Databricks service principal or a Postgres role. Row-level security keyed on that login is the same rule in another form.
   - **Alternative:** one login for every customer, with the operator's code adding the customer filter to each query.
   - **Reason:** the customer's AI writes its own SQL. Only the warehouse's own permissions stop a query that names another customer's table.

10. **What a customer space builds on, and the internal mark.** **Decided (Vinay, 2026-12-20): as recommended.**
    - **Chosen:** the operator's own business lives in its own space (`acme`), marked internal. Customers read a separate base, `customer-base`. A customer key can't be made for a space that is internal or builds on one, and a key whose space comes to build on one is paused.
    - **Alternative:** customer spaces may build on the operator's own space, with its internal definitions marked private, and a warning only.
    - **Reason:** access decision 6 makes a base readable through the spaces built on it. With the alternative, one forgotten private mark is a leak. So is one Editor's `uses:` change, published months after the key was made. The mark only makes things stricter, and it lives beside the lists, never in a space's files.

11. **The base warning, for bases that aren't internal.** **Decided (Vinay, 2026-12-20): as recommended.**
    - **Chosen:** a note wherever a key or a person is given a space that builds on one they can't open. It has counts and area names, never blocks, and is not a `validate` warning.
    - **Alternative:** refuse until confirmed.
    - **Reason:** `customer-base` is meant to be read, and a key per customer is the normal case. A team list must never change what a check says.

12. **Where customer keys live in the hosted app.** **Decided (Vinay, 2026-12-20): as recommended.**
    - **Chosen:** in Lorefile's own token list, kept with the workspace in the bucket. The app lets customer keys through on `/mcp`, and lets the key-making key through to `/api/keys`.
    - **Alternative:** the app keeps its own keys in Firestore, with its own API.
    - **Reason:** one API and one set of rules, the same on www.lorefile.dev and on a server the operator runs, so the operator's code is the same against both. The preview, the internal mark and revoking live in one place, and the app adds routing, not a second key system.
    - **The cost:** the app's door lets through one kind of bearer it didn't check itself. Lorefile checks it, as it does on any server.

13. **Known questions, and free SQL.** **Decided (Vinay, 2026-12-20): as recommended.**
    - **Chosen:** both. `can_answer` comes first, and a known question runs with the SQL fetched from Lorefile. Free SQL runs too, labelled "not a checked answer", within the caps.
    - **Alternative:** known questions only.
    - **Reason:** the customer should explore as the operator's own people do. The label keeps checked and unchecked answers apart.

14. **Which tables the customer space names.** **Decided (Vinay, 2026-12-20): as recommended.** This is the operator's guidance, for any warehouse.
    - **Chosen:** the views in the customer's share (a schema, or in BigQuery a dataset), which the operator's own people also use for that customer.
    - **Alternative:** the operator's internal tables, with the operator's server rewriting names on the way.
    - **Reason:** "exactly as the operator sees it" then holds by construction, and a checked recipe runs unchanged in any warehouse.

15. **Who pays for queries.** **Decided (Vinay, 2026-12-20): as recommended.** This is the operator's guidance, for any warehouse.
    - **Chosen:** queries run in the operator's own warehouse account, with a limit per query, a limit per customer per day, and a tag naming the customer (Part 5 shows each in four warehouses).
    - **Alternative:** queries run in the customer's own account, so the customer pays.
    - **Reason:** not every customer has a warehouse, one bill is simpler, and the caps bound it. An operator whose customers all bring their own warehouse, such as a data provider sharing into each subscriber's account, may run there instead. The rules stay the same.

16. **People's names and decision links.** **Decided (Vinay, 2026-12-20): as recommended.**
    - **Chosen:** a customer key reads them as today: owners, who decided, who checked, and links to where a decision was made. The preview counts them, and private hides any that must not go out. Links to Lorefile's own page are always left out (decision 7).
    - **Alternative:** a customer key also leaves out people and links.
    - **Reason:** "Checked by Priya Shah" is what makes a checked answer worth trusting, and the customer often works with that person. A link into the operator's internal chat is a decision to mark private, and the preview shows how many there are.

17. **When.** **Decided (Vinay, 2026-12-20): as recommended, in the open-source release after 0.4.28.**
    - **Chosen:** Lorefile's pieces (Parts 3 and 4) go in the open-source release after 0.4.28. The app's part comes after the app moves onto that release. Meanwhile an operator can build its server and warehouse setup against a Lorefile it runs itself, with today's read-only `--space` token as a stand-in.
    - **Alternative:** add Lorefile's pieces to 0.4.28.
    - **Reason:** 0.4.28 is being tagged now and carries only the Entities fold. Adding to it would reopen its reviews.

---

## Tests

**Lorefile** (`tests/tokens.rs`, a new `tests/keys_http.rs`, `tests/mcp_http.rs`, `tests/host.rs`). They run on a workspace of `acme` (internal), `customer-base`, `customer-globex` and `customer-northwind`.
1. **The key-making key** makes `globex` through `POST /api/keys`. The answer holds the key once, `sees`, and the `customer-base` warning. `GET /api/keys` lists it without the key.
2. **The key-making key does nothing else:** `/mcp`, `GET /api/spaces`, `POST /api/tokens` and a page edit are all refused. A bearer on any other write is still refused (M5).
3. **A customer key can't be widened:** a request for `query`, `needs_you`, `propose_patch`, two spaces, or private is refused, and so is the same request on `token add --customer`.
4. **Internal:** a key for `acme` is refused, and so is one for a space that builds on `acme`, directly or through another base. Publishing `uses: [{ space: acme }]` into `customer-globex` pauses Globex's key (403, with why), and the Publish card says so first. Unmarking brings it back.
5. **The canary:** none of these four words appears in any answer to Globex's key, or in its preview. Their counts do appear.
   - a word only in `customer-northwind`;
   - a word only in `acme`;
   - a private word in `customer-globex`;
   - a private word in `customer-base`.
6. **No name:** no answer, description or instruction to a customer key contains "Lorefile" (outside the space's own text) or a link to the server's page. A space's own text that names Lorefile reaches the key as written.
7. **The preview is the truth:** for each kind, the names the preview counts are exactly what `list` gives that key.
8. **Revoke:**
   - the next call with the key is 401;
   - a key-making key with a `--space` list gets 404 for another space;
   - revoking the key-making key leaves the keys it made working.
9. **An older Lorefile:** with a customer key in `tokens.json`, it turns every named token off.
10. **In a host on a bucket:** a customer key in the workspace's token list answers on `/mcp` when `identify` names nobody. A revoke on one server holds on another within seconds.
11. **Any warehouse kind:** a customer space whose share is a `bigquery`, `snowflake`, `databricks` or `postgres` source gives the same preview and the same answers to its key. Only the source's kind and location keys differ.

**The app and the operator:** their tests are in their notes.

## Docs

- README, "One token per tool": customer keys, the key-making key, `/api/keys`, and "What it sees".
- README, "Who opens which space": a base is read through the spaces built on it; internal spaces.
- STABILITY.md: all experimental:
  - `token add --customer`, `--makes-keys`, `token preview`, `space internal`, `/api/keys`;
  - `TokenSpec::customer`, `Tokens::preview`, `Workspace::set_internal`.
- A short guide, "Give your customers' AI your context, server to server", with Parts 1 to 5 in brief. It has the table of four kinds of business and the table of four warehouses.

## Build steps (Lorefile)

1. **The customer key:** `TokenSpec::customer`, `token add --customer`, the fixed limits, the new `tokens.json` version. Tests 3 and 9.
2. **Answers without Lorefile's name for a customer key:** one list of the sentences, each with its plain form, and no page links. Test 6.
3. **Internal spaces:** the mark in `spaces.json`, the refusals, the pause and the Publish card line. Test 4.
4. **The preview and the base warning** (`Tokens::preview`, `token preview`). Tests 5, 7 and 11.
5. **The key-making key and `/api/keys`,** with the log lines and events. Tests 1, 2 and 8.
6. **The page:**
   - customer keys and the key-making key on Settings › Connections;
   - the internal mark on Settings › Workspace › Spaces;
   - the base line on Settings › Team.
7. **A host on a bucket:** test 10.
8. **Docs.**

## Not in this spec

- The operator's server and its warehouse setup (in the operator notes), and the app's code (in the app notes).
- Making a customer space by API. Today a person makes it from `customer-base`; doing it by API can follow.
- Starting packs for the other kinds of business (a software company's accounts, a franchisor's stores, a data provider's subscribers). The mechanism needs none, and `agency-client-starter` is one example base.
- A "guest" member who signs in to the page without seeing team names or private notes (set aside on 18 Dec).
- A customer's AI that saves to Lorefile. A customer key only reads.
- Lorefile reading a warehouse. It never will: the operator's server runs every query.
- Finer limits for a key inside a space: see "Later: finer than a space" in the access spec.
