# Spec: Other MCPs as sources: how to reach them, recipes in steps, and when they change

Written 2026-12-24 for Vinay to decide on. **Status: Decided 2026-12-24 by Vinay: every recommended answer accepted ("Yes, as recommended"). Not built; ships in 0.4.37.**

**As built (0.4.37, after the release reviews):**
- `learn_tools` keeps names, argument names and the read-only hint only. Descriptions are taken and never kept (not cut at 200), so what one AI read from another server never reaches another AI (Part 4, Tests).
- A changing tool is ruled by an **action** that `does` a function whose `runs` (or a step) names it: actions have no `runs` of their own, and a function alone is not the rule (Part 5, decision 13).
- A list is kept only for an MCP source on main, and a list sent in a shared base reaches every space built on it.
- `add_source` / `set_source_info`'s new fields are marked experimental in `stability/mcp.txt` (Tests, "Unchanged").

**Base:** `main` at `2cc96cf` (0.4.36).

**Builds on:** [ARCHITECTURE.md §17, "any MCP is a source"](../ARCHITECTURE.md), [known questions](2026-12-16-known-questions.md), [what AIs read, and "This answer is wrong"](2026-12-16-usage-and-flags.md), [a customer queries their own data](2026-12-19-client-data-with-context.md) (customer keys, internal spaces), [websites as a source](2026-12-02-format-4-agent-features.md) (Step B).

**In one line:** A business's answers often live in another system that has its own MCP: a platform's runs, a document database, a CRM. Lorefile already lets a space say "this lives on that MCP; call this tool". This spec adds four things:
- how a person connects to that MCP,
- recipes of several calls that a small model can follow,
- a way to notice when that MCP changes,
- a nudge when that MCP can change things and no rule says when.

**Standing rules, unchanged:**
- Lorefile keeps the map and the rules. It never calls another MCP, never holds a login or a token, and never fetches a row. The AI makes every call with its own sign-in.
- People decide. An AI's save waits for a person, as it does now. What an AI only observes (a server's tool list) decides nothing, so it isn't a save.
- Format 5 stays frozen. An MCP source's new settings sit in its open `config` map, as a website's do (no new key). Steps in a known question sit under the preview `known-questions@1`, whose shape may still change before 0.5.

---

## The case, in general

Acme sells a forecasting platform. Each of its customers (Globex, Initech) has studies that Acme's platform runs. The platform has its own MCP, `acme-platform`, with tools such as `list_studies`, `get_study` and `get_diagnostics`. Behind it, Acme keeps the studies in a document database. Acme's team keeps its definitions in Lorefile: one internal space `acme` and one space per customer (`client-globex`) that builds on a shared base.

Someone on Acme's team asks their AI: "Did Globex's latest study finish, and can we trust it?"

The same shape fits any business whose answers live behind another MCP:
- a retailer whose orders are in Shopify,
- a sales team whose deals are in a CRM,
- a support team whose tickets are in a help desk.

Lorefile stays general: nothing here is specific to forecasting or to Acme.

---

## The idea in one picture

```
TODAY                                              AFTER

"Did Globex's latest study finish?"                "Did Globex's latest study finish?"

AI   summary, describe(Study)                      AI   can_answer("Did Globex's latest study finish?")
Lore Study: milestones typed in by hand            Lore KNOWN QUESTION · checked by Priya Shah
     ("readout targeted 28 Dec"), no source             Steps, on the `acme-platform` MCP:
AI   "0 runs recorded"  ← wrong: a study                1. list_studies {customer: "globex"}
     finished on 21 Dec                                 2. get_study {study_id: from step 1, newest}
                                                        3. get_diagnostics {study_id: same}
     A big model may open the platform in a          You don't have `acme-platform`? Connect it at
     browser and find it. A small model can't.       https://mcp.acme.example, signed in as yourself.
                                                   AI   calls the three tools with its own sign-in
                                                        "Finished 21 Dec. R² 0.57; the 8-week accuracy
                                                         check didn't finish, so don't plan budgets on it."
```

And when the platform changes:

```
TODAY                                              AFTER
Acme renames get_study → get_study_v2.             An AI that has acme-platform connected sends its
Every recipe that names get_study fails, and       tool list (learn_tools). Needs you:
nobody knows until an answer breaks.               "acme-platform no longer lists `get_study`:
                                                    2 recipes name it · seen by Sam, today"
```

