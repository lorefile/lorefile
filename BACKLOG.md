# Keep, freeze, bin, backlog

A plain list of what is in the repository, what it is for, and what to do with it. Written 2026-11-25 after the question "what are we overdoing?". The test of each line is the product sentence: *the ontology keeps what matters and where it lives, so any agent with the user's own MCPs can act on it the same way tomorrow.*

## Keep (this is the product)

| Piece | Why it stays |
|---|---|
| The YAML format: entities, links, guardrails, actions, sources, glossary, metrics, functions | The whole value. Everything else is a view of it. |
| The compiler and `validate` codes | What makes agent-written files safe to accept. |
| Spaces, with the shipped examples and packs in the picker | One server per team, one space per brand; examples show how it is done. |
| The page: Home (Overview, Graph, List); Sources, Entities, Links, Logic, Guardrails, Actions; People; Agents; How to use it; Files; Settings; panels that fold | The review surface. People accept, read and demo; they do not type YAML. |
| MCP over stdio and over HTTP with `summary`, `describe`, `where_is`, `constraints_for`, `validate`, `search`, `neighbors` | How agents read it. |
| The login token (`--token`, `LOREFILE_TOKEN`, `auth.toml`) | What a container or a team server needs before anyone else can reach it. |
| Apache Ossie and OWL / SKOS / SHACL import and export, an IRI on everything | Teams start from what they have; nothing is locked in. |
| `propose_patch` and the offer-to-save instruction | The loop: the first report writes the definition down. |
| Proposals inbox, activity log, git commit from Settings | Who learned what, who accepted it, when. |
| Packs for Meta Ads, Google Ads, Shopify | The measurement meaning behind the data MCPs people already have. |
| Tests: unit, MCP end to end, CLI over every example; CI | So all of the above keeps working. |

## Freeze (works; stop investing)

| Piece | Why it is frozen |
|---|---|
| DuckDB inside the binary (CSV, Parquet, `.duckdb`, Postgres, S3) and the `query` tool | Useful for demos and for `validate` against real rows in the examples. It contradicts the principle that agents fetch rows through their own MCPs, it is the slowest part of the build, and it is the only part with a security surface (now fenced). Keep it as the optional feature it already is; add no connectors. |
| Data & SQL page | Stays for engineers; not promoted to marketers. |
| `propose_change` (full-file text) | Needed by Claude Code and power users; `propose_patch` is the path for chat agents. |
| Edge sources on relationships, inline `instances:` on entities | Demo conveniences. Fine as they are. |
| Action `effects: create / remove` | Correct but rarely used; `validate` honours it. |
| `--commit-edits` (one commit per change) | Keep for the hosted path; the Settings commit button covers local use. |

## Team tools, after 0.4.39

Steps 2 and 3 of [the spec](specs/2027-01-01-team-tools-open-source.md): changing outside production (Write, All, `change_with_tool`); changing in production, with somebody's yes. Found while building step 1, and left:

- **Limits are counted in each server's memory:** two servers on one bucket give an app key twice its calls a minute, at most.
- **The holder of an app key who leaves the team** stays named on it until the owner picks somebody else; the key goes on working.
- **The log on Google Storage, twice within a second:** Google slows down a file that is written more than once a second, and a call's file is written as it starts and as it ends. Google may refuse the second writing of a short call; its line then stays "started", and the log doesn't say how it ended.
- **The log's pages, where one ends within a millisecond:** lines are paged by their time, so two calls of the same millisecond on either side of a page's end can leave one of them off both pages. Both are in the log.
- **An older MCP server that answers the first try with 500:** Lorefile tries the newer way of speaking first, and the older one when the server says it doesn't know it. A 500 is read as a fault, so such a server can't be added.
- **The lock's key in the Mac's keychain,** and programs Lorefile starts itself (`npx …`): not planned yet.

## Bin

