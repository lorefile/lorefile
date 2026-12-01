# Lorefile against the field (1 Dec 2026): what to copy, what to leave alone, what to build next

Written 2026-12-01 for Vinay, after the question: "compare what we have against Genie, Palantir and the other ontology tools; what can we copy; what would make the page more usable, especially Logic, Words, Guardrails and Actions together; and if nothing is missing, how do we host it?" This file is the comparison and the page proposal. The hosted version is its own spec, [2026-12-01-hosted-plan.md](2026-12-01-hosted-plan.md).

How it was researched: six independent research passes on 2026-12-01 (Databricks; Palantir; the semantic layers and Apache Ossie; the ontology, knowledge-graph and catalogue tools; how other products show rules and actions to non-technical people; hosting on Google Cloud and SOC 2), each reading vendor docs and dated posts, each claim dated. The notes with every link are in [research/2026-12-01-landscape/](research/2026-12-01-landscape/). Where a note could not confirm something (a price behind "call sales", a page that would not load) it says so, and so does this file. Lorefile is described as it is at 0.3.2 on `main`; I also opened the 0.3.2 page on a copy of the airport space to look at the four screens in question.

The standing rules this file keeps to: the ontology never executes and never holds credentials or rows; agents write the YAML and people review it; the page is light, read-first and not a chat; say plainly what is not built.

---

## 0. The short answer

**Nobody else does what Lorefile does, and three products are now circling the same idea.** As of 1 Dec 2026 no neutral, open-source tool keeps a business ontology as plain files with an MCP server and a review page for people who do not use git. The nearest things are: TextQL's Ontology 3.0 (21 May 2026), a git repository of its own `.tql` models and Markdown where the agent proposes pull requests and humans merge, but closed, metered and bound to a warehouse; Microsoft Fabric IQ Ontology (preview, docs of 16 Oct 2026), which takes the same keeper stance as Lorefile ("it isn't itself a general-purpose data-query engine", its rules tool "is read-only because ontology doesn't execute on them"), has natural-language rules on entities and a proposal-first agent, but lives only inside Fabric; and Databricks Genie Ontology (GA announced 11 Nov 2026), which is not authored at all: a graph of snippets mined from queries and dashboards, ranked by usage, with no file, no export and no version history. Palantir's Ontology is the richest of the four and the opposite of ours: it stores the rows and runs the actions, and its own architecture page says "The Ontology is not a 'semantic layer'".

**What only Lorefile has** (none of the twenty-odd products surveyed has all of these, most have none): actions as written contracts an agent reads before it acts (inputs, what changes, which rules are checked, which it skips and why, who approves); a severity on every rule, with "Checked by" and a coverage list of rules no action checks (no product surveyed shows coverage at all); an evidence grade on the definition itself, with who, when and a fingerprint that drops the grade when the definition changes (Snowflake records who verified a query; Metabase drops a verified badge on edit; nobody keeps three grades); review by meaning, area by area, for people who will never open a diff; both standards families both ways (Apache Ossie, and OWL/SKOS/SHACL with an IRI on everything); a file that is learned, never stored; and no rows, no credentials, no execution, in one free Apache-2.0 binary.