---

## What is true today

I read the code on `main` (2cc96cf):

- **An MCP source:** `sources/*.yaml` with `kind: mcp` and `server:` (`src/schema.rs`, `SourceDef`). `server` is "the MCP server name as the agent has it configured", masked when it looks like an address with a login (`sources::masked`). There is nowhere to say how to connect to it.
- **An entity bound to it:** `source: { connection, tool, params }` (`TypeSource`). `where_is` answers with the exact call: "Call tool `X` on the `Y` MCP server with params {…}; that server returns the rows, this ontology says what they mean." It also sets `readable_here: false` (`src/data.rs`).
- **An action that runs on it:** `runs: { kind: mcp, server, tool, args }`, or `steps:` of several calls (`Runs`, `RunStep`). It also has `writes_back:`.
- **A known question** (preview `known-questions@1`): `run: { connection, sql | tool, params }`, one call only (`src/questions.rs`). `can_answer` finds it.
- **Websites as a source** keep `url`, `account`, `pages` and `notes` in the source's open `config` map (`src/site.rs`): no new key. Anything that looks like a login or a secret is hidden, with W130.
- **Things a person must look at** go to Needs you, e.g. flags ("This answer is wrong") and usage notes kept beside the history in `.lorefile/`. Neither adds a key to the YAML.
- **Customers:** a customer key reads one space and its bases, never an internal space (0.4.29). An operator's own MCP is the customer's only door (decided 2026-12-18).

---

## My review: what is missing

1. **No way to say how to connect.** A recipe names `acme-platform`, but an AI that doesn't have it connected can't tell the person where to connect it, or whether to sign in as themselves.
2. **One call per known question.** Real answers often take two or three calls (list, then get, then check). A big model works the chain out alone; a small one stops after the first call.
3. **No sign that the other MCP changed.** Lorefile has `learn_schema` for a warehouse's tables, but nothing for an MCP's tools.
4. **Changing tools nobody governs.** If an MCP's tool can change things (`update_study`) and no action in the space says when it may be used, nobody is told.
5. **Facts typed in that belong to the other system.** The case above went wrong because a space held a study's status ("readout targeted 28 Dec", "0 runs recorded") as if it were a definition. That's data: it changes every time the platform runs. The guidance should say to bind such facts to their source, not copy them.
6. **Document databases** (MongoDB, Firestore, DynamoDB) can be declared as a source kind, but `where_is` gives them no recipe in their own terms (a collection and a filter).

---

## Part 1 · An MCP source says how to connect

Three settings on the source, read the way a website's are: plain settings at the top of the file, which the format keeps in a source's open `config` map, so no key is new:

```yaml
# sources/acme-platform.yaml
connection: acme-platform
kind: mcp
server: acme-platform
description: Acme's platform: each customer's studies, their versions and checks.
owner: Platform team
authority: system_of_record
url: https://mcp.acme.example            # where a person connects it
sign_in: each_person                      # each_person | shared | none
connect: In your AI app add a connector with this address, then sign in with your own Acme account.
```

- **`url`**: cleaned and masked as a website's address is (no login, query or fragment). A value with a login is hidden, with W130.
- **`sign_in`**: `each_person` means each person signs in as themselves: the MCP sees who asks and can say no. `shared` means everyone uses one account. That makes the other system's own access rules and audit blind, so **W198** warns: "acme-platform is shared: everyone reads as one account, so the platform can't tell who asked". `none` is for a public server.
- **`connect`**: one line, in plain words. A line that looks like it holds a secret is hidden, with W130.
- Anything else under `config` that looks like a key or a token is hidden and warned (W130), as for websites. **Lorefile never stores a credential, even when one is offered.**

What an AI gets: `where_is`, `can_answer` and `describe` add a `connect` block to every recipe on an MCP source:

```
connect: { server: "acme-platform", url: "https://mcp.acme.example", sign_in: "each_person",
           words: "If you don't have `acme-platform`, ask the person to connect it at
                   https://mcp.acme.example and sign in as themselves. Don't use another person's login." }
```

A customer key gets this block only for a source in a space it reads. An internal space's sources never reach it, as now.

## Part 2 · Point, don't copy