| Piece | Why |
|---|---|
| The server executing actions with a credential vault (first Phase 3 draft) | Withdrawn by design: the ontology runs no action. Keys to other MCPs came back in 0.4.39, off by default, to read with: [team tools](README.md#team-tools-your-other-systems-through-lorefile). |
| Dark theme | Removed. |
| "Things" as the word for entities | Renamed. |
| Separate example folders in the picker's place | Replaced by shipped read-only spaces. |

## From the MCP trial (2026-11-25, `NOTES-mcp-trial.md`)

Fixed the same day: the first glossary word in a blank space produced broken YAML; `validate` said "blocked" when the record did not exist (now "unknown", exit 3); no `add_source` op; misses in the implied space said nothing about other spaces; `summary`, `describe` and `search` descriptions forgot metrics and functions; `propose_change` proposals had no sentence; sources did not count metrics and functions as users; the e-commerce example's `success` filtered on a status that does not exist, named no date column or time zone, and its forecast function did not match the real tool on the measurement MCP; a function shared its name with an action.

Still open, in the order they hurt:

1. ~~**One sitting can finish teaching.**~~ Built 2026-11-26: `propose_patch` with `ops: [...]`.
2. **Accepting a stale proposal overwrites newer ones.** Two proposals built from the same file text: accepting the second drops the first. Fix: refuse or rebase an accept when the file changed since the proposal's `before`, and re-check a proposal's `ok` when it is listed.
3. **The `space` list in tool schemas is fixed at start.** A space created in the page cannot be named until the MCP restarts. Fix: `listChanged` notifications, or validate `space` against a fresh scan.
4. **No MCP way to see a space's own errors.** `validate` means "check an action"; the compile errors are only in the page and the CLI. Fix: a `health` tool, or errors in `summary`.
5. **`propose_change` has no way to read a file first.** Add a `read_file` tool, or make `describe` return the YAML for a thing.
6. **`propose_patch` describes its fields in prose with `additionalProperties`.** Strict-schema clients may drop fields. Fix: a schema per op (oneOf).
7. **Claude Desktop needs absolute paths** and the same flags as the Claude Code line; the connect card now says so, a generated config file would be better.

## From the live ChatGPT test (2026-11-27)

ChatGPT on the web connected over OAuth and called tools. Then "@Lorefile save this file" on a promo-sales CSV gave a proposal that could never read a row.

1. ~~**`add_type` makes only a generated key** (`<name>_id`), and no op adds a field, so none of the file's 14 columns became fields.~~ Built 2026-11-27: `add_type` takes `properties` and `key`; a new `add_property` op adds a field, with `column` when the header differs; `set_source` takes `columns`.
2. ~~**"Save this file" has no recipe**: ChatGPT looked for an upload tool, split a flat export into six entities, made up keys and never asked which number counts.~~ Built 2026-11-27: `match_file` and `learn_file` (`specs/2026-11-27-learn-file.md`).
3. ~~**ChatGPT asks to confirm every read**~~, ~~**`/.well-known/openid-configuration` answers 401**~~, ~~**`offline_access` not listed**~~. Fixed 2026-11-27 (whether ChatGPT then stops asking is still to check live).
4. Item 6 above (strict schemas) is done for `match_file` and `learn_file`; `propose_patch` still describes its ops in prose.
5. ~~**ChatGPT skipped `learn_file`'s questions** with `answers: {}`~~. Built 2026-11-27: `answers: {}` needs `skip_because`, the user's own words (`specs/2026-11-27-review-flow.md`, decision 23).
6. ~~**The review card was hard to read**, **Accept needed a second server**, **the link from chat lost its way at sign-in**, **Not now was logged as "person via page"**, **proposals with errors still queued**, **batch file headings were off by one**~~. Built 2026-11-27: the review screen (`specs/2026-11-27-review-flow.md`).


## From the three reviews (2026-11-26)

Three independent reviewers on the Fable model read the working tree, built it, ran the tests and probed a scratch server: a chief engineer, a chief ontologist and a chief security officer. Their full reports are in this session's history; this is the triage.

**Fixed the same day**

| Finding | Fix |
|---|---|
| The DuckDB fence switched off for any space with a Postgres or S3 source, even a broken one, and `query` then read any file on the machine (security S1, engineer M2) | The SQL door reads local files only; the fence is set for every space and a space whose fence cannot be set gets no door. Test. |
| Every read sent `Access-Control-Allow-Origin: *`, and SQL was accepted over GET, so any website in the user's browser could read the API (S2, M1) | Header removed; SQL is POST-only. Test. |
| The write check compared `Origin` with the bind address, so it broke behind a proxy and passed when `Origin` was absent (S5, H5) | Writes need the page's `X-Lorefile: write` header and an `Origin` matching the `Host`. Test. |
| One stalled client blocked the whole server; bodies were unbounded (S3, M6) | A thread per request; bodies over 4 MB refused. Test. |
| A misspelled key such as `severty` compiled clean and silently changed meaning (ontologist F1) | Unknown keys are errors everywhere except source config; the message names the key. Test. |
| Proposal ids collided across processes and overwrote each other (H1) | Files are created, never overwritten; a taken id gets a suffix. Test. |
| Accepting a stale proposal dropped newer accepted changes (H2) | Accept refuses with 409 when the file changed since the proposal. Test. |
| A rule that errored (a missing field) was reported as "blocked" (H4) | Errored rules make the verdict `unknown` with the fields to fetch. Test. |
| `implies` was rewritten inside string literals (M5) | Quote-aware. Test. |
| Names were not escaped for `'` in the page and not validated on save: script injection through an entity name (M3) | `'` escaped; names are plain in every save operation. |
| The MCP process never saw the page's writes; the page never saw git's (H3) | Each space carries a fingerprint of its YAML files and reloads on change; tool lists rescan spaces. |
| A file with a YAML error vanished from Files (M9); `validate --json` failed on a folder of spaces (M13); read commands created folders and extracted examples (M12); a name used by two kinds (M8); summary did not count metrics as source users (L4); CI tested neither the Rust floor nor the CSV-only build (L2) | All done. |
| Docs claimed credentials "never" in files and the fence as absolute | Reworded to what the code enforces. |

**Open, in the order they matter**

1. **Metric semantics** (ontologist F2, F3, F7): an entity anchor (`over:`), a structured measure, a CEL filter checked against the entity's fields, `time: {column, zone}`, `dimensions`, `attribution`, ratio metrics, money and percent property kinds. (`basis` is done: built with evidence grades on 2026-11-26.) Then move ROAS, CPA, GMV and AOV from the packs' glossaries into `logic/`, each with a `basis`. This is the change that lets the compiler catch a wrong status filter and lets a marketing team keep its definitions in fields instead of prose.
2. **Rules that see time, hops and aggregates** (F6, F9): timestamp coercion, `now()`, one-hop traversal, metric references in rules; `kind: reading` with a `message:` for notes that are not guardrails.
3. **Links with identity** (F5): `via:` for the foreign key, `inverse:`, `join:`, composite keys, cardinality as an enum.
4. **Actions finished** (F4, F8): scalar inputs, `approvals:` as evaluated conditions with roles, `does:` to a function, `mutable: false` on entities.
5. ~~**Teaching in one sitting**~~ Built 2026-11-26: `propose_patch` takes `ops: [...]`, each planned against the space as it would be after the previous ones, compiled together, written or queued as one proposal with every file, accepted as one. Still open from the same finding: proposals re-checked when listed; one kind per file is now an error, not a silent drop.
6. **Type-file edits keep the file's shape** (M4): targeted text edits for descriptions and bindings instead of a serde round-trip.
7. **Pack imports and shared enums** (F10); one placeholder syntax with declared params (F11); roles (F12); `entity:` in YAML with `type:` as an alias (F13); richer summary (F14); the missing W-codes (F15).
8. **Performance** (M7): row caches in the loaded space, DuckDB reused when sources are unchanged.
9. **Supply chain** (S7): SHA-pinned actions, `cargo audit`, SBOM, signed releases, a plan off the deprecated `serde_yaml`.
10. **Secrets** (S4, S6): enforce `${ENV}` shapes on credential-bearing fields; keep `.lorefile/` out of syncs; identity on every audit line.
11. **CEL budget** (S8): a wall-clock limit per evaluation; a size cap on inline records.
12. ~~**MCP over HTTP with a login token**~~ Built 2026-11-26 (Part B of the release spec): `POST /mcp` behind the same token as the page. One container per customer belongs to the hosted version, below.

**Readiness, after the fixes.** A laptop: yes. A team on one server with the token and HTTPS in front: yes for reading, teaching and reviewing, one replica, and the open items above as known limits; Claude Code on other machines connects over HTTP with the token, and ChatGPT's and Claude's connectors sign in with OAuth (built 2026-11-27, not yet tried with real accounts). Hosting for customers: no, until items 9 to 11 and accounts.

## Backlog (in order)

1. **`does` on actions, `mutable: false` on entities, `may_be_called_by` honoured by `validate`** (small). The "order table never gets updated" rule as one line.
2. **Derived fields in `logic/`** (medium). `Customer.is_churned` as CEL or SQL, visible in `describe` and `query`.
3. ~~**MCP over HTTP with a login token**~~ Built 2026-11-26.
4. **Table browser and `init --from`** for BigQuery, Snowflake, Postgres (medium). Draft entities from columns.
5. **A marketing-measurement space** as a shipped example (content): MMM, geo experiments, attribution, surveys, with `success` and the forecasting function pointed at a measurement MCP.
6. **More packs**: GA4, TikTok Ads, Klaviyo, Stripe, HubSpot.
7. **Semantic search** over descriptions (nice to have).
8. **Python and TypeScript readers** for the format (ecosystem).
9. **`--push-edits`** (small): when a space has a remote, push after every commit, with the same no-prompt, words-for-errors handling as the Push button. Today a person presses Push.
10. **A branch per experiment** (medium): try a set of changes on a branch, with the MCP pinned to `main` so agents never read a half-made idea. Not in v1 on purpose: the proposals inbox is the local pull request and Accept is the merge; teams that want branch review push and review on GitHub or GitLab. Checked again on 2026-11-27 for the review screen (`specs/2026-11-27-review-flow.md`, question 4): still no branches. They would need agents that run git (ChatGPT cannot), history on, and people reading YAML diffs.
11. **A `history` MCP tool** (small): the space's recent changes and who made them, so an agent can say "Finance changed `success` yesterday". Today `summary` has one History line.
12. **Embedded git for hosts without git** (large, only if needed): `git2` or `gix` compiled in. The system `git` is the engine because it uses the person's own login for push; embedding would make push credentials Lorefile's problem. The Docker image has git, so this waits for a host that cannot.

### Left for later by the open-source release (2026-11-26)

From Parts B to E of `specs/2026-11-26-open-source-release.md`, in the order they matter:

1. **Accounts and single sign-on** (large). One shared token is the Jupyter pattern and fine for "a team's copy behind one URL"; per-person accounts with email and password, then SSO (the Langfuse, Metabase, Grafana pattern), give each change a named author and let a token be revoked per person.
2. ~~**OAuth for Claude Desktop's and ChatGPT's connectors**~~ Built 2026-11-27 (`specs/2026-11-27-oauth-connectors.md`, option B): a small authorization server in the binary, on any HTTPS address that reaches the server. Still to do by hand: a run with real ChatGPT and Claude accounts and through each tunnel (DEPLOY.md §8). What comes next:
   - **Client ID metadata documents (CIMD)** (small to medium). The MCP spec now prefers them to DCR, which it deprecated on 2026-07-28 (kept for at least 12 months). Fetch a client's document from a short host list (chatgpt.com, claude.ai) with a timeout, a size cap and caching. It is Lorefile's first outbound request. Do it when either vendor stops using DCR, or by mid-2027.
   - **An outside issuer** (large; with item 1). `--oauth-issuer https://acme.okta.com`: publish resource metadata pointing at Okta, Entra, Auth0, Keycloak or Google and check their signed tokens, so a change names a person. The `/mcp` check is already one function (`caller` in `serve.rs`) that can learn this answer.
   - **Approval from the local page** (small), if pasting the token on the approval page proves annoying: requests queued in the page on `127.0.0.1`, like the proposals inbox.
   - **Tool annotations** (small). `readOnlyHint: true` on the read tools may stop ChatGPT asking for confirmation on every read (unverified).
3. **DNS-rebinding protection for `--no-auth`** (small). A `Host` allowlist (127.0.0.1, localhost, the bound name) so a web page cannot rebind a name to a laptop's port and read an unauthenticated server.
4. ~~**npm and crates.io trusted publishing**~~ Built 2026-11-27: `release.yml` publishes to npm (npm 11, `--provenance`) and crates.io (`rust-lang/crates-io-auth-action`) with OIDC trusted publishing, so `NPM_TOKEN` and `CARGO_REGISTRY_TOKEN` are gone; a tag in a fork skips both. Each site trusts `lorefile/lorefile` and `release.yml` once, in the package's or crate's settings. npm drops a new trusted publisher that has not published within 2 days, so add it on the day of the release. Later, if wanted: a GitHub environment (`release`) on both jobs and in both settings, and once a tag has published this way, npm's "Require two-factor authentication and disallow tokens" and crates.io's Trusted Publishing Only mode.
5. **Homebrew tap** (small). `brew install lorefile/tap/lorefile` from the release archives; also musl / Alpine binaries, and macOS signing and notarisation if a download path ever needs it (curl and npm do not).
6. ~~**Sub-kinds: `extends`**~~ Built 2026-11-27 for 0.2.0 (`specs/2026-11-27-sub-kinds.md`): `extends` and `where`, `format: 2`, warnings for things said twice (W115–W117) with `distinct:` in `trust.yaml`, the rule-of-three advice and `make_parent`. Imported `rdfs:subClassOf` hierarchies and Ossie's `extends` now come in as kinds, and schema.org's `name` on `Thing` reaches `Person`. What is left is under "Left for later by kinds of entities" below.
7. **Other tools' extensions and Ossie dialects on import** (small). Ossie `nonportable_extensions` from other vendors are dropped, as are dialect-only SQL forms when a portable one exists; an `ossie:` passthrough key would keep them.
8. **`--push-edits`** (small; item 9 above).
9. **More from the RDF bridge** (each small to medium):
   - `owl:inverseOf` and `inverse:` on links, once links have an inverse (the ontologist's F5);
   - OWL restrictions (`owl:someValuesFrom`, cardinalities on a class) read as field facts instead of dropped;
   - SHACL `sh:or`, `sh:node`, `sh:class` on fields, `sh:qualifiedValueShape`, SPARQL constraints and node-level `sh:in` turned into CEL where they can be, instead of listed for a person;
   - SHACL 1.2's `sh:agentInstruction` behind a flag, once the draft settles;
   - `iri:` on metrics, functions and sources (they get derived IRIs today) and on domains;
   - a SKOS concept scheme with no entity to mean (a company glossary on its own) imported as words pointing at entities chosen with `--only`;
   - `--prefix <iri>` on `import --from-rdf` (in the spec, not built): adopt the source's namespace as the new space's `namespace:`, for a space that becomes the company's ontology. Today imported things keep their IRIs as `iri:` keys and the space keeps its own namespace;
   - Turtle output for SHACL lists of non-scalar enum values (written as `lorefile:values` JSON today), and LinkML export.
10. **Two pieces of import code are copied** (small): `src/ossie.rs` and `src/rdf.rs` each have the layout, compile-then-write and never-overwrite logic. One shared module would do.

### Apache Ossie: what `export --ossie` and `import --from-ossie` leave out (2026-11-26)

Built: export of the semantic model, ontology and mapping (all three pass Ossie's validator on every shipped example), import of all three, and a lossless round trip for every example and pack. Left out:

- **Other tools' `nonportable_extensions`** are dropped on import, with a note. Ossie asks readers to keep them; Lorefile has no slot for another vendor's data. A small `ossie:` passthrough key on entities and metrics would fix it.
- **Dialects.** Export writes only the portable `expression.sql`; import takes the first dialect only when there is no portable form.
- **Packs** bind entities to MCP tools, not tables, so their semantic model has no datasets and Ossie's validator rejects it (the ontology document is fine). Waits for Ossie to say how a non-table source is written.
- **Metrics with variants or MCP-tool sources** have no Ossie form and travel in the extension only. A metric's `measure` becomes SQL by a small translation (`count distinct x` → `COUNT(DISTINCT x)`, `filter` → `FILTER (WHERE …)`); the `, by …` grouping hint is left out of the expression, since Ossie groups at query time.
- **Joins** are inferred: a link becomes an Ossie relationship when the one side's key also names a property on the many side. Lorefile links name no columns; a `join:` key on links would make this exact.
- **On import:** compound identifiers (Flights' `Runway`) give no key; `unique_keys`, field-level `ai_context` and `ai_context.examples` are dropped; relationships with three or more roles and the ontology's `requires`/`derived_by` expressions are not turned into links or guardrails; `extends` is read as a kind (one parent; any others become tags); unary link mappings with a `WHERE` are not read. Each is listed by `--report`.
- ~~**IRIs**~~ Built with Part E: concepts carry each entity's resolved IRI (its own `iri:`, or the namespace plus the name), and an imported concept's or relationship's absolute IRI becomes the entity's, field's or link's `iri:`.

## Hosted version, later

Decided 2026-12-01: the hosted version ships as **0.4.0**, built to [specs/2026-12-01-hosted-plan.md](specs/2026-12-01-hosted-plan.md); the service holds credentials to the git home and notification channels only, never to a data system, and the binary holds none. What follows is the 2026-11-26 sketch it grew from. Decided 2026-11-26: the project launches as Lorefile, open source only, and the hosted plan (then called Stella Cloud) waits. It is collected here from ARCHITECTURE.md (§10, §11, §17.6 to §17.8), DEPLOY.md (§2C and the status table), PRODUCTION.md (§2) and the backlog above, so the design is not lost. The rules stand: a hosted copy runs the same open-source binary, never executes, and holds no third-party credentials but those its owner adds as team tools. What it would add is one safe copy of each space that agents read, SSO and roles, an audit log, and GitHub sync.

**What it would be.** The one copy, kept:

```
 your repo (main) ──push──► GitHub App ──► the service pulls, validates, reloads the space
 page edits, accepted proposals ◄──commit / PR──┘        (author = the person, one commit per change)
 agents ──► https://acme.<hosted domain>/mcp/brand-two    one URL per space, one key per agent
```

| | Open source (free) | Hosted |
|---|---|---|
| Format, compiler, page, MCP, DuckDB, examples, packs, `propose_patch`, logic, `validate` | yes | same binary |
| MCP transport | stdio, and HTTP with a login token | HTTPS with a key per agent, so ChatGPT and hosted agents connect |
| Login and roles | the login token, or your SSO proxy | SSO; who may edit, who may accept proposals |
| The one copy | your git, your branch protection | your git through a GitHub App, or a repository held for you, exportable any time |
| Rule changes | commits and proposals in the page | the same, plus Slack or email to the owner named on the rule |
| Audit | `.lorefile/activity.jsonl` | kept, searchable, exportable; part of your SOC2 evidence |
| Credentials | none by convention (not enforced) | none: the MCPs agents call hold their own |
| Isolation | your container | one container per customer |

Updating the hosted MCP would be a push to `main` or an accepted proposal: no deploy, and nothing of the customer's data passing through the service. Backups would be a push to an internal mirror, which needs no customer credentials; syncing with a customer's own GitHub or GitLab would keep its token in the hosted secret manager, never in a space and never in the open-source binary. The earlier sketches (ARCHITECTURE §10, DEPLOY §2C) also had the service hold read-only warehouse credentials; that is withdrawn by the keeper principle.

**Pricing shape.** With no execution and no credentials, what is sold is the kept copy: the hosted MCP URL, the keys, SSO, sync, audit, and the packs with the measurement definitions. Per space is the natural unit.

| Tier | For | Price idea | Includes |
|---|---|---|---|
| Self-hosted | Anyone | Free, Apache-2.0 | Everything |
| Team | One marketing team, a few brands | ~$49 per space per month | Hosted MCP URL, keys, SSO, GitHub sync, audit, table browser |
| Business | Teams with governance needs | ~$199 per space per month | Roles for who accepts rule changes, Slack and email to rule owners, audit export, SOC2 evidence, SLA |
| Enterprise | Several business units | custom | Dedicated containers, data residency, procurement |

The hosted cost per tenant is cents a day, so even the Team tier carries margin. What makes the Business tier worth more is not compute but accountability: who changed a rule, who accepted it, proof for an auditor.

**Hosted roadmap and backlog**, in order:

| Item | Size | Notes |
|---|---|---|
| Keys per agent on top of the open-source HTTP transport, with an agent name | 1 to 2 weeks | The key's name is what `may_be_called_by` matches in hosted. |
| GitHub App sync: a push to `main` reloads the space; page edits become pull requests | large | Local history, commits per change, Share, Push and Pull are built (2026-11-26); this is the hosted, token-holding part. |
| SSO, roles, the control plane | 4 to 6 weeks, with the two rows around it | Who may edit, who may accept proposals; replicas and one container per customer handled by the control plane. |
| Slack and email to rule owners when a proposal waits | small | |
| One container per customer, data residency | with the control plane | A process boundary is what an auditor wants to see between customers. |
| Audit log kept, searchable and exportable as SOC2 evidence | medium | Every change and every tool call: which agent or person, what, when. |

Status: design only.

### Left for later by evidence grades (2026-11-26, `specs/2026-11-27-evidence-grades.md`)

1. **Grades on entities, fields, links, functions, actions and sources** (medium). The first version grades metrics, data bindings, glossary words and guardrails; the mechanism (`trust.yaml`, the fingerprint, the save gate) takes the other kinds as they are.
2. **Rules that read a grade** (medium), with metric references in rules: "a budget change needs a checked success metric".
3. **`calibrated_against:` on modelled metrics** (small): tie a modelled number to the experiment that calibrated it.
4. **A check that expires or is asked for again after N days** (small). Today a check from a year ago still reads "checked", with its date.
5. **`lorefile trust --audit`** (small): compare each line of `trust.yaml` with who committed it, and flag a line an agent's commit wrote.
6. **Named, signed-in people** once accounts exist: "Priya" is a typed name today.
7. **A machine check of a binding for local files** (the table exists, the key is unique), if the frozen DuckDB door is ever reopened.

### Left for later by `learn_file` (2026-11-27, `specs/2026-11-27-learn-file.md`)

1. **A `from_user` source readable here** (medium): `path:` and a glob, read through the frozen DuckDB door, so Claude Code users who drop each month's file in a folder can use `query` (option C in the spec's Part 3).
2. **A `format:` on date fields** (small) for `11/20/2026` and the like; today they are saved as text with a note.
3. **A `set_property` op** (small) to change a field's type or unit.
4. **Splitting a flat entity into several**, on request (medium).
5. **Every sheet of a workbook in one call** (small); today it is one sheet per call.
6. **A totals check against last month** (medium), "revenue is 3× last month's", to catch a meaning that changed under the same headers. Today `match_file` says `same` and the caveat and the person's review are the only guard.
7. **Grades per field** (medium).
8. **An owner for a learned number** (small): a learned metric has none, so it carries warning W109 until a person adds one. Lorefile does not invent who decides what a number means.
9. **Empty flags** (small): `refunded = false` also leaves out rows where `refunded` is empty. Fine for these files; a file with empty flags may want `refunded is distinct from true`.

### Left for later by the review screen (2026-11-27, `specs/2026-11-27-review-flow.md`)

1. **A preview number** (medium) for metrics whose rows are readable here (csv, duckdb), run through the frozen DuckDB door. Files a user gives an agent (`from_user`) never have one: Lorefile has no rows.
2. **Agents seeing what happened to all their proposals** (small): a `my_proposals` tool, or a line in `summary`. Today `match_file` says when a file was set aside, and nothing else does.
3. **Changing a guessed column type on the review screen** (small): needs the `set_property` op.
4. **Review comments that go back to the agent** (medium). Today the "why" of Not now is the only one.
5. **Per-person accounts** (large), so "who accepted" is a signed-in person, not a typed name.
6. **Keeping comments when type files are rewritten** (medium). The screen says how many a change would drop; `set_metric` rewrites the metrics file the same way.
7. **Notifications** (medium): "ChatGPT proposed something", by email or Slack.
8. **"In use, not reviewed" on the review screen** (small): an agent's write in edit mode (or from a connection set to "straight away") keeps no proposal, so its rows open the thing's own page with Looks right instead of the review screen. Keeping a record of each direct write would let the same screen show it.
9. **History's Undo on a blank space** (small): Undo refuses to bring back the space's own "no types found" error, so the first entity of a blank space cannot be undone from History. Take it back remembers the errors the space had and works.


### Left for later by the page fixes (2026-11-27, `specs/2026-11-27-ui-fixes.md`)

- **Keeping who accepted once a check replaces the record**, so a card can say both "accepted by Vinay" and "checked by Priya": a second `by` in `trust.yaml`, with evidence grades.
- **The name with the sign-in itself**: a server-side session holding who signed in. Today's cookie is the token.
- **Owners for guardrails and functions inline**, the way metrics have one now.

### Left for later by the home page (2026-11-27, `specs/2026-11-27-home-plane.md`)

- **An `icon:` key** (or `tags: [icon:…]`) once the YAML format can add keys without breaking older binaries.
- **A shared layout file** for teams who want one arrangement in git; today a dragged layout is kept per browser.
- **What agents read**: in-memory counts of entities named in tool calls, for a "used by agents" signal. Needs its own privacy decision.
- **Lights for agents over MCP**: `summary` could carry "needs a look".
- **A logic tier** for functions, actions and guardrails; an **"all spaces" plane**; **metric values** for readable sources (Decision 21 says no).
- **The bottom sheet on a phone is not draggable**: it has Close, and opens at 60% height.

### Left for later by kinds of entities (2026-11-27, `specs/2026-11-27-sub-kinds.md`)

- **A key saying a kind's rows are also among the parent's** (`rows: also_in_parent | separate`) for a kind with its own source, so agents could add or refuse to add with certainty instead of asking.
- **A merge op** for W116 ("make these one entity"), keeping grades where fingerprints allow.
- **Links between spaces**, so `extends` could name an entity in a shared space (a company-wide `Customer`).
- **Several parents or mixins**, if a real space needs them.
- **`instances(Sale)` marking each row's kind** (`_kind: PromoSale`) for `where` kinds.
- **A kind in a shipped example**, once Vinay has used it.
- **"Make a kind of" and "Make a parent" as one click on the page.** Today the Entities page's "Make a kind of X…" opens the new-entity form with `extends` filled in, and `set_kind_of` and `make_parent` are ops for agents and the API.
- **The rule-of-three advice in `lorefile validate`'s output**, and "These are different" beside warnings on the Entities page and the Logic card once those list warnings.
- **"The same as Sale: Sale revenue"** offered first in `learn_file`'s "which number?" question when the parent has a metric.
- **A typed `type: string` over a parent's number field** reads as leaving the type out (string is the default), so it keeps the parent's type instead of giving E021. Loosening `required` can't be noticed for the same reason.
- **Imports into an existing space** don't write `format: 2` into its `ontology.yaml`; W118 says so, and the next save that touches a kind writes it.
- **Take it back leaves one small thing behind.** With history on, a `distinct:` said on Accept is its own commit, so Take it back keeps it. With history off, the `format: 2` line an Accept wrote stays. Both are harmless; History's Undo removes the first.

### Left for later by people, areas and the Graph (2026-11-27, `specs/2026-11-27-people-areas-graph.md`)

- **Accounts and sign-in**, so "who" is a signed-in person (item 1 above). The People screen and the owner pickers stay; they swap a typed name for a signed-in one.
- **Team members, roles and "my things"** (what I own, across spaces), and **telling owners** when something of theirs changes.
- **`iri:` on areas**, to keep an area's IRI through a rename (today the derived IRI follows the new name).
- **Sub-areas**, and **dragging entities between areas** on Overview (moves are explicit: the area card, the entity's "Move…").
- **A whole-space Graph mode**, **links between spaces**, and **adding a link by drawing it** in the Graph.
- **The People list is worked out on every call**, not cached per space version and `.git/HEAD` as the spec suggested; `git log -500` and the activity log are read each time. Fast on the spaces tried; worth a cache for very large histories.
- **Other spaces' names** for the owner picker are worked out with each space's stats and kept until it changes; a space never summarised (no `/api/spaces` call yet) is loaded once, compiled without DuckDB.
- **The ontology.yaml `domains:` block is rewritten whole** by an area op (flow lists, one line per key); comments inside that block go, the rest of the file keeps them.
- **The page has no automated tests.** The Graph, the pickers, the People screen and the panels were checked by hand in a browser on scratch copies; a headless browser suite would keep them honest.

### Left for later by the airport drafts (2026-11-29, each area's `NOTES.md`, "Product rough edges")

Drafting the airport example in sheets (`specs/2026-11-28-airport-example.md`, Part 7: "every rough edge in the product goes into BACKLOG") gave each area's notes a list of rough edges. This is each one not yet fixed, once, with the areas that hit it: Airfield (AFD), Assets (AST), Cargo (CGO), Commercial (COM), Passengers (PAX), People (PPL), Safety (SAF), Security (SEC), Terminal (TER), Turnaround (TRN), and Environment (ENV, still being drafted). Fixed already, and left out: a bracketed `implies`, an integer with a decimal, a kind's own field types and W104 after the dot (the first fix pass); a link name two entities declare read through the action's inputs, a declared field with no CSV column read as null, `--by` reaching the grades of a fresh import, and a kind's rule in `checks` skipped for rows of another kind, with the new W125 and W126 (the second fix pass).

#### The rule language

1. **Comparing with null is an evaluation error, and an empty cell passes `x != ""`.** `pass.valid_to <= check.valid_to` with an empty `valid_to` is "could not evaluate" ("no matching overload for '_<=_' … null_type") (SEC 1). And since an empty cell is null and `null != ""` is true, every "has a value" rule written `x != ""` holds when the value is missing: FLT-106, FLT-061 on XD010, FLT-018 letting a null dispensation through (TRN 1, ENV 5). The drafts guard by hand with `(x != null && x != "")` or `has(x.field)`. **An open product decision for the owner**: null compared with anything is false, or null equals "" for `==` and `!=`, or `validate` warns on an unguarded comparison of a field that may be empty. The second fix pass made a missing column read as null and left what null compares equal to alone.
2. **Dates are compared as text.** A date is a string, so a date against a datetime compares characters: "2027-03-12" < "2027-03-12T05:00:00Z" (PPL 2). Typed dates, or a warning for a date compared with a datetime.
3. **What a rule can call is undocumented.** Date arithmetic works (`timestamp(a) - timestamp(b) >= duration("11h")`, `timestamp(date + "T00:00:00Z")`) and removes several figures "kept by another system" (PPL 2); `has()` works as a guard (SAF 1, AST 9); `contains`, `matches` and `startsWith` work and `split` does not (ENV 7). One paragraph in "A rule", with the date caution from item 2.
4. **A rule can't say "now", count rows or compare two rows** (decision 13's `needs-rule-language` list: 21 guardrails in the first drafts, each checking the nearest one-row rule and leaning on a figure another system keeps). The same "another row" shape: the skills matrix can't drive other areas' checks, since "the person named by this field holds the competence each matching requirement row names" is a join (PPL 3); a rule can't look up the approver's level and trusts the copy on the record (COM 4).
5. **A rule can't see the row before or after the action.** Inputs are the proposed state, so "only an action reported done may be closed" can't be written (SAF 6, SAF-097 dropped); an entity's own rule holds inside the action that breaks it, because the row is not yet changed, so the action needs a second rule (TER 5, TER-140 and TER-148).
6. **No rounding or tolerance for money after arithmetic.** `turnover_share == amount * pct / 100` holds on exact figures and will meet rounding on real ones (COM 8).

#### What `check` runs and says

1. **`check` runs an input's entity rules only when they are listed in `checks`, but a kind's rules always.** AFD-001 on `Stand` doesn't run for `allocate_stand`, CGO-002 to CGO-004 only when listed, SAF-056 was skipped by `open_investigation` until added (AFD 4, CGO 2, SAF 5; the first drafts' README). A kind's rules run on every action whose input row is that kind, so an operational rule on a kind fires on unrelated actions (AST 5); and an input declared as the kind runs fewer rules than one declared as the parent, because a kind named as the type isn't "found" (SEC 3, TRN 3). Guardrails on a link the action's effects make are skipped too unless listed (the README; W123 covers only a listed one). Every drafted action lists its inputs' rules by hand. **An open product decision for the owner**: run every rule of every input's entity (and of the links an action makes), or keep `checks` explicit and say so where kinds run by themselves.
2. **Action inputs can't be optional.** `confirm_stand_fit` needs a restriction for a stand with none (AFD 5); work with and without a permit are two actions (AST 6); `accept_dangerous_goods` is a second action because most shipments have no checker (CGO); `bill_charge` reads a copied `source_status` instead of the `Movement` (COM 3); `allocate_check_in_desks` needs a flight even for common check-in (TER 6); ENV-014 can't sit on `request_deicing` (ENV 6).
3. **Passing a row inline is all or nothing.** To check "this row with one field changed" the whole row goes as JSON, or every rule reading a missing field "could not evaluate" (TRN 7, PAX 5, CGO 9, PPL 7). `row=KEY` plus overrides would make what-if checks short.
4. **A key with no row gives a misleading verdict**: one "No such key" or "Undeclared reference" per rule and "unknown", instead of one line saying GroundEquipment has no row PS-01 (PAX 4, CGO 5).
5. **Suggestions are only rule-true.** `check` suggests a team that is already staffing another lane (SEC 2), and suggested flights for which SAF-006 held only because they had no value (SAF 2; with a missing column now null, whether such a row passes depends on item 1 of the rule language). Say they are rule-true alternatives, or let a guardrail mark a row as taken.
6. **A guardrail no action reaches says nothing.** A link rule runs only through an action whose inputs carry the ends' snake_case names, so SEC-080 runs on no action (SEC 5); four Commercial entity rules have no action to run them yet (COM 5). An info line in `validate` would show them.

#### What `validate` doesn't catch

1. **No warning for an action without an approver.** The spec's machine check "every action has an approver" was done by script in every area (AFD 6, AST 8).
2. **Sample rows aren't checked against entity rules, nor a link value against the rows it names.** SH-0105 breaks CGO-003, AD-0312-01 breaks AST-045, CAP-2604 breaks COM-154, a tank fills past its capacity, and `validate` is clean (CGO 3, AST 8, COM 5, ENV 3); `Shipment.arrived_flight_id` names a flight with no row, 81 desks name belts with no row (CGO 4, TER 3). The release check of the sample day needs "rows that break a rule" and "values with no row": `validate --rows`, or the page's instances view.
3. **A rule borrowed through `checks` isn't checked for its names among the borrowing action's inputs** (PAX 2); `machine_checks.py` does it.
4. **A word defined twice across areas shows only as W112 (an IRI clash) and W117, and only after import** (AFD 7, TRN 8), as does a field and a link of one name on one entity (`TruckVisit.docked_at`, CGO 1). "This word is defined twice" would say it.
5. **A field set has no set-level description in the sheets**, so the spine's eight field sets each warn W101 and the sheets can't fix it (AFD 8, TRN 5).
6. **The importer's warning count isn't the validator's**: 152 at import, none listed, most of them W106 for rows not yet copied (TER 9). Print them grouped, or count after the rows step.

#### Sheets, areas and the importer

1. **One area can't add a sample binding to a spine entity, or correct another folder's word.** A second `entities.csv` row for `Asset` or `Passenger`, even one with only `sample` and `sample_table`, is refused as "in the entities sheet twice", though fields from another folder merge (AST 2, PAX 3); the spine's `pier → Gate` turned wrong once `Pier` existed and only `spine/words.csv` can fix it (TER 2). Merge a later row's non-empty cells as fields are merged, or say which folder must change.
2. **Rows don't merge across areas as sheets do.** `bag_drop_units.csv`, `bhs_zones.csv` and `organisations.csv` belong to other folders, so Terminal's desks and transport operators have no rows to point at (TER 3).
3. **A guardrail is filed by the action it guards, not by its owner.** TER-012 to TER-014 and AST-034, AST-035 land in `constraints/flight-operations.yaml` whichever folder holds them, so review by area shows another department's rules (TER 1, AST 7). An action is filed under the area of its first input, silently (ENV 2), and action rules go to one area-level file split at 50 by count (`-2.yaml`), not by sub-area (PPL 4, TRN 4, ENV 4). File by the owner's area or the action's own folder, or say in the layout docs that a rule lives with what it guards.
4. **Two glossary files for one area**: words that mean an entity are filed by the entity's area, words that mean a source by the sheet folder; metrics by folder (TER 4).
5. **A field's tag becomes the entity's tag.** `personal` on one field marks the whole entity (CGO 8, PAX 6, PPL 6, SAF 9, SEC 4, TER 8, ENV 8; the first drafts' README items 9 and 12), and a field set's field can't be tagged at all.
6. **Kinds' own fields are all columns of the parent's table.** Nine kinds of `Asset` make `ast-assets.csv` 57 columns wide, five kinds of `Charge` 31, four `SafetyReport` kinds 30 mostly empty; `instances BoardingBridge` lists the other kinds' fields as `""` (AST 4, COM 6, SAF 8). A line in "Modelling a large space", and `instances` of a kind listing its own and inherited fields only.
7. **One `owner` per guardrail.** PPL-009 and SEC-080 are one promise with two owners (PPL 5).
8. **A guardrail can't say which obligation it stands behind.** Safety uses a tag (`OBL-02`) nothing checks; a `basis:` or `obligation:` naming a row would make `Obligation` the hub Part 1 says it is (SAF 3).
9. **Field set names reserve entity names.** The entity `Audit` is E026 because the field set `audit` exists (SAF 4); the "one flat list of names" should say field sets are in it.
10. **The sheet template could say more**: a metric and a function can't share a name (E015) and Baggage's `forecast_bags_per_hour` against `forecast_bag_flow` convention is written nowhere (CGO 6); a function's `runs: mcp <server> <tool>` needs that server as a row in `sources` (E014, SAF 7); a many-to-many link through its own table uses `source`, `table`, `from_key` and `to_key` in the links sheet (TER 7).

#### Metrics and money

1. **The `money` field set holds one sum.** An invoice has a net, a tax, a total and an outstanding amount; `money(net)` with a prefix would give each its own `currency`, which must then agree, so each entity has one `money` and plain numbers for the rest (COM 2).
2. **No `basis` for a plan or a calculation.** A budget is neither counted nor modelled, so `aeronautical_revenue_budget` is `modelled` with a caveat (COM 1); scope 1 and 2 emissions are counted activity times an assumed factor, `transactional` with a `calculated` tag (ENV 1). A `planned` and a `calculated` basis, kept apart by the "never added" rule.

### Left for later by the screen-gap batches (2026-11-30, `specs/2026-11-29-screen-gaps.md`)

Items marked **known issue in 0.3.0** belong in the release notes.

1. ~~**SC-062 warns wrongly on `qualify_supplier`**~~ **Fixed before the tag** (0.3.0 release review, O1). "Approved status required" is about new awards, so it reads `to` on `switch_supplier`, the supplier a part moves to; `qualify_supplier` no longer runs it, and neither does `approve_contract`, which did not list it in 0.2.0 (a contract can renew existing business, which the rule allows). SC-043 had the same fault on `from` and moved the same way, with `approve_contract` and `qualify_supplier` given their own rule for a suspended supplier (CT-005, QS-002).
2. **SP-004 now reads only the plan being moved onto** (saas-pricing). Not a bug, a change to note: as an entity rule it read both plans in `upgrade_plan`, so before 0.3.0 it also blocked a customer moving *off* the legacy plan PLAN-TEAM22, against its own rationale ("nobody moves onto a legacy plan"). Moved onto `upgrade_plan`, it reads `to` only. If the old behaviour is wanted, it becomes `from.status == "active" && to.status == "active"`.
3. **Approver names are read from free text.** **Known issue in 0.3.0 (cosmetic).** People's "approves N actions" cuts each action's `requires_approval_from` at its condition and drops clauses that read as sentences. On the airport example it finds 211 approvals from 297 actions, and some names come out lowercase ("measurement team", "chief executive"). A structured approver (a name from People, with the condition apart) would make it exact.
4. **No "colour by" on the Overview's area tiles.** Screen gaps Home #2 asked for colouring tiles by grade, coverage or severity; the tiles show review progress as text ("0 of 186 accepted"), but the toggle was not built.
5. **The review board can show two dates on one row.** **Known issue in 0.3.0 (cosmetic).** "Accepted by …, last on 29 Nov · as an area today 0:51": the grade date comes from `trust.yaml` (UTC) and the area-accept time from the activity log (local time). One clock for both.

### Left for later by the 0.3.0 release review (2026-11-30)

Three independent reviews of the 0.3.0 candidate (engineering, security, ontology) left these for after the tag. Items marked **needs a decision** wait for the owner.

1. **`data/` goes into history.** **Needs a decision.** History that starts by itself commits a space's `data/` folder, and Share › Push uploads it. Should `data/` be left out by default?
2. **Lorefile's own git commits use the person's git config.** **Needs a decision.** GPG signing and hooks apply to the commits Lorefile makes, and a write commit has no time limit, so a GPG prompt can hang a save. Pass `-c commit.gpgsign=false -c core.hooksPath=` on Lorefile's own commits, and give writes a time limit?
3. **A name is a label, not a login.** **Needs a decision.** Anyone with the token can act under any name. At least say so in the docs.
4. **No security headers.** **Needs a decision.** The page is served without CSP, X-Frame-Options or `nosniff`; it matters most with `--no-auth`.
5. **An agent deleting a guardrail or lowering its severity isn't held for a person unless the guardrail is graded.** **Needs a decision.** From the security fixes: an agent's skip always waits for a person now, but removing the rule itself, or turning `block` into `warn`, is written straight away on an `--allow-edit` server when the rule has no grade.
6. **Write and commit bugs**: a branch is deleted after a failed commit, Publish overwrites hand edits, and a stale state can follow a save.
7. **`cargo audit` or `cargo deny` in CI.**
8. **The scale budgets don't run in CI** (`tests/scale.rs`, release build).
9. **The a5000 scale test is flaky**: compare against a warm search.
10. **Tests use fixed ports.**
11. **The xlsx zip-bomb check.**
12. **curl's size cap on a response with no length.**
13. **Overflows caught only in debug builds.**
14. **xlsx error cells.**
15. **W128 should maybe be an error.**
16. **The `format_2` names.**
17. **A lint for a redundant `checks` entry.**
18. **Owners written as emails in the examples.**
19. **The sensitivity and authority vocabularies.**
20. **`edge.` rules can never be evaluated.**
21. **A warning for a metric with no basis.**
22. **`domains:` against "areas" in the names.**
23. **Skips carry no who or when.**
24. **W133 covers an entity's fields only.** A link's edge-table fields with no column aren't named by it, nor, for a parquet or duckdb table, a `columns:` entry naming a column the table lacks (DuckDB's rename passes over it and the field reads its own column, if there is one).

### Left for later by the file fence of 0.4.39 (2027-01-02)

1. **A pattern over tens of thousands of files is listed again for each question**, to see whether one came or went (40,000 files: 0.18 s a question in a debug build). Look at the folder's own time first, or ask the computer to tell when it changes.

### Left for later by the reviews of 0.4.38 (2026-12-29, `specs/2026-12-29-spaces-pr-view-and-advice.md`)

1. **"Keep" on an old list is not the owner's alone everywhere.** Making a space on the page under an id that an old key, token or person still names asks "clear or keep", and an Editor of every space may answer keep, which opens the new space for that old key. The same answer on a branch-made space is the owner's only. One rule for both: the owner's. (Older than 0.4.38. An AI that makes a space is refused instead, so it never opens one that way.)
2. **A branch sent for review is read whole by any Reader of that space** (`/api/draft/all`, as `/api/draft/saves` before it), not only by those who may review it. Decide whether a Reader should.
3. **Rows into an entity another space has already.** Left out of 0.4.38 on purpose (2026-12-29): deciding from two definitions whether two rows are the same thing went wrong in a new way in each of three reviews. A move is refused, and the AI is told how to add the rows as an ordinary save. If it comes back, a person decides row by row.
4. **Whose a space is, said once.** Lorefile goes by the internal mark, a customer key and the ready answers, and asks when they don't say. The mark and the key are the owner's to know, so an Editor is asked what the owner isn't. A field on the space would settle it for everybody, with the next file format.
5. **A stub names the new home to whoever may open both when the move is made.** A person or a customer key added later, who opens only the old home, is told that name too ("Moved to acme-internal"); its rows and words stay shut to them. Judge it when it is read, not when it is written. (As in 0.4.27.)
6. **`summary` names a base a person kept to one space can't open.** As in 0.4.37.
7. **Two people who each add a row of one key get two rows of it.** Update my branch lines up lists by value, so `gx-1` from `main` and another `gx-1` from the branch both stay, and nothing says so. Name the row, as a field changed twice is named.
8. **A row of a key of several fields is named by the first in older places**: the chat card's new rows and To settle's rows (`save_extras`, `row_scope`).
9. **A row that breaks a `block` guardrail is saved with no word**, by `set_row` as by a move: guardrails are asked before an action, not at a save.
10. **Changing an entity's key can leave several rows with one key**, with no warning, and a change to one of them then reaches the first alone. One check for two inline rows of one key would cover this and item 7. (Older.)
11. **Merging two spaces with "take theirs"** points links at the entity that stays, and doesn't say which rows go with the other one or that a row's `c-1` now names another space's `c-1`. A move says it by the entity's name since 0.4.38; a merge asks one question per name. (Older.)
12. **A row changed on the page or by an AI drops the YAML comments inside that file**, all but the ones at its top. (Older, for every op that writes a list.) A word that leaves a glossary takes them all, the ones at its top too.
13. **Publishing some saves of a branch and not a later one that takes them back** (a policy holds the later one, or a reviewer accepts only the first) may lose the taking back when the branch is lined up again. Read in the code (`mine::publish_some`, then `branch::update`), not tried.
14. **Moved out, changed there, moved back home before Publish**: Publish holds with a reason that isn't true ("on main too, added after your branch"). It was always there. The same when she changed it at home before it went, and when two customers' Contacts change places by way of a third space. Nothing is lost, and Update my branch doesn't free it: undo the last move, publish, move again. (0.4.37 published it, and left the thing live in two spaces with no word.)
15. **Undo every change after a chain with an edit in the middle** says to undo the move she is undoing. Nothing changes, and undoing one at a time, the last first, works.
16. **An Undo that could write only one of two spaces** (git's lock at that moment) says so and asks for Undo again; Publish instead puts the thing live in both. Publish could hold while a move's old home still has it. (Older.)
17. ~~**A Publish that keeps asking for Update**, in a space that both gains and loses, when a line changed on both sides ends up the same.~~ Gone in 0.4.38, with the first half published by what the files hold.
18. **A department on a shared base or beside an internal space** (`customer-support`, `client-services`) is asked "Will the customer read it?" once; "Only our team" ends it.
19. **The answer to "which of your spaces keeps them?" isn't kept** as that space's own first answer, so the next customer's space asks again. The step could say to send that too.
20. **Several internal spaces:** HR's `EmergencyContact` takes a customer's `Contact`, as the last word of the name is compared. Compare the whole name.
21. **Somebody whose access to a space was taken away after a move** can press Update my branch, and what `main` changed there since comes to their branch in the new home. Their card also says, by its name alone, when something of theirs names an entity that space has as its own ("acme-internal has a Project of its own"), one made there since too. (Older.)
22. **A promote waiting in a base** shows whoever reads that base the source space's name and the rows, before anybody accepts. (Older.)
23. **The step offers Move when what moves links to an entity the other space lacks**, and the move then says "move the entity Project too". Offer both in the call.
24. **An answer with a second thought in it** ("Only our team, and the customer from March") is read as its ready answer alone.
25. **A list of sources with a field `table_name`** is asked which table holds it, and an audit firm's map of its client's systems still gets W199.
26. **A chain of moves that comes back through a space, half published when `main` changed**: Update my branch "could not be read", and only Discard is left, which names what stays live in two spaces. (0.4.37 finished it and left one there with no word.)
27. **The step offers a move that is refused** when the other space has a private or retired entity of that name: it reads only what is in use and open to all. The refusal then says the name is taken.
28. **A file with a mistake in it on `main`** isn't seen at a move, so an entity of the same name goes in beside it, and the space has two once the file is mended.
29. **A move that takes a source along** is refused when the new home's source file holds a single `connection:` and no `sources:` list. (Since 0.4.27.)
30. **The caution about a name both spaces have** is worked out as the branch is now: it goes from the card when the named entity moves on to a third space, and is said of a thing that went and came back. An undone split leaves its empty space on the card.
31. **Several entities in one file, one moved out, another changed by her, and `main` changes the moved one:** Update my branch is refused ("Make it what main has"), which she can't do, as it isn't there any more, and Publish stops half way. Way out: Cancel, undo the move, update, move again.
32. **`main` renames the file of the thing she moved out:** Publish now asks for Update my branch before it starts, and after it all is well. Left: Undo before the Update says "What you saved there since needs it", which isn't true; when a stub stays behind, Publish still stops half way; and when she moved something else out of that space after the rename, her branch has the new file already, so Publish says it worked and the thing is live in both homes. (Older.)
33. **After a stop half way, Update my branch counts what her own publish put on `main`** among "new things since you started: Ad. Move any?". Nothing is asked of her, and nothing waits for it. (Older.)
34. **The step asks again after the rows were added to the other space**, word for word, until the old entity is emptied or taken out of use. Another chat may add them twice.
35. **An entity there that is read from a table** (a CRM's contacts): the step still says to add rows, and `instances` shows no key in use, so the row goes in beside the CRM's. Better a question.
36. **Somebody who only reads the other space** is asked "Shall I add these there?" and is then refused.
37. **Nothing says what a moved row names** when no link says it and the other entity's key is `id`, or the field is called `project`.
38. **W199 speaks on a few lists that are real rows**: a software company's `Integrations`, an IT team's `SystemInventory`.
39. **`main` holds a broken link of its own, in the same file as something that moves** (put there by hand, as every save is checked): Publish does the other spaces and is then refused at that one ("points to unknown type"). Way out: mend it on `main`, press Update my branch, then Finish. (Older.)
40. **`main` changes something that moved on twice:** Update my branch asks about the space in the middle ("on your branch in client-globex"), where it isn't any more, and only "keep yours" goes: the change doesn't follow it to its last home. Way out: undo both moves, update, move again. (Older.)
41. **A guardrail numbered by Lorefile, of which a part was accepted:** her AI adds GL-009 and changes it in a second save, a reviewer accepts only the first, and what is left on her branch becomes GL-010, a second guardrail beside the first. She sees both, and moving one out leaves the other in the old home. Way out: take one out first. (Older: 0.4.37 does the same, and can hold a row twice in the same way.)
42. **Somebody who opens a space on the page may still read in History what left it**, when the publish also took out something `main` had there: that step is a merge of the person's branch, and their saves come along. Never on `main`, and no customer key, AI or export reads it. Write that step from the files, as the one before it is written. (Older: 0.4.37 does the same.)
43. **A refusal may name a file** ("main has CallNote of acme-internal in another file since your branch began, types/…") to the branch's own person after their access to that space was taken away. Only for something they deleted there by hand: for what moved, the sentence names no file. Leave the file out when they can't open the space. (New in 0.4.38; see 21.)
44. **A stub keeps what was said about the thing that left:** its description, its fields and its decided facts, which whoever reads the old home reads. The move's answer says only that it is "without its rows". (Older: 0.4.37 does the same, and kept the rows too.)
45. **"client-globex both gains and loses, and in between it wouldn't check"** shows the check's own words when a file's kind changes on the way ("E001 types/all.yaml: parsing entity: unknown field `entities`, expected one of …"). Say what is in the way instead.
46. **A server killed in the very moment a publish takes something out:** the file is gone from the space's folder and still on `main`, so Publish says "types/visit.yaml does not exist" each time. Nothing is lost. Way out: put the file back in the folder (`git checkout -- types/visit.yaml`) and press Publish, or Cancel and undo the move. (Older: 0.4.37 does the same.)
47. **A thing that only passes through a space** (client-initech, client-globex, acme-internal, all on one branch) where a colleague published one of its name meanwhile: Publish holds and says to undo the move, though nothing of it would be in client-globex. Way out: undo both moves, and move it from the first straight to the last. (0.4.37 published it, and left the row in the colleague's.)
48. **A colleague's new thing can be moved out twice**, to two spaces, before Update my branch: her page still shows it in the old home after the first move. Publish puts it in both. Way out: undo one of the two moves. (Older: 0.4.37 does the same, and kept it in the old home as well.)
49. **A stub of hers stays in the old home and a colleague publishes a thing of that name there in another file:** Publish stops at the step that takes things out ("duplicate entity"), and neither way out that Undo names works. Way out: delete the stub's file on the branch, then Publish. Nothing is lost.