**What they have that we do not, in the order it matters:** accounts and single sign-on (every one of them); known questions with a verified answer recipe (Snowflake, Power BI, Genie, Looker all have a form of it); a way to tell owners something waits for them (Slack, email); a test of a new rule against history before it is switched on (Stripe, Atlan); a signal of which definitions agents actually use (Genie's ranking); named releases of the model (Fabric IQ, Sierra); synonyms on fields, not only on entities (Snowflake, Ossie); a way to retire a definition and name its successor (Collibra, PoolParty, Purview). Everything that needs the rows (sample values from live data, benchmarks against result sets, per-user filtering of what an agent sees) stays with the platforms, by our own rule.

**Do we need more kinds of thing? No.** The format is complete for what it claims. The six-pass research produced no new *kind* worth adding. It produced eight borrowings (Part 3), all small or medium, and strong evidence for one change to the page (Part 4): make the entity page the place where its numbers, rules, actions and words meet, with the four catalogues kept as lists behind it. After that, the hosted version is the right next thing, and the hosted spec is written to start from.

---

## 1. The field in one table

State as of 1 Dec 2026. "Keeper" means it describes meaning and never runs anything; "Executor" means it runs queries or actions. Prices are list prices seen on the date, or "quote" where none is published.

| | What is authored | Where it lives | Who writes it | Review and versions | How agents reach it | Holds rows? Runs things? | Open? | Price |
|---|---|---|---|---|---|---|---|---|
| **Lorefile 0.3.2** | Entities, fields, links, guardrails (severity), actions (inputs, effects, checks, skips, approver), sources, words, metrics (basis), functions, field sets, areas, people | YAML files in a git repository you own | Agents over MCP (proposals), people on the page, sheets import | Proposals by meaning, Accept this area, grades proposed/accepted/checked with who, when, fingerprint; every change a commit, drafts and proposal branches, History with Undo | MCP over stdio or HTTP; OAuth sign-in for ChatGPT and Claude connectors; 18 tools | Keeper. No rows (an optional local-files SQL door, frozen), no credentials | Apache-2.0; Ossie and OWL/SKOS/SHACL both ways | Free; hosted idea ~$49 per space |
| **Databricks** Genie Agents, UC metric views, Pages, Genie Ontology | Per agent: ≤50 tables, a knowledge store (≤200 snippets: descriptions, synonyms, joins, SQL expressions), ≤100 instructions with "trusted" SQL, ≤500 benchmarks; metric views as YAML 1.1 (measures, dimensions, joins, windows); Pages (glossary: owner, synonyms, body); a "certified" tag; Genie Ontology mined from usage | Databricks control plane and Unity Catalog objects; the agent config is a JSON blob readable with CAN EDIT | Analysts in the UI; Genie Code drafts YAML and Pages | Review at the answer level (Request review → confirm → Add as instruction); Pages draft → publish with batch suggestions accepted whole; no version history for agent config or the ontology; "certified" is a tag with no reviewer or expiry | Managed MCP `genie_one_mcp` (GA), per-agent read-only MCP, Conversation API; external agents get answers, never the definitions | Executor. Holds the lakehouse; Genie One MCP can write to tickets and mail; Unity Gateway policies allow/deny/ASK per call (Beta) | Metric views open-sourced into Apache Spark; Ossie converter for metric views only; nothing else exportable | No seats; 150 DBU/user/month free (blog: "$10"); warehouse billed apart; Genie One and Agents free through 31 Jan 2027 |
| **Palantir** Foundry Ontology and AIP | Object types, properties, link types, action types (parameters, submission criteria as condition rows with a failure message, side effects as notifications and webhooks, an optional action log), functions, interfaces. Its own architecture page: "The Ontology is not a 'semantic layer'" | Foundry's own stores (Object Storage v2, writeback datasets) | Ontology Manager (actions-admins group); AI FDE, Palantir's building agent, proposes on a branch | Global Branching GA the week of 18 May 2026: branch from main, preview, rebase, "Create proposal", per-resource tasks with approve or reject and comments, a changelog by user and time, "protected" resources that force branch plus proposal; the older proposals are being sunset; a test run shows proposed changes and an execution log | Ontology MCP (an app's object types, actions and query functions as tools, GA 25 Jun 2026) and Palantir MCP (about 100 builder tools that edit the schema on a branch, GA 25 Jun 2026); AIP Chatbot Studio (renamed from Agent Studio on 22 Apr 2026) runs an action "automatically or after user confirmation" | Executor. Stores the data, runs the actions, evaluates security at query time | OSDK libraries are Apache-2.0 but only work against Foundry; the schema export is JSON Palantir says "you should not depend on"; no native RDF or OWL (a community converter, Sep 2026); SuperRepo (beta, Aug 2026) adds ontology-as-code | No list price. UK G-Cloud 15 (29 Jan 2026): £21,500 per server core per year for support and maintenance, £175,000 per engineer per quarter; third parties put first contracts at $500k to $2M. A free Developer Tier (5 users, 60 action types) existed from 2024; whether it still does in late 2026 is unconfirmed |
| **Microsoft Fabric IQ Ontology** (preview) | Entity types, properties, relationships, metrics (DAX stays owned by Power BI), rules in natural language linked to concepts ("Must / Must not / Should normally") with key-value metadata, namespaces, inheritance, data bindings | A Fabric item | Fabric contributors; an ontology agent drafts | Proposal-first agent: Plan mode previews a patch with "what changed and why", Act mode applies; named manual versions with restore; CI/CD | MCP (preview): `list_ontology_entity_types`, `search_ontology`, `list_ontology_rules` (read-only) | Keeper by its own words; data stays in lakehouses and semantic models | RDF/Turtle/OWL import, RDF/Turtle export | Needs a Fabric capacity (F2 or more); old experience retires 31 Jan 2027 |
| **Snowflake** Semantic Views, Cortex Analyst and Agents | YAML semantic view: tables, dimensions with synonyms and sample values, metrics, relationships, verified queries (with `verified_by`, `verified_at`), instructions split into "how to write SQL" and "what to refuse or ask" | A schema object ("metadata") | Semantic Studio with the CoCo assistant; Autopilot generates from a description or a Tableau or Power BI file | Deploy shows a diff and overwrites ("Deploy does not know whether your local file is ahead of or behind the live object"); git optional; a suggestion queue of verified queries mined from unmatched questions (preview since 9 Oct 2025) | Cortex Agents (the view is a tool); REST | Executor | Ossie import of 0.1.1 (preview) and export | AI Credits $2.00–2.20; Analyst API per 1,000 messages; warehouse apart |
| **dbt** Semantic Layer, MetricFlow, dbt MCP | Semantic annotations inside model YAML (spec redesigned 21 Jan 2026 to cut file sprawl) | The dbt project, in git | Analytics engineers | Pull requests; dbt Catalog shows health, lineage, Used by, no owner field on models | dbt MCP (list metrics, dimensions, query metrics) | Executor (queried metrics are the billing unit) | dbt Core 1.12 reads Ossie 0.1.x JSON and emits `osi_document.json` | Developer free (no Semantic Layer); Starter $100/user/month with 5,000 queried metrics |
| **Cube** | YAML or code data model: measures, dimensions, joins, access rules; an "AI context layer" of glossary, rules and exclusions in prose | Git | Developers | Git | Cube Cloud MCP; a chat tool | Executor | Cube Core open source | Free dev tier; Cube Cloud metered in consumption units (aggregators: $40–80 per developer plus usage; conflicting) |
| **Looker** LookML, Conversational Analytics | LookML fields with descriptions; agents with custom instructions and verified ("golden") queries | Git | Developers | Git; agents shared by content access | Managed MCP (preview, Next '26, 23 Apr 2026) | Executor | LookML is Google's | "Call sales"; token quotas with overage |
| **TextQL** Ontology 3.0 (21 May 2026) | `.tql` semantic models, Markdown playbooks, dashboards, notebooks, in folders with per-folder access | A git-backed repository | Its agent Ana proposes; "Ana does not merge its own changes" | Pull requests, RBAC, SCIM, SSO, audit, rollback | Its own agent | Executor (compiles to warehouse SQL) | Closed | Metered in "Agentic Compute Units", no list price |
| **Catalogues** Atlan, Collibra, Alation, Purview, Dataplex; OpenMetadata and DataHub (open source) | Glossary terms with owner, status, synonyms, related terms, linked assets; policies; DQ rules | Their own databases | Stewards; AI drafts terms "as draft" | Status lifecycles (Collibra: Candidate → Under Review → Accepted / Obsolete; OpenMetadata: Draft → In Review → Approved, "no reviewers means auto-approve"); Atlan approves from Slack; DataHub MCP has `propose_create_glossary_term` and `accept_or_reject_proposals` | MCP servers (Atlan 41 tools, Collibra 27, Alation stable 23 Oct 2026); writes preview then wait for approval | Hold metadata and lineage, not rows; execute DQ checks | OpenMetadata and DataHub open source; others quote | Quote (OpenMetadata and DataHub Core free) |
| **RDF tools** Stardog, TopBraid EDG, GraphDB, Protégé | OWL classes, SHACL shapes, SKOS; If/Then rules (Stardog); forms with a source-code fallback (TopBraid) | A triple store | Ontologists | TopBraid: an isolated working copy with states Uncommitted → Frozen for Review → Approved → Complete, a before/after "Workflow Report", SHACL commit gates that warn or block; WebProtégé revisions; Stardog none | GraphDB MCP over SSE; Stardog and PoolParty have no MCP in their release notes | Hold the triples; run SPARQL | OWL/SKOS/SHACL native | Stardog Free (1M edges); TopBraid per collection, quote; Protégé free |
| **Apache Ossie** (the standard, ex-OSI) | Datasets, fields, metrics, relationships, `ai_context` (instructions, synonyms, examples); a draft ontology layer (concepts, `derived_by`, `requires`) and mapping documents | A YAML or JSON file | Tools | Released 0.1.1 (11 Dec 2025); main is 0.3.0.dev0; entered the Apache Incubator 10 Jul 2026 | n/a | n/a | Apache-2.0 | Free |

Two things the table hides. First, the whole field has converged on one shape for a "definition": six kinds of thing (dataset, field, metric, relationship, a verified question with its query, and free-text instructions with synonyms) plus an MCP endpoint. Lorefile's extra kinds (guardrails with severity, actions with approvers, functions as tool contracts, evidence grades) have no equivalent in any of them; Fabric IQ's natural-language `Rule` is the only cousin. Second, the warehouse vendors keep semantics as database objects with permissions and treat git as optional; dbt, Cube, LookML, TextQL and Lorefile are git-first. Only Snowflake's docs admit the hazard that follows from the first choice ("Deploy ... overwrites"), which is the argument for a proposal queue over a deploy button.

Is anyone doing it open source, our way? The open-source neighbours are Cube Core, dbt Core, Malloy, LinkML, OpenMetadata, DataHub, Protégé, Graphiti and Cognee. None of them is a business ontology with rules and actions. The "files in git, agent opens a pull request, a curator merges" pattern has existed for years in biomedical ontologies (the Ontology Development Kit, and Ontobot, where "it cannot be merged until at least one curator approves it"). So the pattern is proven in one field; nobody has shipped it for businesses, open, with a review page instead of GitHub. That is the position, and also the warning: eight "context layer" start-ups raised about $85 million in 2026 (Jedify $24M, Euno $23M, SageOx $15M, Modus $10M, Uvi $7.5M and three smaller) on the pitch "give agents trusted business context", nearly all as hosted graphs mined automatically from the warehouse. The market is being made; the file-based, review-first answer to it is ours to prove.

---

## 2. Feature by feature

For each thing Lorefile has, who else has it and how theirs differs; then the things others have that we do not. "Yes" means a first-class, authored thing; "partly" means it exists in prose, as a tag or as a side effect of something else.

### 2a. What Lorefile has

| Lorefile | Databricks | Palantir | Fabric IQ | Snowflake / dbt / Cube / Looker | Catalogues | RDF tools | How theirs differs |
|---|---|---|---|---|---|---|---|
| Entities, fields, links with sentences | partly (tables, comments, PK/FK "informational") | yes (object, property, link types) | yes | yes (datasets, fields, relationships) | yes (assets, terms) | yes (classes, properties) | Ours are nouns of the business, not tables; Palantir's and Fabric's are the same idea |
| Kinds of entity (`extends`, `where`) | no | yes (interfaces) | yes (inheritance) | no | no | yes (subclass) | |
| Areas with owner and reviewer; sub-areas | Domains (tags, ≤5 levels), Pages owner | no equivalent | namespaces | no | domains, communities | no | Databricks' domains are tag-driven and Terraform-managed |
| Words (glossary) with two-meanings flag | Pages (GA 11 Nov 2026): owner, synonyms, body, draft → publish | no | no (descriptions) | synonyms per field; glossary in prose instructions | yes: the catalogue's core product, with status lifecycles | SKOS altLabel | Nobody flags one word with two meanings; IBM's old advice is to split the term by context, which our Words screen shows in one row per meaning |
| Metrics with basis, grain, owner, caveats | metric views (YAML 1.1, measures, windows), certified tag | functions, derived properties | metrics (DAX owned by Power BI) | yes, all of them; `basis` nowhere | "Measure", "KPI" asset types | no | Theirs compute; ours say where the number comes from. `basis` (transactional, attributed, modelled, experimental) exists nowhere else |
| Functions (an operation's contract pointing at a tool) | UC functions, MCP tools | functions on objects | no | no | no | no | Only Palantir has it as a model concept, and it runs them |
| Guardrails with severity, "Checked by", coverage | prose instructions; Unity Gateway allow/deny/ASK per call | submission criteria (per action), with a failure message | rules in natural language, "Must / Must not / Should normally" | no (dbt tests warn/error are on data) | DQ rules, policies | SHACL (TopBraid warn vs block at commit) | Severity by verb is common (Stripe Review/Block, Power Apps Recommendation/Error, Sentinel advisory/soft/hard). **No product surveyed shows "nothing checks this rule"** |
| Actions (inputs, effects, checks, skips with reasons, approver) | no model; Genie One MCP writes governed by gateway policies | action types, the closest thing, executed: parameters, submission criteria with a failure message, side effects; no severity and no approver on the action itself (the confirmation sits on the chatbot's tool); each run can write an action log with user, time and the action type's version | no | no | no | no | Palantir and Agentforce have per-action "require confirmation"; Claude connectors have Always allow / Needs approval / Blocked per tool. An approver named on the action is ours alone |
| Evidence grades with who, when, fingerprint | certified tag (no reviewer, no expiry); "trusted" SQL | no | no | Snowflake `verified_by` / `verified_at` on a query; Power BI checkmark; Metabase strips verification on edit | certificate status; Fabric Promoted vs Certified (certifiers delegated per domain) | no | Nobody keeps three grades or a fingerprint; nobody expires a check |
| Proposals reviewed by meaning; Accept this area | answer-level review; Pages batch suggestions (accept one batch, the rest are discarded, "can't be undone") | ontology proposals by task, approve/reject, comments (off by default) | patch preview with "why" | Snowflake suggestion queue (accept, edit, dismiss); Cortex CoCo inline diff | reviewer tasks; Slack approvals | TopBraid Workflow Report before/after | Ours is the only one aimed at a person outside the vendor's console |
| History: every change a commit, Undo, drafts, Push and Pull | none for agent config or the ontology; `etag` only | branches, proposals | named manual versions | git (dbt, Cube, Looker, TextQL); Snowflake optional | per-asset history | WebProtégé revisions | |
| `learn_file`: a file is learned, never stored | Genie One uploads files (stores them) | no | no | Autopilot reads a Tableau or Power BI file | no | no | Unique |
| MCP over stdio and HTTP; OAuth for ChatGPT and Claude | managed MCP (GA) | Ontology MCP | MCP (preview) | dbt, Cube, AtScale, Malloy, Looker (preview) | all of them | GraphDB only | Table stakes now; what differs is read-only versus "run" |
| Ossie both ways; OWL/SKOS/SHACL both ways; IRIs | Ossie export of metric views | none neutral | RDF/OWL in, RDF/Turtle out | Snowflake Ossie (preview); dbt reads 0.1.x | JSON/CSV via APIs | OWL native | We are the only one with both families |
| No rows, no credentials, no execution | holds everything | holds everything | keeper, by its own words | hold or run | hold metadata | hold triples | Fabric IQ is the only other keeper |
| Free, one binary, Apache-2.0 | no | no | no | dbt Core, Cube Core, Malloy free | OpenMetadata, DataHub free | Protégé free; Stardog Free tier | |

### 2b. What others have that Lorefile does not

| They have | Who | What it is | Does it need rows or credentials? | Our version, if any |
|---|---|---|---|---|
| Accounts and SSO | all | Signed-in people, roles | no | One shared token; "a name is a label". The hosted spec fixes this |
| Known questions with a verified recipe | Snowflake verified queries (with who and when), Power BI verified answers (human-approved visuals, 250 per model), Genie trusted assets, Looker golden queries | A question → the exact query or tool call that answers it, so the agent stops guessing | theirs run the query; the record does not | Part 3, item 1 |
| Telling the owner | Atlan (Slack), Copilot Studio (inline in Teams), Stripe (review queue), Linear (triage) | A queue, plus a message to the person named on the rule | a credential, for the message | A "Needs you" inbox now (Part 4); messages in the hosted version |
| Test a rule before switching it on | Stripe Radar ("Test rule" runs six months of history and counts what it would have blocked; 0% "shadow" rollout), Atlan (candidate rules tested against traces) | A number before a commitment | rows | Run a new guardrail against the sample and reference rows read here; say what it would touch where rows are not here (Part 3, item 5) |
| Usage as evidence | Genie Ontology ("OntoRank": source, author, how often relied on, freshness) | Definitions nobody uses sink | needs query history | A question log of agent searches, terms and counts only, off switch (screen-gaps decision 4, still open) |
| Named releases | Fabric IQ (manual named versions with date, creator, note), Sierra (numbered snapshots QA → staging → production) | "This is what agents read in December" | no | Part 3, item 3 |
| Synonyms and allowed values on fields | Snowflake (`synonyms`, `sample_values`, `is_enum`), Ossie `ai_context` | A column named `cust_id` is "customer" to people | no (values are examples, not rows) | Enums exist; field synonyms do not (Part 3, item 6) |
| Retire with a successor | Collibra Obsolete, PoolParty Deprecated, Purview Expired | "Do not use; use X" | no | Nothing; W-codes only (Part 3, item 7) |
| Per-user filtering of what an agent sees | Databricks (snippets inherit Unity Catalog permissions) | Two users get two ontologies | credentials | By design, no: the agent fetches rows with its own login; the ontology is one for the team. Per-space roles in hosted |
| Sample values from live data; benchmarks against result sets | Databricks entity matching (1,024 values per column), benchmarks (first 5,000 rows compared) | Accuracy aids | rows | Not ours. The agent's own data MCP does this; `checked` records that someone did |
| Executing the number | all the semantic layers | "What was success yesterday?" answered by the layer | rows and credentials | Not ours, on purpose; `describe` gives the recipe and the agent runs it |
| A log of every action run | Palantir (an action log object per action type: user, time, version, which rows) | Who did what, through which version of the rule | execution | The activity log records proposals, accepts and checks, not runs, because agents run elsewhere. The hosted version can keep each `validate` call per agent key, which is the nearest honest thing |

---

## 3. What to copy, in order

The "email list". Each item says where it comes from, what it is, the version that keeps Lorefile's rules, where it goes in the format and on the page, and its size (S: a day or two; M: up to a week; L: more). Items 1 to 5 are the recommendation; 6 to 8 are worth it and small; the rest were looked at and left.

**1. Known questions.** From Snowflake's verified queries (the only ones that record `verified_by` and `verified_at` in the file), Power BI's verified answers and Genie's trusted assets; also what Thoughtworks (17 Jun 2026) calls competency questions, "each tied to a decision or dollar value", and what Stardog shipped in Designer in Oct–Nov 2025. The Lorefile version: a `questions.yaml` in `logic/` with one entry per question people actually ask: the words, which metric, entity or function answers it, the exact recipe (the `where_is` recipe or the function call), who verified it and when, and caveats. Never a number: the agent runs the recipe with its own login. It is graded like a metric (proposed, accepted, checked), the fingerprint covers the recipe, and `summary` tells agents "12 questions have a known recipe; ask `describe` for one". The "How to use it" screen already lists "the questions this space can answer now" worked out from the model; this makes the list a kept thing a person stands behind, and the first thing a new space is asked to write down (Thoughtworks' "minimum viable ontology" test). `learn_file` and `match_file` already know the question a file answers; they would write one. Size M. Where: format (one new file kind, `format: 4`), MCP (`describe` of a question, `propose_patch` `add_question`), page (How to use it becomes Questions), exports (Ossie's roadmap lists "verified or curated query definitions" as future; until then the `lorefile` extension).

**2. A check that expires.** From the gap every product shares: "no product documents expiry, re-verification cadence or staleness alerts for verified queries, answers or endorsements." Already item 4 under evidence grades in [BACKLOG.md](../BACKLOG.md). The version: `recheck_after: 90 days` per space (settings) or per metric; a `checked` grade older than that reads "checked by Priya on 28 Aug, 95 days ago: due a look" on the stamp, in `trust.say`, in `summary`'s Trust line and in the Needs-you inbox; nothing is downgraded by itself. Size S.

**3. Named releases.** From Fabric IQ's named versions and Sierra's numbered snapshots. The version: "Mark a release" in History: a name and a note become a git tag on `main`; `summary` opens with "release 2026-12, 3 Dec, by Vinay"; History lists releases above commits; Share pushes tags. Agents read `main` as before; a space can be served `--at <release>` so a demo or an auditor sees one fixed state. Size S.

**4. A Needs-you inbox.** From Stripe's review queue, Linear's Triage, Palantir's rejected-tasks section and Copilot Studio's inline approvals. The page already has the pieces scattered: lights and "What to do next" on Home, "To review" and "In use, not reviewed" on Agents, Coverage on Guardrails, unowned numbers on People, W117 on Words. The version: one list with a count in the header ("Needs you · 7"), grouped: proposals waiting; in use, not reviewed (by area, with Accept this area…); checks due a look (item 2); numbers with no owner; words with two meanings; rules no action checks; a field no column feeds (W133). Each row opens the thing. The design-system spec left a "needs you" queue out on 28 Nov (decision 6) because the pick named only the search; the evidence now is that every product with a review loop has exactly one such queue. Size S to M, mostly display: the server knows all of it.

**5. Try a rule on the rows that are here.** From Stripe's "Test rule" and Atlan's candidate rules "tested against historical traces and known cases before review". Lorefile never fetches rows, but a space often has sample or reference rows in `data/`, read through the frozen door. The version: on a new or edited guardrail, before Save, "Against the 2,153 rows read here: 2,101 pass, 52 fail (show 10)"; on a source not read here, "reads `status` and `shipped_at` of Order; checked by cancel_order and refund_order". The airport drafts asked for the same thing from the other side (`validate --rows`: sample rows that break a rule, values that name no row). On the review screen the same line sits under a proposed guardrail. Size M.

**6. Words on fields.** From Snowflake's `synonyms` and `sample_values` and Ossie's `ai_context.synonyms`. The version: `also_called:` on a field (`cust_id` is "customer"), shown on the entity page and found by search and `describe`; exported as `ai_context.synonyms` in Ossie and `skos:altLabel` in RDF. Allowed values already exist (`sh:in`). No sample values beyond enums: the rule that example values never enter the ontology stands. Size S.

**7. Retired, with a successor.** From Collibra's Obsolete, PoolParty's Deprecated and Purview's Expired. The version: `retired: { since, use: <name>, reason }` on a metric, word, entity, guardrail or action. `describe` of a retired thing answers "retired on 3 Nov; use `net_revenue`"; `summary` leaves it out unless asked; the page greys it; W-code when something still points at it. Thoughtworks names "retirement of outdated concepts" as one of the three things that stop maintenance drift. Size S to M.

**8. Three words for what agents may do.** From Claude connectors (Always allow, Needs approval, Blocked), Copilot Studio (approve once, for the session, deny) and Agentforce (`require_user_confirmation`). The version: `agents: run | ask_first | never` on an action, beside `requires_approval_from`, which stays free text until approvers are structured. `describe` says it in those words; the action page shows it as the first line; `validate` answers "ask first: Procurement lead" instead of only pass, warn, blocked. The vocabulary is what every agent product now uses, so it needs no training. Size S.

**Looked at and left.** Databricks' learned-versus-modeled split: we have it, it is called proposed and accepted. Databricks' "fix-location" rule (wrong table → table description, wrong value → example values, wrong calculation → example SQL): worth one paragraph in the README's teaching section, not code. Snowflake's split of instructions into "how to compute" and "what to refuse or ask": our `caveats` and guardrails already divide the same way. Palantir's per-task comments on a proposal: the review screen's "Not now, with a why" covers the one case that matters; threaded comments are item 4 under the review screen's leftovers and still medium. Side-by-side conflicting definitions (Google's Knowledge Catalog): W115 to W117 already find them; the merge op is in the kinds backlog. Benchmarks that compare result sets (Databricks), entity-value matching, usage-weighted ranking from query history, call-time approval through a gateway: all need rows, credentials or execution, so they stay with the platforms.

---

## 4. The page: Logic, Words, Guardrails and Actions as one thing

### What the research says

Three findings, each from more than one source, decide this part.

- **People read cards and tables; graphs are for one neighbourhood.** The one interview study of knowledge-graph practitioners (19 people, IEEE TVCG, Jan 2024) found node-link diagrams "showed a lack of efficacy" for consumers, who preferred tables, "Wikipedia-style" pages for browsing and search for precise questions; one team's users "ultimately preferred simple table-based representations over custom-built interactive graph interfaces". Vendors agree by what they ship: GraphDB shows a node "with its first hop neighbours", TopBraid opens a diagram only on demand, Fabric IQ leads with "entity-focused experiences". The Graph as we built it (one entity in the middle, one hop) is the right picture. The Overview's isometric plane is distinctive and stays; it is not where a returning person should land in a large space.
- **The object is the hub.** Palantir, the product most used for operations, puts an action's buttons and its blocking messages on the object's page, and auto-populates "applicable actions" there. The catalogue products compensate on the other side by giving each definition a "Used by" list. No controlled study says object-first beats catalogue-first, so the safe shape is both: an entity page that lists its numbers, rules, actions and words, and catalogues that each say which entity a thing belongs to. We have the second already.
- **Sentence first, expression one click away, and do not hide the condition.** Stripe Radar's rules are sentences with three slots ("When this happens", "Then do this", "If this condition is met"), the expression under them, a mandatory test, and history that shows the predicate before and after. Power Apps draws the rule and prints the generated code read-only underneath. NN/g's guidance is two disclosure levels at most. When Asana hid "check if" conditions behind a click in its new automation builder (21 Sept 2026) users called it "completely unintuitive" and Asana surfaced them again on 4 Oct 2026. Severity is carried by the verb everywhere (Review / Block; Recommendation / Error; advisory / soft-mandatory / hard-mandatory), not by colour alone.

### What the four screens are today

I opened the 0.3.2 page on a copy of the airport space (553 entities, 202 metrics, 1,104 words). Each of Logic, Words, Guardrails and Actions is its own catalogue: a list column on the left, a reading pane on the right, filters above. The reading panes are good and already in the Ledger look: a rule shows its sentence, "Signs off", "Checked", "Checked by" (each action, as a link) and "How it is written" at the bottom; an action shows "Checks before it happens" grouped by why each rule runs, with STOP and WARN pills, then "Sign-off" and "Then", then a Try-it form; a metric's own page shows the sentence, a caveat, the owner, "What it counts" and "How it is counted". The entity page has tabs (Fields, Links, Guardrails, Data, Notes, Graph) and Notes lists what uses it in one sentence each. The Graph's side panel lists an entity's metrics, guardrails and actions as counts.

Four things get in the way.

1. **The four kinds meet only as counts and tabs.** To see what an Order's rules and actions are, a person opens Entities, then Guardrails tab, then Notes, then follows links into two other catalogues. Palantir shows it on one object page.
2. **Try it is written for engineers.** Each input is a box that wants "a key, or inline JSON like {"status":"open"}". A marketer will not type that. The research's best "try it" (Palantir's test run, Agentforce's Testing Center, Stripe's Test rule) picks real things and returns what would happen in words.
3. **Severity is a pill, not a verb.** STOP and WARN are coloured chips; the sentence next to them does not say "stops" or "warns". Every product that non-technical people use carries severity in the verb.
4. **Stamps repeat.** On the airport every one of 202 metric rows wears the same two-line stamp, "AGENT WROTE · NOT REVIEWED". The stamp is the Ledger's signature and right on a page; on a list of 200 identical ones it is noise that hides the one row that differs.

### The proposal, in three moves

**Status: built 2026-12-01** and merged to `main` as 0.3.3 (PR lorefile/lorefile#4), then fixed after the merge from the three release reviews (0.3.3 was never tagged; it ships inside 0.3.4), after Vinay said "start the page". Built as drawn below: move 1 as the entity page's first tab, **About** (the Guardrails tab is gone, its rows are on About; Notes keeps area, owner, source and IRI); move 2 (verbs on every severity, stamps collapsed into one line on a list of eight or more identical ones); move 3 (a row picker over `/api/instances`, a typed row where no rows are read here, one verdict line over `validate`'s answer); and the Needs-you inbox of Part 3, item 4, as a header count and a screen (`#needs`, also in the Use menu). The README's screen table says what each does. Checked by hand in a headless browser at 1280 px on the ecommerce example and a copy of the airport space, and at 375 px; not Safari, Firefox, real devices or a screen reader; `tests/ui_tokens.rs` passes. Not built: inline word meanings on hover; the verbs are the page's own, `describe`'s words still say `block`, `warn` and `info`.

**Move 1: the entity page is where the four meet.** Keep the tabs for Fields, Links, Data and Graph. Replace the Guardrails tab and most of Notes with one reading page in this order, each section a list of one-line rows that open the thing's own page (those pages exist today):

```
 Order                                                   ACCEPTED · Vinay · 26 Nov   ✎
 A thing a customer buys, paid or not. One row per checkout.
 Area Pipeline · Owner Growth team · Rows in shop_bigquery.orders · How an agent reads it ▸

 FIELDS · 12         order_id · customer_id · status · revenue (USD) · placed_at …   Show all
 LINKS · 3           is placed by one Customer · has many LineItems · is paid by one Payment

 NUMBERS ABOUT IT · 2
   success               Paid orders. Not sessions.                 CHECKED · Priya · 28 Nov
   average_order_value   Revenue over paid orders                   AGENT WROTE · not reviewed   Looks right

 RULES THAT HOLD · 3                          Checked whenever an action takes an Order
   Stops   Only unshipped orders can be cancelled      EC-001    checked by cancel_order
   Warns   Large first orders need fraud review        EC-003    checked by cancel_order, refund_order
   Notes   An order names its currency                 EC-007    checked by none  ⚠

 WHAT AGENTS MAY DO WITH IT · 3
   cancel_order     takes an Order · stops on 1 rule, warns on 1 · Growth lead approves      Try it
   refund_order     takes an Order and a Payment · warns on 2 · Finance approves              Try it
   apply_promotion  takes an Order and a Promotion · ask first                               Try it

 WORDS PEOPLE USE    "basket", "checkout" mean Order · "cart" also means Cart (two meanings)
 WAITING             ChatGPT proposed 2 changes to Order · Review
```

Everything on it already comes back from `describe("Order")` (`metrics`, `functions`, `actions`, `on_actions`, `waiting`, `word`). The server knows all of it; this is display. The Graph tab keeps the picture, with the same rows in its side panel instead of counts.

**Move 2: the catalogues stay, as one component.** Logic, Words, Guardrails and Actions remain for "every rule in Baggage" and for the filters. They become the same list: a filter row (area, grade, owner, plus the kind's own: basis and grain for metrics, severity for rules, approver for actions), rows, and the reading pane for the one you click, which is the thing's own page. Two changes inside them: severity by verb ("Stops", "Warns", "Notes" where the pills are, and in `describe`'s words), and stamps collapsed on long lists: one line above the rows ("All 202: imported by airport drafting agents on 29 Nov, not reviewed · Accept this area…") and a stamp only on a row that differs from the line.

**Move 3: Try it for a person.** The form picks rows instead of asking for JSON:

```
 Try cancel_order as an agent would
   order   [ ORD-1007 · shipped · $2,890 ▾ ]     a row from the sample, or paste a row
   [ Run the check ]
 ──────────────────────────────────────────────────────────────────────
 BLOCKED · 1 rule stops it · 1 warns · Growth lead would need to approve
   Stops   Only unshipped orders can be cancelled (EC-001): ORD-1007 is shipped         on the action
   Warns   Large first orders need fraud review (EC-003): $2,890 and a first order       order is an Order
   Passed  4 more rules ▸
   Skipped OR-002: "This is how an order without a customer gets one."
   Treated as linked: SP-003, the link was not looked up ▸
```

The verdict line is the whole answer; the rows under it are what `validate` already returns (`because`, `skipped`, notes). Where no rows are read here, the picker becomes "paste a row" with the fields pre-filled as a form, one box per declared field, typed. This also gives item 5 of Part 3 its home: "Try this rule against the rows here" is the same card on a guardrail.

Two smaller things fit the same moves. The Words screen gains inline meaning: a glossary word used in any sentence on the page gets a dotted underline that opens its meaning in place (no product documents this; it is cheap and it is what "the words people use" is for). And the header's Needs-you count (Part 3, item 4) replaces the lights-and-What-to-do-next scatter as the one place a returning person looks first.

What this is not: not a chat, not a dashboard, no new kind of thing, no new colours. It takes the Ledger as built and moves the reading order so that the four catalogues are views of one page.

Size: Move 1 is M (the entity page and its API are there; the sections are new markup over `describe`); Move 2 is S for the verbs and the collapsed stamps; Move 3 is M (a row picker over `instances`, a typed form from the entity's fields, the verdict card over `validate`). The page has no automated tests, so each move is checked by hand in a browser, as before.

---

## 5. Standards: where Ossie is, and what to do

Apache Ossie (the Open Semantic Interchange, renamed on entering the Apache Incubator on 10 Jul 2026) released spec 0.1.1 on 11 Dec 2025; `main` is a 0.3.0.dev0 draft that drops the wrapper and renames `custom_extensions` to `nonportable_extensions`, so the released and the draft format differ. The core has datasets, fields, metrics, relationships and `ai_context`; the draft ontology layer has concepts with `derived_by` rules and `requires` constraints; the spec says in its own words that governance, access control, actions and lineage are "not addressed", and the core has no owner, certification, lineage, glossary or verified queries. Adoption is real but shallow: dbt Core 1.12 (GA 17 Aug 2026) reads 0.1.x JSON only and writes `osi_document.json`; Snowflake imports 0.1.1 (preview); `apache/ossie-converters` has a `databricks` converter to Unity Catalog metric views; of 83 ecosystem logos, 26 state a role, and Cube, AtScale, dbt Labs, Microsoft, Salesforce, ThoughtSpot, Sigma and Hex are logo-only. The sharpest critique (datapace, Aug–Nov 2026): "Definitions travel; trust does not", and converters lose composite keys, `ai_context` and glossary terms.

What to do: keep the export as it is (it passes Ossie's validator); add a 0.1.1 JSON export so dbt 1.12 can read a Lorefile space today, since the YAML the export writes targets the draft; put glossary words into `ai_context.synonyms` (and field words, item 6); watch the ontology layer and the "verified queries" roadmap item, and say nothing about Ossie "support" without the version number, since every vendor's claim is version-specific. Size S for the JSON export. OWL/SKOS/SHACL are where the knowledge-graph tools and Fabric IQ meet us, and that side is done.

---

## 6. What the money looks like, and what it means for ours

| Product | How it charges (1 Dec 2026) |
|---|---|
| Databricks Genie | No seat; 150 DBUs per user per month free; the SQL warehouse each answer spins is the real cost; practitioners report 40–80% month-on-month bill jumps |
| dbt | Starter $100 per user per month with 5,000 queried metrics; the Developer tier has no Semantic Layer |
| Snowflake Cortex | AI Credits at $2.00–2.20; Analyst per 1,000 messages; warehouse apart |
| Cube Cloud | Consumption units; aggregators put seats at $40–80 per developer plus usage |
| Looker | "Call sales"; third parties put the platform at about $60k a year |
| Palantir | No list price; UK G-Cloud 15 lists £21,500 per server core per year and £175,000 per engineer per quarter; first contracts reported at $500k to $2M; forward-deployed engineers embedded "often for months" (a16z, Jan 2026) |
| Atlan, Collibra, TopBraid, PoolParty, Timbr, TextQL | Quote; TextQL meters "Agentic Compute Units" |
| Fabric IQ | A Fabric capacity, F2 or above |
| Open source | dbt Core, Cube Core, Malloy, LinkML, OpenMetadata, DataHub, Protégé, Graphiti, Cognee, Stardog Free |

Every paid product meters execution (queried metrics, credits, capacity units) or deployed objects. A keeper has no execution to meter, which is why the backlog's "per space per month" unit is the uncontested one: nobody sells "the kept copy" alone. The hosted spec prices it.

---

## 7. What to go for next

In this order, with the reasoning in one line each.

1. **The page, moves 1 to 3 (Part 4).** It answers the question that started this, it is display over APIs that exist, and it is what a hosted customer would see first. Two to three weeks of page work, checked by hand.
2. **Known questions, the Needs-you inbox and three words for agents (Part 3, items 1, 4 and 8).** The three borrowings that change what an agent does and what a person sees on day one. Item 4 lands with the page work; items 1 and 8 are format work with MCP twins.
3. **The hosted version, as the hosted spec lays it out.** Accounts are the one thing every product has and we do not, and they only come with hosting. The spec reuses the binary as it is and lists the five small flags it needs first.
4. **The rest of Part 3** (expiring checks, releases, rules tried on the rows here, words on fields, retired with a successor) as 0.4.x items, each S or M, each with a decision below.
5. **Leave alone:** new kinds of thing; anything that computes a number; a dark theme; a chat.

## 8. Decisions only you can make

1. **The entity page as the hub (Part 4, move 1).** Yes as drawn, or keep the tabs and add the sections to Notes only? **Taken 2026-12-01: yes, as drawn (0.3.3).**
2. **Known questions as a new file kind (`format: 4`).** Yes, or keep "How to use it" as a worked-out list with no grades?
3. **Three words for agents on actions** (`run | ask_first | never`). Yes, or wait for structured approvers and do both at once?
4. **Collapsed stamps on long lists.** Yes, or keep a stamp on every row, as the design system's rule 2 ("ungraded things say so, never as silence") reads today? **Taken 2026-12-01: yes; the line above the rows says it for all of them (0.3.3).**
5. **The question log** (agents' searches, terms and counts only, with an off switch). Still open from the screen-gaps spec; it is the only usage signal a keeper can have.
6. **Ossie 0.1.1 JSON export** so dbt 1.12 reads a space. Small; yes unless you want to wait for Ossie 1.0.
7. **The research notes.** They sit in `specs/research/` with every link; keep them in the repository, or delete them before the next commit? They quote vendor docs and name competitors, which is fine for a public repository but is a choice.

What this file could not check: whether Palantir's free Developer Tier still exists in late 2026 (its old sign-up page is now an examples catalogue) and the look of Ontology Manager beyond its docs; Reddit, which blocked the crawler, so practitioner sentiment is second-hand; Google's and Microsoft's pricing pages, which did not render, so Fabric's F2 price is unconfirmed; and any usability study comparing these products' pages for business users, because none exists.