A space says where a fact lives and how to read it. It doesn't keep the fact. Two changes:

- **Guidance.** The AI's instructions and the save answer gain one line: "A fact that changes each time another system runs (a run's status, a result, a date it finished) belongs to that system: bind the entity to it (`source:` with its `tool`), and don't write the fact into a description or a decision." `propose_*` answers repeat it when a save writes a description with such a fact in it, and the save still goes ahead.
- **A known shape.** The docs show an entity bound to an MCP, with the ids that find a customer's rows kept as `params` (`{customer: "globex"}`). Those ids are definitions: they don't change when a study runs.

No check's verdict changes. Telling a run's status apart from a definition needs judgement, so this is guidance, not a warning.

## Part 3 · Known questions with steps

A known question's `run` may hold `steps`: up to 6 calls, in order, each on an MCP source, the way an action's `runs.steps` does. This is under the preview `known-questions@1`.

```yaml
# logic/questions.yaml
questions:
  - question: latest_study_and_trust
    asks: Did a customer's latest study finish, and can we trust it?
    params: { customer: "the customer's id on the platform, e.g. globex" }
    run:
      connection: acme-platform
      steps:
        - tool: list_studies
          params: { customer: "{{customer}}" }
          keep: the newest study's study_id
        - tool: get_study
          params: { study_id: from step 1 }
        - tool: get_diagnostics
          params: { study_id: from step 1 }
    answer: Say when it finished, its fit (R², MAPE), and whether its accuracy check passed. If the check didn't pass, say it isn't ready for planning.
    uses: [Study]
    owner: Priya Shah
```

- **Values pass between steps in words** (`keep:`, `from step 1`), never in a template language. Lorefile runs none of it; the AI reads and follows it.
- A step may name another MCP source (`connection:` on the step). Every source a step names must exist, and must name a `tool` (E008 and E012, as for a binding).
- `can_answer` and `describe` give the steps numbered, each with its `connect` block (Part 1).
- The fingerprint that makes a check lapse (from the known-questions spec) covers every step. Changing a step makes the question need checking again.

## Part 4 · The other MCP's tools, as an AI saw them

A new MCP tool, **`learn_tools`** (experimental; not in the core list):

```
learn_tools { connection: "acme-platform",
              tools: [ { name: "list_studies", args: ["customer"], read_only: true },
                       { name: "get_study", args: ["study_id"], read_only: true },
                       { name: "update_study", args: ["study_id", "notes"], read_only: false } ] }
```

- The AI sends what its own connection lists: names, argument names, and the server's read-only hint when there is one. It sends no descriptions longer than 200 characters, and no rows.
- **It isn't a save.** A tool list decides nothing, so it's kept beside the history in `.lorefile/` as "seen", with who sent it and when, the way usage notes are. No person needs to accept it, and the YAML doesn't change.
- Who may send it: a key that may save to this space. A customer key or a read-only key may not. The newest list from each person is kept; the page shows whose list it is.
- **Drift goes to Needs you, not to `validate`.** `validate` reads only the files, so its verdict stays the same on every machine. Needs you gains a group "Another MCP changed":
  - "acme-platform no longer lists `get_study`: 2 recipes name it (known question latest_study_and_trust, entity Study) · seen by Sam, today"
  - "acme-platform's `list_studies` no longer takes `customer`: 1 recipe passes it"
- `where_is` and `can_answer` add a note to a recipe that names a tool missing from the latest list: "acme-platform didn't list `get_study` when Sam's AI last looked (today). Check before you call it." The AI is told to say so to the person, not to guess another tool.
- With no list sent yet, nothing changes: recipes are given as now.

## Part 5 · A changing tool with no rule

From the same list: a tool the server marks as not read-only, and that no action in the space names (in `runs.tool` or a step), adds a Needs you item. For example: "acme-platform's `update_study` can change things, and no action here says when an AI may use it." It's one item per tool, and it goes away once an action names the tool or a person marks it "no rule needed".

What Lorefile adds is the rulebook. The action says who may use the tool, for what, and what to check first (guardrails, approvals), and the AI calls `validate` before acting, as it does now. **The other MCP is still the one that enforces**: it checks its own permissions for the person signed in, because only it can stop a write. The docs say so plainly.

## Part 6 · Document databases as a source

