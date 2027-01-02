# Lorefile — Architecture Options

> Status: **approved 2026-11-25 — Option A core + DuckDB as the data door, in Rust.** Phases 1 and 2 are built; see [README.md](README.md) to run it. Phase 3 (any MCP as a source, the capture loop, logic, hosted) is designed in [§17](#17-phase-3-design-any-mcp-is-a-source-the-ontology-keeps-what-matters); its first steps are built. Sections below are the design as approved. Since 0.2.0 the product has been made ready for a space of thousands of entities, measured before and after: [§23](#23-ready-for-a-large-space). Since 2026-11-26 the project is released as **Lorefile**, open source only; the hosted parts of this design are parked in [BACKLOG.md](BACKLOG.md) under "Hosted version, later".

---

## 0. The one idea that shapes everything

**Ontology is not data.**

| | Ontology | Data |
|---|---|---|
| What it is | The rules of the business: what a Supplier *is*, how it relates to a Part, what is allowed | The 5,000 actual suppliers, 2 million purchase orders |
| Size | Small. A complex company with thousands of rules is still a few megabytes of text | Big. Millions of rows |
| Changes | Slowly, deliberately, reviewed | Constantly |
| Lives | In this tool | In your warehouse (Snowflake, Postgres, BigQuery, Parquet) |

"Thousands of suppliers" is **one** `Supplier` type plus a pointer to the table where the suppliers live. Thousands of *constraints* is real ontology, and still fits in memory on a laptop instantly.

Every option below keeps this split. They differ in **what the source of truth is** and **how far the tool reaches into the data**.

---

## 1. What we are building, in plain English

A folder of readable files that describes your business, plus one small program that reads that folder and opens three doors into it:

1. **UI** for people. Browse types, relationships, rules, where data lives.
2. **MCP server** for AI agents (Claude, ChatGPT, Cursor, your own agents).
3. **API and CLI** for code and CI.

### Before / after: supply chain

**Before.** An ops manager asks Claude: *"Can we move part BRK-220 from Acme Corp to Beta Ltd?"*
Claude has no idea what a supplier is at this company. It doesn't know Beta Ltd is tier 3, that BRK-220 is a safety-critical brake part, or that switching needs Procurement sign-off. It either guesses or asks ten questions.

**After.** Claude's MCP connection calls the ontology:

```
describe("Part")             → BRK-220 has safety_critical = true
constraints_for("supplies")  → SC-041: safety-critical parts require a tier-1 supplier (block)
where_is("Supplier")         → snowflake_prod · ERP.VENDORS · key VENDOR_ID
validate(switch_supplier, {part: BRK-220, to: Beta Ltd})
                             → FAIL · SC-041 · Beta Ltd is tier 3
                             → alternatives with tier 1: Gamma Inc, Delta Co
                             → approval needed: Procurement Lead (policy PR-007)
```

Claude answers in one turn, correctly, and cites the rule. Nobody wrote a prompt for this. The ontology *is* the prompt.

### Before / after: a measurement company's own apps

**Before.** A marketing-measurement company's MMM, experiments, and attribution tools each carry their own idea of "channel", "campaign", "KPI", "pre-period". Agents using its MCP learn these by trial and error.

**After.** One `marketing-measurement` ontology defines `Channel`, `Campaign`, `Experiment`, `KPI`, `Model`, with rules like *"a geo experiment needs at least 4 weeks of pre-period data"* and *"a Channel's spend has exactly one source of truth"*. Every tool it ships and every agent reads the same definitions.

---

## 2. Three architectures

### Option A — "Ontology as code"
**Source of truth: YAML files in a git repo. The program compiles them into an in-memory graph.**

```
ontology/            ← humans and agents edit this
   types/*.yaml
   constraints/**/*.yaml
   sources/*.yaml
        │
        ▼  lorefile serve ./ontology
   in-memory graph + small snapshot file (.lorefile/ontology.db)
        │
   UI · MCP · API
```

- Instances (the 5,000 suppliers) are **not stored**. Each type has a `source:` block saying which warehouse table holds them.
- Small reference data (regions, tiers, a few hundred named entities) can be inlined or dropped in as CSV/Parquet in a `data/` folder.
- Change review is a git pull request. An agent proposing a new rule opens a PR like any engineer.

**Good:** zero infrastructure, fully readable by humans and LLMs, git gives versioning, diff, rollback, blame, and branches for free. Runs on a laptop, a container, or any cloud that can mount a folder or clone a repo.
**Bad:** no live data queries out of the box (the agent uses its own warehouse connector, guided by `where_is`). Thousands of files need folder conventions and a good compiler to stay sane.

### Option B — "Embedded graph database"
**Source of truth: a binary graph store (KùzuDB, Oxigraph, or SQLite-with-graph-tables). YAML is import/export only.**

- Real query language (Cypher or SPARQL), real transactions, millions of nodes.
- Can store instances too, so one tool holds ontology *and* suppliers.

**Good:** proper database behaviour, multi-writer, big scale.
**Bad:** the ontology becomes opaque. An agent can't `cat` a rule, a reviewer can't diff a PR, and users must learn Cypher or SPARQL. You've rebuilt a smaller Neo4j and lost the "it's just files" property that makes agents and newcomers productive.

### Option C — "Lakehouse ontology"
**Source of truth: Parquet/Iceberg tables in object storage (`nodes`, `edges`, `constraints`) plus a manifest. DuckDB queries everything.**

- Scales to billions of rows, cloud-native, cheap, loved by data engineers.
- Instances and ontology live side by side in the same lake.

**Good:** huge scale, one SQL engine for everything, natural fit if the company is already Parquet/Iceberg-first.
**Bad:** Parquet isn't human- or agent-readable. Editing one constraint means rewriting a columnar file. The ontology, which is small and precious, gets lost inside the data, which is big and noisy. Overkill for the thing we actually care about.

### Side by side

| | A · Ontology as code | B · Embedded graph DB | C · Lakehouse |
|---|---|---|---|
| Source of truth | YAML in git | Binary DB file | Parquet / Iceberg |
| Agent can read & edit directly | Yes | No, via API only | No, via SQL only |
| Change review | Git PR diff | Custom audit log | Custom |
| Setup | 1 binary + 1 folder | 1 binary + 1 file | Object store + catalog |
| Ontology size it handles | ~100k nodes in RAM (plenty) | Millions | Billions |
| Stores instances | Small reference data only | Yes | Yes, massive |
| Query | Tools + traversal + SQL | Cypher / SPARQL | SQL |
| Cloud hosting | Trivial | Easy | Native |
| Main risk | Folder sprawl without tooling | Opaque to humans and agents | Ontology drowned in data |

---

## 3. Recommendation: A as the core, DuckDB as the data door

Take Option A for the ontology. Borrow only the good part of Option C, DuckDB, as the engine that reaches into data when someone wants a live answer. Don't take Option B at all.

```
  ontology/  (YAML · git)                 ← humans + agents edit; PRs review
        │
        ▼
 ┌───────────────────────────────────────────────────────────────┐
 │  lorefile          (one Rust binary, ~50 MB, starts in <100ms) │
 │                                                               │
 │  1. parse      every YAML file                                │
 │  2. validate   types exist · rules reference real properties  │
 │                · no duplicate IDs · cardinalities make sense  │
 │  3. graph      in RAM (10k nodes → microsecond lookups)       │
 │  4. snapshot   .lorefile/ontology.db  (fast cold start, UI)    │
 │  5. DuckDB     ontology tables + optional live connectors:    │
 │                Parquet · CSV · Postgres · MySQL · S3 ·        │
 │                Snowflake · BigQuery · Iceberg · Delta         │
 └───────┬──────────────────┬──────────────────┬─────────────────┘
         │                  │                  │
        UI               MCP server         HTTP + CLI
      (people)        (Claude, ChatGPT,       (code, CI,
                       Cursor, agents)         dbt hooks)
```

Why this wins for the next 5 to 10 years:

- **Files are the API.** Every LLM already reads YAML perfectly. No SDK required to understand an ontology; `cat` works.
- **Git is the audit log.** Who changed rule SC-041, when, why, and what it looked like last quarter. SOC2 reviewers like this.
- **The agent loop closes.** Agents don't just read the ontology, they propose changes to it as PRs. The ontology gets better the more agents use it.
- **No lock-in, ever.** A team that stops using it, or leaves any hosted copy, still has a folder of YAML and a free binary.
- **DuckDB is the right bet for "connect to everything via config".** One embedded engine already speaks Parquet, Postgres, MySQL, S3, Iceberg, Delta, and more, with Snowflake and BigQuery reachable through Arrow. We don't write connectors; we write a 10-line YAML `source` and DuckDB does the rest.

---

## 4. File format wireframe

```
ontology/
├── ontology.yaml                 # name, version, which folders to load, defaults
├── glossary.yaml                 # plain-English terms → canonical types ("vendor" = Supplier)
├── sources/
│   ├── snowflake_prod.yaml       # connection config, secrets via env vars only
│   └── postgres_erp.yaml
├── types/
│   ├── supplier.yaml
│   ├── part.yaml
│   └── facility.yaml
├── relationships/
│   └── supplies.yaml             # Supplier ─supplies→ Part, with its own properties
├── constraints/
│   └── supply_chain/
│       ├── tier_rules.yaml       # 10–50 rules per file, grouped by topic
│       └── lead_time.yaml
├── actions/
│   └── switch_supplier.yaml      # what an agent is allowed to *do*, and what gets checked
└── data/                         # optional small reference data; DuckDB reads it directly
    ├── regions.csv
    └── tiers.parquet
```

### A type

```yaml
# types/supplier.yaml
type: Supplier
description: >
  A company we buy parts or services from. Every supplier has a tier that
  reflects how critical they are and how deeply we have audited them.
properties:
  supplier_id:    { type: string,  key: true, description: "ERP vendor number, e.g. V-10422" }
  name:           { type: string }
  tier:           { type: enum, values: [1, 2, 3], description: "1 = strategic and audited, 3 = spot buy" }
  country:        { type: string }
  lead_time_days: { type: integer, description: "Average days from PO to dock" }
  approved_until: { type: date }
relationships:
  supplies:    { to: Part,     cardinality: many-to-many }
  located_in:  { to: Facility, cardinality: many-to-one }
  audited_by:  { to: Auditor,  cardinality: many-to-many }
source:
  connection: snowflake_prod
  table: ERP.VENDORS
  key: VENDOR_ID
  columns: { supplier_id: VENDOR_ID, name: VENDOR_NAME, tier: TIER_CODE, lead_time_days: AVG_LEAD_DAYS }
owner: procurement@company.com
tags: [supply-chain, core]
```

Every object has a `description`. That single habit is what makes the ontology "AI-readable": the agent never has to guess what a field means.

### Constraints

```yaml
# constraints/supply_chain/tier_rules.yaml
constraints:
  - id: SC-041
    name: Safety-critical parts need tier-1 suppliers
    applies_to: supplies                       # a relationship, a type, or an action
    rule: part.safety_critical == true implies supplier.tier == 1
    severity: block                            # block | warn | info
    rationale: Regulatory requirement under ISO 26262 and customer contract clause 14.2
    owner: quality@company.com

  - id: SC-042
    name: Tier-1 lead time ceiling
    applies_to: Supplier
    rule: tier == 1 implies lead_time_days <= 30
    severity: warn
```

Rules use **CEL** (Common Expression Language: Google's small, safe, non-Turing-complete policy language with a Rust implementation). Readable by humans, evaluable in microseconds, and an LLM writes it correctly on the first try. Rules that need live data (`"no supplier may exceed 40% of total spend"`) can carry an optional `sql:` predicate that DuckDB runs against the source.

### Actions

```yaml
# actions/switch_supplier.yaml
action: switch_supplier
description: Move a Part from one Supplier to another
inputs: { part: Part, from: Supplier, to: Supplier }
checks: [SC-041, SC-042, PR-007]
requires_approval_from: Procurement Lead
side_effects: Updates ERP.SUPPLIER_PARTS; notifies Planning
```

Actions are what make this "agent-driven first". An agent asks `validate(switch_supplier, …)` before it does anything, and gets a yes/no with reasons.

### A source

```yaml
# sources/snowflake_prod.yaml
connection: snowflake_prod
kind: snowflake
account: ${SNOWFLAKE_ACCOUNT}
database: PROD
auth: env            # credentials never live in the repo
refresh: 15m         # how often row counts / freshness are checked for the UI
```

---

## 5. UI wireframe (plain English)

One page, three columns. Boots with `lorefile serve` and opens in the browser.

```
┌──────────────────────────────────────────────────────────────────────────┐
│ ● acme-ontology    main ✓   142 types · 1,380 rules · 3 sources   [Publish]│
├───────────────┬────────────────────────────────────┬─────────────────────┤
│ 🔍 search…    │  Supplier                          │ Rules on Supplier   │
│               │  "A company we buy parts from…"    │ ───────────────     │
│ ▾ Supply chain│                                    │ ⛔ SC-041  block    │
│   Supplier ●  │  Properties (6)   Relationships (3)│   Safety-critical…  │
│   Part        │  supplier_id key  ─supplies→ Part  │ ⚠  SC-042  warn     │
│   Facility    │  tier       enum  ─located_in→ Fac.│   Lead time ≤ 30 d  │
│   Auditor     │  lead_time  int   ─audited_by→ Aud.│ … 29 more           │
│ ▸ Finance     │                                    │                     │
│ ▸ People      │  [Graph] [Table] [YAML] [History]  │ Data                │
│               │                                    │ snowflake_prod      │
│ Rules         │     (Facility)──(Supplier)──(Part) │ ERP.VENDORS         │
│ Actions       │                   │                │ 5,212 rows          │
│ Sources       │               (Auditor)            │ fresh 2 min ago ✓   │
│ Glossary      │                                    │                     │
├───────────────┴────────────────────────────────────┴─────────────────────┤
│ ✓ valid · 0 errors · 2 warnings     💬 Ask: "what blocks switching a part?"│
└──────────────────────────────────────────────────────────────────────────┘
```

- **Left:** domains and types as a tree, plus rules, actions, sources, glossary.
- **Centre:** the selected thing. Tabs for graph view, table view, raw YAML, and git history.
- **Right:** rules that apply, and where the data lives with live freshness.
- **Bottom:** compiler status and an "Ask" box that is literally the same MCP server the agents use.

As built (0.4.21), every Build page (Sources, Entities, Links, Logic, Words, Guardrails, Actions, People) is drawn by one frame in `src/ui/index.html`, `framePage`: the list (`frameItem` rows, at most 300, loaded 100 at a time), the picked item's head (`pageHead`, with a `menu` for its ⋯) and only the tabs that have something behind them, and Notes (`frameAbout`, then the step's "Look at"). Each item has an address (`#sources/<name>`, `#links/<Entity.link>`, `#logic/<metric>`, `#logic/fn:<function>`, `#words/<word>`); a deep link asks the server where the item sits (`at=`) and `lstOpenNear` loads that page of the list (it replaced `lstOpenAt` and the scroll-to `SEEK`). What a build can do comes from the server (`/api/summary`'s `can.sql`; a source's `reach`), never from a list of kinds typed into the page.

Editing from the UI is opt-in (`serve --allow-edit`): an Edit button on every page and a "+ New" menu write the same YAML files, after the compiler has accepted the change (errors block, warnings pass). Each save is one git commit when the space keeps its own history (the default for a space the app created; `--no-commit-edits` turns it off); a space nested inside another project's repository leaves its changes uncommitted for review, or commits them with `--commit-edits`. Agents get the same path as the `propose_change` MCP tool. Where the space's history is its own, nothing unreviewed is ever in what agents read (specs/2026-11-28-history-branches-identity.md): the folder always has `main` checked out and everyone's agents (MCP, stdio and HTTP) read `main`; a person's own AIs (My branch, 0.4.20, `src/mine.rs`) read `main` with that person's branch laid over it, marked, and save to it, while checks answer from `main`; a person's page edits go to `drafts/<name>`, each waiting agent proposal is also `proposals/<id>`, a bulk import `imports/<id>`, all made with git plumbing (a temporary index, `hash-object`, `commit-tree`, `update-ref`, every step time-limited, the ref moved last) in `src/branch.rs`. Publish and Accept write the files through the save gate and commit a merge with the branch's tip as second parent; the page lays a person's draft over `main` for that person only (by the name the page sends).

---

## 6. What the agent sees (MCP wireframe)

**Tools**

| Tool | Returns |
|---|---|
| `search(query)` | Types, relationships, rules, glossary terms matching plain text |
| `describe(name)` | A type or action in full: properties, relationships, rules, source |
| `neighbors(name, depth)` | The subgraph around a type |
| `constraints_for(name)` | Rules that apply to a type, relationship, or action |
| `validate(action, inputs)` | Pass / fail, which rules fired, why, what would fix it |
| `where_is(type)` | Connection, table, key, column mapping, so the agent can query with its own connector |
| `query(sql)` | *(built in phase 2)* One read-only SELECT over the ontology tables and the data views DuckDB attaches |
| `propose_change(patch, reason)` | *(phase 3)* Opens a PR with a YAML change |

**Resources** (for system prompts)

- `ontology://summary` — a compact Markdown of the whole ontology, under ~4k tokens, meant to be pasted into any agent's context.
- `ontology://types/Supplier` — one type as Markdown.
- `ontology://glossary` — business words → canonical names.

The agent never loads 1,380 rules. It asks for the 31 that apply to what it's doing.

---

## 7. How querying works

Three levels, simplest first. Most agent traffic is level 1.

1. **Lookups.** `describe`, `search`, `constraints_for`, `where_is`. Hash-map reads from the in-memory graph. No query language.
2. **Traversal.** `neighbors`, `path(A, B)`, `subgraph(root, depth)`. Built in, in Rust, over the in-memory graph.
3. **SQL.** DuckDB, for power users and for live data. The ontology itself is exposed as tables: `nodes`, `edges`, `constraints`, `sources` (plus `properties` and `actions`). Every readable type or relationship is a view named after it, reading from its source (Parquet, CSV, a `.duckdb` file, Postgres through the postgres extension, S3/HTTP Parquet through httpfs). One SQL joins "rules about Supplier" to "actual suppliers". Phase 2 built this; the README's "Data sources" section is the user-facing description.

Yes, the compiled snapshot is "just a few metadata tables". That is genuinely all the ontology needs. The graph is an index over them.

No Cypher, no SPARQL, no GraphQL in v1. Add GraphQL later if UI builders want it; it can be generated from the types automatically.

---

## 8. Why Rust

| | Rust | Go | Python |
|---|---|---|---|
| One binary, no runtime to install | Yes | Yes | No |
| Startup | ~50 ms | ~50 ms | ~1 s plus imports |
| Compiles to WASM (validate YAML in the browser, no server) | Yes | Partial | No |
| DuckDB, CEL, MCP, petgraph libraries | All exist | Mostly | All exist |
| Speed to write v1 | Slowest | Medium | Fastest |
| Fits "anyone can `brew install` and run" | Best | Best | Worst |

Rust. The file format is the real product and is language-neutral, so Python and TypeScript SDKs that read the same YAML come later and cheaply. The cost of Rust is development time, which is the thing we have the most leverage on.

---

## 9. Staying sane with thousands of rules

- **Folders by domain, files by topic**, 10 to 50 rules each. 1,000 rules ≈ 30 files.
- **Stable IDs** (`SC-041`) that never change; names can.
- **The compiler is the maintainer.** Every referenced type and property must exist. No duplicate IDs. Flags contradictions it can detect (two `block` rules that can never both pass).
- **Nobody reads the whole list.** UI shows rules per type. Agents call `constraints_for`.
- **Semantic search** over descriptions (local embeddings) once a repo passes a few hundred rules, so `search("lead time")` finds `SC-042` even if the word isn't in the title.
- **Performance:** compiling 10,000 YAML objects takes under a second in Rust. Lookups are microseconds. This is never the bottleneck. (Measured in Nov 2026, it was: two quadratic checks made `validate` take 14 s at 2,000 entities and the Overview 85 s at 500. Fixed; the numbers are in [§23](#23-ready-for-a-large-space). Rules per file: at most 50, by area and sub-area, checked by `validate --layout`.)

---

## 10. Hosting: laptop → any cloud

**Local.** `npx lorefile`, the Docker image, `cargo install lorefile` or one `curl` (all specified, being built; today `cargo build`), then `lorefile serve ./ontology`. UI at `localhost:7070`, MCP on stdio, and over HTTP at `localhost:7070/mcp` once the login token lands.

**Any cloud.** The same binary in a container. The folder comes from a git clone at boot, or an S3/GCS bucket mount. Stateless, so it scales horizontally and restarts freely. Fly.io, Cloud Run, ECS, a $5 VPS, all fine.

**Hosted, later.** A hosted version may come later. It would run the same open-source binary and add what is hard to do alone: one safe copy that agents read, SSO and roles, an audit log, and GitHub sync. It is not being built now; the earlier design and pricing ideas are in [BACKLOG.md](BACKLOG.md) under "Hosted version, later".

---

## 11. Open source strategy

**Apache-2.0, all of it.** The file format, compiler, MCP server, API, CLI, page, DuckDB door, examples and packs are open and free. A hosted version, if one comes, would add hosting, SSO, roles and audit around the same binary, not features held back from it.

How people benefit:

- **No lock-in.** Their ontology is a folder they own.
- **Community connectors and starter packs.** `supply-chain`, `saas-metrics`, `marketing-measurement`, `healthcare-claims`. Each a repo anyone can fork.
- **Agent framework integrations** contributed by the community: Claude Agent SDK, OpenAI Agents, LangChain, CrewAI.
- **Interop.** Apache Ossie and OWL / SKOS / SHACL (Turtle, JSON-LD, N-Triples, RDF/XML) both ways, built (§18). Still to come: LinkML, and import from dbt, LookML, OpenAPI, Protobuf and raw database schemas.
- **Trust.** Companies adopt ontology tooling slowly. Being able to read every line of the thing that governs their agents' behaviour matters.

Why open: a format becomes a standard only when anyone can read it, run it and fork it.

---

## 12. The 5 to 10 year view

- **The ontology becomes the contract between humans, data, and agents.** Every agent action is validated against it. "Did the agent follow policy?" becomes a query.
- **Bootstrapping from what exists.** `lorefile init --from postgres://…` reads a schema and drafts the types. An LLM fills in descriptions. Day-one onboarding goes from weeks to an afternoon.
- **Agents improve the ontology.** "40 suppliers have a `sustainability_score` column that isn't in the ontology. Add it?" arrives as a PR.
- **Time travel for free.** Git gives "what did our rules look like in Q2?" without building anything.
- **Standards gravity.** Palantir Foundry proved the ontology-as-operating-layer idea is worth billions, but closed. In autumn 2026 NVIDIA (Auto Ontology), Databricks (Genie Ontology), Snowflake (Business Ontology) and Microsoft (Fabric IQ Ontology) all shipped agent ontologies; each either runs the queries itself or is locked to one platform. What stays distinctive here:
  - **a keeper**: it never runs a function or a write, and by default holds no credential and calls nothing; agents do the work with their own logins. A server whose owner switches on team tools (§17.4) also reads other MCPs for them, with keys it keeps locked;
  - **across warehouses and beyond them**: one ontology spans several warehouses and the non-warehouse MCPs a team already uses (ad platforms, a shop, a measurement tool);
  - **actions, guardrails and approvers**: what an agent may do, what must hold first and who signs, checked by `validate` before the agent acts;
  - **plain files in git**: a person reviews every change, and leaving costs nothing;
  - **speaking the standards**: Apache Ossie, the draft interchange format backed by Snowflake, dbt and others, and the W3C's OWL, SKOS and SHACL, both ways, with an IRI on every entity, field, link, word, guardrail and action (§18), so a draft made elsewhere can move in and other tools can read it out.

Tools we are deliberately not becoming: Neo4j (instance graph DB, heavy JVM), an OWL editor or reasoner like Protégé (we export to it and import from it; the YAML stays the source of truth), dbt semantic layer and Cube (metrics only, not rules or actions), LinkML (schema language with no runtime; we borrow its ideas).

---

## 13. Phased roadmap

| Phase | Weeks | Deliverable |
|---|---|---|
| **1 · Core** | 1–3 | File format, Rust compiler with validation, in-memory graph, CLI (`validate`, `serve`, `describe`), MCP server with `search / describe / neighbors / constraints_for / where_is / validate`. Supply-chain example. Read-only. |
| **2 · Doors** | 4–8 | **Built:** web UI; DuckDB inside the binary (cargo feature `duckdb`, on by default) reading Parquet, CSV, `.duckdb` files, Postgres and S3/HTTP Parquet, with the ontology as SQL tables; `query(sql)` as MCP tool, CLI command, `/api/query` and a SQL box in the UI; `examples/supply-chain-parquet`; edit mode in the UI (`--allow-edit`, `--commit-edits`) and `propose_change` in MCP, both validated by the compiler before a file is written. **Open:** MySQL, `init --from <db>`, a `marketing-measurement` ontology in production use. |
| **3 · Any MCP is a source** | 9–16 | Designed in §17: agents offer to save what they settle during their work (`propose_patch`), a `logic/` folder (derived fields, metrics, functions as recipes), `does` and `mutable: false` checked by `validate`, the table browser and `init --from`. Built: `propose_patch`, metrics and functions, MCP over HTTP with a login token. A hosted copy (GitHub App sync, SSO, roles, audit) is parked in BACKLOG.md. The ontology never executes, and holds no credential unless its owner switches on team tools (§17.4). |
| **4 · Ecosystem** | ongoing | Open-source launch as Lorefile. **Built:** `npx`, Docker and `cargo install` ready for the first tag; Apache Ossie and OWL / SKOS / SHACL import and export with IRIs (§18). Kinds of entities (`extends`, `where`) for 0.2.0. History on by default, drafts and proposals as branches, agents reading `main` only, every page write named (work package 9). Ready for a large space (§23): linear validation and plane, no request waiting on another, answers sized for agents, the page in pages, Layers, format 3, sheets import and bundles, examples on request. **Open:** starter packs, Python/TS SDKs, LinkML, dbt/LookML import, GraphQL. |

---

## 14. The heavy example (built at the end for power users)

A fictional automotive parts manufacturer:

- **14 types:** Supplier, Part, Assembly, Facility, Auditor, PurchaseOrder, Contract, Region, Certification, Incident, Shipment, Carrier, Customer, Employee
- **22 relationships** including `supplies`, `assembled_from` (recursive bill of materials), `ships_via`, `certified_by`
- **~80 constraints** across tiering, lead time, dual-sourcing, geographic risk, certification expiry, spend concentration
- **6 actions:** switch_supplier, approve_contract, qualify_supplier, raise_incident, reroute_shipment, expedite_order
- **3 sources:** a Parquet folder with 5,000 suppliers and 60,000 parts, a Postgres ERP mock, a CSV of regions
- **Demo:** an agent is asked to reroute around a port closure; it traverses the graph, hits three constraints, proposes a plan, and `validate` approves it.

---

## 15. Decision needed

**Recommended: Option A core with DuckDB as the data door, in Rust (section 3).**

Alternatives if you disagree:
- **Option B** if you expect to store millions of instances *inside* the ontology tool and want Cypher.
- **Option C** if the company is already Parquet/Iceberg-first and you want ontology and data in one lake.

On approval, the first working example is **Phase 1**: file format, compiler, CLI, MCP server, and the supply-chain sample ontology, runnable with one command and connectable to Claude the same day.

---

## 16. Format gaps found while dogfooding

Writing `examples/ecommerce`, `examples/saas-pricing` and `examples/b2b-sales` (37 types, 75 rules, 15 actions) against the Phase 2 binary surfaced the following. Each entry says what we wanted to write, what happened, the workaround the example uses, and the change to the format or compiler that would remove the workaround. None of these changed `src/`.

1. **Reserved CEL words cannot be action inputs or property names.** `refund_order` naturally takes `return: Return`; every rule mentioning `return.order_id` failed with `reserved identifier: return`, and `validate` only reports it as E009 on the rule, not on the action. The example names the input `rma`. CEL also reserves `in`, `as`, `break`, `const`, `continue`, `else`, `for`, `function`, `if`, `import`, `let`, `loop`, `package`, `namespace`, `var`, `void` and `while`. *Fix:* a validator check (new code, say E011) on input and property names, with the message pointing at the action file.

2. **Empty CSV cells are `null`, not `""`, so "is set" tests need both.** `contract_id != ""` passed for a subscription with no contract because `null != ""` is true in CEL; `partner_id == ""` failed for every direct deal. The examples write `x != null && x != ""` and `x == null || x == ""`. *Fix:* either coerce empty cells of `string` properties to `""`, or add a `required: true` enforcement and an `isSet(x)` helper so rules can say what they mean. The `required` flag already exists on properties but nothing reads it.

3. **No `now()` or today's date.** "Close date must be in the future", "promotion not expired as of today" and "trial has ended" cannot be written; rules can only compare dates on the records with each other (`promotion.starts_on <= order.placed_on`). `timestamp()` and `duration()` do work once a `date` string gets a `T00:00:00Z` suffix (`RT-001` uses them for the 30-day return window). *Fix:* expose `now()` (and a `today` string) in the evaluation context, with a `--as-of` override for reproducible checks and tests.

4. **Cross-row rules cannot be expressed.** "No two reps own the same account in one territory", "a part needs at least two approved suppliers", "no supplier above 40% of spend" are uniqueness, count and sum rules over many rows. CEL sees one record (or one edge). `RP-001` in `b2b-sales` checks the row-level half and carries the uniqueness query in `sql:`, which the schema accepts but the engine never runs. *Fix:* evaluate `sql:` through DuckDB when the type is readable here (Phase 2 already has the engine), scoping it with the action's inputs, and make `describe` say whether a rule's `sql:` is live.

5. **Actions cannot take scalar inputs.** `restock(variant, warehouse, qty)`, `issue_credit(invoice, amount)` and `add_seats(subscription, count)` are the natural signatures, but `inputs` only maps a name to a type. The examples move the quantity onto a record (`Invoice.credit_usd`, `Subscription.seats`) and check the record, which means the agent has to pre-write the change into the row it passes inline. *Fix:* allow primitive input kinds (`qty: integer`, `amount_usd: number`) that become plain CEL variables.

6. **Inline `instances:` are not coerced by declared kind, CSV rows are.** A CSV cell is parsed according to the property's `type`, so a `number` column is always a float. An inline value keeps whatever YAML type it was written in: `max_parcel_kg: 30` arrives as an integer. Comparing across the two works (`shipment.weight_kg <= carrier.max_parcel_kg` holds), but arithmetic does not: `to.base_rate_usd <= from.base_rate_usd * 1.25` fails with `Unsupported binary operator 'mul': Int, Float` as soon as one side is an integer. The examples write every `number` value in inline rows with a decimal point (`30.0`). *Fix:* run inline instance values through the same `coerce_json` path as DuckDB rows, and add a warning for an inline value whose JSON type disagrees with the property kind.

7. **Relationship rules only bind to edges an action creates.** `add_seats` has no `effects`, so it cannot reuse the `on_plan` seat-cap rule `SP-002`; the engine would evaluate it against the action inputs with a note. The example duplicates the rule as an action-level `AS-003`. *Fix:* an optional `binds:` list on an action (`- { relationship: on_plan, from: subscription, to: plan }`) that names an existing edge without creating or removing it.

8. **Type rules are opt-in per action, and easy to forget.** Every action must list the type-level rules it wants in `checks` (`PR-002` on Promotion, `SH-006` on Carrier), while rules whose `applies_to` is the action are added automatically. Forgetting one means an agent is told "pass" for a suspended carrier. *Fix:* `checks: auto` (or a manifest default) that includes every rule on an input's type, with an explicit `skip:` list for exceptions, and a W-code when a bound type has blocking rules none of its actions check.

9. **Suggestions only swap the `to`/`from` side of a created edge.** For `restock` (no effects) and for a bad `rma` in `refund_order`, nothing is suggested even though another local row would pass. *Fix:* try alternatives for any input whose type is readable here, ranked by how many failing rules the swap fixes, and cap the work.

10. **Unresolved inputs fail as "could not evaluate", not as "unknown".** When `PaymentMethod` cannot be read, `PM-002` reports `Undeclared reference to 'status'` and blocks. That is the right verdict, but the message should say "input payment_method not loaded" rather than leak the CEL error. *Fix:* mark results for unresolved inputs as `unknown` with the fetch hint attached, and let `--strict` decide whether unknown blocks.

Smaller observations: `sql:` and `required:` are accepted silently and do nothing (see 2 and 4); a plain `description:` containing `: ` or starting with a quote breaks YAML parsing and E001 points at the line but not the key, which newcomers hit on their first rationale; the glossary's `means:` must name a type or action, so business words for a property (`EB` for `economic_buyer_contact_id`) have to be hung on the type instead.

---

## 17. Phase 3 design: any MCP is a source, the ontology keeps what matters

> Status: **design, written 2026-11-25, revised the same day after discussion, not built.** The first draft made the ontology server execute actions and hold credentials. That is withdrawn. The ontology is the keeper of information: what matters to this business, where it lives, what may and may not be done. Agents do the work through the MCPs they already have, and those tools authenticate every request themselves. Since 0.4.39 one thing beside it, off by default: a server started with `--team-tools` holds keys for other MCPs and reads with them for the people its owner names (§17.4).

### 17.1 The principle: a Yellow Pages, not a switchboard

| The ontology is responsible for | The ontology is not responsible for |
|---|---|
| What the entities, links, metrics and words mean | Fetching rows (the data MCP does, with the user's login) |
| Where each thing lives: which MCP server, which tool, which table, which filter | Running functions (the tool or API the function names does) |
| Which guardrails an agent must check before it acts, and `validate` to check them | Authenticating or authorising anything (every API and MCP does that per request) |
| Recording what agents learned and proposed, for a person to accept | Enforcing anything inside Snowflake, BigQuery, Shopify or Meta |
| Recording who stands behind each definition (proposed, accepted, checked) | Checking a definition against data itself: "checked" is a person's word |
| Being the one copy agents read, so a definition is the same tomorrow as today | Being in the path of a write |

This is the competitive position against Foundry: the same vocabulary (entities, links, functions, actions with criteria) without owning the data, the code or, unless you ask it to (§17.4), the credentials. Anyone whose agent runs in Claude, ChatGPT or Cursor with a data MCP installed can use it. There is nothing to host to get value; a hosted version, if one comes, would be about keeping the one copy safe, not about executing.

### 17.2 Any MCP is a source, and the first run writes the ontology

**Before.** Monday, a marketer in Claude: "Give me last week's campaign performance." Claude has the Meta Ads MCP, the Google Ads MCP and the BigQuery MCP installed. It explores: finds the Meta insights tool, picks a date range, finds the GA4 export in BigQuery, guesses that `purchase` is the conversion that matters, joins by campaign name, reports. Thirty tool calls and three clarifying questions. Tuesday, a colleague asks the same thing and Claude explores again, guesses differently, and the numbers do not match Monday's.

**After.** Same Monday, but the ontology MCP is installed too and its instructions say: *when the user settles a definition during the work, offer to save it.* At the end Claude asks:

```
Claude: I used three things worth remembering for next time. Save them to the ontology?
  • Success metric: "purchase" events in bigquery analytics.ga4_events, count distinct transaction_id
  • Spend: Meta Ads MCP → get_insights(level: campaign, fields: spend, date_preset: last_7d)
                           Google Ads MCP → campaign_report(metrics: cost_micros)
  • Join: Meta campaign name ↔ ga4 utm_campaign (lower-cased)
User: yes, and the success metric is different for the SaaS product, there it's trial_started
Claude: Saved as a proposal in the space "acme"; someone with edit rights accepts it in the page.
```

Tuesday: "show me yesterday's performance." Claude calls `summary`, sees `Metric: paid_performance`, sees where each piece comes from, makes four tool calls, and the numbers match Monday's because the definition is the same file.

What gets written, in the file format that exists today plus the Logic folder from 17.3:

```yaml
# sources/meta_ads.yaml                     (kind: mcp exists today)
connection: meta_ads
kind: mcp
server: meta-ads
description: The Meta Ads MCP the team has installed in Claude. Spend and results by campaign.

# types/campaign.yaml
type: Campaign
source: { connection: meta_ads, tool: get_insights, params: { level: campaign, fields: [campaign_name, spend, impressions] }, key: campaign_id }

# logic/measurement.yaml                    (new)
metrics:
  - metric: success
    description: What counts as a win for this business. Different per product line.
    variants:
      - when: product_line == "store"
        source: { connection: warehouse, table: analytics.ga4_events, filter: "event_name = 'purchase'", measure: "count distinct transaction_id" }
      - when: product_line == "saas"
        source: { connection: warehouse, table: analytics.ga4_events, filter: "event_name = 'trial_started'", measure: "count distinct user_pseudo_id" }
    owner: growth@acme
  - metric: paid_performance
    description: Spend by channel next to success events, joined on campaign name.
    needs: [Campaign.spend, success]
    join: lower(meta.campaign_name) = lower(ga4.utm_campaign)
    caveats: Platform-reported spend; Meta conversions are attributed, not incremental.
```

Three businesses, three success metrics: an e-commerce store counts purchases, a SaaS product counts trials or activations, a B2B company counts qualified opportunities. The metric has the same name in every space, `success`, so a pack, a prompt or a report can ask for it without knowing the business. Only the definition differs.

**The mechanics that make the loop work:**

1. **Instructions.** The MCP `initialize` text already tells agents to load `summary` first. It gains one sentence: *when the user settles a definition (a metric, a table, a filter, a word), offer to save it with `propose_patch`.* That sentence is the product.
2. **`propose_patch`.** Today an agent proposes a change by sending the full text of one YAML file. That is fine for Claude Code and hard for a chat agent. `propose_patch` takes the same small operations the page uses (`add_type`, `set_source`, `set_property_description`, `add_relationship`, `add_constraint`, plus new `add_metric`, `add_function`, `add_term`), builds the file, compiles it, and writes or queues it exactly like `propose_change`. Agents stop writing YAML by hand.
3. **`where_is` for `kind: mcp`** already answers "which server, which tool, which params". A metric source adds `filter` and `measure` so it is a complete recipe; `join` comes with step 2.
4. **The page.** The Agents inbox shows each proposal in words: *"Claude learned: the success metric for the store is purchase events in ga4_events. Accept?"* with the YAML one click away. Accepting is what makes it true for everyone.
5. **Warehouses are the best case, not the only one.** With BigQuery or Snowflake the ontology sits on the whole business and DuckDB or the warehouse MCP can run the metric SQL. With only ad-platform MCPs it still works: the recipe says which tool and which params, and the agent runs it.

The table browser from the first draft stays, as a convenience for warehouses: list tables, tick, draft entities from columns, `init --from bigquery://…`. It is the batch version of the same loop.

### 17.3 Logic: recipes with typed ins and outs

The `logic/` folder holds three kinds of declaration. None of them run inside the ontology server.

**Derived fields**, a computed property on an entity, as CEL or SQL. `Customer.is_churned: days_since(last_order_at) > 90`.

**Metrics**, as in 17.2: a name, the definition, where it comes from, who owns it, the caveats.

**Functions**, a contract and a pointer. Forecasting is the example that came up:

```yaml
# logic/forecast.yaml
functions:
  - function: forecast_spend_outcome
    description: Projects success events for a proposed weekly spend per channel, from the MMM.
    inputs:  { plan: SpendPlan }                       # entities in, so an agent knows what to gather
    outputs: { forecast: Forecast }                    # entities out, so it knows what comes back
    runs:    { kind: mcp, server: measurement, tool: mmm_run_budget_optimizer, args: { study_id: "{{plan.study_id}}", budget: "{{plan.weekly_budget}}" } }
    writes_back: { entity: Forecast, to: { connection: warehouse, table: forecasts } }   # where the result lands, if anywhere
    may_be_called_by: [growth_agent]
```

When the user says "run the forecast on this plan", the agent reads the function, gathers a `SpendPlan`, calls the measurement MCP tool named, gets a `Forecast` back, and writes it where `writes_back` says, through the warehouse MCP. The ontology told it what to run, how, and where the result goes. That MCP authenticated the call. Nothing passed through the ontology server.

Who writes functions: the vendor whose MCP has the tool (a measurement vendor, Meta, Shopify), or the team's engineers as an HTTP endpoint the agent can call, or a pack. The ontology only needs the contract.

### 17.4 Actions and the guardrails that are for agents

An action says what may be done, what it changes, which guardrails to check, who must approve, and from Phase 3 which function does it:

```yaml
# actions/cancel_order.yaml
action: cancel_order
inputs: { order: Order, reason: string }
checks: [ORD-004, ORD-011]
requires_approval_from: support-lead@acme
does: cancel_order                    # a function in logic/, which names the Shopify MCP tool
```

`validate(action, inputs)` stays the gate: the agent calls it, gets pass, warn or fail with reasons and the approver's name, and only then calls the tool the function names. The ontology server never calls the tool.

Two small additions make the common policies one line:

- `mutable: false` on an entity means no action may change it. *"The order table never gets updated"* becomes `type: Order` + `mutable: false`, and `validate` fails any action whose effects touch an Order. The compiler also refuses an action file that declares such an effect (`E014`).
- `may_be_called_by` on a function, matched against the agent's declared name, so a reporting agent cannot run a budget change even if a person could.

**Execution as an option, not the core.** A team that wants the server to call the tool for them (one door, one audit line, credentials in one place) can have a thin runner later, off by default, for `runs: http` and `runs: mcp`. It is not needed for the product to work and it is not where enforcement comes from.

**Built in 0.4.39, for reading: team tools** ([the spec](specs/2027-01-01-team-tools-open-source.md), its step 1). Not the runner above, which would do an action's function: the owner of a server started with `--team-tools` adds another MCP with a key, and people's AIs and app keys read with the tools the owner gave each of them.

```
 find_tool · read_with_tool                                  src/team_tools/
   │  who is asking?   a connection's person · a token's person · an app key · the owner · what the app says
   ▼
 access.rs     the entry runs · the tool is on and unchanged · ticked for this caller · this AI app may ·
               the key's mark is the entry's                       any "no": one line in the log, and the reason
   ▼
 mod.rs        "started" is in the log ──► keeper.rs opens the key, tied to the entry and its address
   ▼
 client.rs     one call, over outside.rs: a checked name, the address checked as the connection is made,
   ▼           no redirect, 45 seconds, 2 MB                       never inside the bucket's save
 mod.rs        the key is taken out of whatever came back ──► "ended" is in the log ──► the answer
```

Each tool's text is kept with a fingerprint when the owner switches it on, so one the service changes is off until somebody has looked. `places.rs` holds the four places an app can replace: the lists, the lock, the log and the limits. Changing things, and the yes it needs in production, are later steps with a spec of their own.

### 17.5 Enforcement: three layers, and which one is ours

| Layer | Who enforces | What it stops | Whose job |
|---|---|---|---|
| **The agent** | The agent, by reading the guardrails and calling `validate` before acting. Model vendors' agents do this reliably when the instructions and tools make it the obvious path. | An agent updating the order table, moving a budget past the cap, skipping an approver. | **Ours.** The ontology exists for this layer. |
| **The tools** | Every API and MCP, by authenticating and authorising each request: the warehouse's grants, Shopify's API scopes, a measurement vendor's own auth. | A human or an agent doing what their login does not allow. | **The customer's and the vendors'.** Already there; the ontology never widens it. |
| **The one copy** | Whoever holds the ontology agents read: a protected `main` with review and CI, or the hosted space where rules cannot be changed casually and every change is logged. | A local edit becoming everyone's rule. | **The team's, with git** (and a hosted copy's, if one comes). |

Someone with a local copy can still edit a guardrail and run their own agent against it. What they cannot do is change what everyone else's agent reads, and they cannot do anything their own logins do not already allow. That is the right boundary for a keeper of information. Teams that are serious put the hard limits in their APIs and functions, and write them into the ontology so agents stop before the API has to.

### 17.6 Hosted, later

A hosted version may come later, and with no execution and no credentials it would sell only the kept copy: one safe copy of each space that agents read through one HTTPS URL, SSO and roles for who may edit and who may accept proposals, an audit log kept for SOC2 evidence, and GitHub sync so page edits and accepted proposals become commits. It would run the same binary, and nothing of a customer's data would pass through it, but for what an AI reads with team tools (§17.4), which it keeps nowhere. It is not being built now; the earlier design (the sync diagram, the open-versus-hosted table and the pricing tiers) is in [BACKLOG.md](BACKLOG.md) under "Hosted version, later".

### 17.8 Build order

| Step | What | Size | Where |
|---|---|---|---|
| 1 | **The loop**: the "offer to save" instruction, `propose_patch` with the page's operations plus `add_metric` and `add_term`; metrics as the first `logic/` kind with a Logic step in the page; proposals shown in words in the Agents inbox | **built 2026-11-25** | open source |
| 2 | `logic/` folder: derived fields, metrics with variants, functions with `runs` and `writes_back`; validation codes; Logic step in the page | **metrics and functions built 2026-11-25**; derived fields open | open source |
| 3 | `does` on actions, `mutable: false`, `may_be_called_by`; `validate` honouring both | 1 week | open source |
| 4 | MCP over HTTP with a token and an agent name | **token and HTTP built 2026-11-26**; agent name open | open source |
| 5 | Table browser and `init --from` for BigQuery, Snowflake, Postgres | 2 weeks | open source |

The hosted control plane (GitHub App sync, SSO, roles, Slack and email) is parked in BACKLOG.md. Step 1 is the product in miniature and can be built this week on what exists: `kind: mcp` sources, `propose_change`, the proposals inbox and the patch operations are all there.

### 17.9 Decisions needed

1. **The name of the universal metric.** `success` is proposed so packs and prompts can ask for it in any space. Alternatives: `conversion`, `primary_outcome`.
2. **Expression languages.** CEL for derived fields and guardrails (in), SQL for metrics. Python stays out of the open-source path.
3. **Does the server ever call a tool?** No in the core; since 0.4.39, to read only, on a server started with `--team-tools` (§17.4). A thin optional runner later, off by default, for teams that want one audit line.
4. **How an agent identifies itself.** A name in the MCP command (`--agent growth_agent`) on stdio; over HTTP, a name given with the token. Needed for `may_be_called_by`.

---

## 18. Standards: Apache Ossie, OWL, SKOS and SHACL

The YAML stays the source of truth: agents write it, people read it, git diffs it, and even LinkML's own FAQ says OWL should not be used as a schema language. Lorefile then speaks the two families of standards an organisation already has, both ways, and joins them with one identity per thing. [docs/standards-explained.md](docs/standards-explained.md) walks one order through all of it.

**IRIs** (`src/iri.rs`). `ontology.yaml` may set `namespace:` (ends in `#` or `/`; default `https://lorefile.dev/ns/<space>#`) and `prefixes:`; common ones (`rdf`, `rdfs`, `owl`, `xsd`, `skos`, `sh`, `dcterms`, `schema`, `foaf`, `lorefile`) are built in. Entities, fields, links, glossary terms, guardrails and actions take an optional `iri:` (absolute, `prefix:local`, or `:local` for the space's own namespace). Without one the IRI is derived: entity `<ns>Order`, field `<ns>Order.total_usd`, link `<ns>Order.placed_by`, guardrail `<ns>EC-001`, action `<ns>cancel_order`, term `<ns>term.basket`, metric and function `<ns>name`, source `<ns>source.shop_files`, domain `<ns>domain.<slug>`, the space itself the namespace without its `#`. Fields are per entity because two entities' `status` rarely mean the same thing, and OWL would intersect their domains; to say they do, give both the same `iri:` (fields of different entities may share one, and so may links). The compiler resolves every IRI into `Ontology::iris`; E016 refuses one IRI on two things when either was written with `iri:`, W112 warns when two derived ones collide, E017 refuses an IRI that does not resolve. Files without these keys compile exactly as before.

**Apache Ossie** (`src/ossie.rs`) is the semantic-layer world (Snowflake, dbt, Cube, AtScale, Atlan, DataHub, Collibra, NVIDIA's Auto Ontology), a draft at `0.3.0.dev0`. Export writes its three documents: the semantic model (entities with a table become datasets, fields fields, metrics SQL, links with key columns joins), the ontology (every entity a concept carrying its IRI, every link a relationship whose `verbalizes` pattern comes from its sentence) and the mapping between them. Each object is rebuilt from its portable parts the way import will, and only the difference goes into `nonportable_extensions` under `vendor_name: lorefile`, which Ossie readers must keep; things Ossie has no word for (guardrails, actions, functions, sources, owners) ride there whole. So a portable edit made in another tool wins on the way back, and a Lorefile export imported back is identical, which `tests/ossie.rs` checks for every shipped folder.

**OWL, SKOS and SHACL** (`src/rdf.rs`, cargo feature `rdf`, on by default) are the W3C's ontology world (Protégé, GraphDB, Stardog, TopBraid, LinkML). `export --rdf` writes one graph as Turtle (written by our own pretty printer), JSON-LD, N-Triples or RDF/XML (Oxigraph's `oxttl`, `oxjsonld`, `oxrdfxml`); `import --from-rdf` reads all four with the same crates. No reasoner, no triple store. The mapping:

| Lorefile | Standard | Notes |
|---|---|---|
| Space (`name`, `description`, `version`, `namespace`, `prefixes`) | `owl:Ontology` with `rdfs:label`, `rdfs:comment`, `owl:versionInfo`, `vann:preferredNamespaceUri`, `sh:declare` per prefix | `lorefile:formatVersion` marks a graph Lorefile wrote |
| Domain | `skos:ConceptScheme` with `rdfs:label`, `rdfs:comment`; entities `skos:inScheme` it | `lorefile:types` keeps the order |
| Entity | `owl:Class` with `rdfs:label`, `skos:prefLabel`, `rdfs:comment` | `tags` → `dcterms:subject`; `owner` → `lorefile:owner`; `source` binding and inline `instances` → `lorefile:source`, `lorefile:instances` (`rdf:JSON`) |
| Field | `owl:DatatypeProperty` with `rdfs:label`, `rdfs:comment`, `rdfs:domain` the entity (an `owl:unionOf` when shared), `rdfs:range` an XSD type | string and enum `xsd:string`, integer `xsd:integer`, number `xsd:decimal`, boolean, date, datetime `xsd:dateTime`, json `rdf:JSON` |
| How an entity uses its fields and links | one `sh:NodeShape` (also `lorefile:EntityShape`) per entity, `sh:targetClass` it, one `sh:property` per field and link: `sh:path`, `sh:name`, `sh:description`, `sh:order`, `sh:datatype` or `sh:class` | `required` → `sh:minCount 1`; enum `values` → `sh:in`; many-to-one or one-to-one → `sh:maxCount 1`; `key` → `lorefile:key`; `unit` → `lorefile:unit`; the cardinality text → `lorefile:cardinality` |
| Link | `owl:ObjectProperty` with `rdfs:label`, the sentence as `rdfs:comment`, `rdfs:domain`, `rdfs:range` | many-to-one and one-to-one also `owl:FunctionalProperty`; one-to-one and one-to-many also `owl:InverseFunctionalProperty`; edge properties and edge tables → `lorefile:properties`, `lorefile:edgeSource` |
| Glossary term | `skos:Concept` with `skos:prefLabel`, `skos:definition`, `lorefile:means` (and `lorefile:meansName`), and `skos:altLabel` on what it means | |
| Guardrail | `sh:NodeShape` with `sh:severity` (`sh:Violation`, `sh:Warning`, `sh:Info`), `sh:message` (its name), `rdfs:comment`, `sh:targetClass` (or `sh:targetSubjectsOf` the link) | the rule always as `lorefile:cel`, with `lorefile:appliesTo`, `lorefile:rationale`, `lorefile:owner`; a conjunction of `x in [...]`, `x >= n` and friends, `x == v` and `has(self.x)` also becomes native `sh:in`, `sh:minInclusive` …, `sh:hasValue`, `sh:minCount`; anything else is `lorefile:celOnly`. A guardrail on an action gets `sh:deactivated true`, because it is a condition for that step and SHACL checks every row at any time; one on an entity or a link is true of the thing at any time and stays on (0.3.0 release review, O6). Every shape names the actions whose check runs it (`lorefile:action`, from `checked_by`, an action that skips it left out) |
| Action, metric, function, source | `lorefile:Action`, `lorefile:Metric`, `lorefile:Function`, `lorefile:Source` with `rdfs:label`, `rdfs:comment` and the object as `lorefile:definition` (`rdf:JSON`) | valid RDF that other tools store; a changed `rdfs:comment` wins on import |
| File layout and order | `lorefile:file`, `lorefile:order` on each node | so an export imported back is identical, file for file |

The `lorefile:` vocabulary lives at `https://lorefile.dev/vocab#`. Import has two modes per node: a node Lorefile wrote (it carries `lorefile:file`, or it is a `lorefile:EntityShape`) is restored exactly; anything else is read the way the standards mean it, with `rdfs:Class` and schema.org's `domainIncludes` / `rangeIncludes` understood, `owl:hasKey` as the key, `rdfs:subClassOf` as `extends` with the parents brought along (`--no-parents` keeps a `subclass-of:` tag), SHACL property shapes as guardrails (`sh:minCount` → `has(self.x)`, `sh:in`, ranges, lengths, `sh:pattern` → `matches`), and a report of what was guessed, dropped (statements for reasoning, links to classes not imported) or kept for a person (SHACL with no CEL form). `--only` and `--depth` cut a large vocabulary down. Like the Ossie import, the files are compiled over the target folder first and nothing is written unless that compiles; no existing file is overwritten. `tests/rdf.rs` round-trips every shipped folder, checks the four formats carry the same graph, imports a slice of schema.org, and checks that a SHACL shape becomes a guardrail `check` enforces.

## 19. Evidence grades: who stands behind each definition

Built 2026-11-26 from `specs/2026-11-27-evidence-grades.md`. Agents read a definition another agent guessed yesterday in the same voice as one Finance checked against the ledger; grades make the difference visible, without letting an agent promote itself.

| Grade | Means | Set by |
|---|---|---|
| (none) ungraded | nobody has said | existing spaces, hand-written files, imports, copies |
| proposed | an agent wrote it, no person has looked | the save gate, for an agent's direct write (`--allow-edit`) |
| accepted | a person stands behind the words | a person's edit or Accept in the page, Looks right, Vouch for all (never-graded things only), `lorefile trust accept` |
| checked | a person ran it against real rows and it was right (who, when, which source, what was compared) | Mark as checked…, `lorefile trust check`, or a person confirming an agent's `record_check` |

**Who opens which space** (`src/access.rs`, specs/2026-12-18-access-per-space-in-workspace.md, experimental). The folder a server starts on is one company's workspace; its people, tokens and connections are one list for the whole folder, in `.lorefile/`. One function, `Reach::open_as(space)`, answers "may this caller open this space, and as what?" for the owner, a person on the page, a person's token or connection, and an app's caller: the access it follows (a person's, read from `team.json` on every request, or what the app passed with `HostCaller::access`), capped by what its token or sign-in was given, narrowed by its own list (#78). The page's route and write gate, `/mcp` (`Hub.roles`), the Allow page, the notification stream, the name lists and `waits_for` all ask it; a space it answers `None` for is the 404 an unknown space gets, checked before the space is loaded. Nothing about access is ever read from a space's own files: what is in a space may only make things stricter.

**People** (`src/people.rs`, built 2026-11-27, specs/2026-11-27-people-areas-graph.md). Who owns and decides things is worked out on every load from owner fields, `trust.yaml`, the activity log and git authors (names only); `people.yaml` at the root, written by Lorefile only like `trust.yaml` (`edit::is_people_file` refuses raw and agent writes), keeps what can't be worked out: other spellings, teams, who left, pairs that are two people. An owner-only change by a person keeps a checked or accepted grade (`trust::owner_only`); a rename uses `trust::restamp_keep`, which keeps every grade as it was.

**Store.** One `trust.yaml` per space (`src/trust.rs`), one flow-style line per graded thing under `metrics`, `bindings`, `terms`, `guardrails`, written only by Lorefile. Not a key on each fact: agents write the fact files, so a grade there would have to be filtered out of every agent's text; inserting it would also rewrite hand-written files and turn every waiting proposal stale. `edit::apply` and `apply_files` refuse `trust.yaml` unless the write is Undo, which covers agents and the page's raw editor in one place; a `grade:` key in a fact file is an unknown key (E001).

**Fingerprint.** Each line carries `of`, the first 12 hex characters of an FNV-1a hash (written in the crate, stable across Rust versions) of the thing as compiled, with keys sorted and `file` left out; a binding's covers its entity name, key and `source:`. A metric's and a binding's also carry the definition of every source they read (its description left out), so re-pointing a source stops, or for an agent queues, every grade that depends on it; a word written twice is one graded thing covering every meaning. A thing that no longer matches counts as ungraded and `validate` warns W113; an entry naming nothing warns W114; nonsense (checked without a source, a word marked checked, an empty `of`) is E018. A space with no `trust.yaml` compiles with exactly the diagnostics it had.

**The gate.** Inside the save gate (`edit::stamp_for`), the ontology before and after a change is compared kind by kind: new and changed things get the saver's grade (agent → proposed, person → accepted; the person who accepted a proposal, not the agent who wrote it), deleted ones lose their line, and a person's words-only change to a checked metric or guardrail keeps the check with a fresh `of`. The entries are laid over `trust.yaml` as it is on disk, under a lock file in `.lorefile/` (stdio `mcp` and `serve` are separate processes), and the file is written before the facts in the same commit, so a crash leaves a harmless W114 orphan and never an unflagged fact. Undo does not restamp: the file goes back entry by entry with the facts (`trust::merge_undo`). `mcp::Server::propose` asks `edit::graded_overwrites` first and queues, even with `--allow-edit`, any agent change that would alter or remove an accepted or checked thing, saying which and why. `record_check` (`patch::plan_check`) is always queued, as a proposal with a `check` claim instead of a file.

**What agents read.** `summary` gets one Trust line (only when the space has a `trust.yaml`) and marks proposed things UNVERIFIED and checked things with date and source; `describe` returns `trust` with `say`, a sentence the agent can use as it is; the server's instructions tell agents to say "unverified" before relying on a proposed definition and never to add numbers of different `basis`. `validate` verdicts do not change (an unreviewed blocking rule still blocks, failing safe); `unverified` names the unreviewed rules and data bindings the answer relied on, each rule result carries `grade` once the space has a `trust.yaml`, and `where_is` returns the binding's `trust`. An agent's `record_check` carries the fingerprint of what it compared, and a person's click is refused when the definition has changed since.

**basis.** A separate optional key on metrics and variants (`transactional`, `attributed`, `modelled`, `experimental`): what kind of number it is, part of the definition and graded with it.

**Export and import.** RDF: `lorefile:trust` on the graded thing (`lorefile:bindingTrust` on an entity), plus a `lorefile:Grading` record that is also a `prov:Activity` (`prov:wasAssociatedWith` a named `prov:Person` or `prov:SoftwareAgent`, `prov:endedAtTime`, `prov:used` the thing and the source). Ossie: the whole book in the root `lorefile` extension, and `ai_context.instructions` "Unverified: …" on a proposed metric or dataset (Ossie 0.3.0.dev0 has no native review-status field). Imports start ungraded; the claims are counted in the report (unreadable ones too); no imported object may name `trust.yaml` as its file; `--keep-grades` restores, for a team's own export, the grades that still match and that the compiler accepts. A copy of a space leaves `trust.yaml` behind.

**Not done.** It grades definitions, not answers; it runs no check; it is as tamper-proof as the repository's review; "Priya" is a typed name until accounts exist. Grades on entities, fields, links, functions, actions and sources, and rules that read a grade, are in the backlog.

**Known questions (0.4.22, preview `known-questions@1`).** A known question is a kind of its own (`src/questions.rs`, not `schema.rs`, so `stability/format-5.txt` is untouched), graded as `trust::Kind::Question` in a `questions:` section of `trust.yaml` with the same three grades. Its fingerprint covers the recipe (`answer`, `uses`, `params`, `run`) and the fingerprint of each definition it uses, so a check lapses when something it uses changes; a save leaves the old check record as it was (`Regrade::Leave`) so the answer can say who checked it and what changed. `can_answer` (`src/answer.rs`) reads the space's files only: no data layer is passed to it, so it can't read a row, and Lorefile never runs the recipe.

**Flags (0.4.22): an answer said to be wrong.** Grades are about definitions; a flag is a person saying an answer built on some of them was wrong (`src/flags.rs`). It is one JSON file under `.lorefile/flags/`, beside the space and never in git or the YAML, holding who, when, a note of at most 500 characters, and each definition with its fingerprint when flagged, so "It's fixed" can say whether anything changed on `main` since. A bucket keeps each flag by a plain name (`flag-<id>.json`) rather than in `current.json`'s card folders, because Lorefile 0.4.10 to 0.4.21 refuse a card folder they don't know and leave a plain name alone. Closing a flag as right writes an ordinary decision (`add_decision` with `extra.answers_flag`), so what the next AI reads comes from the YAML, not from the flag.

**What AIs read (0.4.23): counts, not a log.** `src/usage.rs`. A server counts from its own answer, after the private guard: `mcp::Server::count_use` runs at the end of `call_tool_plain` and names what the answer read by name (`describe`, `where_is`, `constraints_for`, `validate`/`check`) or showed in a list (`search`, `list`, `neighbors`, `path`). Only HTTP `/mcp` counts: `serve` wraps `hub.handle_body` in `usage::counting`, a thread-local, so stdio, the page's tool box, the library and the CLI never do, and no `Hub` field changes. A name is counted only when main's public view holds it (`Server::usage_seen`), so a private definition, or one only on a person's branch, never reaches the file. Counts wait in memory (`usage::Book`, one per space in `serve::Ctx`); a count never writes by itself, since it comes inside a read. They are written with every save the server makes (inside the bucket's save, with `flush_for_save` / `put_back` if that save doesn't go in), once they have waited 10 minutes (after a request, and on `serve::usage_timer`'s once-a-minute look, which on a bucket saves inside `Home::write` and takes in what that save brings, as a request's look does), and when the space closes (`Drop for Ctx`). Each definition main has is noted once a day (`Book::see`, `Entry::first`): how old one nobody graded is. The file `.lorefile/usage.json` keeps names and a count per UTC day for 35 days, never a row, an argument, a person or a time of day. A bucket keeps it by a plain name and joins two servers' copies by adding (`usage::add_up`: theirs plus what ours added since the base), never "the later wins"; unlike the `SEEN` files, its save stands in another server's way, so the second server lines up and saves again. Needs you's `unread` group (`usage::unread`) is the page's and MCP's one function. Nothing here is read by `validate` or `search`.

**Who a thing waits for (0.4.23).** `needs::waits_for` is the one rule: a definition's owner, else its area's owner and reviewer (each once), a team nobody, a person People marks as left handing it to the area. `needs::for_person` builds "what waits for this person" from main's Needs you (`Around`, plus the suggestions waiting in `Around.pending`) and the person's own asks and branches, each item with a stable id and a page fragment; a caller who may not see private definitions gets those held back and counted. `GET /api/needs?for=me` answers it for the person the request signs in as (a team person, or the app's `identify`, whatever name the page sends) and reads main; MCP `needs_you` gives it as `for_you` to a person's own AI. Events carry the same rule: `for` and `page` on `proposal_created` (worked out only when somebody listens), and `review_asked` / `review_answered` from `/api/draft/ask` and `decide::accept_draft`, `accept_some` and `give_back`. The flags' "yours" asks `waits_for` too. Lorefile opens no connection and keeps no address: an app turns this into mail.

## 20. A file is learned, not stored

Built 2026-11-27 from `specs/2026-11-27-learn-file.md`. When a person gives an agent a file (a monthly export uploaded to ChatGPT, say) and says "save this", Lorefile saves what the file *means*, so the next file of the same shape is read the same way by any agent. It never sees a row. The agent sends the file's name, its column names, up to five example values per column and some counts; `src/learn.rs`, pure functions with no I/O, turns that into a draft by fixed rules (field names from the headers, types from the examples, the key from the counts, a `table` from the file name without its date), and the examples are dropped when the call ends: they never reach YAML, a proposal, the activity log or history, and a description that quotes one is left out. Two tools: `match_file` reads only and answers same, changed, waiting or new, by column names alone, over every bound entity and over `learn_file` proposals still waiting (each records the entity and the normalized headers, `Proposal.learned`); `learn_file` turns the user's answers into ordinary `propose_patch` ops (`add_source`, `add_type` with `properties`, `set_source`, `add_metric`, `add_term`, or `add_property` for a changed file) and saves them through `patch::plan_many` and `propose_many` as one proposal, so the existing gate, grades and Accept apply unchanged. The rows' home is a new source kind, `from_user`: never readable here, and every surface (`where_is`, `instances`, `query`, `summary`, `describe`, the page) says the rows arrive as a file a person gives the agent. What does not count goes in the metric's `filter` and `caveats`, not a guardrail. Lorefile never computes the number: `read_it` is a recipe, and the agent applies it to the file with its own tools.

**A warehouse's table list (0.4.22).** `learn_schema` and `lorefile import --from-schema x.json` share one pure engine, `src/warehouse.rs`: tables, columns, keys, declared foreign keys, join counts the AI made and joins seen in query history in; patch ops out, through the same planner as every save (`patch::plan_many_unbounded`, the planner without the agent's 40-op limit, never reached from MCP `ops`). There is no field for a row or for query text. A join nobody counted is written as one open decision on the link (`source.kind: schema`), and `unverified` in `describe` and `where_is` is worked out from that decision while it is open: no new key, so the format stays 5.

## 21. Reviewing by meaning

Built 2026-11-27 from `specs/2026-11-27-review-flow.md`. A proposal is reviewed by what it means, not by its lines. `src/review.rs` compiles the space as it is and with the proposal's files laid over it (the same `check_many` the save gate uses), and compares the two thing by thing: entities and their columns, links, metrics, rules, glossary words, sources, functions and actions, with renames found by shape. It words the result for people (types as "money (USD)", recipes as "add up revenue, leaving out lines where refunded is true", rules as "refunded must be false") and turns the warnings a proposal adds into questions, three of them with a fix the screen offers. The page only renders `GET /api/proposals/<id>/review`.

Accept runs in a fixed order under a per-space decision lock (`.lorefile/decide.lock`, outside the save gate's own `trust.lock`): read the proposal again; if its files moved on, plan it again from its stored ops (or `learn_file`'s input without examples) on today's files, or refuse in words when it cannot be; check the fingerprint of what the screen showed; plan the person's fixes on top; then the save gate, one change with the agent as author and the person as committer (a proposal on its own branch, `proposals/<id>`: a merge commit "Accept: …" by the person, the agent's commit its second parent). History off, it keeps the before and after texts so Take it back can put them back while nothing else has changed them; history on, Take it back is that commit's Undo. A connection approved with "wait for me" gets edit mode off whatever `--allow-edit` says, which is what lets one server take ChatGPT's proposals and the page's Accept.

A `learn_run` proposal's claims are always planned again at Accept (`review::kept_files`), each decision signed by the person who accepts it (`review::by_person`): `by` becomes their name and `extra.accepted_on` the day, while `at` stays the run's day (the day it was decided) and `statement` stays the claim's words. `run::decision_for` writes the other facts beside the statement, `extra.reported_by: agent` and `extra.confirmed_in: chat | none` (with `extra.confirmed_by`, the run's person, for `chat`), never into it (#67). Under a policy that asks for approvers (#76), the last approver's Accept plans the stored ops again with `extra.approved_by` on each decision (`policy::stamp_approvers`), when they still plan to exactly the files the screen showed, and puts every name in each grade's `note:` (`edit::Note::approved`), the commit and the activity. The five names are Lorefile's (`decisions::OWNED_EXTRA`): `decisions::agent_problem` refuses them in an agent's ops and `decisions::agent_file_problem` in an agent's whole file, and the page's `/api/patch` stamps a person's decision `reported_by: person`, `confirmed_in: page` (`decisions::stamp_person_body`).


**How a changed file is written (0.4.4, #63).** What Accept writes is still a file a person may read as a git diff, so only the lines a change means should differ. The patch ops in `src/patch.rs` edit text where they can: one line (`set_line`, `set_approvals_text`), one item's lines (`splice_item`), lines added after an item (`record_lines`, `append_list_item`) or one top-level block (`with_top_key`); every other line and comment stays. What they write themselves, and every whole-file rewrite (an item that can't be found as text, a standalone link file, `people.yaml`, `migrate`'s fallback, the manifest's `format:`, Undo's and a draft's YAML merge, a big proposal's shared file), goes through one writer, `patch::write_yaml(before, value)`. `YamlStyle::of(before)` reads the file's style: the indent of a nested mapping, how far a block list sits in from its key (flush is 0), the line end and the last newline, skipping the lines inside a value (a block scalar, a string over several lines). A step wider than `MAX_KEPT_INDENT` (8) is not kept, so one line indented 20,000 spaces can't make every nested line written again that wide; such a file gets the house step. The first block list under a top-level key decides how lists sit, so a file that mixes styles comes out in that one; a file with no list gets the house style, lists two spaces in under their key, which every shipped file and `sheets::to_yaml` use, and so does a new file. The writer lays out mappings and lists itself and lets serde write every key and scalar exactly as it would in a whole file (its quoting, its `|-` blocks), moving a scalar's lines together. Its text is parsed back and compared with the value; if they ever differ, serde's own layout is written instead. Every save then passes each file through `edit::keep_line_ends`, before it is checked, proposed, written and committed: CRLF stays CRLF (0.3.6), and a file keeps whether its last line ends in a newline, whatever the op or the sent text did. Comments are still dropped by a whole-file write (`review::comments_lost` counts them for the review page). There is no setting: rule 1 allows no new manifest key in 0.4.x, and each file carries its own answer. A unit test writes every YAML file under `examples/` and `packs/` again and holds each to the same value with every list item at its column.

## 22. The home page and the Map

`GET /s/<space>/api/plane` (`src/plane.rs`) answers with one picture of a space: each entity with its traffic light and the reasons for it in words, how important it is and why, a glyph guessed from its name, the metrics that count it (matched on the source's connection and table) and the fields they use, the sources underneath, the agents above (OAuth connections that can reach the space, plus channels seen in its activity), and up to five waiting proposals as ghosts (`review::graph`, cached by proposal and the space's files). Lights roll up: an entity shows the worst of itself, its source, its metrics and its guardrails. `?version=` answers `{same: true}` when nothing changed, so the page can ask every 30 seconds.

Lights come from diagnostics, so every diagnostic that names one item carries it as `subject` (`validate::Diag`), and `review::questions` reads the subject instead of parsing messages.

The page draws Home and Map with the same code (`// ---------- plane ----------` in `index.html`): one SVG, a deterministic layout (best-first walk from the most important entity, on a square spiral per area), two projections (isometric and flat) and one camera transform for pan and zoom. Map's dragged cells and pins live in the browser's `localStorage`, never in the space. The plane carries names, words and grades only, never a row value or a metric's value.

## 23. Ready for a large space

Built 2026-11-28 and 29 from `specs/2026-11-28-readiness-build-spec.md`, work packages 1 to 12. The one idea: make Lorefile honest at 2,000 entities before anyone writes 2,000 entities. Before, it was built and tested for spaces of about ten: at 500 entities the Overview took 85 seconds to arrive, and at 2,000 an agent's `summary` was 181,000 tokens. The README's [Modelling a large space](README.md#modelling-a-large-space) is the user's side of this; what follows is what a contributor needs.

### 23.1 Measured, before and after

**How.** The three synthetic spaces of the spec's Part 1, with an airport's shape: each entity has 6 to 19 fields, a key, an owner, an area and a source; about 20% are kinds of another, up to 4 levels; about 3.3 links each, 70% inside the area, plus 5 hubs that 15% of all entities point at; about 1.5 guardrails each, an action for 30%, a metric for 15%, a word for half. a500 is 500 entities, 765 guardrails, 712 files; a2000 is 2,000 entities, 6,635 links, 2,988 guardrails, 2,797 files; a5000 is 5,000 entities, 16,580 links, 7,522 guardrails, 6,930 files. They were made by the spec's seeded Python generator; `tests/support/synth.rs` is the same shape in Rust, used by the tests.

**Where.** Apple M2 Max, 12 cores, 32 GB, macOS 26.3, release builds, `--no-examples`, `--no-auth`, 127.0.0.1, one run each, not averaged. *Before*: `main` at `643eb56` (0.2.0), 28 Nov 2026; the page numbers from the Ledger build of that day, and g2000 (a2000 with one guardrail) because the a2000 plane did not answer. *After*: `f72454d` (work packages 1 to 9 and 11), 29 Nov 2026, 50.3 MB. The machine is shared; the one-minute load average was 2.3 to 3.7 during every *after* run (the spec's line for a fair run is about 8). Scripts: the spec's `bench.py` (with one change: a large space's `/api/summary` is paged now, so the hub is named and the typical entity is the middle row of `/api/list`), a small save script like the spec's `mcpw.py`, and `scripts/page-check.py`. A cell reads *before → after*.

**Server and CLI**

| What | a500 | a2000 | a5000 |
|---|---|---|---|
| `lorefile validate` | 0.85 s → 0.13 s | 14.2 s → 0.46 s | 96.5 s → 1.20 s |
| Server start until it listens | 0.07 s → 0.07 s | 0.02 s → 0.04 s | 0.02 s → 0.04 s |
| `GET /api/spaces` (first; the picker loads the space) | 0.9 s → 0.10 s | 14.6 s → 0.41 s | 94.6 s → 1.11 s |
| `GET /api/summary` (first after the picker) | 1.9 s → 0.045 s | 17.6 s → 0.057 s | 105 s → 0.086 s |
| `GET /api/summary` (warm): what the page loads first | 0.45 s · 1.2 MB → 0.029 s · 16 KB | 1.33 s · 4.9 MB → 0.043 s · 28 KB | 4.6 s · 12.7 MB → 0.072 s · 51 KB |
| `GET /api/summary.md` (the full Markdown, by design) | 0.65 s → 0.006 s · 181 KB | 7.5 s → 0.021 s · 734 KB | 47.7 s → 0.058 s · 1.95 MB |
| `GET /api/plane` (the Overview; after: the far plane of a large space) | 85–91 s · 418 KB → 0.032 s · 135 KB (16 KB gzipped) | about 1.5 hours, not run → 0.14 s · 368 KB (45 KB gzipped) | not run → 0.37 s · 1.0 MB (112 KB gzipped) |
| `GET /api/plane`, nothing changed | 7 ms → 3 ms | 11 ms (g2000) → 12 ms | not run → 33 ms |
| A search sent while the first plane is worked out | waited for it | → 0.029 s, the plane 0.15 s | → 0.071 s, the plane 0.39 s |
| `GET /api/search?q=gate` | 7 ms → 7 ms | 30 ms → 27 ms | 77 ms → 72 ms |
| `GET /api/describe` of a hub (the page's API, not capped) | 4 ms · 19 KB → 4 ms · 19 KB | 17 ms · 62 KB → 14 ms · 62 KB | 41 ms · 151 KB → 37 ms · 151 KB |
| `GET /api/neighbors` depth 1 / 2 (not capped) | 21 / 115 KB, unchanged | 80 / 548 KB, unchanged | 205 KB / 1.3 MB, unchanged |
| Server memory after these | 41 MB → 40 MB | 130 MB → 101 MB | 111 MB → 226 MB (the whole plane is now kept per space and version; before, the a5000 plane was never worked out) |

**MCP over stdio** (tokens are bytes ÷ 4, an estimate)

| Tool | a500 | a2000 | a5000 |
|---|---|---|---|
| First call of a session (loads the space) | 1.8 s → 0.14 s | 16–25 s → 0.45 s | 100–148 s → 1.21 s |
| `summary` | 174 KB ≈ 45,000 tokens → 3.9 KB ≈ 1,000 | 707 KB ≈ 181,000 tokens → 10.9 KB ≈ 2,800 | 1.9 MB ≈ 483,000 tokens → 21.6 KB ≈ 5,500 |
| `search` (15 hits) | 3 KB → 3.7 KB | 4 KB → 4.2 KB | 4 KB → 4.4 KB |
| `describe` a typical entity | 8 KB → 6.0 KB | 8 KB → 6.4 KB | 4 KB → 7.5 KB |
| `describe` a hub (297 links at a2000, 735 at a5000) | 24 KB → 23.6 KB (whole: it fits) | 77 KB → 13.5 KB | 188 KB → 13.4 KB |
| `neighbors` depth 1 | 27 KB → 18.5 KB | 102 KB → 19.1 KB | 260 KB → 19.3 KB |
| `neighbors` depth 2 | 148 KB → 19.0 KB | 704 KB ≈ 180,000 tokens → 19.7 KB | 1.6 MB → 19.9 KB |
| `constraints_for` a hub | 1 KB → 1.1 KB | 1 KB → 0.7 KB | 1 KB → 1.1 KB |
| `validate` with a wrong action name | not run → 0.2 KB | 16.5 KB (all 626 actions) → 0.2 KB (the 8 nearest) | not run → 0.2 KB |
| `list(kind="guardrail")`, new | → 4.2 KB | → 4.1 KB | → 4.4 KB |
| `resources/list` | 60 KB → 24 KB | 62 KB → 24 KB | 65 KB → 24 KB |
| One small save, `propose_patch` with `--allow-edit` (add a word; describe an entity) | not run | 59 s; 57 s → 1.10 s; 0.94 s (1.16 s; 0.99 s when each is also a commit) | not run → 2.77 s; 2.31 s |

An agent's save on a server with `--allow-edit` compiles the space once more to see whether the change waits for a person. In a space that others beside it are built on, it also compiles each of those twice, unless the change waits already: about 0.3 s more for each when the base has 2,000 entities, and next to nothing for a small one.

**The page** (headless Chrome, 1440 × 900, from a cold server; *before* is a500 and g2000, *after* a500, a2000 with all its guardrails, and a5000; a screen's time is from the click until it is drawn, with the elements it put in the page)

| What | a500 | a2000 (before: g2000) | a5000 |
|---|---|---|---|
| First open until the Overview is drawn | 85 s → 0.94 s | 6.5 s → 1.40 s | not run → 2.39 s |
| The same page opened again | → 0.17 s | → 0.25 s | → 0.37 s |
| What the page loads first | 1.2 MB → 16 KB | 3.8 MB → 28 KB | 12.7 MB → 51 KB |
| Overview | 53 ms · 2,256 SVG nodes → 58 ms · 279 | 61 ms · 2,521 → 76 ms · 770 | → 107 ms · 1,670 |
| Graph | 56 ms → 66 ms | 69 ms → 81 ms | → 106 ms |
| List | 71 ms · 5,379 elements → 96 ms · 1,251 | 187 ms · 21,119 → 201 ms · 1,498 | → 310 ms · 2,068 (over the 2,000 a list may draw) |
| Entities screen | 36 ms → 58 ms | 214 ms → 103 ms | → 207 ms |
| Links screen | 125 ms · 19,215 → 64 ms · 1,186 | 592 ms · 76,995 → 63 ms · 1,180 | → 114 ms · 1,182 |
| Guardrails screen | 40 ms → 113 ms | (one guardrail) → 225 ms | → 810 ms |
| Browser memory (JS heap) | 10 MB → 7 MB | 19 MB → 8 MB | → 28 MB |
| A Layers view opened from its link (Guardrails only · Airside · not yet accepted) | | → 0.25 s to the Overview; List 62 ms; Graph 82 ms; the same 140 guardrails on all three | |

**What changed the numbers.** Validation and the plane were quadratic and cubic; they are linear now (§23.3 has the list). The picker and the first request load a space once and keep it. A save keeps the state its own check compiled instead of loading the space four times. Requests no longer queue behind each other (§23.4). Agents and the page get answers in pages (§23.6). What is still large, on purpose: `lorefile summary` and `/api/summary.md` (the full Markdown, for people and scripts), and the page's own `/api/describe` and `/api/neighbors`, which the page asks for one entity at a time.

**Found by these runs, not yet fixed:** at a5000 the List view draws 2,068 elements, just over the 2,000 it may, and the Guardrails screen takes 0.8 s.

### 23.2 The budgets

The spec's Part 2, on the machine above. Each is an ignored test in `tests/scale.rs` for a500, a2000, a5000 and the airport shape (`ap1100`): `cargo test --release --test scale -- --ignored --test-threads=1`. `LOREFILE_BIN` measures another build, `LOREFILE_BUDGET_FACTOR` scales the time budgets for a slower machine, and each size's numbers land in `target/tmp/scale-<size>.json`. CI does not run them yet: the budgets are this machine's.

| What | Before, at 2,000 | Budget at 2,000 | Budget at 5,000 | After, 2,000 · 5,000 (§23.1) |
|---|---|---|---|---|
| `lorefile validate` | 14.2 s | 1.5 s | 5 s | 0.46 s · 1.20 s |
| First request after start | 14.6 s, then 17.6 s again | 2 s, once | 6 s | 0.41 s · 1.11 s, once |
| `/api/plane` | about 1.5 hours | 0.5 s | 1.5 s | 0.14 s · 0.37 s |
| What the page loads first | 1.33 s · 4.9 MB | 0.2 s · 300 KB | 0.4 s | 0.043 s · 28 KB; 0.072 s · 51 KB |
| MCP `summary` | 707 KB | 24 KB at any size | 24 KB | 10.9 KB · 21.6 KB |
| Any MCP answer | up to 704 KB | 24 KB, then "more" | 24 KB | at most 23.6 KB measured |
| One small save | 57 s | 3 s | 8 s | 0.94–1.10 s · 2.3–2.8 s |
| First open until the Overview is drawn | does not arrive | 2 s | 4 s | 1.40 s · 2.39 s |
| A request while another is slow | waits for it | does not wait | does not wait | 0.029 s · 0.071 s, during the plane |

`tests/mcp_size.rs` keeps every MCP answer under the ceiling on a500 and follows each "Next:" to the end; `tests/mcp_loop.rs` walks summary → area → list → describe on a2000 in about 12,600 tokens (budget 15,000); `tests/freeze.rs` holds a save for 5 s and checks a search does not wait for it; `scripts/page-check.py` is the browser check, run by hand.

### 23.3 Linear: what was quadratic

- `validate::said_twice` (W115 to W117) groups recipes, tables, `where` parents, field names and words instead of comparing every pair, and visits the pairs it does compare in the old order, so the same warnings come out in the same order. Each rule is compiled once.
- `Ontology::from_raw` indexes links by `from`, by `to` and by name, each entity's area, kinds by parent, names and words by lower case, and bindings by table and tool. `outgoing`, `incoming`, `neighbors`, `path`, `constraints_for`, `summary_markdown` and `domain_of` use them.
- `plane::plane` finds guardrails through what they apply to (it was entities × guardrails × links), and gathers actions, words and area lights once.
- `Registry::summaries` keeps the space it loads for the picker. DuckDB opens on the first question about rows, not on every load. A written save hands back the space its check compiled, and the server and MCP keep it.
- `validate`'s text groups a flood: a code said more than 20 times shows its first 5 and "W101 × 412 · first 5 shown · --all for the rest". `--json` is unchanged.

Not done, on purpose: re-parsing only the files that changed (the budgets hold without it), and `spaces::fingerprint` still reads every file's date on each request (inside the search times above).

0.4.24 (the 16 Dec context-at-scale report, §23.13 and §23.14 too):

- `card::save_extras` finds the rows a save adds by a hash of each old row (`row_hash`: each field and its value hashed alone and added up, so field order doesn't count, as it doesn't for `==` on a map), and a match is still checked with `==`. An AI save on an entity with 100,000 rows: 194 s → 3.9 s.
- `people::Index` is `people.yaml` by fold, built once per loaded space (`Ontology::people_lookups`, a `OnceLock` beside `people_seen`; a new `Ontology` starts empty, so a private view never reads another's). `same_person` compares only names that share their first words, their squashed letters or all but one letter (`alike_candidates`), then decides each pair with the old test, in the old loop's order. W119, W121 and W181 look names up. 10,000 names: first answer 115 s → 0.6 s.
- What waits is read alone (`proposals::waiting`, §23.13), and the activity log is read from its end (`log_tail`).
- `validate`'s W194 and every op's 2,000-character cap on a description (`patch::check_descriptions`, in `plan_in`) keep one hand-written text from riding along with every `describe`.

### 23.4 How a request avoids the registry lock

Before, every page request and every `POST /mcp` held the one registry lock until it had answered, git included: one slow plane or one hung `git`, and the whole server waited. Now the lock is held only to find a space.

- `spaces::Slot` holds each space's state as an `Arc<Loaded>` plus a one-writer lock. A request takes the `Arc` (`Slot::read`) and works with no lock held. A save takes the slot for writing (`Slot::write`, a `Writer` that reads like the `Loaded`): one writer per space at a time, while readers go on with the space as it was until the save publishes the new state, never a half-written folder. Other spaces never wait.
- `Loaded` is shared across threads (DuckDB in a `OnceLock`); its picker line and owner names are worked out once per state. The fingerprint is taken before the files are read, so a change made during a read is seen next time.
- `serve::handle` finds the space under the lock, then reads or writes through the slot. `/api/spaces` and the owner picker load spaces with the lock let go. The MCP `Hub` (stdio and HTTP) locks the registry per lookup; a propose tool takes the space for writing, the others read.
- `edit` lets one git write happen at a time per repository, so two commits never meet at `index.lock`.

### 23.5 Git: a time limit and a back-off

Option B of the git-freeze notes. Every read-only git question runs through `edit::run_limited` with a 5-second limit and `GIT_OPTIONAL_LOCKS=0` (so `git status` never takes the lock a commit needs); a child still running is killed and reaped on its own thread. After a time-out Lorefile does not ask about that folder (or one it lies in, or one inside it) for 30 seconds, then asks once more. `LOREFILE_GIT_WAIT` and `LOREFILE_GIT_RETRY` (seconds) shorten both for tests.

`edit::git_root` says three things: a repository, none, or no answer, and no answer is never "no repository" (`Home::Unknown`, shown as "History: unknown right now"). While git is silent, a save that would commit is refused up front ("git did not answer within 5 seconds, so nothing was changed"), `--no-commit-edits` saves still go through, and nothing starts a second repository. Git steps that change things (add, commit, init) keep no time limit; the branch plumbing below goes through the same time-limited runner (`edit::plumb`).

**One door, two backends (#54, 0.4.8).** Every git question and write goes through the `History` trait in `src/history/`. `history::Shell` is the code above, moved unchanged (`edit::run_limited` and `edit::plumb` are now `history::shell::*`); `history::Builtin` (feature `git-builtin`, in `default`) is libgit2, linked in, which starts no process. `history::current()` picks once: with the feature, the built-in for every local operation, always (so the machine's git plays no part and nothing a sent folder's config names can run); without it, the git program. Push and Pull pick per call (`history::net`): the git program only when no token was given and a git program is present (on macOS by `xcode-select -p` or a git other than `/usr/bin/git` first on `PATH`, never by running `/usr/bin/git`), else libgit2's https and folder transports with the token for that call. The built-in writes each file into a commit as the bytes Lorefile wrote (no crlf or ident filter), takes git's own `index.lock`, and never deletes one; its errors are libgit2's in words, never `GIT_SILENT`. `history::root` keeps each folder's repository root while no `.git` appears or disappears on its path (one `stat` per folder up to `/`), so a propose, list, accept sequence asks once where 0.4.3 ran `rev-parse` 15 times. The test-only `test-history` feature lets a test pick a backend (`use_for_tests`, or `LOREFILE_HISTORY=shell|builtin`, read only by that build); CI's `history` job runs the history tests on both, the built-in with git taken off the machine.

### 23.6 Paged answers and the MCP ceiling

- **The size rule.** A space is large above 150 entities (`ontology::LARGE`). The MCP ceiling is 24 KB (`mcp::CEILING`) on every tool answer and resource. Small spaces, and every shipped example, answer byte for byte as before.
- **`summary`** in a large space (or a small one whose full text would pass the ceiling) is a map of fixed size: counts, the trust line, the areas (sub-areas under their top) with their entities, guardrails and most linked entities, the 20 most linked entities, and the calls that go deeper. It shrinks names per area, then areas, until it fits. `summary(area=…)` is the old text for one area; a top area too big for one answer lists its sub-areas. `Ontology::summary_markdown` (the CLI, `/api/summary.md`) is unchanged.
- **Pages.** `describe` of an entity too long for one answer gives the fields in full, 30 links a page by importance, counts by area and the next call; `neighbors` takes `limit` (50), `offset`, `area` and `link`, and around a hub gives the first ring and counts per area for the rings beyond; `constraints_for`, `instances` and `query` take `offset`; `resources/list` pages with MCP's cursor. Any other answer still too long has its longest list cut at a whole item. A cut is never silent: it ends with how many were left out and "Next:" with the exact call.
- **One question, three users.** `Ontology::select(kind, filter)` chooses for MCP `list` (and `search`'s filters), the page's `/api/list` and `/api/layers`. That is why a Layers choice and `list(kind="guardrail", area="Baggage", grade="not_accepted")` give the same names (`tests/layers.rs`).
- **The page loads in pages** (`src/page.rs`). Over 150 entities `/api/summary` keeps its keys but leaves the long lists empty and adds `paged` (counts, facts, samples). `/api/list` gives one page of one kind (100 rows, at most 500; `offset`, `sort`, `count=1`, the filters). `/api/plane` of a large space is the far plane: each area's first places, links between those, every entity's place (`order`) and the links between areas; `?area=` and `?names=` give entities with their links, `?list=1` the List view's rows. The whole plane is kept per space and version and the parts are cut from it. Answers over 1.4 KB go gzipped to a client that asks.

### 23.7 Branches without switching the folder

`src/branch.rs`, `src/mine.rs`. The space's folder always has `main` checked out, and every agent reads `main`, but a person's own AI (My branch, 0.4.20): it reads `main` with that person's branch laid over it (`mine::view`, cached by the branch's tip and main's state), `describe`, `search`, `list` and `summary` mark what comes from the branch, and `validate`, `check` and `constraints_for` answer from `main` with what the branch would change beside it. Who a caller is the AI of is `serve::person_branch`: a team person's token or connection, an owner's connection with `whose`, a host caller with `Verified::person_of`; never guessed from a name. Branches are made with git's plumbing and a temporary index (`GIT_INDEX_FILE`): `hash-object`, `update-index`, `write-tree`, `commit-tree`, then `update-ref` with the old value checked, the ref moved last. Every step goes through the history backend: with the git program, the time-limited runner (`history::shell::plumb`), so a git that stops answering leaves objects nobody points at, never a branch half made; with the built-in, an in-memory index, `Repository::commit` with explicit parents and no ref, then `reference_matching` with the expected old value, the ref still moved last.

- `drafts/<name>`: a person's page edits (`X-Lorefile: page` with a name, where the space's history is its own), planned on `main` with the draft laid over it and saved by `edit::apply_draft`. That person's requests (`X-Lorefile-Me`) get the draft laid over `main`, compiled once per draft tip and state of `main`; everyone else gets `main`. `/api/draft`: Publish (the save gate, then one merge commit "Publish N changes" by the person), Discard, Update my draft (a merge of `main` into the draft; a file both changed is merged line by line, else key by key, else refused naming it). `trust.yaml` is lined up entry by entry (`trust::merge_draft`).
- A person's own AI's saves (My branch): one commit each on that person's `drafts/<id>` (`edit::apply_draft`, through the same gate), by the AI's label, its id `s-` and the commit's first ten characters. What came after a save says so in the last lines of its commit: `Corrects:`, `Takes out:` (Take out, a revert), `Brings back:`, and on a commit that changes nothing, after part of the branch joined `main`, `Published:`. They are read only from a commit's last paragraph when every line of it is one of them, and a line of a reason or summary that reads like one is written `· Takes out: …` (`edit::defang`). Each save keeps its commits as steps (the commit before, the commit, its files), so Take out, Bring back and a partial publish lay on or take off each commit's own change, never a range that holds another save's. `mine::saves` reads the branch as cards. Publish of a branch with an AI's saves grades what it adds anew, accepted by the person (`edit::publish_branch`); a reviewer's Accept of part of it lays the saves it takes on `main` as one commit (`mine::publish_some`) and lines the branch up, `Published:` naming them.
- `proposals/<id>`: each queued agent proposal, from `main`'s tip, by the agent. `imports/<id>`: an import onto a space with content, and `propose_bundle` (`proposals::open_branch_kind` with `branch::Kind::Import`).
- Accept and Publish write the files to the folder through the save gate and commit a merge whose second parent is the branch's tip (`branch::merge_into_head`); the branch then goes. Take it back undoes the merge and opens the branch again.
- `GET /api/git/branches` and `/api/git/branch` feed History › Branches; History's list is `main`'s own line (`--first-parent`). Push and Pull still move `main` only.
- `releases/<id>` (`src/releases.rs`, 0.4.23): a name on `main`. One marker commit made with `commit_tree` (parent: `main`'s tip, files: exactly its, last lines `Lorefile-Release:` / `Lorefile-Release-Of:`) and `update_ref` with no old value, so it is made once and never moved; `main` and the folder never move. Not a `branch::Kind`: `Repo::list`, Needs you and the lanes never see one. Read with `releases::view`: the marker's tree as overrides on the folder (every other YAML file "gone", `private/` included), compiled once and kept (two a space, eight in all, by marker commit and main's private print), and guarded by main's private set joined to its own (`PrivateSet::join`): a release holds the old, public text of a definition made private since, and none of `private/`. `releases::since` compares the release and `main` as a caller who may not see private definitions reads them (`review::compare`), kept by main's state. Go back is `edit::apply_draft` of every definition file that differs (grades, People, `private/` left out). MCP: `Hub::releases_for` reads `release`, `summary`'s line and the `releases` answer before the call's server is built, and `Server::read_from` says what the answer was read from before the last private guard. The page reads one with `X-Lorefile-Release` (`serve::reading_release`), and every write and check it sends then is refused. Push, Pull and Sync don't carry releases yet (`releases::shared_ref` names the tag they would use).
- Names: the page sends its name on every request and a page write without one is refused (400, "Say who you are first"); scripts sending `X-Lorefile: write` keep writing to `main`. An agent on the login token is named from `initialize`'s `clientInfo.name` ("agent via MCP (Claude Code)"). Names are typed, not checked.
- `serve` and `mcp` with `--allow-edit` start history (`git init -b main`, "Start history") for each space of the user's with no repository; `--no-history` leaves it. A space inside another project's repository is never given one.

### 23.8 Format 3 in the loader

- **Sub-areas.** `schema::Domain` gains `areas: Vec<SubArea>`; an entity's `domain:` may be `Top / Sub`. `ontology::area_names`, `area_path`, `split_area` and `area_top` are the only places that parse a path; area lists put each area's sub-areas right after it, and asking for a top area includes them. A sub-area takes its area's colour; there are 14 (`schema::AREA_COLORS`).
- **Field sets.** The loader classifies a file with `field_set:` as a set (`Ontology::field_sets`). `from_raw` copies a set's fields into each entity that `includes:` it, after the entity's own, each marked with its set (`TypeDef::from_set`, `field_set` in `describe`); a prefix renames them (`start_` + `scheduled_at`). `own_properties` leaves them out, so W116 and the rule of three never count them. Problems are E026 and E027, collected like the kinds' (E020 to E024).
- **`sample:`** beside `source:` names readable rows for a binding whose real rows are elsewhere. `where_is` answers with the real source and the sample beside it; `instances` and the action check read the sample and say so in every answer. A kind that picks its parent's rows reads the parent's sample.
- **One logic file** may hold `metrics:` and `functions:`.
- **The number.** `Ontology::format_3_uses` lists what needs format 3; `validate` warns W118 when `format: 3` is missing, and `edit::format_needed` writes it in the save that brings the first use in. An older binary refuses the space with E019 before anything else. A space that uses none of these stays format 1 or 2.
- **`validate --layout`** (`validate::layout`, W124) checks the file layout for a large space; it never runs by default and never errors, because files are classified by content.
- Exports: Ossie and RDF write a set's fields on each entity and the sets in Lorefile's extension; the imports keep `includes:`.

### 23.9 The importer and bundles

- `src/sheets.rs` reads sheets (a folder of CSV files, one sub-folder per area, or an `.xlsx` through `calamine` behind the `xlsx` feature; a workbook over 50 MB, or whose parts say they unpack to more than 200 MB or 200 times over, is refused before `calamine` opens it) into one book, then builds the Part 6 layout from it. Every file it writes is parsed back and must read as meant. Names with a path separator, `..` or a leading `.` are refused. Credentials (by column name or by the look of the value) stop the import. Guardrail ids are assigned from the prefixes already in use; an id in the space is never given to a new guardrail, but a row with no id that matches one the space has on the same thing (the same rule with spaces and line breaks aside, else the same name) keeps that one's id, so the same sheets imported twice add nothing. Owners become `people.yaml` teams. Everything is graded "proposed" by `--by`, and worded as that person's import wherever a grade is said (`trust::imported_by_person`: the stamp, `summary`, `check`, the plane's reasons and waiting proposals), never as an agent's.
- Nothing is written unless the result compiles over the target folder. Into a new or empty folder, the files are written (`Landed::Written`). Onto a space with content, things it already has exactly are left alone, a changed thing replaces a file that holds only it (else it is left for a person), new list items go in new files, and the rest becomes one proposal of kind "import" on `imports/<id>` (`Landed::Queued`, through `bundle::queue`).
- `--from-schema` turns a column list into the same book (`sheets::schema_book`): one entity per table, bound to it, database types read as field types.
- `src/bundle.rs` is `propose_bundle`: up to 500 files and 5 MB (`bundle::MAX_FILES`, `MAX_BYTES`), YAML only, relative paths inside the space, nothing under `.git` or `data/`, no symbolic link on the way, never `trust.yaml` or `people.yaml`. Compiled and checked as a whole; new errors refuse it. Then one proposal of kind "bundle" on one `imports/<id>` branch, never written straight away. `/mcp` takes bodies up to 12 MB so a 5 MB bundle fits once JSON escapes it.

### 23.10 Review at size

`src/review/big.rs`, for a bundle, an import, or any proposal of more than 20 files (`large_by_shape`), and one whose changes come to 50 or more.

- **Checked once per version.** The proposal is laid over `main`, compiled and checked as a whole once (`Big`), kept per proposal version (its status, its accepted groups and its files' fingerprint) and space version. The summary (`GET /api/proposals/<id>/review`), every page of cards (`/changes?group=&offset=`, 50 cards, grouped by entity) and every group read that one result. `/api/proposals` lists a large proposal without its texts (`slim`, `files_count`) and makes its card from the stored summary; the plane draws no ghost for it and never compiles it; an agent's error hint reads the names a bundle stored (`names`).
- **Cutting groups.** Each thing a file of the proposal defines belongs to the area of the entity it is about (a link to its `from`, a guardrail to what it applies to, by entity, link or action, an action to its input, a word to what it means, a metric to what it counts) and to a kind; a sub-area's top goes with it. A file whose things are all in one group goes whole. A file holding several groups' things (the glossary, `ontology.yaml`'s areas) goes as `main`'s text with only the group's items laid in, written back through `serde_yaml`, so its comments are lost; items the proposal leaves as `main` has them belong to no group. A source or field set goes with the first group that reads it. What belongs to no group (by area, a function or a metric that counts no entity; always, the space's own keys: `params:`, `time_zone:`) waits for Accept all. Before anything is written, `only_shown` compiles `main` with the group's files alone and compares: each line of that must stand on one of the group's cards, else the press is refused and says what would come with it. What a group points at in another group is its `needs`; the summary names it and `take` lists the groups to accept together. `POST /api/proposals/accept_group` refuses a group without what it needs, and when the save gate still finds errors naming things the proposal adds elsewhere, it names those groups too and writes nothing.
- **`branch::rebase_rest`.** An accepted group is one merge commit on `main` of its files (through the save gate, graded "accepted" in the same write). What is left is committed again onto the new `main` tip as the `imports/<id>` branch, with a temporary index like every branch commit, and the proposal keeps the files left with `main`'s text as their `before` and records the group (`accepted_groups`). The last group marks it accepted and closes the branch. A proposal accepted in groups has no Take it back: each group's merge is undone from History.
- **`.lorefile/writing`.** A save holds this marker while it writes a space's files. A reader in another process (an agent's `lorefile mcp`) waits for it to go and reads again if the files changed while it read, so it sees `main` from before or after, never half; inside the server, readers keep the old state until the save lands (§23.4).
- **History of a big commit.** `/api/git/log` lists a commit's first 50 files and `files_total`; `/api/git/show` of a commit of more than 50 files lists its files first, 200 a page, each with lines added and removed (`file=` gives one file's diff). A merge shows its diff against its first parent.
- **The library takes it whole** (0.4.4, #58). `Space::accept` calls `decide::accept`, the code behind the page's Accept all, for an import or a bundle as for any proposal: one save, one merge of `imports/<id>` when the folder's history is its own, the branch closed, one record. It never accepts a group. `Space::proposals` compiles each import or bundle once per call (`big::fresh`, the same check as `get` without its cache, since the space may change between two calls) for `Waiting::areas` (the summary's area groups and how many definitions each holds; a definition in a top area and its sub-area counts in both) and `Waiting::definitions` (its total, in definitions, not edits). Before that, the listing runs the per-file checks of `edit::apply_files` (path, `trust.yaml`, `people.yaml`, a link out of the folder, empty text), so `acceptable` is false, with the accept's reason, wherever the accept would refuse; `planned_file` never reads a path outside the folder.
- **Measured** (§23.1's machine, release build): a 1,977-change bundle (`synth::draft(312)`, 426 files) on a2000 reviews in 0.69 s cold and 0.03 s warm, and one area (Runways: 45 entities, 292 changes) is accepted in 2.16 s; in Chrome, from clicking Review to the summary drawn, 0.76 s cold. On a500: 0.24 s, 0.02 s, 0.97 s and 0.30 s. `tests/review_big.rs` holds it (the size check is release-only and ignored).

### 23.11 Examples on request

The binary carries the list of large examples, not the examples: `examples.lock`, compiled in with `include_str!`, gives each one's address and SHA-256 (it is empty: the examples repository does not exist yet). `src/examples.rs` fetches one only when a person names it, with `curl` and fixed arguments (no shell, https only, time and size limits), checks the SHA-256 before a byte is unpacked, unpacks only plain files and folders inside the example's own folder into a new folder, compiles it, and renames it into place only when it loads. The small examples and packs stay inside the binary, so a first run works offline.

### 23.12 MCP sessions and the notification stream over HTTP

A space's files can change outside the server (an editor, `git pull`, a sync tool). Over stdio the one client's `Hub` keeps `changed` across calls and says so in a note (#39). Over HTTP every request builds a fresh `Hub` on a `Slot` every session and the page share, so whichever request found the change would see `Slot::read`'s reread flag. Instead (#61):

- **Sessions.** `initialize` gives every caller an `Mcp-Session-Id`. `serve::Ctx::sessions` keeps, per id, whose it is (`Holder`: the owner, a named token's name and creation time, or an OAuth connection's id, never the bearer, which a refresh changes), the client's name, each space's fingerprint as the session last read it, and a pending note; at most 10,000, the one used longest ago dropped, and at most 200 for one named token or OAuth connection, whose own oldest goes first (the owner has no share, only the total); in memory only. Another caller's id, or an unknown one, is 404, and the client starts again.
- **The note.** The request's `Hub` gets the session's map (`Hub::seen`) and pending flag (`Hub::changed`). `with_space` compares the fingerprint of the state it reads with the one the session last read; a space it never read is no change, and its own save is recorded as read. A caller who may not read private definitions compares `Loaded::shown`, the fingerprint without each folder's `private/` files (`spaces::fingerprints` makes both in one walk), so a change only there tells it nothing. The note is `mcp::CHANGED_OUTSIDE`, the stdio sentence, and the map and the flag go back to the session once the answer is built.
- **The wake.** `Registry::on_change` is told, with the space's id, each time a slot keeps a new state of a space (a reread that found changed files, or a save; never a first read). The server raises that space's count in `Ctx::changes` (`Changes`: a count per space and one for the rest under a `Mutex`, and a `Condvar`). Nothing watches files and no thread polls: on a quiet server a stream hears nothing until a request reads the changed files.
- **The stream.** `GET /mcp` with `Accept: text/event-stream` runs on its request's thread: it writes its own head (chunked on HTTP/1.1) through tiny_http's raw writer and flushes each event. It waits on `Changes` for at most one keep-alive tick (15 s): woken by a count of one of its spaces, it compares the kept fingerprints (no file is read) with what it said last, or with what the session read, and sends `notifications/resources/list_changed` when one moved. On the other count or a tick it checks its session is still there and its holder still let in (`tokens.json` read again when it changed; the connection not disconnected). At most 32 streams, 4 for one named token or OAuth connection (`Ctx::streams`, `open_stream`); one ends when a write fails (the client went), on `DELETE /mcp`, a revoke or a disconnect, after 24 hours, or when the server stops (`Running::begin_stop` stops `Changes`, so `stop` does not wait on a stream). A host's events (#74) can wait on the same counts.

### 23.13 Settled suggestions (0.4.24)

Every suggestion used to stay in `.lorefile/proposals/` as a card of its own, with the whole text of every file it touched before and after, and every request read all of them. Now a card waits in `proposals/` while it waits, and a while after it is decided. Once 50 decided ones are there (`settled::SWEEP_AT`), they move into `settled/` a piece at a time: the piece (`settled/<stamp>-<print>.jsonl`, up to 200 whole cards, never changed again), then the index naming it (`settled/index.jsonl`, the cards without the files' texts, newest first, rewritten whole), then that piece's cards leave `proposals/`, each only if it is still what was read. A step that fails takes its piece back; at most 10 pieces move in one call (`SWEEP_PIECES`), the rest on a later one. The move takes the decision lock (`SpaceLock::try_take(DECIDE_LOCK)`) and never runs in a store's space, where git could see `.lorefile/`, or in a bucket's working copy outside a request that saves (`bucket::writing()`).

`proposals::waiting` and `waiting_count` read `proposals/` alone; `list` adds the settled ones from the index, marked `slim`; `get`, `lookup` and `list_whole` read a piece for a whole card. A card written again after it moved (Look again, Take it back) is in `proposals/` again and wins. A bucket keeps the index and pieces by plain names (`settled.jsonl`, `settled-<piece>.jsonl`), which 0.4.23 leaves alone; `bring` doesn't fetch pieces, and `bucket::bring_settled` fetches one when one of its cards is asked for. Pieces are never merged or deleted yet.

### 23.14 People's views, by memory (0.4.24)

A person's view (main with their branch laid over it) is a whole compiled copy of the space. `mine::VIEWS` keeps one per (space folder, branch), shared by the page and the person's AIs, within a memory budget (`VIEW_MEMORY_MB = 300`, `ServeOptions::view_memory_mb`), with 64 at most. `view_bytes` estimates a view's live memory from what it holds (320 KB + 1,200 bytes a definition + 540 a decision + 165 a row value, counted with a counting allocator); before one is kept, the views read longest ago go until it fits, and one larger than the budget is not kept. A host's `close` (and its close of the least used) and `Server::stop` call `forget_views`. Release views (`releases.rs`, 8 kept by count) are not under the budget yet.

## 24. The library and the program (0.4.1)

One crate, two targets (`specs/2026-12-03-library-crate.md`). `src/lib.rs` declares every module, all private, and makes public only `src/api.rs` (`pub use api::*`): `Space` and its answers. The program's code is the library's private `cli` module (what `src/main.rs` held until 0.4.0); `src/main.rs` is three lines that call `lorefile::__cli_main`, a door hidden from the docs. So the program reaches the internals the library keeps private by being inside, not by reaching in.

```
src/main.rs ──► lorefile::__cli_main ──► cli (clap, commands) ──► serve, oauth, examples, mcp::run_stdio …
                                                                         │
a Rust app ──► lorefile::Space (src/api.rs) ──► mcp::Server::call_tool ──┴──► rules, task, data, patch, proposals …
                                         └──► patch::plan_many, edit::apply_many (plan), validate (report)
```

- **The same path as MCP.** `check`, `summary`, `where_is` and `propose` build an `mcp::Server` for one call (a local caller, edits off, no history, `with_whole`: never cut to the size ceiling) and type its JSON answer. A private definition is held back by the code that holds it back for MCP (`call_hidden`, the last guard), so the two can't drift.
- **`plan` has no MCP tool beside it**, so it applies MCP's guards itself: the last guard (`Scrub`) over its refusals and summary, `hold_back_diags` and the last guard over its diagnostics, and a file's text held back whenever the scrub would change it (it names a private definition) or the file holds one. Every caller, asked either way, gets a file with W130's values masked (`sources::mask_secrets`); a file whose flagged setting is a list or a map (its keys can say the secret), or whose secret can't be masked by its written value, is held back whole. `validate()` holds back a `private/` file's words itself, since a file that doesn't parse names no definition.
- **Accept and Set aside** (0.4.2, #31) call `decide`, the page's own functions, under the space's decision lock and on the files read again: `Space::accept` adds only what a page screen does for itself (a person's name checked like `run::person_ok`, the private gate, the fingerprint of what the person was shown, and a refusal for a proposal on a branch of a history the folder doesn't hold). Since 0.4.4 (#58) it adds no size or shape gate: an import and a bundle are accepted whole, as Accept all takes them (§23.10).
- **The Markdown view** (0.4.4, #59). `src/markdown.rs` needs nothing of the program (its parser is its own; `sha2`, `serde_yaml` and `serde_json` are the library's), so it is no longer behind `cli`. `Space::export_markdown`, `markdown_notes` and `import_markdown` call what `lorefile export --markdown` and `import --from-markdown` call (`private::for_export` for the view, `markdown::scan`, `export`, `ids`/`layout`/`render`, `read_notes`, `plan_changes`, then `bundle::queue` with kind `import`), on the space read again from disk, and refuse in the program's words; `markdown::resolved` is shared with the program. The import is a person's (`Sam via library (app)`, the name checked as `Decider::person`'s), and opens `imports/<id>` only where `Space::accept` can merge it back (the folder's own history).
- **The `cli` feature** (on by default; `rdf` and `xlsx` turn it on) is the program: clap, tiny_http, getrandom, flate2 and tar, and the modules `cli`, `serve`, `oauth` and `examples`. Off (`default-features = false`), the library compiles without them; CI builds it that way, checks its dependency tree and runs its own tests: the doc tests, `tests/library_alone.rs` and the pins (a test that runs the program says `#![cfg(feature = "cli")]`).
- **The guard.** `stability/api.txt` is generated from `src/api.rs`'s syntax tree (`syn`, test builds only): every kind of public item with its `#[serde(..)]`, and the private fields an answer serializes; a `pub use`, a `pub mod`, a macro call or a `cfg_attr` stops it being made, and a test finds no `#[macro_export]` anywhere in `src/`. `api-0.4.txt` is the list 0.4.1 shipped, and no later 0.4.x list may lose or change a line of it. Three more tests: `lib.rs` exports nothing else, no internal type appears in a public signature, and `Space` and `Error` are `Send + Sync`.
- **Tools and the caller from an app** (0.4.4, #55). `lorefile::ToolSet` is the library's own copy of `mcp::ToolSet`, converted privately (a hand-made `Only` list is read again by `mcp::ToolSet::parse`, so it holds tools only). `ServeOptions::tools` is `serve::start`'s set (`Ctx.tools`, "this server was started with"); a named token's own set still wins in `serve::caller`'s answer. `McpSession` keeps the converted set and the bound caller it checked at `open` with `approvals::acts_as_flag`, and its hub sets `tools` ("this session was opened with") and `connection` only, never `unnamed`, so a client's `caller` is ignored with `check_caller`'s note rather than refused.
- **Named tokens from an app** (0.4.4, #56). `lorefile::Tokens` (the `serve` feature) calls `tokens::add`, `list` and `revoke`, the functions `lorefile token` calls, so the name rule, the 100-token ceiling, `tokens.lock` and the file are one code path; `add` and `revoke` say `tokens::Fail::Refused` for what was asked and `Fail::Io` for the file, which the library maps to `Error::Refused` and `Error::Io`. The server's live view of the file, `tokens::Tokens` until 0.4.3, is `tokens::Live`. A listed token is typed once, `tokens::Row`: the page's `GET /api/tokens`, `lorefile token list` and `Tokens::list` all read it. `Tokens::open` and `list` make no folder; `add` makes `.lorefile/` as `token add` does.
- **Where the sign-in's files are** (0.4.8). `src/signin.rs` answers it for `auth.toml`, `tokens.json`, `oauth.json` and `oauth.key`, and `serve`, `tokens` and `oauth` all ask there: the file in `.lorefile/`, or its successor at `<git folder>/lorefile/<served folder from the top>/` when git holds that one, could commit it (the `.gitignore` beside it is not Lorefile's, or is tracked), or can't be asked. "Holds" is `history::held`: the index or `HEAD` has the path, or the repository has the same text in any commit. It asks the repositories whose `.git` is at or above the folder where it really is, about the file and each part of the way to it from there (a submodule at `.lorefile` is one entry of the repository around it); a `.git` on that way is a yes without a question. No answer is never a no: one that can't be opened, or fails part way, counts as holding the file, since some are made that way by whoever one clones from. Once there is a successor it is used and git is not asked again. A git program that did not answer in time is asked once more at the start, with a minute for each question (`shell::patiently`), and a running server keeps its named tokens while a question has no answer. `signin::line` is the one line `serve` starts with about all four files. `proposals` uses the same question for the approvals in a waiting proposal. `spaces::own_path` is the one way to a file under `.lorefile/` that is about to be written, and refuses a link on the way; `history::stays_here` keeps those files out of Lorefile's own commits.
- **A space kept in a store** (0.4.8, #72, experimental). `Space::open(Arc<dyn Store>)` reads a space through an app's store (`src/store.rs`). The code reads and writes a space by its root path everywhere, so a store's space gets a root of its own, an *anchor*: a path no folder can ever have (below `/dev/null` on Unix, below the program's own file elsewhere), bound to the store in a registry while a `Loaded` holds it. The few places that touch a space's files ask through `store::read`, `is_file`, `is_dir`, `read_at` and `is_file_at`: for an anchor they ask the store, for a folder they do what they did (`std::fs::read_to_string(root.join(rel))`), so a folder's path is unchanged and a read that missed the store finds nothing, a write that missed it fails. The loader lists a store's files in a folder walk's order (`store::listed`: what the walk skips is skipped, and a YAML file under any other name than a save would give it, or a manifest missing from the list, fails the load); the manifest's text is kept from the load (`Ontology::own_manifest`), so what is private is never worked out from a later read; `compose` refuses `uses: {space: ..}` for an anchor; rows are read from `Ontology::rows_root` (`Store::rows`, or the anchor where nothing is). The save gate (`edit::apply_files`, `apply`, `grade`) reads the store's version before compiling (or the one the accept read under its decision lock, `store::expecting`) and, where a folder writes and commits, makes one `Commit` and hands it to `Store::commit`, compare and swap; a conflict is the page's "changed while you were looking". Much of the code reads a file with `.ok()` or `unwrap_or_default()`, so each `Space` call on a store runs inside `store::call`, which keeps the first store call that failed: `commit` and `put_proposal` then write nothing, the loader stops, and the call answers in the store's words. `proposals.rs` keeps proposals and activity lines in the store's `StateStore`, `SpaceLock` takes its locks, and `git_root` answers "no repository" for an anchor, so nothing asks git. `Loaded` keeps the store and the version it read every file at (`open_store`, read again when the version moved during the load); `fp` is made from it. A `FolderStore` never takes this path: `Space::open` reads it as `Space::load` does. `Space::copy_to` sends every YAML file through `apply_files` into an empty store as one change.
- **A space in one file** (0.4.8, #99, experimental; specs/2026-12-09-issue-99-one-file-export.md). `src/onefile.rs`, built with `cli` only (the library has no `tar`), writes and reads `acme.tar`: `lorefile.json` (the file's version, the format), `space/…` (the YAML files `store::folder::list` gives, so nothing hidden and nothing under `data/`), `proposals.jsonl` and `changes.jsonl`. `pack` masks or refuses what is private, then reads its own bytes back with `unpack` before the file is made (`create_new`, outside the space's folder). `unpack` writes nothing: it reads plain files at those names into memory, within `LIMITS`. `load` sends the files through `apply_files` as one change with no grade given, and makes each proposal again through the MCP tool an agent would call, edits off, as `agent via file (…)`: no approval, decision or record in the file is read. The past changes go to `.lorefile/earlier.jsonl` (`store::past`), apart from `activity.jsonl`, which decides who reviewed what; `/api/git/log` gives them as `earlier`, and `copy_to` hands them to `StateStore::put_earlier`.
- **A space in a bucket** (0.4.10, #110, experimental; specs/2026-12-10-issue-110-bucket.md). `src/bucket/`, built with the `bucket` feature. `home/meet.rs` has the first time a folder and a bucket meet (an empty bucket, an empty folder, one space on both sides); after an error both are as they were. `home.rs` has the order of things from then on: one lock that reads share and that a save, bringing in news and putting a save back hold alone; `known.json` in `.lorefile/bucket/` says what the folder has as the bucket has it, and `trying.json` is there while the folder is changed, so a server that died in between puts the folder back when it starts. One step makes that note and takes it away; a step inside another leaves it alone. Who may come in is brought in before anything else, whatever stands in the way of the rest. Those lists are also changed outside a request (`lorefile team`, an app's `Team`), so whoever reads one to change it holds its lock until it is written (`bucket::list_lock`), in the order gate, then lock, and from outside only while `trying.json` isn't there; and `current.json` names everybody who was taken off a list (`gone`), whom no server saves again. Lists in a save that gave no answer are remembered too (`Known::perhaps`): whoever is on one, and not on the list here, was taken off since. What goes out passes the same checks as what comes in (`packs::fits`, `Current::read`, `most`). `current.rs` has `current.json`: what may be in it (it comes from outside), what one save changes, and when two saves clash, also over who may come in: a save is looked at again when that changed meanwhile. `google.rs` is Cloud Storage's API and the key, behind the trait `Bucket` (get, put if it is still that version, list), which is all another company's bucket would need. `src/history/packs.rs` makes and takes git packs and lays a commit into the folder, in libgit2. In `serve.rs`, `door` lets a request in, `answer` works the answer out and sends nothing, and `kept_answer` goes between the two: with a bucket the answer leaves once the save is in, or is worked out again.
- **A workspace in a bucket** (0.4.27, slice B of access per space, experimental; specs/2026-12-18-workspace-in-a-bucket.md). `src/bucket/home/workspace.rs`. What `home.rs` calls a `Book` is one space, #110's order of things unchanged, told where its lists of who may come in are (`Lists`: its own folder for a space alone, the workspace's folder for the first space, none for the others) and sharing one lock with the other spaces of its working copy (`Shape::gate`), since a read of one space reads the spaces it builds on. `Home` is the workspace: the first space's `Book` at the address's own folder (where a bucket of one space keeps it), which also keeps the lists and `spaces.json`, a plain name (as flags and usage are) listing each other space's id and its folder `spaces/<number>`; and a `Book` for each other space at that folder, with none of the lists and no `oauth.key`. A folder that is one space is a workspace of one space (`alone`), exactly as before. A read looks at the space it names (`serve::bucket_space`), the spaces it builds on and the first; a write (`write_in`, with the space the request names, by id or name, else the one the page opens for its sender: `serve::write_target`) brings in the news of that space and the first, can put those two back, writes what AIs read in that space alone and tidies decided suggestions only in a space it changed, so its cost doesn't grow with the number of spaces; one that names no space (an AI app's call, a structure step, the usage timer: `write`) does so for every space; it saves the one space it changed, refuses one that changed two, and before another space's swap looks again at the first space's lists (`lists_unmoved`), so somebody removed on another server is refused. A new space is its own first save at a new folder, then one swap of the first space's `current.json` that lists it; a lost race moves the folder aside (`.lorefile/bucket/kept-*`). The workspace's folder is marked `rules::alone`, not each space, so its spaces use each other and nothing beside it. The team's log (`team-log.jsonl`) is a workspace file too: saved with the lists, put back with them when a save doesn't go in. Which space is archived (or on a branch) is that same list, on a plain folder too: `src/space_list.rs` reads and writes `.lorefile/spaces.json` for `workspace::archive`, `restore` and `delete`, the page's and `/mcp`'s reach and the structure lane's merge, reads the access lane's first `{version, archived}` file into it, and on a bucket changes it only inside a request that saves; a list that can't be read is answered 503 with why (`serve::list_unread`), never taken as every space closed.