`kind: mongodb` (also `firestore`, `dynamodb`) with `table` read as the collection and `filter` as the match. `where_is` then answers in the database's own terms:

```
Read collection `studies` in database `platform`, matching {"customer": "globex"}, with your
document-database MCP (read-only). This ontology says what the fields mean.
```

The docs advise:
- Connect such an MCP in read-only mode, with a read-only database user, for your own team only.
- Prefer the platform's own MCP, which applies the business's rules, over the raw database. Snowflake's docs give the same advice.

## Part 7 · Front doors (nothing new to build in Lorefile)

| Who | Door | What happens |
|---|---|---|
| The business's own team | Their AI app, with Lorefile and the other MCPs connected side by side | Lorefile says where and how; the AI calls each MCP as that person |
| A customer | The business's own MCP (`acme-platform`) only | The platform fetches context from Lorefile server to server with a customer key (0.4.29); the customer never sees Lorefile |
| Anyone, through Lorefile alone, which forwards calls on to other MCPs | ✗ not in this spec | That would make Lorefile hold everyone's logins and run calls: a gateway, not a keeper. The MCP rules also forbid a server passing a client's token on. |

## Part 8 · How others do it, and what we copy

| Product | What it does | We copy | We don't copy |
|---|---|---|---|
| Databricks (Unity Catalog, Genie) | Registers outside MCP servers as governed objects; an "OAuth per user" option sends calls as each person | Declare each MCP once; each person signs in as themselves (`sign_in: each_person`) | Running the calls: Databricks owns the data, Lorefile doesn't |
| Snowflake (managed MCP, Cortex) | Permissions per tool; advises raw SQL on a separate, least-privileged server | Keep raw database access separate and read-only (Part 6) | The query engine |
| dbt (MCP, Semantic Layer) | Metrics asked for by name (`list_metrics`, `query_metrics`) | Ask by name; the recipe is kept once (known questions) | Running metric queries |
| Palantir (Ontology MCP) | Actions run under the caller's own permissions; warns that governance passes to whoever receives the data | Writes are declared actions; the target MCP enforces (Part 5) | Hosting actions |
| Microsoft Fabric IQ (Ontology MCP, preview) | Recommends a short list of allowed tools | Name the tools a recipe may use; flag changing tools with no rule | — |

Two things others found don't work, and we avoid:
- **One shared service login for everyone.** Nobody can tell who asked, and everyone sees everything; W198 warns about it.
- **Passing a person's token through to another server.** The MCP rules forbid it, and Lorefile never sees the token anyway.

Sources: [Databricks managed MCP](https://docs.databricks.com/aws/en/generative-ai/mcp/managed-mcp.html), [Databricks MCP services](https://learn.microsoft.com/azure/databricks/agents/mcp-tools/mcp-services), [Snowflake-managed MCP](https://docs.snowflake.com/en/user-guide/snowflake-cortex/cortex-agents-mcp), [dbt MCP server](https://docs.getdbt.com/blog/introducing-dbt-mcp-server), [Palantir Ontology MCP](https://palantir.com/docs/foundry/ontology-mcp/overview/), [Palantir MCP governance](https://palantir.com/docs/foundry/palantir-mcp/security/), [Fabric IQ Ontology MCP](https://learn.microsoft.com/en-us/microsoft-copilot-studio/mcp-fabric-iq-ontology), [Foundry Agent Service Fabric IQ tool](https://learn.microsoft.com/azure/foundry/agents/how-to/tools/fabric-iq), [MongoDB MCP read-only mode](https://www.mongodb.com/docs/mcp-server/configuration/enable-or-disable-features/), [MCP authorization: no token passthrough](https://workos.com/blog/mcp-authorization-failures).

---

## Part 9 · Decisions

Each has my recommendation. Vinay accepted them all as recommended on 2026-12-24.

| # | Decision | Recommended |
|---|---|---|
| 1 | Other MCPs are declared in Lorefile, never called or forwarded by it | **Yes** (the keeper rule) |
| 2 | How to connect lives in the MCP source's open `config` (`url`, `sign_in`, `connect`), not new keys | **Yes**: no format change, like websites |
| 3 | `sign_in` words: `each_person`, `shared`, `none`; absent means `each_person` in answers | **Yes** |
| 4 | W198 warns about a `shared` sign-in | **Yes**, a warning, never an error |
| 5 | Anything that looks like a secret under an MCP source's `config` is hidden, with W130 | **Yes**, as for websites |
| 6 | Every recipe on an MCP source carries a `connect` block telling the AI what to say when it lacks the server | **Yes** |
| 7 | Guidance: facts that change each time another system runs are bound, not written in (Part 2) | **Yes**, guidance only, no check |
| 8 | Known questions get `run.steps`, up to 6, under the preview | **Yes** |
| 9 | Values pass between steps in words (`keep:`, `from step 1`), never a template language | **Yes** |
| 10 | `learn_tools` keeps a server's tool list in `.lorefile/` as "seen", not as a save | **Yes** |
| 11 | Who may send `learn_tools`: keys that may save to the space; never customer or read-only keys | **Yes** |
| 12 | Drift goes to Needs you and to recipe notes, never to `validate` | **Yes**: `validate` stays the same on every machine |
| 13 | A changing tool that no action names → one Needs you item, until an action names it or a person says "no rule needed" | **Yes** |
| 14 | Document databases (`mongodb`, `firestore`, `dynamodb`) get recipes in their own terms | **Yes**, small |
| 15 | Lorefile as a gateway that forwards calls to other MCPs | **No**, not in this spec |
| 16 | Ship it as 0.4.37, with the app's "internal" tag on the workspace card already waiting on its branch | **Yes**: one release, one test run |

---

## Tests

- `tests/mcp_sources.rs` (new):
  - An MCP source with `config.url`, `sign_in` and `connect` gives a `connect` block in `where_is`, `can_answer` and `describe`.
  - An address with a login is masked; a token-looking value is hidden, with W130.
  - `shared` raises W198; `each_person` and `none` don't.
  - A customer key gets `connect` only for its own space's sources, never an internal space's.
- **Known questions:** a question with `steps` is given numbered by `can_answer`. A step naming a missing source is an error. Editing a step makes a checked question need checking again. More than 6 steps is refused.
- **`learn_tools`:** the list lands in `.lorefile/`, not in the YAML, and the history doesn't move.
  - A customer key or a read-only key is refused.
  - A renamed tool gives a Needs you item naming every recipe that uses it, plus a note in `where_is`.
  - With no list sent, answers are as today.
  - Descriptions are cut at 200 characters, and nothing that looks like a secret is kept.
- **A changing tool with no rule** gives one Needs you item. It goes away when an action names the tool, and when a person dismisses it.
- **Document databases:** `kind: mongodb` with `table` and `filter` gives the collection-and-filter recipe.
- **Unchanged:** `validate` gives the same verdict with or without a tool list, on every example and pack. `tests/format_guard.rs` passes, and `stability/mcp.txt` gains only experimental lines.

## Docs

- README: a section "Other MCPs as sources (0.4.37)", with the before/after above, in made-up names.
- The AI's instructions (`src/mcp.rs`): the connect block, the steps, `learn_tools`, and the "point, don't copy" line. `docs/tutorial.html` and `docs/index.html` are regenerated from the README (`scripts/build-tutorial.py`).
- CHANGELOG: Upgrading (nothing to do), Checks (W198 new; no verdict changes), Known issues.

## Build steps (Lorefile)

1. Read `config.url`, `sign_in` and `connect` on `kind: mcp` sources; mask and hide them as `site.rs` does; W198. Add the `connect` block to recipes.
2. Add `run.steps` to known questions (preview); `can_answer` and `describe`; the fingerprint.
3. Add the `learn_tools` tool; store its lists in `.lorefile/`; add the Needs you groups and the recipe notes.
4. Add the changing-tool item.
5. Add document-database recipes.
6. Add the guidance lines to the instructions and save answers.
7. Tests, docs, `stability/` (bless), `gen-answers`.

## Not in this spec

- **Lorefile calling or forwarding to other MCPs** (decision 15).
- **Storing any credential, even encrypted.** It's never needed: each person's AI app holds their own sign-in.
- **Checking that a tool's answer is right.** That needs the rows; it stays with the AI and the person (flags exist for that).
- **The hosted app's settings page for MCP sources.** The page's Sources step shows the new settings as it shows a website's; a dedicated form can come later.
