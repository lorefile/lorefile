# Lorefile

Your business, written down once, so every AI agent reads the same thing and acts the same way tomorrow.

**Lore** is what a team knows and newcomers have to be told: what counts as a sale, where the orders live, which number the business is run on, what an agent may never do. A **Lorefile** is that lore written down in plain files that agents read.

> Status: version 0.4.39, open source under Apache-2.0. Built and tested: the format and its strict compiler (an unknown key in any file is an error, except a source's own settings, which it keeps; a format 4 space read by 0.4.0 still only warns about one beside `divide_by` or in a param, W165), the web page, the MCP server over stdio and over HTTP, a login token for the page and an agent token for MCP, spaces, the save-what-you-learned loop, metrics and functions, evidence grades (proposed, accepted, checked, kept in `trust.yaml`; the gate, the API, the CLI and the exports are covered by tests, the page's grade buttons were checked by hand in a browser), local git history from day one (every change a commit, History with Undo, Share / Push / Pull to any git address), Apache Ossie import and export, OWL, SKOS and SHACL import and export with an IRI on everything, tests and CI. Install it with `npx lorefile`, the Docker image `ghcr.io/lorefile/lorefile`, `cargo install lorefile` or the install script ([Install](#install)); binaries for macOS, Linux and Windows are on the [releases page](https://github.com/lorefile/lorefile/releases). From 0.2.0: an OAuth sign-in so ChatGPT's and Claude's connectors (claude.ai, Desktop, mobile) can connect through any HTTPS tunnel; tried live with ChatGPT on the web on 27 Nov 2026 and covered by tests that script the whole flow, not yet tried with Claude's connectors or with each tunnel service ([§4](#4-connect-your-ai-tool)). `learn_file` for a file a user gives an agent ([§6](#6-teach-it-a-file)), tried live in ChatGPT the same day, and a review screen that shows what an agent proposes by meaning, with a link from the chat ([§7](#7-review-what-it-learned)), tested end to end and not yet tried live. Also: [kinds of entities](#kinds-of-entities) (`extends: Sale`, with `where:` to pick the parent's rows) and warnings when the same thing is said twice (W115–W117); tested end to end and on the page, not yet tried live. A space that uses kinds, a people file or an area colour says `format: 2`, which 0.1.0 refuses to load. Also: [people and areas](#people-and-areas) (owners picked from a list that fills itself, areas made and moved from the page), panels that fold, and the Graph in place of the flat Map; tested end to end and on the page, not yet tried live. New in 0.3.0: ready for a space of thousands of entities ([Modelling a large space](#modelling-a-large-space)): sub-areas, field sets and a sample beside a source (`format: 3`, which 0.2.0 refuses to load), import from sheets and from a database's column list, the Layers control, answers sized for agents, drafts and branches in the space's history, a review that opens on a summary and accepts area by area, a review board, and large examples fetched on request (none published yet). An action's check now runs every rule on what it takes, so an action that passed in 0.2.0 may now warn or block; a rule is skipped only with a written reason. Tested end to end and at 500, 2,000 and 5,000 entities, not yet tried live. New in 0.3.1: a new space's history leaves `data/` (its rows) out of git, so Share never pushes them, and the npm launcher gives up on a connection that never opens instead of waiting for minutes. New in 0.3.2: the sign-in page and the pages that connect ChatGPT or Claude wear the page's design, like everything else. New in 0.3.3 (not published on its own: it ships inside 0.3.4): the entity page opens on About, where its numbers, rules, actions and words meet; severity reads as a verb (stops, warns, notes); a long list of identical stamps says it once; Try it picks a row and answers in one line; and Needs you, a count in the header and one list of what waits for a person. Checked by hand in a browser, not yet tried live. Two specs came with it, [the landscape comparison](specs/2026-12-01-landscape-comparison.md) and [the hosted plan](specs/2026-12-01-hosted-plan.md). New in 0.3.4: format 4 (which 0.3.3 and earlier refuse to load), from drafting a real company's whole business as one space ([the spec](specs/2026-12-01-0.3.4-format.md)): decisions recorded on any definition, an action naming the function that does it (`does:`), rules that count linked rows and know today, metrics with their time, grain, window and unit as structure and five more basis words, spaces built on the shipped packs with `uses:` and `params:`, optional, either-or and value inputs, bindings that filter rows, convert columns and list copies, references to another space's definitions, composite keys, personal values masked where rows are listed, and rules on a field set; and nine new packs (Stripe, GCP billing export, Fivetran, Airbyte, Vercel, Amplitude, a CRM, Google Sheets and an agency client starter). Tested end to end, not yet tried live. New in 0.3.6, still on file format 4 and all marked experimental: `summary` within a word budget and scoped to a task, websites as a source (`kind: website`, with its pages, the account to be signed in as and its notes), `learn_run` to save what an agent learned in a run of its own, each claim beside the step that showed it, and a personal pack for one person's work. Tested end to end, not yet tried live. New in 0.4.0: file format 5, once, for every 0.4.x release ([The format number](#the-format-number)): `entity:` and `area:` in place of `type:` and `domain:`, an action's `approvals:` list in place of `requires_approval_from`, `retired:`, `extra:`, previews, `checked_with:`, `iri:` and grades on more kinds, two basis words and two rule functions. `lorefile migrate` moves an older space as one commit ([Moving a space to format 5](#moving-a-space-to-format-5)); until then 0.4.0 reads it as 0.3.x did and saves nothing to it. [STABILITY.md](STABILITY.md) says what is stable for every 0.4.x release, and every MCP tool says its level. Tested end to end, not yet tried live. New in 0.4.1, still format 5: the crate is also a Rust library ([Use it from Rust](#use-it-from-rust)), and the e-commerce example's `refund_order` checks that its customer is the order's (RT-005). Tested end to end, not yet tried live. Each person on a server can have a sign-in link of their own ([a small team on one server](#a-small-team-on-one-server), experimental). An app that runs Lorefile inside it can sign people in to the page itself, add its own links to the page's menu, and answer many spaces in one process (0.4.11, experimental; tested, not yet tried live), open its own pages inside the page and put its own links in place of the page's connection items (0.4.12, experimental; tested, not yet tried live). New in 0.4.20: what a person's own AI saves goes to that person's branch, which they and their AIs use at once, and one Publish takes it to `main` ([My branch](#my-branch-your-ais-build-on-what-they-just-saved)); Claude and ChatGPT draw a small Lorefile card after a save, a `describe`, a `summary` or `needs_you` ([Cards](#cards-in-claude-and-chatgpt), experimental); wide record tables scroll sideways with their headers whole; tested through the real program, a host stand-in and a browser, not yet tried live in Claude or ChatGPT. New in 0.4.19: every page reads like the entity page (a small crumb, the sidebar's word as its title, one plain line, small-caps sections with counts, the plain sentence before the code name, what to look at in the Notes beside it); a review says what a suggestion fixes ("Fixes your 2 warnings. After this: 0 warnings."), and each card on its Picture says what changes ("+ 3 fields: impressions, reach, frequency"); Needs you lists the open questions; People lists only people, once each ([People and areas](#people-and-areas)); rows written in an entity's file show on its Data tab as a table to filter and sort, and a review shows the rows it adds as a table; three new warnings with their fix (W181 a `by` that names its own source, W182 "doesn't apply" text in a field, W183 dates or a few values kept as plain text); tested through the real program and in a browser, not yet tried live. New in 0.4.18: an AI hears what its suggestion leaves out of date or says twice (open questions or columns kept as text, a question it answers left open, a source still saying "suggested", one link as the proof for many facts, an entity like one already there), each with its fix, and sends the corrected one in its place, so a person reviews one; every AI is told to extend what a space has before adding ([Modelled so agents can use it](#modelled-so-agents-can-use-it)); tested through the real program and in a browser, not yet tried live. New in 0.4.17: a bundle or an import is titled like any suggestion, the same on Needs you, its review and History ("ChatGPT suggests 10 changes, including 2 removals: …"), and its review shows it accepted, with Undo, right after Accept; tested through the real program and in a browser, not yet tried live. New in 0.4.15: an agent that changes a definition hears what is still wrong in it, and `describe` and `summary` say it too, each with the op that fixes it ([Modelled so agents can use it](#modelled-so-agents-can-use-it)). New in 0.4.14: an agent connected over MCP models things the right way on its own, told how when it connects and answered by three new warnings (W171 to W173) the moment it suggests ([Modelled so agents can use it](#modelled-so-agents-can-use-it)); tested through the real program, not yet tried live with ChatGPT. New in 0.4.13: the review screen opens on a Picture of what a suggestion changes, its sections, kinds of things and connections, with today's text one tab away and Accept this section only ([§7](#7-review-what-it-learned)); tested, and checked by hand in a browser at 13, 200 and 1,000 changes, not yet tried live. Not yet: passwords, roles and single sign-on. [BACKLOG.md](BACKLOG.md) has the honest list; [PRODUCTION.md](PRODUCTION.md) has what a team server still needs. This file is also a web page: `python3 scripts/build-tutorial.py` writes [docs/tutorial.html](docs/tutorial.html).

## The problem, in one Monday

**Before.** Monday morning a marketer asks Claude: "Give me last week's campaign performance." Claude has the Meta Ads MCP, the Google Ads MCP and the BigQuery MCP installed. It explores. It finds the Meta insights tool and guesses a date range. It finds the GA4 export in BigQuery and decides that `purchase` is the conversion that matters. It joins spend to orders by campaign name, roughly. Thirty tool calls and three clarifying questions later, there is a report. Tuesday a colleague asks the same question. Claude explores again, guesses differently, and the numbers do not match Monday's. Nobody can say which report is right, because the definition of "performance" lived in two chat windows and nowhere else.

**After.** Same Monday, but the Lorefile MCP is installed next to the data MCPs. Claude reads one short summary first: what the entities are, which number counts as success and where it comes from, which guardrails apply, which operations exist. It makes four tool calls instead of thirty. At the end it says: "I used three things worth remembering: the success metric, where spend comes from, and how campaigns are joined. Save them?" The marketer says yes. On Tuesday the colleague's question runs against the same files and gives the same number. Nothing was typed into a config, and nothing left the company's own tools: Claude fetched the rows with the marketer's own BigQuery and Meta logins, as it always did.

```
 BEFORE                                          AFTER
 ┌──────────────┐    explore, guess, join       ┌──────────────┐   summary → four calls
 │ Claude + the │ ───────────────────────────►  │ Claude + the │ ─────────────────────►  same number
 │ data MCPs    │   Mon ≠ Tue                   │ data MCPs    │   Mon = Tue              every day
 └──────────────┘                               └──────┬───────┘
                                                       │ "save what we settled?"
                                                ┌──────▼───────┐
                                                │ the ontology │  entities · links · guardrails · actions
                                                │ (YAML, git)  │  sources · words · metrics · functions
                                                └──────────────┘
```

## What it is, in one picture

A folder of small YAML files describes the business. One Rust binary compiles the folder, checks it, and opens three doors into it. The ontology holds what matters and where it lives; it holds no rows and runs nothing. **By default it holds no key and calls nothing.** Switch on [team tools](#team-tools-your-other-systems-through-lorefile), and it keeps the keys you give it, locked on your own server, and calls only the addresses you added.

```
 your folder of YAML ───► lorefile ──────────► MCP server ───► Claude, ChatGPT*, Cursor, your own agents
   entities  links        compiles,          ───► web page   ───► people: build, review, accept, demo
   guardrails  actions    checks,            ───► CLI        ───► scripts and CI
   sources  words         serves
   metrics  functions
                                              agents fetch rows from YOUR data MCPs (BigQuery, Snowflake,
                                              Meta Ads, Shopify…) with their own logins, and run functions
                                              on YOUR tools (a model's MCP, an endpoint). The ontology
                                              only says what things mean, where they are, and what may be done.
 * ChatGPT's and Claude's connectors reach a server from their vendor's cloud, so they need a public
   HTTPS address: put any HTTPS tunnel in front and they sign in with OAuth (§4). Claude Code
   connects over stdio, or over HTTP with the token.
```

## The words

The page, the review screen, the YAML keys and what agents say all use these words. Each screen shows the plain hint the first time it names one.

| Word on the page | Plain hint | In the files | What it is | Example |
|---|---|---|---|---|
| **Entity** | a kind of thing in your business | `entity:` under `types/` | A noun of the business, with its fields in plain words and where its rows live | Order, Customer, Campaign |
| **Field** | one fact about an entity, like a column | `properties:` of an entity | One fact about an entity, with its type, unit and a sentence | `revenue`, money (USD) |
| **Link** | how two entities connect | `relationships:` inline or under `relationships/` | How two entities connect, with a sentence and a cardinality | an Order *is placed by* one Customer |
| **Metric** | a number every agent computes the same way | `logic/` | What counts, and the recipe for where the number comes from | success = paid orders in shop_bigquery.orders |
| **Function** | an operation an agent can run with its own tools | `logic/` | What an agent can run: inputs, outputs, and which tool does it | forecast_success → the measurement MCP |
| **Guardrail** | a rule an action must not break | `constraints/` | What must hold before an action, as a sentence first and an expression second, with a severity and an owner | only unshipped orders can be cancelled |
| **Stops** / **Warns** / **Notes** | how hard a guardrail bites | `severity: block`, `warn` or `info` | What a failing check does: stops the action, lets it through with a warning, or only notes it. The files and what agents say keep the keys; the page says the verb | Stops · Only unshipped orders can be cancelled |
| **Blocked** / **Allowed, with a warning** / **Allowed** / **Can't tell** | what Try it answers | `validate`'s verdict: `fail`, `warn`, `pass` or `unknown` | The outcome of a check in one word, with the rules that failed under it; "Can't tell" when a rule could not be evaluated or nothing was checked | Blocked · 1 rule stops it · Sign-off: Support Lead |
| **Action** | something agents may do | `actions/` | What agents may do: inputs, what changes, which guardrails to check, who must approve | cancel_order |
| **Source** | where an entity's rows come from | `sources/` | Where rows live: a warehouse, files, or an MCP server. Never a credential. An entity's `source:` says which one ("Promo sale's source") | shop_bigquery, meta_ads |
| **a kind of Sale** / **Kinds of Sale** | an entity that is a narrower version of another, with all its fields | `extends:` (and `where:`) in an entity | An entity that gets every field, link and guardrail of its parent and adds its own, and may pick the parent's rows | PromoSale, a kind of Sale where kind is promo |
| **Person** / **Team** | who owns or decides something: a name, nothing more | `owner:` on entities, metrics, functions and guardrails; `people.yaml` for other spellings, teams and who left | Someone who owns a definition or decided on one. The list fills itself from owners, grades and history; no emails, no logins | Vinay Karode, Growth team |
| **Area** | a group of entities, like Pipeline or Channel | `areas:` in `ontology.yaml`, or `area:` in an entity | How entities are grouped on Home and in the summary agents read; made, renamed and moved between on the page. An area may hold sub-areas, one level down (`area: Airside / Stands`) | Pipeline, Accounts & people |
| **Field set** | fields many entities share, written once | `fields/<set>.yaml`, and `includes:` in an entity | A named group of fields (who recorded a row and when, a validity window) that an entity includes; fields only, never rows, links or a key | audit, validity |
| **Graph** | every entity and every link at once; or one entity in the middle, everything it touches around it | (the page) | Home's second tab. **Everything**: each entity a circle in its area's colour, each link a line, Find and zoom; **Around one entity**: links in and out with their words, the logic above, rows and family below; click a neighbour to move there | Quote and its 4 guardrails |
| **Layers** | what the drawing shows, and how far it is narrowed | (the page, and MCP `list`) | One choice on the Overview, the Graph and the List: which kinds of thing show, narrowed by area, kind, owner, grade or light; kept in this browser and in the page link | Guardrails only · Baggage · not yet accepted |
| **Also called** | another word people use for an entity, or for one field (0.4.21) | `glossary.yaml` | What people say and which entity or field they mean | "basket" means Order |
| **Decided** / **To settle** | who settled a definition, when and where; or a question still open | `decided:` on any definition or inline row, with `status: decided`, `open` or `conflict` | Who decided it (a name or a role), the date, and where: a mail, a call, a document, as a pointer Lorefile never fetches. `open` and `conflict` are questions the review board lists under "To settle" | "Revenue excludes staff orders", decided by the head of finance on 20 Nov |
| **Waiver** / **Skip** | one row let through one rule; a rule an action never runs | `waivers:` on an entity or an action; `skips:` on an action | A skip turns a rule off for every row an action takes, with who and why; a waiver lets one named row through one rule, with who and when. A check says both | O-7 passes OR-001: waived by the Founder on 21 Nov |
| **Done by** | the function that would do an action | `does:` on an action | The function an agent's own tools would run for the action, and how its inputs are filled from the action's; Lorefile never calls it | cancel_order is done by shopify_cancel_order |
| **Base** / **Param** | a pack or space this one is built on; a value it fills in | `uses:` and `params:` in `ontology.yaml` | Definitions loaded from a shipped pack or a space beside this one, under a prefix when asked, with nothing copied; a param is one plain value a client space fills into the base's files | the acme space uses the agency starter with `connector_tool: fivetran` |
| **Basis** | what kind of number a metric is | `basis:` on a metric or a variant | Where the number stands: counted from the records (`transactional`), assigned by a platform (`attributed`), estimated (`modelled`, `experimental`), told by someone (`self_reported`), agreed but not billed (`contracted`), due later (`scheduled`), split by a rule (`allocated`), offered or expected but not agreed (`quoted`), set by a person as a budget or a target (`planned`) or counted figures times an assumed factor (`calculated`). Numbers of different basis are never added unless `combines:` says so and who decided it | MRR is contracted; revenue is transactional |
| **Space** | a folder of these folders | one folder under `--dir`, with its own `ontology.yaml` | One ontology per brand, business unit or client; one server holds many | brand-one, brand-two, @ecommerce |
| **Proposal** | something an agent wants to save, waiting for you | `.lorefile/proposals/` (decided ones move to `.lorefile/settled/` once there are 50), and a branch `proposals/<id>` or `imports/<id>` | Something an agent learned and wants to save, or an import, waiting for a person to accept | "An agent learned: added metric success" |
| **Retired** | replaced, and kept so nothing built on it breaks | `retired:` on a definition | A definition with a successor: still there for old reports, listed last and greyed, and `describe` says what to use instead ([Retired definitions](#retired-definitions)) | gross_revenue, retired on 3 Nov: use net_revenue |
| **Draft** | your edits from the page, not yet published | a branch `drafts/<your name>` | Your own changes. They are not on `main`, so agents don't read them; where people share the server, your team can look at your draft in History | "Draft · 3 changes not published" |

## Install

Every way gives you the same `lorefile` command: one file, no runtime to install first.

| Way | Command | Needs |
|---|---|---|
| npx | `npx lorefile serve --dir spaces` | Node.js 18 or newer, on macOS (Apple silicon or Intel), Linux (x86_64 or arm64, glibc 2.28 or newer) or Windows (x86_64). `npm install lorefile` brings the Node library too ([Use Lorefile from Node](#use-lorefile-from-node)) |
| Docker | `docker run -p 7070:7070 -v lorefile-spaces:/spaces -e LOREFILE_TOKEN=… ghcr.io/lorefile/lorefile` | Docker |
| cargo | `cargo install lorefile --locked` | Rust 1.87 or newer, `perl` and `make` (it compiles libgit2 and OpenSSL in) |
| Install script | the `curl` line below | macOS or Linux |
| pip | `pip install lorefile`, then `lorefile serve --dir spaces` | Python 3.10 or newer, on macOS (Apple silicon or Intel), Linux (x86_64 or arm64, glibc 2.28 or newer) or Windows (x86_64). It brings the Python library too ([Use Lorefile from Python](#use-lorefile-from-python)) |
| From this checkout | `cargo build --release`, then `./target/release/lorefile` | Rust 1.87 or newer, `perl` and `make` |

**npx** runs the program that comes with the package (0.4.26): npm installs, beside it, the one small package built for your computer (`@lorefile/darwin-arm64`, …), whose native file holds the program and the library. Nothing is downloaded on first use and nothing runs at install time. If npm left that package out (`--omit=optional`), the command downloads the binary built for your computer from the project's GitHub Releases on first use instead, as before 0.4.26, checks its SHA-256 against the checksum published with the package, and keeps it in `~/.cache/lorefile/<version>/`. For Claude Code over stdio: `claude mcp add lorefile -- npx -y lorefile mcp --dir /path/to/spaces`.

**Docker** keeps your spaces on the `/spaces` volume and runs as a non-root user. Pick the login token yourself with `LOREFILE_TOKEN`, and the agent token with `LOREFILE_AGENT_TOKEN` (or read the one it makes in `docker logs`); the container starts read-only, and to let the page and agents write you pass the command:

```bash
docker run -d -p 7070:7070 -v lorefile-spaces:/spaces -e LOREFILE_TOKEN=choose-a-long-secret \
  -e LOREFILE_AGENT_TOKEN=another-long-secret-for-agents \
  ghcr.io/lorefile/lorefile serve --dir /spaces --host 0.0.0.0 --allow-edit
```

**The install script**, for machines without Node, downloads the latest release, checks the checksum and puts `lorefile` in `~/.local/bin` (`LOREFILE_VERSION=…` for another version):

```bash
curl -fsSL https://raw.githubusercontent.com/lorefile/lorefile/main/scripts/install.sh | sh
```

**One build.** Each release has one build per platform, about 70 MB once unpacked. It includes DuckDB, so the `query` tool and the Data & SQL page can run SQL over local CSV, Parquet and DuckDB files, and its own git, so history needs nothing else on the computer. A build without DuckDB (`--no-default-features`, as www.lorefile.dev runs) shows no Data & SQL and offers agents no `query` or `tables`; a call to either says "This server has no SQL. Call `where_is` for how to read these rows with your own login." (0.4.21; `/api/summary` says `can.sql`).

**Nothing on the network unless you ask.** Lorefile calls nothing on the network by itself. Five things call out, and only when you ask: Push and Pull (to the address Share shows), a server you start with `--bucket` (to that Google Cloud Storage bucket), one you start with `--team-tools` (to the other MCPs its owner added, when somebody they gave a tool to uses it), a large example you name (below), and `--events-webhook`, in a build with the `webhook` Cargo feature, which the release binaries and `cargo install lorefile` leave out. The small examples and packs (369 KB) are inside the binary, so a first run works offline. Large examples, such as the airport one to come, are to live in their own repository (`lorefile/examples`) and be fetched only when a person asks for one by name: `lorefile examples add <name>`, the first-run question, or Download on the New space screen. Then Lorefile runs `curl` once for that one file, checks its SHA-256 against the list compiled into the binary ([`examples.lock`](examples.lock)), and only then unpacks it. With no network, `lorefile examples add ./file.tar.gz` adds a file someone gave you, checked the same way. **None are published yet:** the examples repository does not exist yet and the list in `examples.lock` is empty, so `lorefile examples` says "No large examples to download for Lorefile 0.4.17 yet."

The rest of this page writes `lorefile`; from a checkout, read it as `./target/release/lorefile`.

**From Rust**, Lorefile is also a library: `lorefile = { version = "0.4", default-features = false }` in a `Cargo.toml` asks a space the same questions in the app's own process. See [Use it from Rust](#use-it-from-rust).

**From Python** (0.4.25), `pip install lorefile` gives the same library to Python, and the program with it. See [Use Lorefile from Python](#use-lorefile-from-python).

**From Node** (0.4.26), `npm install lorefile` gives the same library to Node, and the program with it. See [Use Lorefile from Node](#use-lorefile-from-node).

## End to end, in eleven steps

Everything below was run on a laptop.

### 1. Open the page

In an empty folder, on a terminal, `lorefile` with nothing after it asks one question and then serves:

```
$ lorefile
No space here yet. Start with:
  1  A blank space
  2  The starter (one small example entity with a guardrail and an action)
  3  An example to look at:
       b2b-sales                 11 entities   built in
       ecommerce                 12 entities   built in
       …
Type 1, 2, or 3 and an example's name (3 ecommerce).
> 3 ecommerce
Next time: lorefile serve --dir spaces --allow-edit
Lorefile 0.4.19 · 0 spaces of yours in spaces, plus 8 shipped examples · edit mode on
Open    http://127.0.0.1:7070/s/%40ecommerce/?token=k3f9…   (first run: login token saved to spaces/.lorefile/auth.toml)
```

Blank and starter make `spaces/<this folder's name>`; an example opens read-only. Anywhere else (a folder that already has a space, a script, an agent, a pipe) `lorefile` prints the help, as it always did. The long way, which the rest of this walk-through uses:

```bash
lorefile serve --dir ./spaces --port 7070 --allow-edit
```

The first run makes two tokens and saves both in `spaces/.lorefile/auth.toml` (readable by you only): the **login token**, your password for the page, and the **agent token**, which agents connect with. It prints the page's link, then, separately, how agents connect:

```
Lorefile 0.4.19 · 0 spaces of yours in ./spaces · edit mode on
Open    http://127.0.0.1:7070/?token=k3f9…   (first run: login token saved to ./spaces/.lorefile/auth.toml)
        the login token is the page's password, where Accept is: never give it to an agent
Agents  http://127.0.0.1:7070/mcp   Authorization: Bearer q7Lm…   (agent token made and saved to ./spaces/.lorefile/auth.toml)
        claude mcp add --transport http lorefile http://127.0.0.1:7070/mcp --header "Authorization: Bearer q7Lm…"
```

Open that link once; the browser keeps you signed in. Settings has Sign out, which signs out every browser on this server, not only yours: they share one login token, so Sign out changes the cookie they all hold (a copy of the old one stops working too), and each signs in again with the login token. Only the page itself can sign out: a request from another origin (another port on this machine, a sibling subdomain) changes nothing. Sign out lasts as long as the server's `.lorefile/` folder does, so keep that folder on a disk that persists; to end a stolen cookie for good, change the login token. Without the login token the page shows a box asking for it, and the API answers 401. This is the Jupyter way of doing it: no accounts, one login token per server, and since 0.3.6 one agent token beside it. To choose them yourself, set `LOREFILE_TOKEN` and `LOREFILE_AGENT_TOKEN`, or pass `--token` and `--agent-token`; that is how Docker and servers get theirs (the two must differ, and an agent token under 16 characters is refused; a shorter login token still works, with a warning at start, because setups made before 0.3.6 may have one). On your own laptop, `--no-auth` turns the login off (it is refused on an address other machines can reach unless you add `--i-know`, for a proxy that already signs people in).

Why two tokens: so an agent can propose but never accept. Agents send the agent token to `/mcp` (`Authorization: Bearer …`); `/mcp` refuses the login token with a 401 that says which token to use instead. The page's sign-in (the `?token=` link and the box) takes only the login token and refuses the agent token. Once you sign in, the browser keeps a cookie made from the login token (a keyed hash), never the token itself: it is neither token, and it works as no bearer. Every page write (accepting, editing, grading, Settings › Connections) takes only that cookie, never a bearer, so nothing an agent holds can accept its own proposal. That protects you from agents that reach Lorefile over MCP or HTTP. It doesn't from an agent with a shell in the folder the server runs on (Claude Code working in that folder, say): it can read `.lorefile/auth.toml`, run `lorefile trust … accept` or edit the YAML, as it always could, and the stdio door (`lorefile mcp`) is built for exactly that kind of agent. Keep an agent you don't want accepting out of that folder. Reading the page's API with either token still works while you work alone; once there is a team or a required review, the agent token opens `/mcp` only. **Already connected an agent over HTTP before 0.3.6? Switch it to the agent token once**: its old setup sends the login token, which `/mcp` now refuses. Run the `claude mcp add` line the server prints (after `claude mcp remove lorefile`), or press **Show the agent token** in Settings. Agents over stdio (`lorefile mcp`) and OAuth connections need no change. A third kind, named tokens, gives one tool less than the agent token (§4).

**A login that git holds is not used** (0.4.8). `.lorefile/` hides itself from git, but a repository can still hold an `auth.toml`: it came with your clone, or someone committed it. Then other people may know the tokens in it. Lorefile says so when it starts, makes new ones and keeps them in the repository's own git folder, which git never commits, pushes or clones:

```
Login   This folder's git history holds auth.toml in ./lore/.lorefile, so other people may have it: it is not used. This server's own are kept in /home/sam/lore/.git/lorefile. For tokens that stay the same, set LOREFILE_TOKEN and LOREFILE_AGENT_TOKEN.
```

Named tokens (`tokens.json`) and OAuth connections go the same way, in the same line: make the tokens again with `lorefile token add`, and connect ChatGPT or Claude again. The same holds when the `.gitignore` in `.lorefile/` is not the one Lorefile writes there, since git could then commit the login, and when Lorefile can't open the repository to check (a SHA-256 or reftable repository, an older partial clone, a folder another user owns). You get a new login once, and it stays. Only where `.git` can't be written to does it last until the server stops: set `LOREFILE_TOKEN` and `LOREFILE_AGENT_TOKEN` there.

**If someone else sent you the folder, delete the `.lorefile/` in it before you start it.** It may hold a login, and then the sender knows it too. Deleting it also removes the proposals waiting in that folder.

**With `--no-auth` there is no sign-in at all, so any program on this machine can accept a proposal**: use it only where that is fine. With no login the server answers only to this machine's names (`localhost`, `127.0.0.1`, `[::1]`) and its `--host` address; behind a proxy or in Docker, add `--allow-host <name>` for the name it sends.

The `spaces` folder is created empty, and the page opens on "Your first space". The picker at the top already lists the examples and packs that ship inside the binary, read-only, so you can look at how things are done before you make anything.

```
┌────────────────────────────────────────────────────────────────────────────┐
│ [Pick a space… ▾]   Lorefile                               edit mode        │
├──────────────┬─────────────────────────────────────────────────────────────┤
│ A space is   │  Your first space                                            │
│ one ontology:│  A space is one ontology: one brand, one business unit, one  │
│ one brand…   │  client. It becomes a folder under spaces/.                  │
│              │                                                              │
│              │  Name        [ Brand One                       ]             │
│              │  Start from  A template (pick one or two)                    │
│              │              [ ] D2C brand        [ ] SaaS                   │
│              │              [ ] Services         [ ] Agency                 │
│              │              (•) Blank: just the name                        │
│              │              ▸ Or copy an example                            │
│              │                                              [ Make space ]  │
└──────────────┴─────────────────────────────────────────────────────────────┘
```

### 2. Make a space

Name it after the brand and start from a template (what kind of business it is: [Start from a template](#start-from-a-template)), blank, or as a copy of an example. A copy of `ecommerce` is the fastest way to see every page with real content. Each space is a folder under `spaces/`; `.lorefile/` inside it holds the server's own state and hides itself from git. On the command line, `lorefile init <folder> --template saas,services` does the same; `lorefile init <folder>` alone still writes the small starter.

### 3. Look at an example to see how it is done

Pick `ecommerce` in the picker. It is read-only, which the banner says, and a nudge on the map offers to copy it into a space of your own. `lorefile examples` lists the examples: the ones inside the binary, the large ones added to this folder, and the large ones you can download (none yet). The rail on the left is the order of work: Sources, Entities, Links, Logic, Words, Guardrails, Actions, People. Each step shows what is still missing, in words.

```
┌──────────────────────────────────────────────────────────────────────────────┐
│ [ecommerce · 12 entities ▾]  lumen-ecommerce   12 entities · 13 links ·      │
│                              26 guardrails · 5 actions   ▰▰▰▰▰▱▱▱ 55% ready  │
├────────────────────┬─────────────────────────────────────────────────────────┤
│ BUILD              │  shipped example · read-only · copy it to change it     │
│ ✓ Sources  6       │                                                         │
│ 2 Entities 12 · 12 │   ┌─────────┐      ┌─────────┐      ┌─────────┐         │
│   need plain words │   │Customer │──────│ Order   │──────│ Product │         │
│ 3 Links 13 · 10    │   │3 need   │placed│ 6 stop  │has   │3 need   │         │
│   without sentence │   │words    │by    │ rules   │line  │words    │         │
│ ✓ Logic 2 · 2      │   └─────────┘      └────┬────┘      └─────────┘         │
│ 5 Guardrails 25    │                         │ shipped as                     │
│ ✓ Actions 5        │                    ┌────▼────┐          WHAT TO DO NEXT  │
│ ✓ People           │                    │Shipment │          12 entities have │
│ USE                │                    │4 stop   │          fields without   │
│ Known questions    │                    └─────────┘          plain words      │
│ Agents             │                                         [Add words]      │
│ Data & SQL         │                                                          │
│ Files · Settings   │  ● Customers & orders ● Catalogue ● Fulfilment          │
└────────────────────┴─────────────────────────────────────────────────────────┘
```

### 4. Connect your AI tool

Edit the files with anything (an editor, `git pull`, a sync tool): the next request reads them. Over stdio, the first answer after an outside change also says so, in a second note, so the agent knows to read the summary again. Over HTTP the same note comes in a session: `initialize` gives every caller (the agent token, a named token, an OAuth connection) an `Mcp-Session-Id`, and the session's first tool answer after an outside change carries the note, once; a client that never sends the id back gets the files as they are and no note. A session can also open its notification stream, `GET /mcp` with `Accept: text/event-stream` and its `Mcp-Session-Id`: it says `notifications/resources/list_changed` once each time the space's files changed, and a keep-alive comment every 15 seconds. Nothing watches the files: a stream hears of a change only when a request for that space (any agent's, or the page's) reads the changed files, so on a quiet server it says nothing until one comes. Every 15 seconds it sends a keep-alive and checks that its token or connection still stands. A server holds at most 32 streams, and one named token or OAuth connection at most 4 of them and 200 sessions (past that, its own oldest session ends), so one caller can't crowd out the others; a stream closes when the client goes, on `DELETE /mcp`, when its token is revoked or its connection disconnected, and after 24 hours. Neither the note nor the stream names the file that changed: a file's name can be a private definition's. A caller who may not read private definitions (a token made without `--private`, a connection not allowed them) hears of no change made only to files in `private/`; a definition marked private inside a shared file counts with that file. Sessions live in the server's memory only, so after a restart the client starts a new one (a session id the server doesn't know, or another caller's, gets 404); Claude Code does that by itself and retries the call.

**Several servers at one address** (0.4.11, experimental: a load balancer, serverless functions): start each with `--no-mcp-sessions`. Then `initialize` hands out no `Mcp-Session-Id`, every request stands on its own, and a request that still sends an id, another server's or one from before a restart, is answered as if it sent none. There is no notification stream and no note about a change made outside then, and `initialize` doesn't claim `listChanged`; every tool answers as before. `--no-mcp-streams` keeps sessions and their note but opens no stream (`GET /mcp` says 405), so no thread is held for one. Both are on by default. With sessions off, the name an AI app gives when it connects (`initialize`) isn't kept, so what it suggests reads "agent via MCP". One POST to `/mcp` holds at most 100 calls, either way.

Claude Code, on the same machine (stdio; the agent starts its own Lorefile, no token needed):

```bash
claude mcp add lorefile -- lorefile mcp --dir ./spaces
```

Claude Code, against a server or a container (MCP over HTTP, with the server's agent token, never the login token):

```bash
claude mcp add --transport http lorefile http://127.0.0.1:7070/mcp --header "Authorization: Bearer <agent token>"
```

Settings and Agents › Connect show the HTTP command with the agent token masked. Press **Show the agent token** to put the real one in it, then Copy; the page never reads it by itself (`GET /api/auth` says only whether you are signed in), and never hands out the login token.

**A small local model** (LM Studio, Ollama, Open WebUI; 0.4.2, experimental). Every tool with its full description is about 46,000 characters, more than a small model's whole context. `--tools core` sends five, `summary`, `where_is`, `constraints_for`, `validate` and `propose_patch`, with short descriptions, in about 2,900 characters plus a 670-character `initialize` text (about 900 tokens):

```json
{ "mcpServers": { "lorefile": { "command": "lorefile", "args": ["mcp", "--dir", "spaces", "--tools", "core"] } } }
```

Since 0.4.4 `--tools core` alone is enough: a core agent is offered your own spaces only, never the built-in examples, so `space` and the connect text name no `@` example (with one space of your own, `space` is left out altogether). A call that names an example by hand still works. Add `--examples` to offer them again; `--no-examples` still leaves them out for every set. `lorefile serve --tools core` does the same for every agent over HTTP. A named token can have its own set: `lorefile token add open-webui --level read --tools core`. A token's own set wins over the server's, wider or narrower, so `serve --tools` is the default for the rest, not a limit. `--tools stable` sends the stable tools in full, and `--tools summary,validate` exactly those. A tool left out is refused when called; every op and argument of the five still works when sent.

**One token per tool** (0.4.2, experimental). The agent token is yours: full rights, and every tool that uses it is the same caller. For Open WebUI, LM Studio or a script, make each its own named token, with its own level:

```bash
lorefile token add open-webui --level read
lorefile token add nightly --level propose --as words-bot
lorefile token add reports --level read --space acme-shop --space acme-blog
```

Each prints its token once (`lft_…`); send it to `/mcp` as `Authorization: Bearer lft_…`. `read` gets no propose tools, `propose` suggests and always waits for a person, `direct` is written when the server runs with `--allow-edit`, marked unverified (without it, `direct` suggests as `propose` does). A `direct` token with no `--space` acts as the workspace's owner: it makes spaces, marks them internal, and is told who opens each and which key-making keys there are; give it `--space` to keep it to some. Two `lorefile token` commands at once take turns (`.lorefile/tokens.lock`), so neither loses the other's token. `--as` is the caller its checks carry (without it the token acts as no caller, as an OAuth connection with no "Acts as" does); `--private` lets it pass `include_private`. A proposal says which token sent it: `agent via MCP (token "nightly", made 5 Dec)`, and since 0.4.4 a token made with `--as` adds its caller: `agent via MCP (token "nightly", made 5 Dec) as words-bot`. `lorefile token list` shows them, and `lorefile token revoke open-webui` cuts one off from its next request, the others untouched; Settings › Connections lists them with Revoke. An app that hosts the server makes, lists and revokes them with the library's `lorefile::Tokens` (below). **`--space`** (0.4.5, experimental, repeatable, after `token add`; the global `-s` before it is refused) limits a token to the spaces it names on a server of several: `spaces` lists those only, every tool's `space` takes those only (one space: no `space` argument at all, as a server of one), and any other space, by address (`/s/acme-blog/mcp`) or by name, is 404 with the sentence an unknown space gets ("no space named 'acme-blog'"), so nothing about the others is told. A space the folder doesn't hold is refused when the token is made; one removed later stays in the list, marked "(gone)" in `token list`, and the token keeps the others. Without `--space` a token reaches every space, as before; the agent token is the owner's and always reaches every space. A `tokens.json` that holds a list is written as version 2, which Lorefile 0.4.4 and older refuse whole (every named token off), so going back doesn't by itself give a limited token every space. Before going back, revoke the limited tokens (or delete the file after), and never change its version number by hand: 0.4.4 doesn't know the list and would give those tokens every space. A token a person makes for their own AI app ("Connect my AI") has no list of its own and follows its person instead: it reaches the spaces they open, as the lesser of its level and their role in each, read on every call ([who opens which space](#who-opens-which-space)). A named token opens `/mcp` and nothing else: not the page, not `/api/*`, except a key-making key on `/api/keys` ([customer keys](#customer-keys-your-customers-ai-server-to-server)). The owner makes a key-making key here with `lorefile token add <name> --makes-keys`, or on the page, where an owner with no command line makes theirs: Settings › Connections › Customer keys › Make a key-making key (`POST /api/keys/makers`, the owner signed in with the login token only, never a bearer). An app that runs Lorefile and signs its own people in calls that route itself, as the owner: nobody it signs in sees the button. Lorefile keeps only each token's hash, in `.lorefile/tokens.json` in the folder the server runs on. Anyone who can run `lorefile` on that folder can make one, as they can read `auth.toml` already: keep agents you don't trust out of that folder.

Claude Desktop, in `claude_desktop_config.json`, with absolute paths:

```json
{
  "mcpServers": {
    "lorefile": {
      "command": "/absolute/path/to/lorefile",
      "args": ["mcp", "--dir", "/absolute/path/to/spaces", "--allow-edit"]
    }
  }
}
```

One server holds every space. With one space of your own the tools use it; with several, every tool takes `space: "brand-one"` and the tool list names the choices. Leave out `--allow-edit` and every save from an agent waits for a person in the page instead of being written. With it, some changes still wait: one to anything a person accepted, to who approves an action or may call it, and to a blocking guardrail's rule or severity, or where it runs (not to the rows, fields and links it reads). A `.mcp.json` in this repository does the same for any Claude Code session opened here.

**ChatGPT and Claude (claude.ai, Desktop, mobile), from their cloud.** Their connectors reach your server from OpenAI's or Anthropic's servers, not from your laptop, so the server needs a public HTTPS address, and they sign in with OAuth. The sign-in is built into Lorefile. Before, the only way in was `--no-auth` behind a tunnel, so anyone with the URL could read everything. Now the login stays on and any HTTPS tunnel works, with no extra flag:

```bash
lorefile serve --dir ./spaces          # the login stays on
ngrok http 7070                        # or: cloudflared tunnel --url http://localhost:7070, or any other HTTPS tunnel
```

The address to give them is the one your tunnel printed (`https://quiet-otter.ngrok-free.app` from ngrok, say) with `/mcp` on the end. Lorefile does not print an address it read from a request until you have approved a connection on it, because anyone can send a request with a made-up name. After the first approval it says:

```
Seen    https://quiet-otter.ngrok-free.app   a connection was approved on this address; its connector URL is https://quiet-otter.ngrok-free.app/mcp
```

- **ChatGPT**, on the web: chatgpt.com/plugins › **+** › *Add custom MCP server*. URL: that address with `/mcp`. Authentication: OAuth. Then type `@` in a chat and pick it. As of November 2026, the ChatGPT desktop app's Settings › Plugins › MCPs (and its plugin marketplace) are for Codex only: plain chats never see a server added there, so add it on the web. Per OpenAI's help article as read on 27 Nov 2026, on Business only admins and owners can add a server and Pro gets read and fetch only; Plus is not stated. It is OpenAI's product and it moves: check on the account you will use.
- **Claude**: Settings › Connectors › Add custom connector, with the same URL; leave the OAuth client ID empty. On Team and Enterprise an owner adds it under Organization settings › Connectors and each member connects.
- **Claude Code without the token**: `claude mcp add --transport http lorefile https://quiet-otter.ngrok-free.app/mcp`, then `/mcp` and Authenticate. (The `--header` command above, with the agent token, keeps working too.)

A window opens on your own server:

```
┌────────────────────────────────────────────────────────────┐
│  Connect "ChatGPT" to Lorefile?                            │
│  It asks to:                                               │
│    ✓ read every space on this server                       │
│    ☑ suggest changes                                       │
│        ◉ wait for me to accept them                        │
│        ○ go in straight away, marked unverified            │
│  ▾ Acts as  [ support-agent        ]                       │
│      The name its checks carry, for actions limited by     │
│      may_be_called_by. You choose it; the app can't.       │
│  After you allow it, you go back to  chatgpt.com           │
│  Asked just now. Only allow it if you pressed Connect      │
│  yourself just now.                                        │
│  This browser is signed in to Lorefile.                    │
│                                     [ Deny ]   [ Allow ]   │
└────────────────────────────────────────────────────────────┘
```

Press Allow in a browser signed in to Lorefile on that address. If it isn't, the window says so and links to the page: sign in there with the login token, then press Allow. Since 0.3.6 only a person signed in on the page can allow a connection (the page's cookie, from the page's own address): a token typed into the window or sent with the request is refused, so no agent can approve one. OAuth's own tokens work on `/mcp` only, never on the page. Untick "suggest changes" for a connection that may only read. On a server with `--allow-edit` you also choose what happens to what it suggests: **wait for me to accept them** (the default), or **go in straight away**, written at once and marked unverified until a person looks. Settings › Connections shows the choice and changes it; agents cannot. Connections approved before 27 Nov 2026 read as "wait", which is a change for a server run with `--allow-edit`: their saves used to be written straight away. Without `--allow-edit` everything waits, as before. Someone who only has the URL gets a 401 from `/mcp` and a page that asks them to sign in. Settings › Connections lists every connection (which address, what it may do, when it was approved and last used) with Disconnect, and a change it suggests is logged as `agent via MCP (connection "ChatGPT", approved 27 Nov)`. Changing the login token disconnects them all. **Acts as** (0.4.2) is the caller name its checks carry, for actions limited by `may_be_called_by`: you type it, the app can't, and it starts empty (once the browser is signed in it suggests the names your spaces list). The name the app gives itself ("ChatGPT") is only its claim, and no check trusts it; a connection with no "Acts as" can't ask for a limited action. Settings › Connections changes it later. For a stdio launch, bind the caller in the client's config file: `"args": ["mcp", "--dir", "spaces", "--as", "support-agent"]`. **Which spaces** (0.4.5, experimental): when the app asked for `/mcp` on a server of two or more spaces, the Allow page shows a box for each, all ticked (every space, as before, and spaces made later too). Untick the ones it should not reach: it keeps the address `/mcp`, reaches the ticked spaces only, by name or by `/s/<id>/mcp`, and any other is 404 to it as a space that isn't there. Settings › Connections shows each connection's spaces; to change them, disconnect and connect again. An app that asked for one space's address (`/s/acme-shop/mcp`) gets that space only, and no boxes.

Good to know:

- `https://…/s/<space>/mcp` connects to one space only; its token opens nothing else.
- A free tunnel that changes its address on every start means adding the connector again. A fixed name saves that (ngrok gives free accounts one; Cloudflare named tunnels have one).
- Behind your own nginx, have it pass the name and HTTPS: `proxy_set_header Host $host; proxy_set_header X-Forwarded-Proto $scheme;`. Or start with `--public-url https://your.name`, which also limits sign-ins to that one address. Lorefile has to sit at the root of its address (a subdomain, not `example.com/lorefile/`). `--no-oauth` turns the sign-in off.
- Plain `http://127.0.0.1` sees no change: OAuth answers only on HTTPS addresses. It stays off with `--no-auth`, and with a login token shorter than 32 characters (the start-up line says why): on a public approval page, the token's length is what stops guessing.
- What connecting shares: the definitions, rules and metric logic go to OpenAI or Anthropic under their terms. The rows stay in your data MCPs, as before, and with [team tools](#team-tools-your-other-systems-through-lorefile) on, what an AI reads through Lorefile goes to it the same way, and Lorefile keeps none of it. Lorefile makes no outbound request to OpenAI or Anthropic and stores no credential of theirs; the tokens it issues are keys to itself, kept only as hashes in `.lorefile/oauth.json`.
- Status: built, and covered by tests that run the whole flow through the real binary with tunnel-style headers. Tried live on 27 Nov 2026 through ngrok: ChatGPT on the web connected from OpenAI's cloud and called `summary` in a plain chat, and Codex desktop connected too. Not yet tried with Claude's connector, or through other tunnel services ([DEPLOY.md §8](DEPLOY.md#8-status-of-each-path)).
- Discovery addresses Lorefile does not serve (ChatGPT asks for `/.well-known/openid-configuration`) answer 404 before the login check, never 401. Read tools say `readOnlyHint: true`, so ChatGPT should stop asking you to confirm every read (not yet checked live); the metadata lists `offline_access`, as OpenAI asks.

### 5. Teach it by using it

Ask your AI tool, in your own words:

> Give me last week's performance for Brand One. Spend is in the Meta Ads MCP; orders are in BigQuery, dataset `shop`.

The agent calls `summary` first, then works. When it settles something, it offers to save it. Say yes, and it calls `propose_patch` once, with everything it learned as one batch of ops, in the order they depend on each other:

```
propose_patch  reason: "First reporting conversation."  ops:
  - op: add_source   connection: shop_bigquery  kind: bigquery  project: acme  dataset: shop
  - op: add_type     name: Order  domain: Core  description: One checkout, paid or not.
  - op: set_source   type: Order  connection: shop_bigquery  table: orders  key: order_id
  - op: add_metric   metric: success  connection: shop_bigquery  table: orders
                     filter: payment_status = 'paid'  measure: count distinct order_id
                     grain: day  owner: Growth team
  - op: add_term     term: basket  means: Order
```

Each op is planned against the space as it would be after the ones before it, so the entity can be bound to a source that is new in the same batch. The whole set is compiled together. In edit mode it is written at once, as one change. Otherwise it is queued as one proposal, and a blank space can be taught in a single sitting.

After a task the agent carried out itself (a browser run, a weekly report), it can save what the run taught with `learn_run` (experimental, 0.3.6): a short step log and its claims, each pointing at the step that showed it.

```
learn_run  run_name: "weekly newsletter, 28 Nov"  run_at: 2026-11-28
  steps:  14 send_newsletter → "Refused: lists over 500 need approval"
          22 observe        → "Draft saved automatically (every 30s)"
  claims: 1 add_constraint on send_newsletter: list_size <= 500 (block)   evidence_step: 14
          2 set_type_description Draft: "… It autosaves every 30 seconds."  evidence_step: 22
  answers: { by: Sam, confirmed: [1] }
```

Without `answers` nothing is saved and the agent gets the questions to ask: whose run it was, and a yes in the chat for a claim that changes what agents may do (a blocking guardrail, or who approves an action). With them, one proposal waits for a person, always, even in edit mode. The review screen puts each claim beside its step, says what the agent reported as the agent's ("for Sam, the agent says", "The agent says Sam said yes to this in the chat"), and **Leave out** takes one claim out before Accept ("Accept 1 of 2"), from the claims and from the list of changes below them; each file there shows the decision Accept writes, with your name and today; a left-out claim never reaches the space's history. Each saved definition gets a decision that points at `weekly newsletter, 28 Nov#14`, names the person who accepted it as `by` (a run needs a name to be accepted), keeps the run's day as `at` (the day it was decided), and keeps the claim's own words as its statement, word for word (or, when the claim sent none or its words break a statement's rules, "An agent saw this at step 14 of its run … for Sam."). Who reported it, where and by whom the person said yes and the day of Accept sit beside the statement in its `extra:`, as `reported_by: agent`, `confirmed_in: chat` (or `none`), `confirmed_by: Sam` (with `chat` only: the run's person, as the agent tells it, kept when someone else accepts) and `accepted_on`; `describe`, `list` and the page say them in words: "Reported by an agent · confirmed in the chat by Sam, the agent says · run 28 Nov. Accepted by Priya, 30 Nov." The step's text never goes into a file. The agent's `reason` does: it is the change's commit message, so it holds no address and nothing secret either. A claim already true of the space is `already_known`: the same guardrail is the same action, rule and severity, so another name or a reworded rationale is no second rule, and the answer's note says the wording differs. Three things are not wording: a rationale, description or owner the space's guardrail doesn't have yet (that claim goes to a person), a rule on another place (the entity `Draft` is not the action `draft`), and a rule that is just `true` (a reminder, or a `sql:` guardrail whose query is the check), which is the same only when every field is. One run that sends the same guardrail twice saves it once. When two waiting runs carry the same thing, the second's review marks it "already in the space" and its Accept leaves it out. The same run sent twice is queued once.

### 6. Teach it a file

A monthly export is the thing people hand an agent most. Upload it to ChatGPT or Claude and say "save this to Lorefile". The agent asks at most two questions (three if nobody has said the currency), you press Accept once, and next month's file is read the same way by any agent:

```
You:      [promo_sales.csv]  save this to Lorefile
ChatGPT:  I'll save it as "Promo sales": one row per order line, 14 columns.
          Two questions so next month's file is read the same way:
          1. Which number is the result you care about: revenue?
          2. Do refunded lines count?
You:      revenue, and no refunds
ChatGPT:  Saved for review: PromoSale (14 columns, each described) and
          promo_sale_revenue = revenue without refunded lines. Accept it in Lorefile: <link>
── next month, a new chat ──
You:      [promo_sales_2026-12.csv]  how did we do?
ChatGPT:  $1,209.60 in promo revenue, refunded lines left out, as you set on 27 Nov.
```

Two tools do it:

- `match_file` only reads. The agent sends the file's name, its column names and up to five example values per column. Lorefile answers **same** (and how to read it: "sum(revenue) where refunded = false, accepted by Vinay on 27 Nov"), **changed** (columns added or gone), **waiting** (saved, not accepted yet) or **new** (what it would save, and the questions to ask).
- `learn_file` saves. The same columns, one short description each, and the user's answers. It saves **one** proposal: the `user_files` source (the first time only), one entity with every column as a field under the file's own names, the key, the binding, the metric, and any words the user uses for the file. Without answers it saves nothing and returns the questions.

What gets saved for the November file, apart from the agent's descriptions:

```yaml
# sources/user_files.yaml
connection: user_files
kind: from_user
# types/promo_sale.yaml (14 fields, abridged)
entity: PromoSale
properties:
  line_id:  { type: string,  key: true }
  revenue:  { type: number,  unit: USD }
  refunded: { type: boolean }
source: { connection: user_files, table: promo_sales, key: line_id }
# logic/metrics.yaml
metrics:
  - metric: promo_sale_revenue
    description: Sum of revenue in PromoSale, leaving out rows where refunded is true.
    source: { connection: user_files, table: promo_sales, filter: refunded = false, measure: sum(revenue) }
    caveats: Refunded lines never count.
```

The rules it follows:

- **A file is recognised by its column names**, never its file name: `promo_sales_2026-12.csv` and `Promo Sales (1).csv` are the same file if their columns are. Any bound entity can match: an orders export matches `Order`.
- **Types come from fixed rules**: dates written 2026-11-20, whole numbers, decimals (money when the name or a € £ $ says so), true/false. Never an enum, so next month's new promo code is not refused.
- **Example values are used in memory and dropped.** They never reach the YAML, a proposal, the activity log or history. A description that quotes one is left out, and the reply says which.
- **Rows never reach Lorefile.** `kind: from_user` says the rows arrive as a file a person gives the agent; `where_is`, `instances`, `query`, `summary` and the page all say so. Lorefile never computes the number: the agent does, from the recipe.
- **A changed file** gets its new columns proposed as fields. A missing column is never removed, and a saved number that reads it is flagged before any number is given.
- **"Refunded lines don't count" is part of the number**, in the metric's `filter` and `caveats`, not a guardrail: a refunded line is a valid row that just does not count.

Why the grain matters: refunds in these files are marked per line. Leaving out refunded lines gives $1,275.20 for November and $1,209.60 for December. Ignoring the rule gives $1,435.40 and $1,231.20. Dropping every order with a refunded line gives $1,142.40 and $1,117.80.

Status: built. Tests run it end to end through the real binary over stdio and over HTTP with an OAuth connection, and run the saved recipe in DuckDB against the two files (1,275.20 and 1,209.60). The file tools were tried live in ChatGPT on the web on 27 Nov 2026 (it learned the November file and gave $1,275.20). Accept and December were not yet tried live.

**The agent asks first.** `learn_file` saves a file without saying which number counts only when the user says so: `answers: {}` needs `skip_because`, the user's own words ("just save it"). Without them it saves nothing and returns the questions with "ask the user now". In the live test ChatGPT skipped the questions; this is the fix. The review screen asks "which number counts?" too, as a safety net.

### 7. Review what it learned

The link in the chat opens Lorefile's review screen for that one proposal, through sign-in if you are not signed in. Agents › To review lists the same proposals as short cards with a Review button. The screen shows what changes by meaning, not by YAML lines:

```
┌ ChatGPT wants Lorefile to remember a file ─────────────────────────────────────┐
│ promo_sales.csv · asked in a chat with ChatGPT · today 1:37 pm                  │
│ ChatGPT says: "Use the user-confirmed definition: sum revenue in USD, excluding │
│ refunded order lines."                                                          │
│ ADDS  1 thing (Promo sale, 14 columns) · 1 number (Promo sale revenue)          │
│       · 1 place rows come from                                                  │
│ + Promo sale · one row per line (key line_id) · rows come from user_files       │
│     line_id   text          Unique identifier for the order line.               │
│     order_id  text          Identifier for the order that contains the line.    │
│     + 12 more columns · show all                                                │
│ + promo_sale_revenue = add up revenue, leaving out lines where refunded is true │
│     Lorefile can't preview this number: the rows stay with the agent.           │
│ ? Who decides what Promo sale revenue means?  [ Vinay          ]  (optional)    │
│ You can take this back until something else changes (history is off).          │
│ [ Accept as Vinay ]  [ Not now ]                Show the files · Show on the map │
└─────────────────────────────────────────────────────────────────────────────────┘
```

- **What it shows.** Things, columns, numbers, links, rules, words and sources added (+), changed (~, before → after) or removed (−, with what still uses them, and a second click to confirm). A rename shows as a rename. A number shows as a sentence; a recipe too complex for one is shown as written. A file that would lose `#` comments says how many. The YAML diff is behind "Show the files", and "Show on the map" draws the space as it would be, with new things green, changed amber and removed red, and a legend in words.
- **Warnings are questions.** Only the ones this proposal adds. Three get a box on the screen: who owns a number, what a thing or number is, and, for a saved file with no number, which number counts. Your answers ride along with Accept as your own fixes, in the same change.
- **Who is recorded.** The name you give (asked at the first decision, kept in the browser like Settings › Your name) goes on every decision: Accept, Not now, Look again and Take it back. It goes into `trust.yaml`, the activity log ("Vinay accepted ChatGPT's promo_sales.csv file: Promo sale and Promo sale revenue") and, with history on, the commit, where the agent stays the author.
- **Not now** asks an optional "why?". The agent sees it: `match_file` on the same file says it was set aside, by whom and why. **Look again** brings it back.
- **Take it back.** With history off, it puts the files and `trust.yaml` back as they were, while nothing else has changed them; the proposal then waits again. With history on, it is that commit's Undo.
- **The space moved on since.** A proposal made from ops (`propose_patch`, `learn_file`) is applied again to today's files, and the screen shows that result before you accept. A full-file `propose_change` cannot be, so the screen says what changed and gives a sentence to copy to the agent. If two people decide at once, the second is told what happened ("accepted by Priya a moment ago").
- **Proposals with errors are not queued any more.** The agent gets the errors at once, and when one names something that only a waiting proposal adds, the message says which one.
- **Why not approve in ChatGPT?** Accept means a person looked. Lorefile cannot tell a person's "yes" in a chat from the model's own tool call: both arrive on the same token. That is why the page's Accept takes only the page's sign-in, never that token (since 0.3.6). For people who want chat-only, a connection can be set to go in straight away, marked unverified (§4).
- **One server does both.** A connection approved with "wait for me" (the default) queues its saves even on a server with `--allow-edit`, so that server's page can accept them. Without `--allow-edit` the screen shows and its buttons are off.

**The Picture tab** (0.4.13). The review opens on a picture of what the suggestion changes. Today's text is one tab away, on **Details**, as it was.

```
BEFORE (0.4.12)                            AFTER (0.4.13)
An agent suggests 13 changes: …            An agent suggests 13 changes: …
ADDS  2 areas · 6 entities · 5 links       Adds 2 sections, 6 kinds of things and 5 connections.
+ Suppliers  area · new                    [ Picture ]  [ Details · the 13 changes as text ]
+ Supplier  entity · new                   ┌ PURCHASING ─[Accept this section only]┐ ┌ SUPPLIERS ──[Accept this section only]┐
    supplier_id  text  …                   │ + new section · needs Suppliers       │ │ + new section                         │
+ Purchase order placed with Supplier      │ [Purchase order]──placed with────────────▶[Supplier]◀─held by─[Certificate]   │
  link · new                               │ [Purchase order line]──orders──┐      │ │ [Supplier contact]                     │
… (keeps scrolling)                        └────────────────────────────────│──────┘ └───────────────────────────────────────┘
                                           ┌ ALREADY IN YOUR SPACE ┐          ▼
                                           │  [= Variant]          │
[ Accept as Sam ]  [ Not now ]             [ Accept all 13 ]  [ Not now ]
```

- **Sections, cards, connections.** Each section (an area) is a tinted region; each kind of thing it adds, changes or removes is a card stamped **+ new**, **~ changed** or **− removed**; its connections are arrows labelled with their words. What is already in the space and a connection reaches, and a few neighbours one step out, are drawn grey (**= already there**), for context.
- **Plain words.** Section = an area, kind of thing = an entity, column = a field (listed under `properties:` in the files), connection = a link (`relationships:`). A dotted word says what it means when you point at it or tab to it.
- **Click a card** and the notes beside the picture say what it is, its key, its columns and its connections in sentences ("Each Purchase order points to one Supplier; one Supplier can have many."), and what else changes about it. A card's own changes are read when you open it.
- **Accept all N, Accept this section only, Not now.** Accept this section only is the accept by area a large review already had ([Reviewing a big import](#reviewing-a-big-import)): that section's things in one change, graded accepted by you, the rest still waiting. A section with a connection into another can't be accepted alone: the page says which, and offers to accept them together. Where the other one can be accepted alone, it can also go first, and this one after, which waited; two sections that point into each other only go together. A person's draft, a run's claims (`learn_run`) and a suggestion applied again to newer files are accepted whole.
- **Hundreds of things.** The picture lays itself out: sections as groups, cards inside them, arrows through the gaps between cards. Over 40 cards, every section starts folded into one block ("Suppliers · 33 new things · 65 connections · Open") and opens one at a time. Drag to move, scroll to zoom (on a small picture, with Ctrl or ⌘), **Fit all**, **Find** a kind of thing (it opens its section and goes there), and filters for new, changed, removed and already there. Only what is on screen is drawn, and far out the cards are plain boxes, so 1,000 changes stay smooth.
- **Narrow screens.** Where the review is narrower than about 860 px (a phone, a tablet), the sections are a list, each with its kinds of things and its connections; in a large suggestion each shows its first eight until you open it.
- **Try it at size.** `python3 scripts/review-fixture.py target/debug/lorefile /tmp/review-spaces` puts suggestions of 13, 200 and 1,000 changes on copies of the e-commerce example; `lorefile serve --dir /tmp/review-spaces --allow-edit` shows them.

The Picture is covered by tests through the real binary (`tests/review_picture.rs`: what the review sends, the old fields as they were, Accept this section only refused and allowed) and its layout in node (`tests/ui_picture.rs`: no card or section overlapping, no arrow through a card, folding over 40 cards, 5,000 cards laid out in well under a second). Checked by hand in Chrome at desktop and tablet width with 13, 200 and 1,000 changes. Not yet tried live, nor in Safari or Firefox.

Status: built and covered by tests through the real binary (`tests/review.rs`): Accept fresh, replayed and refused, the fingerprint of what was shown, the fixes, two Accepts at once, Not now, Look again, Take it back with history off and on, a read-only server, and the link through sign-in. The screen was checked by hand in a browser at desktop and phone width. Not yet tried live with ChatGPT.

For a metric an agent proposed, Accept writes the file through the same checked path. This is what got written:

```yaml
# logic/metrics.yaml
metrics:
  - metric: success
    description: Paid orders. Not sessions, not platform-reported conversions.
    source:
      connection: shop_bigquery
      table: orders
      filter: payment_status = 'paid'
      measure: count distinct order_id
    grain: day
    owner: Growth team
```

Accepting also records who stands behind the definition. Every metric, data binding, glossary word and guardrail carries a grade, kept in one file Lorefile writes, `trust.yaml`:

```
 ungraded   nobody has said: files from before grades, hand-written YAML, imports, copies
 proposed   an agent wrote it and no person has looked          agents call it "unverified"
 accepted   a person stands behind the words                    Accept, Looks right, or an edit in the page
 checked    a person ran it against real rows and it was right  who, when, which source, what was compared
```

A grade moves up only by a person's click and down by itself: when the definition changes, by hand, in a merge or by another tool, the grade stops counting until a person looks again (warning W113). When the server runs with `--allow-edit`, what an agent saves is written at once as **proposed** and listed under Agents › *Written by agents, not reviewed*, where **Looks right** makes it accepted. An agent's change to something a person accepted or checked is never written directly: it waits for a person, like any proposal. **Mark as checked…** on an accepted metric, binding or guardrail asks which source's rows you used and what you compared ("412 paid orders for 16–22 Nov, the same as Shopify's own report"); Lorefile records your word and runs nothing. An agent that did the comparing with the user can report it (`propose_patch` with `op: record_check`); that is always queued, and the card asks "Did you see this match yourself?". A space with no `trust.yaml` behaves exactly as before; **Vouch for all** on Home grades everything nobody has graded yet in one change; what an agent proposed, and what changed since a person graded it, still need a look each. Where you have read a whole area, **Accept this area…** accepts what is proposed or ungraded in it, in your name, in one change ([Accepting an area you have read](#accepting-an-area-you-have-read)). A reported check is tied to the definition the agent compared: if that definition changes before a person clicks, the click is refused. Settings › *Your name* puts your name on what you accept and check (`Priya via page`): up to 60 letters, digits, spaces and `. - ' _`, never "agent" or "via", and the page says so when a name cannot be used.

### 8. Ask again tomorrow

> Show me yesterday's performance.

The agent reads `summary`, sees the metric and its recipe, fetches the rows through the BigQuery MCP with the user's own login, and reports. Same files, same definition, same number. The How-to-use-it page lists the questions a space can answer now, with the tool call behind each and a Try-it button that runs it.

### 9. Put a guardrail in

Guardrails are what an agent checks before it acts. The sentence comes first, then where it goes: always true of the thing → on the entity; a condition for one step → on the action; a skip is for a real exception, with its reason. "Only unshipped orders can be cancelled" is a condition for cancelling, so it goes on `cancel_order` and reads the order by its input's name:

```
┌ Guardrails · new ────────────────────────────────────────────────────────────┐
│ Say it       Only unshipped orders can be cancelled                          │
│ About which entity, link or action   [ cancel_order ▾ ]                      │
│ Expression   order.status in ["placed", "paid", "packing"]      (editable)   │
│ Severity     (•) stop  ( ) warn  ( ) note                                    │
│ Why          Shipped orders are returns, not cancellations.                  │
│ Who signs    Support Lead                                        [ Save ]    │
└──────────────────────────────────────────────────────────────────────────────┘
```

On an entity the builder writes the expression for you from a field and a value, and every action that takes that entity runs it without naming it. This one only `cancel_order` runs, against real rows, so refunding a delivered order never meets it:

```bash
lorefile check cancel_order order=ORD-1007 --dir spaces/brand-one
```

```
✗ cancel_order is blocked by OR-001.
 FAIL  OR-001   Only unshipped orders can be cancelled — violated for order=ORD-1007
         why: Shipped orders are returns, not cancellations.
approval: Support Lead
```

An agent gets the same answer from `validate`, with the reason and the approver, and tells the user "no" before anything is touched. A key that matches no row answers `unknown`, never "blocked", unless a rule reads only the key itself: e-commerce's RT-005 compares the customer's key with the order's, so `customer=CUS-9999` is blocked (it is surely not the order's customer). The guardrail's page says which actions check it ("Checked by"), and an action that is the real exception to a rule on an entity says so with a reason ([An action](#an-action)).

### 10. Add the numbers and the operations

Logic is two lists the business agrees on once. **Metrics** are the numbers: what counts and where it comes from. **Functions** are the operations: what an agent can run, with what goes in, what comes out and which tool does it. Nothing runs inside the ontology.

```yaml
# logic/forecast.yaml
functions:
  - function: forecast_success
    description: Projects revenue for a weekly budget over N weeks, from the marketing mix model on the measurement MCP.
    inputs: { study_id: string, total_budget: number, weeks: integer }
    outputs: { forecast: json }
    runs: { kind: mcp, server: measurement, tool: mmm_run_budget_optimizer,
            args: { studyId: "{{study_id}}", totalBudget: "{{total_budget}}", timePeriodWeeks: "{{weeks}}" } }
    owner: Growth team
    caveats: Asynchronous; poll with mmm_refresh_study. A model output, not a promise.
```

When someone says "run the forecast for a £40k week", the agent reads the contract, gathers the inputs, calls the measurement MCP itself, and reports with the confidence intervals the caveat asks for.

### 11. Keep the history and share it

History is on by default. Creating a space starts a git repository in its folder (with Lorefile's own git; nothing to set up, no GitHub account) and makes the first commit, "Start the space". The rows stay out of it: a new history writes a `.gitignore` in the space with `/data/` in it, so the files in the space's `data/` folder (its csv, parquet and duckdb files and its samples) are never committed, and Share never pushes them. A source whose `path:` points somewhere else is not covered. To share one file on purpose (a small sample, say), run `git add -f data/<path>`; to share them all, remove the `/data/` line. A shared file never replaces a teammate's own copy of the same name: their Pull refuses, in words, until they move theirs. A history started before 0.3.1 keeps the rows it already committed, and Push sends them to any new remote. `git rm -r --cached data` (and the line) stops new ones, but each teammate who pulls that commit has their `data/` folder emptied, and the old commits still hold the rows: to remove them from the history itself, use a tool such as `git filter-repo` before you share. A space that has no repository yet gets one by itself when a server that may write starts (`serve` or `mcp` with `--allow-edit`): `git init -b main`, a first commit "Start history" by Lorefile, and one line printed, "History started for branda (its own repository in spaces/branda)". `--no-history` leaves such a space as it is, and the History page keeps its **Start history** button. From then on every accepted change is one commit: the summary in words is the message ("Described Order.basket", "An agent learned: 5 changes: …") and the author says who: `Priya via page`, `agent via MCP (Claude Code)` (the name an agent gives when it connects), or a connection's own name, so an agent's change and a person's look different.

**No git installed?** Since 0.4.8 Lorefile carries its own git (the `git-builtin` feature: in the release binaries, `cargo install lorefile` and the Docker image). History, drafts, proposals, Accept, Undo and Share work on a computer with no `git` program at all, and on a Mac without the developer tools nothing asks to install them. The space's folder is still an ordinary git repository: `git log` in a terminal, GitHub Desktop and any other git tool read it as before. The built-in runs no git hook, so a `pre-commit` or `post-commit` hook of yours stops running on Lorefile's commits: run it from your own tooling, or build without the feature (`cargo install lorefile --no-default-features --features cli,duckdb,rdf,xlsx`). For a person who has git almost nothing looks different: the same commits, authors, messages and History page. The Share card adds "(built in; no git program needed)" after "History on", and git hooks and filters no longer run on Lorefile's own commits (see "Upgrading from 0.4.5" in [CHANGELOG.md](CHANGELOG.md)). Push and Pull use the git program when there is one and no token is given, with your own sign-in and your `pre-push` and `post-merge` hooks, as before; without one, the Share card shows an https address and asks for a token, used for that one press and never kept. A token is a personal access token from your git host (on GitHub: Settings › Developer settings › Personal access tokens) that may write to the repository:

```
Settings › History
  History on (built in; no git program needed) · 14 changes · branch main · shared with github.com/sam/lore
  Token for this push or pull: [ ••••••••••••• ]   used once, never kept
  [Push] [Pull] [Sync]
```

From a terminal, `lorefile push --token-stdin < token.txt` (and `lorefile pull`) do the same; the token is piped in, and a terminal is refused, since it would show the token as you type it. The token goes to the address Share shows and nowhere else: a `pushurl`, `insteadOf` or `pushInsteadOf` in the folder's git settings is not used, a server that sends the push on to another host gets no token, and **Change address** drops a `pushurl` the folder came with. With a git program on the computer and no token, Push goes through it, and it does follow those settings: then the Share card says where the history really goes ("Push sends this space's history to …, not to the address above"), and so does Push's sentence, each with no user name or password, which a `pushInsteadOf` in your `~/.gitconfig` can carry. The built-in uses no proxy: it reads neither git's `http.proxy` nor `https_proxy`, so behind a proxy you must go through, Push and Pull need the git program (and no token). With no git program the token sign-in is built for GitHub, GitLab and Gitea (it was run against GitHub itself from Linux, macOS and Windows before the release, and is tested against a git server on the same computer); Bitbucket wants another sign-in name and needs a git program for now. Each network call of the built-in (what the address has, Pull's fetch, Push's push) stops at 90 seconds, as one call of the git program does, however slowly the server sends or takes the data, on every platform; a server whose list of branches and tags goes past 64 MB, far beyond any real repository's, is stopped too, and so is one whose answer to a push goes past 1 MB. A Push asks the address, then pushes, so it holds the space's saves for up to 180 seconds; a Pull for up to 90. One step still needs a git program (or a tool such as GitHub Desktop): Push and Pull over ssh (or a `git://` address). Lining up a space and its shared copy when both have changed is Sync's since 0.4.8 (below); Pull still refuses it and says so.

**Everyone's agents read `main`**, the branch the space's folder has checked out, and the folder never switches to another one. **Your own AIs read `main` with your branch laid over it, marked** (My branch, 0.4.20). What is not published yet waits on a branch beside `main`, made with git's own plumbing without touching the folder:

- **Your edits from the page, and what your own AIs save, go to your branch**, `drafts/<your name>`, made from `main` by the first save. You and your AIs see the space with your branch laid over it; everyone else, and every other agent, sees `main`. The header says "Your branch · 3 saves not published · **Publish**" (since 0.4.20; it said "Draft · 3 changes not published"). Publish opens the Publish screen: each save is a card (who made it, when, what it changes), with **Show** and **Take out** (a revert inside the branch; **Bring back** undoes it); **Accept all and publish** runs the same checks as any save and makes one merge commit on `main`: "Publish 3 saves" when your AIs saved some, "Publish 3 changes" for your own edits alone, by you; **Discard the branch…** throws it away. If someone else changed one of the same files on `main` since your branch began, Publish is refused with the file named, and **Update my branch** lines the two up first. Since 0.4.10 it matches a list's items by their own name, so two people who each add a word to `glossary.yaml` both keep it, comments included, and only what both changed, each in their own way, is refused, by name: "the word "rota" (its means)". Two guardrails that Lorefile numbered alike on two drafts get two numbers, and the answer says so. Undo lines files up the same way.
- **With a team, another person can read it first** (0.4.10, [below](#a-small-team-on-one-server)): **Ask for review** puts your branch in everybody else's Needs you. The reviewer can say **Not now** on one save and accept the rest: it stays on your branch, with their reason on its card.

### My branch: your AIs build on what they just saved

New in 0.4.20 ([the spec](specs/2026-12-15-my-branch.md)). When Lorefile knows which person an AI acts for, what that AI saves becomes a commit on that person's branch, at once, instead of a suggestion that waits:

| Who is calling | Where its saves go |
|---|---|
| A team person's AI app (Settings › Connect my AI, `lft_…`), or their ChatGPT or Claude connected with OAuth | that person's branch |
| ChatGPT or Claude the owner connected with OAuth | the branch of the name typed in that browser when Allow was pressed (older connections: Settings › Connections asks "Whose AI is this?" once) |
| A caller your app names with `Verified::person_of` (the hosted app's AI connections) | that person's branch, the one their page edits use |
| The agent token, the login token, a token made with `lorefile token add`, an app's workspace token, `lorefile mcp` over stdio | a suggestion that waits, as before |
| A connection set to "Write directly" | `main`, graded proposed, as before |

```
BEFORE (0.4.19)                                    AFTER (0.4.20)
ChatGPT  add the entity Partner                    ChatGPT  add the entity Partner
Lorefile queued for review as p-20261215-1          Lorefile saved to Priya Shah's branch as s-3f2a91c0d4,
ChatGPT  link Client to Partner                             1 save not published: you can build on it now
Lorefile refused: "Partner" is not an entity       ChatGPT  link Client to Partner
         (it waits in p-20261215-1)                Lorefile saved … as s-8b10e27a55, 2 saves not published
```

- **Marked where it names a definition.** `describe` says `"unpublished": { "save": "s-…", "words": "in your branch, not yet published" }`; `search` and `list` mark each hit; `summary` starts with "Your branch: 3 saves not published (…)".
- **Checks answer from `main`.** A guardrail, a skip, an approval, `may_be_called_by` or the policy in your branch decides nothing until it is published. `validate` gives main's verdict and says beside it what your branch would change.
- **The answer** keeps `queued` (now the save's id, still what `replaces` takes) and adds `saved_to: "your branch"`, `branch` and `unpublished`; `review_at` opens the Publish screen on that save (`?publish=s-…`). A correction (`replaces: "s-…"`) is one more commit, folded into the save it corrects: one card, "corrected once". Since 0.4.34 that card's headline says what the save does as a whole ("Turns the preview known-questions on; adds 1 entity and 1 action."), its first try folded under **First sent as**, and a `propose_bundle` save's message says what it changes, not which files.
- **`summary` says what it reads** (0.4.34): its History line ends "You read `main` with your branch over it: its 1 unpublished save is in what you read. Other people's branches and suggestions still waiting are not." ("Your branch has nothing unpublished: you read `main`." before the first save, and "… in this space: you read `main` here, with its unpublished changes in the spaces this one builds on." when the branch is in a base only); their page's own `summary` says the same; every other AI is told it reads `main`.
- **When `main` moves**, a save lines your branch up with it by itself when that is clean ("Update the branch with main"); when both changed the same thing, the save still goes in and the answer says to press **Update my branch** before Publish.
- **What still waits as before:** `record_check`, `promote`, `learn_run`, and a caller with no person. Suggestions that waited before the upgrade stay and are reviewed as before; a `replaces` that names one sets it aside and the correction goes to the branch.
- `serve --suggestions-wait` (`ServeOptions::person_branches(false)`) keeps 0.4.19's flow. It needs the space's history to be its own and `--allow-edit`; without either, an AI's saves wait as suggestions. In a space that keeps private definitions, a person's AI that may not read them (a person's AI never does) keeps the old flow too: it reads main's public view, and every change it sends waits for a person, so nothing it writes can read a private value back.

### Cards in Claude and ChatGPT

New in 0.4.20, experimental ([the spec](specs/2026-12-15-chat-cards.md)). Over HTTP, Claude and ChatGPT draw a small Lorefile card under the answer of `propose_patch`, `propose_change`, `propose_bundle`, `describe`, `summary` and the new read tool `needs_you`, through MCP Apps: the tool says `_meta.ui.resourceUri`, the host reads `ui://lorefile/card-<version>.html` (one page, no outside files, no CSP of its own, so the host's strictest), and the answer carries `structuredContent`, a subset of its text. A card's one button only opens Lorefile's page ("Publish ↗", "Open Partner in Lorefile ↗", "Needs you ↗"); it calls no tool and accepts nothing. Since 0.4.22 `can_answer` ([Known questions](#known-questions): CHECKED ANSWER, KNOWN QUESTION, NOT KNOWN · BUILT FROM ACME'S DEFINITIONS, CAN'T BE ANSWERED YET) and `learn_schema` (once it has saved) carry a card too: eight card tools. The answer card never carries the recipe's query. The entity card has a second button, **This is wrong ↗** ([When an answer is wrong](#when-an-answer-is-wrong)), which also only opens the page.

```
┌ ACME · SAVED TO YOUR BRANCH ───────────────────────┐
│ Added the row Globex to Partner                    │
│ ✓ Fixes 2 warnings. After this: 0                  │
│ NEW ROWS · PARTNER · 1                             │
│  key      name          status                     │
│  globex   Globex Media  active                     │
│ Your AI can use it now. Everyone else's AIs read   │
│ main until you publish.                            │
│ 1 save not published               [ Publish ↗ ]   │
└────────────────────────────────────────────────────┘
```

Since 0.4.38 a save's card is a list, not a sentence: its title, the counts ("2 sources · 11 entities · 11 tables connected"), each source with its tables and the entity each fills, short groups with the rest counted, and what is left to fix. An AI app that draws no card gets the same as a short Markdown list (`show_user`).

The text answers gain what the cards draw: a save's `warnings_after`, `new_rows` (5 at most, masked as a review masks them) and `open_questions`; `describe`'s `open_at`; and near the top of `summary` one line, "At a glance: 24 entities, 31 links, … Build: … Needs you: 9 (5 open questions, 2 suggestions waiting, 2 more)." `needs_you` gives the page's Needs you count, group by group. Over stdio nothing of this is declared and no answer carries a card.
- **Each agent proposal is its own branch**, `proposals/<id>`, from `main`'s tip, by the agent. **Accept** on its review screen merges it into `main` (a merge commit "Accept: …", by you); **Not now** leaves the branch set aside; **Take it back** undoes the merge on `main` and the proposal (and its branch) waits again.
- **An import is a branch too.** `lorefile import --from-sheets` onto a space with content, and an agent's `propose_bundle`, make one proposal on `imports/<id>` ([Bringing a large model in](#bringing-a-large-model-in-sheets)); Accept merges it.

The **History** page lists every change, newest first, with `main` ("what agents read") as one line down the left. Each agent's suggestion, import and person's draft is a coloured lane beside it (since 0.4.14): it starts at the change it began from, and it joins `main` where someone accepted or published it ("Joined main · suggested by Claude · accepted by Priya"), ends where someone set it aside ("Set aside by Priya: “we say patron”"), or stays open while it waits, with Review, or Publish on your own draft. The agent's own step stays in the lane after Accept. A suggestion accepted one area at a time says "Part of it joined main", and one taken back since says so where it joined ("taken back by Priya, so it waits again"), with Review beside it. An agent's bundle is a suggestion like any other. At most the newest 40 lanes still open are drawn; History says how many more wait on Agents. There is nothing to switch to: the folder always stays on `main`. **Show** opens a change line by line; **Undo** puts the files it touched back as they were just before it, through the same compiler check as a save, as a new commit "Undo: …" (so an undo can be undone). Later edits to the same file are kept; when they overlap the change being undone, nothing is written and the page says which file. Only a space whose history is its own repository gets branches; with history off, page edits are saved straight to the files as before.

### Named releases

New in 0.4.23, experimental ([the spec](specs/2026-12-16-releases-and-email.md), Part A). Priya Shah and Sam Lee agree the model is good enough for the board pack on 15 December. On the 18th finance asks "the numbers moved, what did the model say when we signed off?" Before, nothing said which commit that was: Priya guessed by date, her AI could only say "I read main", and going back meant undoing four changes one by one.

```
BEFORE (0.4.22)                                   AFTER (0.4.23)
History: a list of commits; which one was         History › Mark a release: "December release",
  "what we signed off"? Guess by date.              "Agreed with Sam for the board pack". main doesn't move.
ChatGPT can only say "I read main".               ChatGPT  summary
                                                  Lorefile Latest release: December release, 15 Dec 2026, by Priya
                                                           Shah. `main` has 4 changes since (Partner, …).
                                                  ChatGPT  describe weekly_impressions, release: "december-release"
                                                  Lorefile Read from the December release (15 Dec 2026, by Priya
                                                           Shah), not from main. weekly_impressions is not in the
                                                           December release: it is on main now, so it was added or
                                                           renamed after the release.
Going back: undo four changes one by one.         History › December release › Go back… → one save on your branch
```

- **What one is.** A name on `main` as it is now: a branch `releases/<id>` on a small marker commit whose parent is main's tip and whose files are exactly main's. Nothing in the space's files changes, `main` doesn't move, and the folder stays on `main`. Made once, never moved.
- **Who marks one.** Anyone who may publish to `main`, on the page only: History › **Mark a release**, a name (1 to 60 characters) and a note. Never a token, never an agent; no MCP tool marks, removes or goes back. With `--require-review` a person may still mark one: it changes no definition.
- **What AIs read.** `main`, as before, so a published fix binds at once. What main keeps private now is private in a release too. An AI reads a release only when asked: `release` on `describe`, `search`, `list`, `summary`, `neighbors` and `path`, and the answer starts with what it was read from. `validate`, `check` and `constraints_for` refuse it: checks answer from `main`. `summary` says how `main` stands to the latest release, and `releases` lists them (with `name`, what changed since one).
- **History** lists the releases above the lanes, newest first (who, when, the note, "main has 4 changes since"), with **What changed since**, **Read it**, **Go back…** and, in ⋯, **Remove the name**. Main's lane carries a flag at the change each one marks. **Read it** opens the whole page as the release has it, to read only, with a bar across the top and **Back to main**; every write and check is refused while you read one, and Needs you stays about main.
- **Go back…** puts every definition as the release has it as one save on your branch ("Go back to the December release: puts back 4 definitions"); grades, People and `private/` are left alone. Then Publish, or Ask for review, as any save; after a Publish, Undo undoes it.
- **Remove** takes the name away, nothing else: History keeps every commit.
- **What it doesn't do yet.** Push, Pull and Sync move `main` only, so a release stays on the computer, or in the bucket, where it was marked; the one-file export carries none either. `git branch` on the space's folder lists `releases/…` beside `drafts/…`.

### When an answer is wrong

New in 0.4.22, experimental ([the spec](specs/2026-12-16-usage-and-flags.md), Part 2). Priya's ChatGPT says "Globex sends data daily". It is weekly. Before, she told ChatGPT, it said sorry, the chat ended, and Sam's Claude gave the same wrong answer on Thursday. Now she says so where everyone's AI reads:

```
Chat card (describe)                         Lorefile page, signed in as Priya
┌───────────────────────────────────────┐    This answer is wrong
│ LOREFILE · acme · Source              │    What did your AI get wrong?
│ globex_weekly                         │    ┌──────────────────────────────────────┐
│ Globex's impressions file. Refreshed… │ →  │ It said Globex sends data daily. …   │
│ [ Open globex_weekly ↗ ] [ This is    │    └──────────────────────────────────────┘
│                            wrong ↗ ]  │    Which definitions did the answer use?
└───────────────────────────────────────┘      [x] globex_weekly  source · owner Sam Lee
                                             Sam Lee will see this in Needs you. Lorefile keeps your
                                             note and these names. It never sees or keeps the chat.
```

- **Where it starts.** The entity card's second button, **This is wrong ↗**; the `flag_at` link `describe`, `where_is`, `constraints_for` and `validate` give over HTTP (an AI joins several as `?flag=source:globex_weekly,entity:Partner`); or **An AI got this wrong…** in any definition's **⋯** menu. Each only opens the page, where the person confirms which definitions the answer used.
- **What is kept.** One small file, `.lorefile/flags/f-20261216-1.json`: who (the person signed in), when, the note (at most 500 characters), the definitions with their fingerprint when flagged, and the state. Never the answer, the question, the chat or a row; not in git, not in the YAML. Anyone signed in may flag, readers too, up to 20 open flags each.
- **Who sees it.** Needs you, "Answers flagged as wrong", the ones on what you own first and marked **yours**. MCP `needs_you` lists them; `describe` of a definition with an open flag says `flagged` (the day and how many, never the note): "A person flagged an answer that used this as wrong on 16 Dec. It is not settled. Say so when you use it."
- **Closing it**, by whoever may edit: **It's fixed** (bold once a flagged definition changed since); **It's right as it is…** (one sentence, saved as a decision on the definition, so the next AI reads it); **Not about a definition…** (with a why). The person who flagged sees how it was closed for 14 days. A save may say `answers_flag: "f-…"` (`propose_patch`, `propose_change`); it closes nothing.

### What AIs read

New in 0.4.23, experimental ([the spec](specs/2026-12-16-usage-and-flags.md), Part 1). ChatGPT asks for `Partner` every day, and nobody could tell. `PartnerScorecard`, which no AI has asked for since October, looked the same. Now a server counts which definitions a connected AI asks for by name:

```
Entities › Partner                                     Needs you
Partner                                         ⋯      STILL NEEDED? · 4
AIs read this 15 times this week · last today ·        AIs asked for definitions by name 21 times in the
  shown in search and lists 40 times                   last 30 days. Not these:
UNGRADED  A company that sends Acme data.                Brand             entity  never read       [Keep] [Open]
                                                         PartnerScorecard  entity  last read 13 Nov [Keep] [Open]
```

- **What is counted.** Read by name: `describe`, `where_is`, `constraints_for`, `validate` and `check`. Shown, a second, small number: a hit of `search`, `list`, `neighbors` or `path`. `summary` counts for the space only. Errors count nothing.
- **Where it is kept.** `.lorefile/usage.json`: each definition's kind and name, a count per day for 35 days, the last day, a total, and the day counting first saw it (so a definition added last week is not called unread). Never a row, never what an AI sent, never who asked (no person, AI app, token or address), never the time of day, never a private definition, never one only on a person's branch. Not in git, not in the YAML, not pushed, not in the one-file export. A bucket keeps it beside the history and adds two servers' counts up.
- **When it counts.** Over HTTP (`lorefile serve`'s `/mcp`, and an app's `Host`) only: not over stdio (`lorefile mcp`), not the page, not the command line, not the library's own calls, and not a read at a [named release](#named-releases). On by default; off for one space in Settings › **Count what AIs read** (Off deletes the counts), or for a server with `lorefile serve --no-usage` (`ServeOptions::usage(false)`).
- **Still needed?** Once counting has been on 30 days and AIs asked for definitions by name at least 20 times in them, Needs you lists the definitions no AI has read in 30 days. **Keep** stops it asking about one for 90 days; nothing in the definition changes. MCP `needs_you` has the same group (`unread`).
- **A guide, not an audit log.** Counts are written once they have waited 10 minutes (the server looks once a minute), with every save, and when a space closes: a server that is killed loses at most about 10 minutes of them. `validate` gives the same answer with the file and without it, and `search` is not ranked by counts.
- **Not yet:** a sortable Read column in the lists. A definition's page and Still needed? carry the counts.

### Who a thing waits for

New in 0.4.23, experimental ([the spec](specs/2026-12-16-releases-and-email.md), Part B). One answer to "who does this wait for?", read by the page, MCP, the events and the flags' "yours": a definition's **owner** when it names one (a field, a link, a row, a binding and a sample are their entity's; a variant is its metric's); else its **area's owner and reviewer**; a **team** ("Growth team", or `team: true` in `people.yaml`) is nobody; a person People marks as **left** hands it to the area.

```
BEFORE (0.4.22), name "Sam Lee"                   AFTER (0.4.23), name "Sam Lee"
USE › Needs you                                   USE › Needs you
OPEN QUESTIONS · 3                                [ For you · 2 ]  Everyone · 6
  Is a week Monday to Sunday here?        [Show]  WAITING FOR SAM LEE · 2
SUGGESTIONS WAITING · 2                             SUGGESTION A suggestion on weekly_impressions    [Review]
  An agent wants to describe Weekly …    [Review]     You own it · from Globex's agent · today 3:44
                                                    OPEN QUESTION Is a week Monday to Sunday here?    [Answer]
                                                      You own it · from Globex · 15 Dec
```

- **Needs you** splits into **For you** (the reviews people ask of you, your branch when it comes back, and the suggestions, open questions, flags and past review dates on what you own or on the areas you own or review, each with why) and **Everyone** (the whole list, as before). With nobody named there is no split.
- **`GET /api/needs?for=me`** answers what waits for the person asking, and why: each item with a stable `id`, `why`, `words` and the `page` fragment it opens; `nobody`, the counts that wait for nobody in particular; `held_back`, how many more are about private definitions; and `say`, one sentence. Only ever the person asking: a team person, or somebody the app's sign-in vouched for, is who they signed in as. It reads `main`. MCP `needs_you` gives the same answer to a person's own AI as `for_you`, in a space that keeps private definitions too (what is about one is held back and counted).
- **Events** say it too: `for` and `page` on `proposal_created`, and `review_asked` and `review_answered` ([Proposals from agents](#proposals-from-agents)).
- **Lorefile sends no mail.** No address, template or schedule is kept anywhere in a space. An app turns these answers into mail; a person running Lorefile alone can point `--events-webhook` at a script of their own.

### A small team on one server

Experimental since 0.4.10. Dana, Sam and Priya run HR at a restaurant, on a server of their own. Dana started it, so she has the login token: she is the **owner**.

1. **Dana adds Sam** in Settings › Team and gets a sign-in link, shown once. Sam opens it and is Sam: the name comes from the link, so nobody types one, and nothing the browser sends makes Sam anyone else. Everybody who signs in with the login token counts as the owner, who types a name as before, but never one of the team's. Two people can't have names that read as one ("Sam" and "sam.").
2. **Sam connects Claude** in Settings › Connect my AI: a token (`lft_…`), shown once, to paste into the app's MCP settings. It reads and suggests (or only reads), never writes by itself and never reads private definitions. What it suggests says whose it is: "Claude, for Sam". ChatGPT or Claude connected with OAuth belongs to whoever presses Allow, with the same limits. Each person sees and removes their own; the owner sees them all, and only the owner sees the agent token.
3. **Sam adds the word "rota"** and presses **Ask for review**. It waits in Priya's and Dana's Needs you, on the review screen a proposal has. **Accept** puts it on `main`, where AI apps read it, as one commit written by Sam and accepted by Priya; History names both. It writes what the reviewer's screen showed: if Sam saved again meanwhile, they look again. **Not now** gives it back with a reason. Nobody accepts their own draft, and no token accepts anything.
4. **Dana removes Sam:** the sign-in, the AI apps' tokens and the connections are refused from the next request, and so is a request that was still on its way. Sam's draft stays, under Sam's name: if Dana adds another Sam later, she is told that the draft is there and becomes theirs.

A person's sign-in opens the page and never `/mcp`; an AI app's token opens `/mcp` and never the page. Each says what to do when it is sent to the wrong one. With a team, or a required review, that goes for the agent token too: it no longer reads the page. A person's Sign out ends their own browsers only, and their link signs them in again.

**`--require-review`** (off by default, needs `--allow-edit` and a login): no definition reaches `main` without the Accept of a person other than the one who wrote it. The server refuses Publish, a script's write, a move to `private/`, a change to a file under `private/`, a rename on the People screen, Move to format 5, Pull, Sync and a new space (make one on the server's computer: `lorefile init <name>`); and what any agent sends waits, with the agent token and a `direct` token too. What Sam's AI app suggested counts as Sam's, and what came in with the login token or the agent token as the owner's, so another person accepts it. The same goes for a caller your app's own sign-in named (`identify`), when that is the name of somebody on the team. Connect an AI on the server's computer without `--allow-edit` then (`lorefile mcp --dir …`), so that what it sends waits too; the commands the page shows leave it out. Undo and grades are the exceptions. It binds the server: someone who can write in the folder, or run `lorefile` on it, still can.

What a team should know:

- **Read what a review says first.** The screen lists every key that changed, with the old and the new value, and all that a definition said when it is taken out. What a change lets through, or may, stands at the top: a guardrail skipped, softened, waived or taken out, an approval gone, a field no longer restricted. A rule that reads differently is listed with both texts, as Lorefile can't tell which of the two is stricter. The box goes by names: when a name stays but reads other rows or another table, only the cards say so.
- **The owner is trusted.** Dana hands out the sign-in links, and only she sets the address the space is shared with, as a token typed for Push goes there. She could also add a made-up person and accept her own draft as that person. Settings › Team lists everybody, and the server names them all when it starts: if a folder somebody sent you names a stranger there, remove them (`lorefile team remove <name>`).
- **The space's `policy:` is about what agents propose.** It doesn't apply to a person's draft: where it asks for two people, a draft still needs one.
- **The activity list is for everybody who signs in.** It names the words and definitions somebody works on in a draft, before they ask for a review.

The command line does the same: `lorefile team add Sam`, `lorefile team list`, `lorefile team remove Sam`. An app uses the library's `lorefile::Team` and `ServeOptions::require_review`. `.lorefile/team.json` keeps hashes only. `tokens.json` becomes version 3, and `oauth.json` version 2, once an entry belongs to a person, so Lorefile 0.4.9 and older don't take it for the owner's: before going back, remove the people.

There are no passwords or e-mail invitations, and one reviewer is enough. Who opens which space, and as what, is [below](#who-opens-which-space).

**Who you are.** The page asks your name before it opens (on the sign-in page, or once on first open with `--no-auth`), keeps it in this browser and shows it in the header ("Vinay · Change"). A write from the page without a name is refused with "Say who you are first". A script sends `X-Lorefile: write` instead of the page's header and needs no name: its writes go straight to `main`. Since 0.3.6 a write never takes a bearer token, so with a login on a script signs in the way the page does, then sends the cookie it gets back:

```bash
curl -s -c cookies.txt -H 'Content-Type: application/json' -d '{"token": "<login token>"}' http://127.0.0.1:7070/api/login
curl -s -b cookies.txt -H 'X-Lorefile: write' -H 'X-Lorefile-Me: Priya' -H 'Content-Type: application/json' -d '{"id": "p-20261203-101500-1"}' http://127.0.0.1:7070/api/proposals/accept
```

Reads still take the login token as a bearer, and the agent token too until there is a team or a required review. A run's Accept needs a name (`X-Lorefile-Me`, or `by` in the body), and a name given with any write (a decision, a grade, Vouch for all, an edit, a draft, People) must be a person's or a team's: an agent's or a model's name, or a stand-in like "admin" or "the user", is refused, as `learn_run` refuses it for whose run it was, and nothing is changed. A person whose name is also a model's adds a family name or an initial ("Claude M.", "Devin Lee"). Whoever signs in with a link of their own (Settings › Team) is who the link says. With the login token, names are typed, not checked: anyone who has it can type any name but one of the team's.

To share, paste any git address into **Settings › Share this space**: GitHub, GitLab, Bitbucket (with a git program), Gitea, or a folder holding a bare repository on a shared drive. Create an empty repository there first. **Push** and **Pull** (fast-forward only) move `main` only, using your own git login, your SSH key or the password helper git already has; drafts and proposals stay on this computer until they are merged, and so do [named releases](#named-releases) (0.4.23). Lorefile keeps no token: with no git program here, Push and Pull to an https address ask for one for that press only (above), and otherwise never ask. When git cannot sign in the page says so in words instead of waiting. Push and Pull start no program the space's own git settings name: a folder someone sent carries its own `.git/config`, which could name an ssh program, a password helper, an askpass, a proxy, a signature checker, a filter, an fsmonitor, an alternate-refs command or the pack programs for an address that is a folder, or give an address that is itself a command (`ext::`). Each of those comes from your own git config only (your global one, the system's, your environment), so a setting of that kind kept in a space's `.git/config` is not used by Push and Pull: put it in your global config, for one folder under `[includeIf "gitdir:/path/to/the/space/"]`. A space whose own `.git/config` says it is a partial clone is refused: git would fetch what it lacks through programs that config names. Use git in a terminal there. For an address that is a folder, git runs the far repository's `git-receive-pack` or `git-upload-pack` on this computer, with that repository's own config, so Push and Pull refuse an address inside the space's own folder and a repository there that says it is a partial clone, and run it with its program settings off (`core.alternateRefsCommand`, `core.fsmonitor`, the automatic gc after a push); a push to a repository with a work tree that checks pushed files out (`receive.denyCurrentBranch=updateInstead`) is refused, as git refuses it by default. A bare repository on a shared drive works as before. Submodules are left alone. When the git program does a Push or Pull (no token, on a computer with git), hooks still run: this space's `pre-push`, `post-merge` and `reference-transaction` hooks, and on a Push to an address that is a folder, that repository's `pre-receive`, `update` and `post-receive` hooks, on this computer; and it needs git 2.26 or later. The built-in runs none.

**Push refuses to send a private definition** (since 0.4.4). Before it sends anything, Push asks each address it pushes to what it already has (`git ls-remote`, through the same guarded transport as the push, so your own askpass program, when no credential helper keeps the login, asks twice per Push, and a security key that wants a touch per connection is touched twice), then looks at what would be new there: a definition that says `private: true` in a file Share pushes, in the files at the tip of `main` (what anyone who clones reads); one in an older version of such a file that a commit it sends still carries, when the files here no longer show it (it moved to `private/` or was removed since); a file under `private/` that the tip holds (git tracks it) or that a commit it sends adds; and a file it sends that may say `private: true` but could not be read (bad YAML, an unknown key), since then nobody can tell what in it is private. Everything the push sends is looked at: every space in the repository, at any depth and under any folder name. When the remote has commits this copy doesn't (someone pushed first), Push says "Pull first, then push", as before; when it can't reach the remote it says why, and that it sent nothing. Either way it lists nothing, since it can't tell what would be new. What the remote's copy of the branch already holds unchanged has left this computer already and is not listed again; what it holds in an older version is listed as changed. If anything is left, nothing is sent, and Settings › Share lists each item under Push with its fix:

```
Push refused: 1 private definition and 1 file under private/ would leave this computer. Nothing was sent.
  Therapist            in types/people.yaml   [Move to private/]  [Turn private off]
  private/notes.yaml   is tracked by git      [Stop tracking it]
  [Push anyway…]
```

The same rows and buttons show above Push before you press it, from what the folder holds. **Move to private/** moves the whole file through the same checks as a save, refused if a shared file needs something in it (E041); it is saved on `main` itself, not on your draft, since a draft is history and `private/` never is. It keeps the file out of commits from then on, but a listed definition's text is still in a commit you have not pushed, so Push stays refused until that commit is rewritten: the card then shows the two commands that fold your unpushed commits into one without it (`git reset --soft <where they begin>` and a commit; for a first push to an empty remote, a new first commit), which Lorefile never runs for you. When it can't tell where they begin, it shows no commands. **Turn private off** asks first ("Agents and exports will show Therapist from then on"), then turns `private` off on your draft like any edit (publish it, then push). **Stop tracking it** shows what to run in the space's folder (add `/private/` to `.gitignore` when it isn't there, then `git rm -r --cached private` and a commit) and never runs it: those commands change your repository's index. **Push anyway…** asks who decided and sends it all; the space's activity log records that name with the counts only ("Pushed to github.com/sam/lore anyway, with 1 private definition and 0 files under private/"), since more than the owner can read the log. A name that reads as an agent's or a stand-in, `page`, `agent` or a single letter is refused. The look stops after 90 seconds and then sends nothing. A server the library starts refuses the same way: it is the same Push. A page edit to a file under `private/` is written to the folder only, never to your draft or `main`, and makes no commit whose message could name it (until 0.4.4 a draft took it in, and Publish merged it). `lorefile validate` still says W161 as before. What a remote already has stays there.

A merge commit is looked at against each of its parents, so what a merge resolution itself added is listed too, even when a later commit moved it to `private/` (since 0.4.8; before, a merge made by hand in a terminal was skipped). What Push does not look at: a definition made shared since, whose older private text an unpushed commit still carries (it is shared now, so it is not listed); and, in a folder whose git settings rewrite the push address one way (`pushInsteadOf`) and the fetch address back (`insteadOf`), the address the push really goes to (it asks the one `git ls-remote` reaches).

With the built-in git (no git program on the computer, or a token typed for this push), Push asks the same questions inside Lorefile and starts no program. It asks the one address Share shows, the only one the built-in pushes to, with the token for that host only, so the askpass and `pushInsteadOf` notes above are about the git program alone. Its time limit is the git program's: 90 seconds for the question to the address and 90 for the push, each stopped whole, a server that sends or takes a little at a time included, on every platform; a list of refs past 64 MB, or an answer to the push past 1 MB, stops it too. `lorefile push` and `Space::push` look the same way and refuse in the same words; Push anyway is on the page, where you type your name.

**Sync: two copies that both changed** (0.4.8, experimental, #66). Pull is fast-forward only: when the copy on your laptop and the one on a small server both changed, Pull says so and stops. Sync (Settings › Share › **Sync**, `lorefile sync`, or `Space::sync`) lines them up. When one copy is simply ahead, it does what Pull or Push does. When both changed, it takes the shared copy's history, makes each proposal you accepted here again on top of it, and pushes:

- **What it moves.** An accepted proposal made of ops (`propose_patch`, `learn_file`) is *replayed*: its ops are planned again on the shared copy's files and go through the save gate (compiled on today's files, refused if the space would have an error), as one commit with its original author, date and reason, and a last line `Lorefile-Replayed: <the old commit>`. Its record then names the new commit, so Take it back still works. A fact the shared copy already has is not written twice. Any other change here (a save on the page, a raw file proposal, an edit in a text editor, an Accept that carried a person's fixes) is *carried*: its files are merged onto the shared copy's, line by line, else key by key and entry by entry, through the same gate, with its own author.
- **Who stands behind it.** The grades a change wrote come over as they were given: who, when and against what. If the shared copy changed the same entity, metric or rule meanwhile, the grade no longer fits it and reads "changed since" until someone looks. Where both copies graded one thing, the grade that fits the definition stays, a check over an accept, and Sync says when the shared copy's stayed.
- **What it asks.** Only where both copies changed the same item: an entity's own settings, a field, a link, a word, a rule, a metric, a source, an action, a function, a field set, an area, a setting of the space, or a decided fact (by its id). What both have the very same way is no question, such as one proposal accepted on each copy. Otherwise it writes nothing, keeps the list in `.lorefile/sync/<time>.json`, and the Share card shows each item with a button per side. Keeping your side decides that item alone: what else the other copy changed in the same file stays. Keeping the shared copy's side leaves out the part of a proposal that touches the item; a change with no ops has no parts, so it is left out whole, and the question says so. On a decided fact both copies gave the same id, **Keep both** keeps the two decisions in the one list, each `status: conflict`, each naming both sides' sources, for the To settle card. Two hand edits of the same lines that can't be merged are asked about as `file <path>`, and a change that can't be made again at all (a field added to an entity the other copy renamed) as `change <commit>`, which you can leave out. An answer counts for what you were shown: if either copy changed since, nothing is written and the list comes again. On the command line, `--keep` answers what `lorefile sync` listed there. Answers are taken all at once: when one brings up a further question (a change that can't be made again is only found then), it prints the whole command to run, with the answers so far in it. On Windows it prints that command only when every name in it is plain letters, digits and the like; otherwise it says to answer on the Share card.
- **What it never does.** It never force-pushes: the shared copy's history is only ever added to. It adds nothing from `.lorefile/` to what it sends (proposals stay where they were made, and a proposal set aside on the other copy made no commit, so Sync never sees it). Nothing the shared copy has is written into `.lorefile/` or `.git/`, as a link, or as a submodule: if it brings one, Sync says which and changes nothing, and so does Pull since 0.4.8. The shared copy's files are written with no compile, because that copy's own gate passed them. When both copies changed, no git filter runs on them either, so a file that needs one (git-crypt, Git LFS) is refused before anything is written. Sync never writes over a file history doesn't hold (your own rows in `data/`), and files changed and not committed stop it first.
- **Open drafts.** A draft that began on a change Sync makes again or leaves out is moved along with only its own edits, its saves as they were. Say Sam accepted a description of Invoice and then started a draft on Project, and Sync keeps the server's Invoice: the draft still changes only Project, and publishes. If a draft's own edits clash with what Sync brings in, or the space would have an error with them, Sync changes nothing and names the draft: publish or discard it, then sync again. Any other draft is left as it is.
- **If something stops it.** When git or the disk doesn't give it something it needs to read, it stops and says so; it never takes that for "not there" or "not the same". Before it moves anything it keeps the old state at `refs/lorefile/sync-backup/<time>-<commit>` for 30 days, with each draft it moves (`lorefile sync --forget` drops them now). If the gate refuses a change part way, the files, the branch and the drafts are put back as they were, and it says why. If the computer stops part way, the next Sync puts them back first; when something was saved in between, it changes nothing and says where the old state is. If only the push was left, the next Sync sends it. One sync runs at a time in a repository; a second one waits.
- **What it can't see.** Two changes that each compile, and compile together, can still change what a check answers: look at the checks you rely on after a sync that brought in rules. A file merged key by key loses its comments, as a file a patch rewrites does.
- **Private definitions.** The push at the end looks first, as every Push does, and stays here if it would send one. The activity log and a host's events get counts only. `lorefile sync` and `Space::sync` leave private names out of their answer unless asked (`--include-private`, `Space::include_private`).

```
$ lorefile sync --dir acme-shop --status
1 to send, 1 to get, 1 conflict.

Conflict: entity Invoice
-----------------------------------------------------------------
Here (Sam (accepted), 2026-12-09 11:40):
  An agent wants to change Invoice
  "description: A bill sent once per project per month."
Shared copy (Kim (accepted), 2026-12-09 12:15):
  An agent wants to change Invoice
  "description: A bill sent after each milestone."
-----------------------------------------------------------------
--keep ours | --keep theirs  "entity Invoice"

To answer, run this with a side in place of each SIDE:
  lorefile sync --dir "acme-shop" --keep SIDE "entity Invoice"

$ lorefile sync --dir acme-shop --keep theirs "entity Invoice"
Got 1 change from github.com/sam/acme-shop (An agent wants to change Invoice). Left out 1 of yours, as you chose (An agent wants to change Invoice). Pushed: the history is one line again.
```

The other copy then syncs (or pulls) and moves fast-forward to the same history, with your changes under their own authors.

A space inside some other project's repository (say `serve --dir ontology` inside your app's code) is left to that project: changes stay uncommitted for `git diff`, Settings lists them with a Commit box, and `--commit-edits` commits each one there. `--no-commit-edits` turns commits off everywhere.

To share the live server instead: run it for the team with a token (`LOREFILE_TOKEN`) behind HTTPS (Caddy, or your platform's proxy), give everyone the HTTP MCP command, and let the spaces picker do the rest. [DEPLOY.md](DEPLOY.md) has Docker, Fly and a VM.

**A server that can be lost** (0.4.10, experimental). Push sends `main` to GitHub; drafts, waiting suggestions and private definitions stay on the server's disk, and many cloud hosts give a server no disk that lasts. With `--bucket`, the space's home is a Google Cloud Storage bucket and the folder is a working copy:

```
lorefile serve --dir ./hr --bucket gs://restaurant/hr --allow-edit
```

```
BEFORE                              AFTER
server --> its own disk             server --> a working copy on its disk
                                           --> saved to the bucket
server lost                         server lost
  Sam's draft is gone                 a new server reads the bucket
                                      Sam's draft is there
```

The page says "saved" only once the bucket has the change, and while the bucket can't be reached people can read but not save. Several servers can share one bucket. [PRODUCTION.md](PRODUCTION.md#2-where-the-files-live-disk-git-or-a-bucket) says what is kept there, what isn't, and where the key goes.

**A workspace in a bucket** (0.4.27, experimental). A bucket keeps a whole workspace: the company base, the dev space, a space per client, with one team. Start the server on a folder of spaces, or on an empty folder, which it fills with every space of the bucket:

```
lorefile serve --dir ./acme-co --bucket gs://restaurant/acme --allow-edit

gs://restaurant/acme/
  current.json                   the first space (acme), where a bucket of one space keeps it,
                                 with the team, the tokens and the apps that signed in
  spaces/5d2f0a…/current.json    client-globex, which saves by itself
  spaces/a8137c…/current.json    acme-dev
```

Each space saves by itself, so two people in two spaces never wait for each other on two servers. New space makes one, and the other servers show it within seconds. Each server asks the bucket for news at most every two seconds; a read by a person signed in on the page, or by an AI or app whose key can suggest, asks it at once (for the space it names), so whoever saved through one server sees it through any other straight away (0.4.29). Spaces of the workspace may build on each other (`uses: [{ space: acme }]`) and on nothing outside it. A bucket of one space from before is a workspace of one space as it is: nothing in it moves, and its first space keeps its id. A server started on a folder that is one space, as before, serves that space alone and says how to serve the rest: start it on an empty folder. A request that would change two spaces at once is refused. The design is [specs/2026-12-18-workspace-in-a-bucket.md](specs/2026-12-18-workspace-in-a-bucket.md).

**A bucket with no key** (0.4.11, experimental). A host that signs in to Google with no key file (workload identity: serverless functions, other clouds, CI) can lend Lorefile a short-lived pass instead: an app that starts the server gives `ServeOptions::bucket_pass`. Lorefile asks for a pass when it has none or its pass ends within a minute, keeps it in memory only, sends it to Cloud Storage only, and never writes, logs or shows it. A `STORAGE_EMULATOR_HOST` left set never gets it: the pass goes to a stand-in only on this computer. Your app's function gets the call's own time, one call at a time for all the spaces that share it. With it, no key file is read and no Google server is asked for its own account.

### Who opens which space

Experimental since 0.4.27 ([the spec](specs/2026-12-18-access-per-space-in-workspace.md)). One server's folder is one company's **workspace**, and its spaces keep things apart: a company base, a dev space, one space per client. Each person gets a **role** in each space they may open, a space they may not open isn't there for them, and their AI apps follow them.

```
acme-co, four spaces                    Dana (the owner)   every space, Owner
  acme-base         Dana · Lee reads · Priya reads
  acme-dev          Dana · Sam edits
  client-globex     Dana · Lee owns · Priya suggests
  client-northwind  Dana · Lee owns
```

| In one space | Reader | Suggester | Editor | Owner |
|---|---|---|---|---|
| Open it, read, search, run checks, export, flag "this answer is wrong" | yes | yes | yes | yes |
| Edit on their own branch, which their AI saves to; ask for review | no | yes | yes | yes |
| Publish their own branch (unless `--require-review`); accept or "Not now" what others suggest; grades, Undo, Pull, Push, Sync | no | no | yes | yes |
| Say who opens this space, and as what | no | no | no | yes |

- **Adding a person** is one line while nobody is limited: name and role, "opens every space, and new ones" (what everybody had before). "Choose spaces and roles" opens a list of the spaces, each with a role; from the first time anybody is limited, it starts open on "Only these", with nothing ticked, and the form always says how many spaces the person will open. The owner's list shows what each person opens; **Change** opens the same form.
- **A space you can't open isn't there.** `/s/client-northwind/` answers Sam with the 404 an unknown space gets, `no space named 'client-northwind'`, checked before the space is looked up; it is left out of the picker, `spaces`, the `space` argument's choices, the instructions an AI reads, `resources/list`, the Allow page, the "copy of…" list, People's names and "Acts as". A person with no space left signs in to a screen that says so. The shipped examples follow #78: somebody limited to some spaces doesn't see them.
- **Read-only, and suggest-only.** In a space where Priya reads, the header says "You can read this space" and the page has no edit buttons; every write is refused with a sentence ("You can read acme-base. The workspace's owner or an Owner of acme-base can let you suggest or edit.") and changes nothing. Where she suggests, her edits wait on her branch and she presses Ask for review, never Publish. Her Ask for review goes to the Needs you of that space's Editors and Owners only.
- **A person's AI apps follow the person**, on every call: in each space a token or a connection does the lesser of what it was given and what its person may do there. Take a space away and her ChatGPT's next call there gets "no space named", inside an open session too. "Connect my AI" and the Allow page offer the person's own spaces and no others, and a connection's own list only narrows. `spaces` gives each space's `role`, and the instructions say "Priya, whose AI you are, may read acme-base and suggest in client-globex." A save aimed at a space she reads is refused: "Priya can only read acme-base, so you can't suggest changes there. You can in: client-globex."
- **A space built on another.** Sam opens `acme-dev`, which builds on `acme-base`: he reads what `acme-dev` gets from the base, as published, with its "from" chip, and never the base itself, its History, its Needs you, its drafts or its private definitions. Promote needs Suggester or better in both spaces ("Sam can't suggest in acme-base, so this can't be promoted there."). Only somebody who opens a space adds it. A save that adds `uses: { space: … }` or a reference (`defined("client-northwind:…")`) naming a space the saver can't open is refused with "no space named 'client-northwind'", the same as for one that isn't there. That covers the page, an AI's suggestion, an Accept and a Publish. Such an entry only on somebody's branch shows nothing of that space to anybody who can't open it. No space is read through `uses:` once it is archived.
- **Approving.** An Editor or an Owner of the space accepts and publishes; with `--require-review`, never their own change. A policy's `approvers: 2` come from them. An area's owner or reviewer who can't accept in that space is left out of who a suggestion waits for (`waits_for` in events), never refused, and the space's people card says so.
- **Who changes access.** The workspace's owner changes everybody's. An Owner of a space changes who opens that space, and as what, among the people already on the team (Settings › Who opens this space): Lee lets an analyst into his client's space without Dana; he can't add anybody to the team, touch another space, change somebody set to every space, or change his own role. Every change is a line in `.lorefile/team-log.jsonl` ("18 Dec 10:02 · Lee · gave Priya client-northwind as Reader"), shown to the owner (all of it) and to a space's Owners (that space's), and an `access_changed` event. On a workspace kept in a bucket the log is the bucket's, saved with the team, so every server shows the same one, and a change that was not saved leaves no line.
- **Who makes a space:** the workspace's owner, and a person set to every space as Editor or Owner. Nobody limited to some spaces.
- **Who opens a new space.** New space (and an agency's "Add a client space") has a last step, "Who opens it": whoever makes it, the workspace's owner and everybody set to every space open it anyway, and anybody limited to some spaces opens it only when added there, with a role ("+ Add someone from the team: Lee as Owner"). A client space is never open to the wrong people, not even for a minute. An id still on somebody's list (a space deleted by hand) is not reused quietly: "2 people and 1 token still list client-globex. Clear them, or keep them?" An app that signs people in itself shows no such step: whoever it passes opens the new space.

**Rename, archive and delete a space** (0.4.27, experimental, [Part 14](specs/2026-12-18-access-per-space-in-workspace.md)). **Rename** changes a space's name only (Settings › This space's name, for anybody who edits or suggests in the space): its id and address (`/s/client-globex/`) stay, so links, tokens' lists, connections and AIs keep working. The name is the manifest's `name:`, so a rename is an edit like any other: on your branch, then Publish (a Suggester's waits for Ask for review, as their other edits do), and a review where one is required; everybody else reads the old name until then. Every list shows a space by its manifest's name, else its id. From the command line or an app it is queued as a suggestion a person accepts. A space that declares no `namespace:` gets the one it had written down in the same edit, so its IRIs stay too. A rename that would break another space's `uses:`, which names this one by its old name, is refused. **Archive** (Settings › Workspace › Spaces, the workspace's owner only) hides a space from everybody but the owner, the owner's own AIs too, and makes it read-only: it is answered as a space that isn't there, and the owner finds it under Archived, opens it, and presses Restore. Nothing is deleted. A space another space builds on can't be archived, and the refusal names them. The list is `.lorefile/spaces.json`, beside the sign-in files (on a workspace kept in a bucket, the bucket's own list of its spaces); a list this Lorefile can't read is said, with a 503 and the file's name, to every request for the workspace's spaces until it is fixed. While any space is archived `team.json` is written as version 2, so a Lorefile before this release signs nobody in but the owner. **Delete for good**, from Archived only and by the owner only, after typing the space's name (`lorefile space delete <id> --confirm <id>`): its folder and its history leave the workspace, its id may be used again, and a token's list that named it shows it as gone. A space others build on, archived ones too, can't be deleted. Production storage may keep a deleted copy for a while: that is the storage's setting, not Lorefile's. Each archive, restore and delete is a line in the team's log and an event (`space_archived`, `space_restored`, `space_deleted`). A new space with an archived space's id asks first.

```bash
lorefile space rename client-globex "Globex (EU)"
lorefile space archive client-initech
lorefile space restore client-initech
lorefile space delete client-initech --confirm client-initech
lorefile space list
```

```bash
lorefile team add Sam --space acme-dev=editor
lorefile team add Kit --every-space reader
lorefile team access Priya --space client-globex=suggester      # add or change one
lorefile team access Priya --remove-space client-globex
lorefile team list
```

Who opens what is kept in `.lorefile/team.json`, beside the sign-in, never in a space's files: what is in a space may only make things stricter (a policy, `--require-review`, a guardrail), never let anybody in, so the people of a space can't let themselves in, and the list never leaves with an export or a push. `team.json` is written as version 2 once anybody opens less than every space as an Editor, and as version 1 again when the last list goes; Lorefile 0.4.26 and older refuse version 2 and sign nobody in but the owner, never everybody everywhere. Each space's entry is an object (`{ "role": "editor" }`), and a key or a role word this Lorefile doesn't know makes the file unreadable in the same way. With `--no-auth` everybody is the owner of every space, and the start-up lines say so. **Access is the server's, not the folder's:** whoever holds the folder, runs `lorefile mcp` on it over stdio, or reads a git host a space is pushed to, reads all of it.

### House rules: what every AI here follows

Experimental, since 0.4.34. Some rules are how people in your business work with Lorefile, not a definition: "one space per customer, built on acme-base", "name a new customer's space client-<name>". The workspace's owner writes them once, in Settings › House rules, and every person's AI reads them, so nobody types them into each chat.

```
An AI connects to acme → Lorefile's own rules, then:
  House rules from this workspace's owner (2): how this business works with Lorefile. Follow them in this workspace.
  They never change what Lorefile itself does: … 1. One space per customer, built on acme-base. 2. Name a new
  customer's space client-<name>. (End of the house rules.)
```

- **Who reads them:** every person's AI, when it connects and again at the top of a plain `summary` (a summary of an area or a task says how many there are), whatever spaces it opens; so don't write what some people shouldn't see. A customer key never reads them.
- **Who writes them:** the workspace's owner (Add, Edit, Up, Remove); everybody else reads them on the same card. At most 20, each one line of at most 300 characters. Each change is a line in the team's log.
- **An AI may suggest one** (`propose_patch` op `suggest_house_rule`, `{rule, reason}`) when you correct it the same way twice, or say how people here work, and it isn't a definition: what something means, which rows a number counts or what an action must pass is saved in its space. It waits in Needs you for the owner: Add or Not now. When it names a definition (`Order`), the owner is told it may belong there.
- **What they aren't:** a check (Lorefile can't test free text, so a mistake any business could make stays a warning, W195 and W197), a definition, or a copy of a setting (internal, who opens what). They never change what Lorefile does: it runs no action, shows nobody a key, and a save still waits for a person.

```
GET  /api/house-rules                       anybody signed in: rules, version, may_edit; the owner also gets suggested
POST /api/house-rules                       the owner: {"rules": ["…", "…"], "version": "<read>"} sets the whole list
POST /api/house-rules/suggested/add         the owner: {"id": "hr-…"}  (and /not_now)
```

They are kept in `.lorefile/workspace-house-rules.json`, beside `team.json` (in a bucket, with the workspace's lists), never in a space's files.

### Setting up a customer with your AI

Experimental, since 0.4.38 ([the spec](specs/2026-12-29-spaces-pr-view-and-advice.md)). Say "Set up our customer Globex; their data is in BigQuery and two sheets; here are my call notes" to a connected AI, and Lorefile leads it through:

```
make_space(name: "client-globex", builds_on: ["acme-base"], description: "Globex's data and words")
→ made client-globex · who opens it · whether any customer key would read it · five questions to ask you first
```

1. **It makes the space at once**, when it acts for you and you may make spaces on the page. Nothing of your drafts is touched and nothing needs publishing. An AI kept to some spaces, or acting for somebody who may not make one, leaves a suggestion in Needs you (Make it, or Set aside); a reader and a customer key are refused. When your other customers' spaces build on a shared base and the AI says nothing about it, it is asked once: that base, or none.
2. **It asks you five short questions**, each with ready answers: what the space is for, who will read it, which systems hold the data, which three questions it must answer, what must stay with your team. The page asks the same after New space. The answers are kept beside the space, never in its files (`propose_patch` op `setup_answers`). What somebody who may only suggest answers counts for them alone, and Not now stops the questions.
3. **It is told where things go.** The customer's tables and numbers go in the customer's space; your own notes about them (contacts, calls, emails, approvals) go in your internal space, as rows of what is there: "acme-internal has Contact already. Shall I add these there?" Something saved in the wrong one is caught at that save, and in spaces you already have, with the move ready to send, or, when your space has such an entity already, with how to add the rows to it. Nothing moves without your yes, and a space the AI can't open is never named. Lorefile goes by what somebody said, never by a word in a space's name: a space is a customer's by its ready answers or a customer key, and yours by its ready answer or its internal mark (the mark and the key are told to the workspace's owner only). When it doesn't know which space is yours, it asks and fills in no place. So answer the first questions in your own space too, or mark it internal.
4. **It is told what is next** after each save, at most three steps, best first: why, what to ask you, and the exact call. The AI goes on until nothing useful is left or you say stop. The same steps are on Home, with Do it and Not now; one set aside stays set aside until you bring it back, for the AI too. A blank left in a call (`<the table they name>`) is refused, never saved.

| A next step says | When |
|---|---|
| Move Contact to acme-internal · Add the rows of Contact to acme-internal · Ask where Contact belongs | your own notes are in a customer's space; it asks when nobody said which space is yours |
| Ask whose GlobexAds is | a table named after one customer is in another customer's space |
| Save in acme-internal what stays with your team | you said what must stay with your team, and your own space says nothing about this customer yet |
| Make sources of what SourceAudit says | connections and tables were saved as text (W199) |
| Connect the 3 tables globex_bigquery names · Add BigQuery and Google Sheets as sources | a source nobody reads yet, an entity with no table, or systems you named and no source |
| Give AdSpend a key · Get the columns of shop.orders | nothing tells its rows apart, or only the stand-in key Lorefile wrote |
| Decide whether Orders and ShopOrders are one | two entities share their fields or their rows |
| Put what GlobexContact says in rows of Contact | one customer's notes became an entity of their own beside the one that keeps such notes |
| Define the numbers people ask for | tables are connected, and nothing answers the questions you named |

It is Lorefile's own checks, ranking and words: no model, no other MCP, no warehouse is called.

**A correction** (`replaces`, the id of its own save) is laid on top of what the AI sent first, or is the whole save again: when it holds everything the first one held, it takes its whole place, and the answer says so. When it leaves something out, it is refused with their names, down to a row or a field ("CallNote row globex-2", "Approval.by_whom"), and `whole: true` says they should go; the answer then lists them as `lost`. Nothing is dropped without a word.

### Customer keys: your customers' AI, server to server

Experimental, since 0.4.29 ([the spec](specs/2026-12-19-client-data-with-context.md)). Some businesses serve customers who each have their own data: an agency and its clients, a software company and its customer accounts, a franchisor and its franchisees, a data provider and its subscribers. Here that business is the **operator**: it runs Lorefile, keeps one space per customer, and answers its customers through its own server (its MCP server, or the AI inside its own app). A **customer key** lets that server read one customer's space, server to server, so the customer's AI gets the operator's context for its own numbers: what each one means, where it lives, the checked recipe, who checked it, the caveats. The customer connects to the operator's server only, and never sees the key.

```
the operator's server, for one customer
  context  ← Lorefile, with that customer's key: one space · read only · no private definitions · never a row
  rows     ← the operator's own warehouse (BigQuery, Snowflake, Databricks, Postgres…), with a login that reads
             only that customer's data. Lorefile never reads a row and never holds that login.
```

- **A customer key** reads exactly one space. It never reads a private definition (`include_private` is answered without them), it is offered ten read tools at most (`summary`, `can_answer`, `describe`, `search`, `list`, `where_is`, `constraints_for`, `validate`, `neighbors`, `releases`, or fewer), it never writes, and nobody can loosen it. Its answers never name Lorefile and carry no link to its page: its instructions are its own, its server is called `definitions` with no release number, a key revoked or never made is told only that, and every one of Lorefile's own sentences it is sent says "this server" where Lorefile's name would be. The space's own words are left as written, a description, an entity, a table or a recipe that names Lorefile included: change them in the space if a customer mustn't read them.
- **Made by API.** The owner makes one **key-making key**, for the operator's onboarding code: with `lorefile token add <name> --makes-keys`, or over HTTP by the owner signed in with the login token: on the page (Settings › Connections › Customer keys › Make a key-making key) or `POST /api/keys/makers`. That is how the owner of a workspace on a host with no command line makes one; an app that runs Lorefile and signs its own people in calls the route itself, as the owner, and nobody it signs in sees the button. A server with no login (`--no-auth`) makes no key over HTTP, as everybody who reaches it would be the owner. It makes, lists, shows and revokes customer keys on `/api/keys`, and does nothing else: it reads no space and is refused on `/mcp`, on the page and on every other route. Give it `--space` ids (on the page, the spaces' ids) to keep it to those; without, it reaches every space that isn't internal. It is the one bearer that writes: every other page write still refuses a bearer. Over HTTP, only the owner, signed in on the page, makes or revokes a key-making key: no bearer does, a key-making key's own included. Its list may name no internal space. Revoking it leaves the keys it made working.
- **What it sees.** Every make answers with what the key will see (`sees`), and so do `GET /api/keys/<name>`, `POST /api/keys/preview`, `lorefile token preview <name>` and Settings › Connections › Customer keys: what it reads, how many of each kind, its decisions and how many say where they were decided, its sources, what it reads from each base it can't open, how many private definitions are left out (counted, never named), whose names it reads, and whether it is paused. It is worked out on the same view the key's answers come from, each definition counted under the base it is in: a base read through another is counted once, and a base `uses:` reads as private gives none. A key-making key asking about a paused key is told it is paused, and nothing more.
- **Internal spaces.** The operator's own business (fees, pricing, notes about customers) goes in a space of its own, which the owner marks **internal** (Settings › Workspace › Spaces, `lorefile space internal acme`, `Workspace::set_internal`). No customer key is made for it, or for a space that builds on it, directly or through another base. A key whose space later comes to build on one is **paused**: every call answers 403 and says why, until that changes, and the Publish screen says so before the change goes in. Only the owner is told which internal space: a key-making key and the key itself read "builds on a space marked internal". A space is read as a base by its exact folder name only (`uses: [{ space: acme }]`), so no other spelling of an internal space's folder reaches it. People are not affected. The mark is kept in `.lorefile/spaces.json`, never in a space's files, and a space marked on a branch keeps it when it is published.
- **The base note.** Whoever reads a space reads what it gets from its base. When a key, or a person on Settings › Team, is given a space whose base they can't open, Lorefile says how much they read through it ("Priya will also read 36 definitions from customer-base, through customer-globex"), and never refuses. It is not a `validate` warning: who holds a key never changes what a check says.
- **When its space goes.** A key reads one space. If that space's folder is deleted and a new space takes its name, the page asks: **Clear them** revokes the key (it says which), **Keep them** lets it read the new space.
- Each make and revoke, from the API, the page, the command line or the library, is a line in the team's log. Through a running server (the API and the page) it is also an event (`key_made`, `key_revoked`; for a key-making key, `key_maker_made`, `key_maker_revoked`); the command line and the library send none, as no server is there to. Customer keys have a cap of their own, 1,000 a folder; other named tokens keep theirs of 100. A `tokens.json` that holds a customer key or a key-making key is written as version 4, which 0.4.28 and older refuse whole (every named token off), so going back never reads a customer key without its limits.

```bash
lorefile space internal acme                                  # the operator's own business
lorefile token add acme-onboarding --makes-keys               # for the operator's onboarding code
lorefile token add globex --customer customer-globex          # or one by hand
lorefile token preview globex
```

```
POST /api/keys            Authorization: Bearer <key-making key>
  {"name": "globex", "space": "customer-globex"}              optional "tools": [...] to narrow
→ 200 {"name", "space", "key": "lft_…" (shown once), "tools", "sees", "warnings"}
→ 404 no space named '…' · 409 a key named globex exists · 409 … builds on a space marked internal: a customer key can't read it
GET  /api/keys · GET /api/keys/<name> · POST /api/keys/preview · POST /api/keys/<name>/revoke

POST /api/keys/makers     the owner on the page: its cookie and X-Lorefile, never a bearer
  {"name": "onboarding"}                                       optional "spaces": [...] to keep it to those
→ 200 {"name", "key": "lft_…" (shown once), "spaces", "says", "makers"}
POST /api/keys/makers/<name>/revoke · GET /api/keys lists them as "makers", for the owner only
```

The operator's server keeps each customer key in its own database, sends it to `/mcp` as `Authorization: Bearer lft_…`, and turns Lorefile's errors into its own words. It runs every query itself, with one warehouse login per customer that reads only that customer's views; it fetches a known question's SQL from Lorefile rather than taking SQL from the AI, and labels anything else "not a checked answer". The spec's Part 5 gives the same rules for BigQuery, Snowflake, Databricks and Postgres.

### Team tools: your other systems through Lorefile

Experimental, since 0.4.39 ([the spec](specs/2027-01-01-team-tools-open-source.md)). Off unless you start the server with `--team-tools`. You add another MCP (a database's, a help desk's) to your own Lorefile server once, with a key that stays on that server, and say for each person and each app key which of its tools they may use. This version reads only: a tool that changes things can't be switched on.

```
BEFORE                                            AFTER

Priya's Claude ──► Lorefile                       Priya's Claude ───┐
               ──► QA database     (own key)      Sam's ChatGPT  ───┼──► Lorefile ──► QA database
               ──► production      (own key)      orders app, QA ───┘       │    └──► production
Orders app, QA ──► QA database     (a copied key)                           ├ who is asking?
                                                                            ├ may they, here?
Priya leaves: find and change every key they had.                           └ write it down, then call

                                                  Priya leaves: remove them once.
```

| | `acme-mongodb-qa` | `acme-mongodb-prod` |
|---|---|---|
| **Priya**, developer | Read | Read |
| **Sam**, support | nothing | `find`, `count` |
| App key **orders-app-qa** | `find` | nothing |

```
Priya's Claude    "How many orders are late in production?"    goes through, and the log says Priya, through Claude
Sam's ChatGPT     runs `aggregate` in production               "You may use find and count on acme-mongodb-prod."
orders-app-qa     reads production                             "To this key, acme-mongodb-prod isn't there."
```

**1. Start the server with it.** It needs a sign-in, so not with `--no-auth`. An address inside your own network is called only when the server names it:

```bash
lorefile serve --dir ./spaces --allow-edit --team-tools --team-tools-allow http://qa-read:3000
```

**2. Add an MCP** on the page, under **Tools** (the owner sees it, in the menu). QA and production are two MCPs here, each with a name of its own, never one with a switch, and each is marked Production or not; one without a mark counts as Production. Give it a login that **can only read**, at the service itself: then the service refuses a change even if Lorefile has a mistake in it, or a tool says it only reads and doesn't.

**3. Switch its tools on, one by one.** You read a tool as the service describes it, then switch it on. If the service doesn't say whether a tool only reads, you say that you checked. When the service changes a tool later, Lorefile sees it within a minute (it looks again before a call, once a minute), and the tool is off for everybody until you have looked at what changed, before and after side by side. **A tool that takes an address** (a `url`, a `connectionString`) can reach other places than its own MCP, also when it says it only reads: MongoDB's `connect` opens any database that is named to it. The page warns you of it, and no quick pick gives it to anybody.

**4. Say who may use what.** Everybody starts with nothing, the owner too. **Read** gives every tool that is on, and the ones you switch on later, but never one that takes an address; **Picked by hand** gives the ones you tick, and never grows. You give it to a person, to yourself (the owner), to a group ("everybody who opens `acme` as Editor or above"), or to an app key. Somebody's own line counts and the group's doesn't. While a line names a space and a role, only the server's owner can raise somebody to that role there.

**5. Each person switches it on for their AI app**, once, in Settings › Connections: every app starts at Off. An AI app with it on only suggests changes to your definitions, whatever it could do before: what it reads from another system may hold orders that nobody here gave.

The AI then has two more tools: `find_tool` (what it may use, and nothing about the rest) and `read_with_tool`.

**Where the key is.** Never in the YAML, in git, in an export, in a log or in an answer, also when the service repeats it.

| | How | What Lorefile keeps |
|---|---|---|
| **Typed on the page** | You type it once | The key, locked (AES-256-GCM) to this MCP's name and address, in `.lorefile/team-tools.json` |
| **Given to the server** | `LOREFILE_MCP_ACME_QA=…` (or `LOREFILE_MCP_ACME_QA_FILE`) **and** `LOREFILE_MCP_ACME_QA_ADDRESS=https://…`; the page names `ACME_QA` | Its name. It goes to that address and nowhere else |

For an MCP that signs in with a client ID and a secret, the secret goes to the sign-in address you said yes to as you added it, and nowhere else: when the service names another one later, Lorefile reads only that one's public page, sends it nothing of yours, and nobody can use the MCP until you have agreed.

The lock's own key comes from `LOREFILE_LOCK_KEY_FILE` or `LOREFILE_LOCK_KEY`. Give neither, and Lorefile makes one on first use, in `.lorefile/lock.key`. If it is lost, the server still starts and the page says so as it opens, and asks you to type the keys again. With `--bucket` the lists are in the bucket and the lock's key never is, so there you have to give one.

| Somebody gets | Lock's key made by Lorefile | Lock's key given from outside |
|---|---|---|
| The MCP list alone (a copied file) | Safe | Safe |
| The whole disk, or a backup of it | **Not safe**: the lock's key is in it | Safe |
| The running server | Not safe | Not safe |
| **An AI with a shell on the same computer** (Claude Code, as your own user) | **Not safe**: it reads what you can read | **Not safe** |

So for production, run Lorefile on another computer than the one your AI has a shell on.

**App keys.** A program's own sign-in is a named token that says what it is for. Make it on the page (Tools › Make an app key) or by command:

```bash
lorefile token add orders-app-qa --for "The orders app, in QA" --not-production --holder Priya \
    --level read --space acme --mcp acme-mongodb-qa=only:find,count --ends 90d
lorefile token replace orders-app-qa          # a second secret; the old one stops in 7 days, or at once with --at-once
lorefile token mark nightly --for "The nightly report" --production     # says what a token from before is for
```

It gets what its own lines say, never a group's. It is for production or not, for good, and reaches only MCPs with the same mark. Replaced again within those 7 days, the secret from before the last one stops at once. It ends, in 90 days unless you say otherwise, and Needs you says so 14 days before. It may make 60 calls a minute, which you can change. (For everybody together, 4 calls run at once to one MCP, and 16 in all. One more is told that it is busy and to try again, and that counts toward nothing; after 20 refused calls in a minute, a caller waits for the next one.) A token from before gets nothing until you say what it is for. An app calls it with one request:

```bash
curl https://lorefile.acme.example/mcp -H "Authorization: Bearer $LOREFILE_KEY" -H "Content-Type: application/json" \
  -d '{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"read_with_tool",
       "arguments":{"mcp":"acme-mongodb-qa","tool":"count","args":{"connectionId":"preconfigured","database":"shop","collection":"orders"}}}}'
```

What goes in `args` is the other service's own: `find_tool` gives each tool's arguments whole, with what is said of each (MongoDB's server wants `connectionId` in every call, for one). When something is missing, its refusal comes back in its own words.

The agent token gets nothing here, since everybody may share it, and customer keys and key-making keys never do.

**The log**, under Tools, has each call from before it goes out: who, through which app, which tool, the names of its arguments and how it ended, never what was asked or answered. A call that can't be written down isn't made. It is kept for 90 days, in `.lorefile/team-tools-log/`, a file for each day (UTC), deleted whole when its 90 days are over; with `--bucket`, in the bucket, where the old ones go a few hundred at a time. What you do with the command line is in it too. An app key's page looks through the newest 500 lines of the whole log, and says so when there may be more.

**What comes back** goes to the AI or the app that asked, marked as data and not as instructions, and Lorefile keeps none of it. Everybody reads with the one login you gave that MCP, so each of them sees what that login sees.

**What it doesn't do:** it starts no program (`npx …`), so an MCP has to answer over HTTP. A tick is for a tool, not for what is inside it: `find` reads any collection its login can see, so to keep somebody out of `salaries`, add it a second time, under another name, with a login that can't see it. And somebody who may read production could have their AI copy a row elsewhere; the log shows the call, and nothing stops it. Only `serve` has team tools: `lorefile mcp` runs as the same user as the AI that started it. An app that runs Lorefile inside it can keep the lists, the lock, the log and the limits in places of its own ([`ServeOptions::team_tools`](#use-it-from-rust)).

### Changing spaces on your branch

Experimental since 0.4.27 ([the spec](specs/2026-12-18-changing-spaces-on-your-branch.md)). Making a space, moving definitions between spaces, merging one space into another and splitting one are changes like any other: they go on your branch, your own AIs work in the new shape at once, and everyone else reads `main` until one Publish puts it all live.

```
Mon  Priya   New space on my branch: globex-eu · who opens it: Lee (Owner)   (nobody else sees it yet)
     Priya   Split client-globex… → globex-eu, 12 definitions                (her ChatGPT reads them there now)
Tue  Sam     changes Order in client-globex, on main
Wed  Priya   Update my branch → "Sam's change to Order followed it to globex-eu.
                                 3 new things in client-globex since you started: Coupon, … Move any?"
Thu  Priya   Ask for review → one card: "Priya: new space globex-eu, 12 definitions moved from client-globex,
                                         client-globex renamed Globex US"
Fri  Lee     Accept → Publishing… 1 of 4 · 2 of 4 · 3 of 4 · 4 of 4 · Published
```

- **On your branch:** a new space (blank or from the business templates; seen only by you, the workspace's owner and whoever could accept your branch; it goes live at Publish, opened by the people its "who opens it" names), **Move to…** on a definition (a preview sheet first says what moves, what comes with it, what is copied, what stays as a stub, and what it needs moved with it), **New space on my branch**, **Merge into…** and **Split…** in the header's ⋯ menu, and a rename (the manifest's `name:`). Who opens what, archive, restore and delete for good happen straight away instead.
- **A move keeps its identity:** one id, a commit on each side naming it (`Lorefile-Move: m-…`), History on both sides, its decided facts and open questions. It needs Suggester or better in both spaces. **What belongs to it goes with it:** an entity's guardrails, the words that mean it or its fields, a link kept in a file of its own, and its area (made at the new home when it isn't there); a source it reads is copied, and stays where it was too, without its open questions, which stay asked there; when nothing left there reads it, it moves instead, its open questions with it (0.4.31). A retired definition left behind whose `use:` names what moved is pointed at its new home. One checked against the old home's data is graded again at Publish, and the card says so. A move up into a space the old one builds on is promote's, and a move that would leave a space with no entity is refused: merge it instead. Where something in the old space still names it, a retired stub stays there, `use: globex-eu:entity:Order`, with its fields and without its rows (0.4.38), so nothing built on it breaks; a guardrail elsewhere that names it by reference (`defined("client-globex:entity:Order")`) is pointed at its new home on your branch. The stub asks nothing (its questions moved with it), and W163 tells what still names it a change it can make: "move this link to globex-eu too, or remove it". It names its new home only when everybody who opens the old space opens the new one; otherwise it says "Moved to another space."
- **When the new home has an entity of that name already,** the move is refused: rename one first, merge the spaces and choose, or add the rows there as a normal save, each under a key nobody uses there. A move never puts rows into an entity that is there, and Lorefile never decides whether two rows are the same thing. When what moves names another entity that each space has as its own (CallNote names Project, and acme-internal has a Project of its own), the move goes ahead and says so before and after it, on the card and at Publish: those rows will name the ones there (0.4.38). When `main` gets an entity of the same name at the new home meanwhile, Publish waits until you undo the move and settle which is which.
- **Merge** moves everything of the space's own and copies its sources, asks about each name both spaces have (keep, take theirs, or keep both with one renamed: what the merge moved follows the new name) and about the people who open only the merged one, then archives it at Publish. It is never deleted, and an archived space isn't there to an AI, over HTTP or stdio.
- **Publish lands what was accepted, where it may.** It goes only to the spaces the change of structure touches, each step by an Editor or an Owner there; each space's saves are pinned when it begins, so a save added since stops it ("Cancel the publish, then publish it again or ask for a review again"). An Accept carries what the reviewer saw. Only the branch's person, the workspace's owner or whoever may accept it finishes a stopped publish; the person, the owner or a reviewer may cancel one (the steps done stay done); anybody else whose Publish waits is told only that another publish is in progress. A save a space's policy holds is named before the first step, with Take it out on the card. A branch that changes spaces is never asked about or accepted in one space.
- **Publish never loses anything.** New spaces go live; moved definitions are added at their new homes; then taken out of their old ones; then renames; then merged spaces are archived. Each step is one space's save, and a "publish in progress" record lets any server finish one that was interrupted ("Publishing… 2 of 4 steps · Finish"). Until then a definition may be in both places, never in neither. Something moved twice before Publish (to the wrong space, then on) is published in its last home alone, and undone from the last move back (0.4.38). A space may both gain and lose on one branch (a swap): what comes in is published at step 2, what leaves at step 3. When it is done, one `structure_published` event says what changed, beside each space's `space_changed`.
- **Others keep working.** Update my branch follows moves: a change on `main` to a moved definition follows it to its new home, or is named as a clash with both sides shown; new things in a space you split are named; a definition another branch moved away first is a clash for whichever publishes second.
- **One card for the whole branch,** accepted by an Editor or an Owner in every space it touches, or the workspace's owner (a merge: the workspace's owner, who archives). It also says the other saves on the branch per space, and the errors and warnings the spaces would hold after. With `--require-review`, never your own. The per-space Publish of a space the branch's structure touches says to publish it as one, and the header's Publish opens the branch's. A merge's choices may be changed until Publish.
- **AIs suggest, people decide:** (a blank new space is the exception since 0.4.38: [`make_space`](#setting-up-a-customer-with-your-ai).) `propose_patch` with `op: move`, `merge_space` or `split_space` is kept for a person and never written; accepting it puts it on that person's branch. A move or a split is checked when the AI sends it (a split since 0.4.31), and one that can't go says what it needs. A split's new space says what it holds (`description`, else the split's reason) and starts with no area of its own. Tidying after it, an AI can take out a source nothing reads (`remove_source`), an open question asked elsewhere now (`remove_question`, never a decided entry), set the space's description (`describe_space`), and read a file's text before changing it (`describe` with `yaml: true`, whose `seen` makes `propose_change` refuse a change made on text that is out of date); each is a save that waits for a person. The banner's **Look first** shows what it would do before you accept it, each space before and after, with a Picture, and writes nothing. `validate` asked about one of these ops says to send it with `propose_patch`. The tool tells AIs to move a definition, never to add it there and delete it here.

```bash
lorefile space new globex-eu --as Priya                          # [--from template:saas] [--open Lee=owner]
lorefile space move client-globex entity:Order entity:Region --to globex-eu --as Priya
lorefile space split client-globex Order Region --new globex-eu --as Priya
lorefile space merge client-globex-eu --into client-globex --as Priya
lorefile space update --as Priya
lorefile space status --as Priya
lorefile space publish --as Priya --by Lee
```

Where it is kept: the workspace's own files beside `team.json` (`.lorefile/workspace-branch-<you>.json`, `workspace-moving-<you>.json` while a move is under way, `workspace-publishing.json`, `workspace-suggested-<id>.json`), never in a space's YAML and never in git. The definitions themselves stay on each space's `drafts/<you>`. On a workspace kept in a bucket every move and every step of Publish is one save of one space, those files are saved with the team, and a space made on a branch is listed as `branch` until it goes live.

## Modelling a large space

The eleven steps above build a space of about ten entities. This part is for one of thousands: an airport, a hospital, a bank.

**Before.** An agent drafts an airport. It writes one YAML file per gate (`gate_a12.yaml`, `gate_a13.yaml`, … 180 files), 50 areas in one flat list, and types `valid_from`, `valid_to` and `recorded_by` into 300 entities by hand. It sends the draft as 40 `propose_patch` calls of 40 ops each. Nobody can review that, and `summary` alone fills the agent's context.

**After.** A gate is a row in a CSV, and `Gate` is one entity that points at the rows. Areas have sub-areas (`Airside / Stands`). The shared fields are three field sets. The draft arrives as a folder of sheets: one `lorefile import` checks it as a whole and makes one proposal on its own branch. On the page, Layers › Guardrails only › not yet accepted shows the rules that still need a person, and an agent asks the same question with `list`.

Everything in this part was run against the release build. How fast it is at 500, 2,000 and 5,000 entities is in [ARCHITECTURE.md §23](ARCHITECTURE.md#23-ready-for-a-large-space).

### Objects, areas and kinds of thing

Three different questions, three different answers:

| You want to say | It is | Written as |
|---|---|---|
| Gate A13 exists, and it is closed | an **object**: a row, not YAML | a line in `data/gates.csv` (or the real system), under the entity `Gate` |
| Gates belong with stands, airside | an **area** | `area: Airside / Stands` on the entity |
| A remote stand is a stand | a **kind of thing** | `extends: Stand` ([Kinds of entities](#kinds-of-entities)) |
| Gates, stands and belts all have a validity window | a **field set** | `includes: [validity]` |

**Objects are rows.** The first rule of Lorefile is that the ontology is not data, and that holds for reference lists too. Before: 180 files, one per gate. After: one entity and one CSV. (The gate, its guardrail OPS-002 and the action `close_gate` are the ones the [sheets import](#bringing-a-large-model-in-sheets) below makes; here the gate reads its rows from a CSV kept beside the space.)

```yaml
# types/operations/gates/gate.yaml
entity: Gate
area: Operations / Gates
description: "A door from the terminal to an aircraft: one row per gate."
properties:
  gate_code: { type: string, key: true, description: "The gate's code, e.g. A12" }
  status: { type: enum, description: Open or closed for boarding, values: [open, closed] }
source: { connection: reference_files, table: gates, key: gate_code }
```

```yaml
# sources/reference_files.yaml
connection: reference_files
kind: csv
path: data
description: Reference rows kept beside the space, one line per gate.
```

```
# data/gates.csv
gate_code,status
A12,open
A13,closed
```

`lorefile instances Gate` lists the rows, and `check` reads them against the guardrails:

```
$ lorefile instances Gate --dir spaces/airport
{"gate_code":"A12","status":"open"}
{"gate_code":"A13","status":"closed"}
$ lorefile check close_gate gate=A13 --dir spaces/airport
✗ close_gate is blocked by OPS-002 …
 FAIL  OPS-002  Only an open gate can be closed — violated for gate=A13
```

Inline `instances:` in the entity's file is still fine for a list of up to about 20 rows.

**Kinds of thing** (`extends`) mean "is a kind of, and its rows are part of the parent's". The compiler allows six levels; keep to three unless there is a reason. Two entities that only share some fields are not a kind of one another: that is what field sets are for.

### Sub-areas

At 2,000 entities a space has 40 to 60 natural groups. Flat, that is 50 tiles sharing fourteen colours. Two levels give 8 to 12 top areas, each with its own colour:

```yaml
# ontology.yaml
format: 5
areas:
  - name: Airside
    description: Behind the fence.
    areas:
      - name: Stands
        description: Where aircraft park.
      - name: Runways
```

An entity says where it is with `area: Airside / Stands`. Two levels, no more: a third level, a sub-area named twice, or a sub-area name holding ` / ` is E025. A sub-area has its area's colour; there are fourteen (blue, teal, violet, pink, slate, sky, green, rose, rust, pine, grape, cyan, wine, ochre). The area ops take the path: `add_area` of `Airside / Stands` makes both levels, `move_to_area` writes the entity's `area:`, and renaming an area rewrites every `area:` under it. Asking for a top area (`summary(area="Airside")`, `list(area="Airside")`, Layers) includes its sub-areas.

**Who answers for an area, and who reads it.** A big space is owned and reviewed area by area, so an area or a sub-area can name an `owner` (who answers for what it means) and a `reviewer` (who reads it and accepts it):

```yaml
# ontology.yaml
format: 5
areas:
  - name: Baggage
    owner: Baggage operations manager
    reviewer: Baggage lead
    areas:
      - name: Screening
        reviewer: Screening lead     # its own; its owner is Baggage's
      - name: Reclaim                # Baggage's owner and reviewer
```

They are names, a person or a team, as every owner is: never an address, never an agent; another word gets W131, and a spelling `people.yaml` lists under someone else W119. A sub-area that names none has its area's, and says so ("owner Baggage operations manager (Baggage's)"). They count as owning on the People screen, where a rename or a merge rewrites them with every other owner field. Set them on an area's card on the Overview (**Name an owner**, **Name a reviewer**), with `propose_patch` `set_area_steward {area, owner, reviewer}` (an empty one removes it; `set_owner {kind: "area", name, owner}` sets the owner too), or in the areas sheet's `owner` and `reviewer` columns. They arrived in format 3 (Lorefile 0.2.0 refuses them). Saying who owns or reviews an area changes no definition, so it keeps every grade.

### Field sets

When many entities share the same few fields (who recorded a row and when, a validity window, a planned and actual time), write them once:

```yaml
# fields/audit.yaml
field_set: audit
description: Who recorded a record and when.
properties:
  recorded_at: { type: datetime, description: "When the record was first written" }
  recorded_by: { type: string, description: "The person or system that wrote it" }
```

An entity includes a set, or the same set twice under different prefixes:

```yaml
entity: TurnaroundTask
includes:
  - audit
  - { set: planned_actual, prefix: start }
  - { set: planned_actual, prefix: end }
```

The compiler copies the fields in after the entity's own and marks where each came from. `describe` says so:

```
| recorded_at | datetime (from the field set audit) | When the record was first written |
| start_scheduled_at | datetime (from the field set planned_actual) | When it was planned |
| end_actual_at | datetime (from the field set planned_actual) | When it happened; empty until then |
```

A set is fields only: no rows, no links, never the key. A guardrail may apply to a set (`applies_to: pointer`, format 4): it runs on every entity that includes it, reading the set's fields by the set's own names, once per include (a set included twice, under two prefixes, is checked twice), so one rule covers three pointer types. An unknown set, a set used twice under one prefix, a key in a set or a bad prefix is E026; the same field from two sets, or from a set and a parent, is E027. An entity's own field of the same name may only add words or narrow, as a kind may. When three entities share fields and each has its own key, the rule of three suggests a field set rather than a parent.

### A sample beside the source

Often the real rows sit in a system Lorefile cannot read (a Postgres database agents reach with their own login), and a person still wants to try a rule. `sample:` beside `source:` names a few rows that can be read here:

```yaml
source: { connection: ops_db, table: gates, key: gate_code }
sample: { connection: reference_files, table: gates, key: gate_code }
```

`where_is` still answers with the real system and gives the sample beside it. `instances`, `check` and `validate` read the sample and say so every time:

```
$ lorefile instances Gate --dir spaces/airport
From the sample rows (reference_files.gates), not from ops_db: the real Gate rows are there, read them with your own connector.
{"gate_code":"A12","status":"open"}
{"gate_code":"A13","status":"closed"}
```

### The layout for a large space

Files are classified by what they hold, not by their folder, so nothing breaks if you ignore this. It keeps each change to one small file, and stops two branches colliding in one long list:

```
ontology.yaml                              areas and sub-areas, no entities: lists
types/<area>/<sub-area>/<entity>.yaml      one entity per file
fields/<set>.yaml
constraints/<area>/<sub-area>.yaml         at most 50 guardrails a file
actions/<area>/<action>.yaml
logic/<area>.yaml                          metrics and functions
glossary/<area>.yaml
sources/<connection>.yaml
data/<table>.csv                           reference rows
```

`lorefile validate --layout` says where a space strays (W124). It is never on by default and never an error:

```
$ lorefile validate --dir spaces/big --layout
warn  W124: area Airside lists 68 entities in ontology.yaml: say the area in each entity's own `domain:` instead, so two changes don't collide in one list [ontology.yaml]
…
```

### Bringing a large model in: sheets

Typing 1,500 entities into YAML is slow for a person and slow for an agent. A folder of sheets is quicker, and it is what a spreadsheet, a database export or an agent can produce in one go.

**1. Make the template.** It writes thirteen CSV files into `./sheets`, one example row each (`--into <folder>` for another place; it never writes over a sheet):

```
$ lorefile import --template sheets
wrote sheets/space.csv
wrote sheets/areas.csv
…
wrote sheets/functions.csv
✓ 13 sheets, one example row each. Fill them in (or one folder of them per area), then:
Next: lorefile import --from-sheets sheets --into <space> --report
```

| Sheet | One row is | Columns, in order |
|---|---|---|
| `space` | the space | name, version, description, namespace |
| `areas` | an area or a sub-area | area, sub_area, description, owner, reviewer, color |
| `sources` | where rows live (never a password) | connection, kind, description, server, path, tool, database, schema, …, owner, authority, sensitivity, retention |
| `field_sets` | a field of a set | set, field, type, description, unit, values |
| `entities` | an entity | name, area, kind_of, where, description, owner, source, table, tool, key, params, sample, sample_table, includes, tags, iri |
| `fields` | a field of an entity | entity, field, type, description, values, unit, key, required, column, tags, iri |
| `links` | a link | from, name, to, cardinality, description, source, table, from_key, to_key, iri, via, resolved (0.4.14) |
| `instances` | one value of an inline row | entity, row, field, value |
| `guardrails` | a guardrail | id, applies_to, name, rule, severity, rationale, owner, tags, description, sql, iri |
| `actions` | an action | name, description, inputs, checks, skips, approval, side_effects, effects, tags, iri |
| `words` | an also-called word | term, means, description, iri |
| `metrics` | a metric, or one variant of it | name, when, description, connection, table_or_tool, filter, measure, params, grain, basis, owner, caveats, sql, tags |
| `functions` | a function | name, description, inputs, outputs, runs, args, writes_back, owner, caveats, may_be_called_by, tags |

The example rows are one small space: the sub-area `Operations / Gates`, owned by the gate operations lead and reviewed by the terminal duty manager, an entity `Gate` in it, its key field, a guardrail `OPS-001`, an action `close_gate`, a word, a metric and a function. A list in a cell is written `a, b`; an input is `name: Type`; an effect is `create <link> <from input> -> <to input>`, several separated by `;`; a skip is `ID: reason`, several separated by `;` (`OR-002: This is how an order without a customer gets one`), and a skip with no reason stops the import. Missing optional columns and empty sheets are fine; an unknown column or sheet is reported and left out. A workbook works too: one `.xlsx` with one tab per sheet.

**2. Fill in two rows**, in a spreadsheet or a text editor. Give Gate a status: add this line at the end of `sheets/fields.csv`:

```
Gate,status,enum,Open or closed for boarding,"open, closed",,,,,,
```

and a guardrail on the action `close_gate`, with the id left empty, at the end of `sheets/guardrails.csv`:

```
,close_gate,Only an open gate can be closed,"gate.status == ""open""",block,A closed gate cannot be closed twice.,Gate operations lead,,,,
```

(In a spreadsheet the rule's cell reads `gate.status == "open"`; the doubled quotes are how a CSV file writes it. A rule on an action sees each input by name, here `gate`.) It goes on the action because it is a condition for closing, not something true of every gate: always true of the thing → on the entity; a condition for one step → on the action; a skip is for a real exception, with its reason.

**3. Import it.**

```
$ lorefile import --from-sheets sheets --into spaces/airport --report
wrote 11 files into spaces/airport
✓ imported into spaces/airport: 1 types · 1 relationships · 2 rules · 1 actions · 1 sources · 0 errors · 1 warnings
10 definitions are graded "proposed": a person accepts them in the page (or `lorefile trust accept`).
guessed (1):
  · guardrails.csv:3: the guardrail "Only an open gate can be closed" had no id; it is OPS-002
Next: lorefile validate --dir spaces/airport --layout
```

What it did:

- **Nothing is written unless the result compiles.** The warning is the template's own: its field set `audit` has no description (W101).
- **It writes the layout above**: `types/operations/gates/gate.yaml`, `fields/audit.yaml`, `constraints/operations/gates.yaml`, `actions/operations/close_gate.yaml`, and `format: 5` in `ontology.yaml`. `validate --layout` gives no W124 on it.
- **Guardrail ids.** An empty id gets the prefix the other guardrails on the same thing use (else the one most used in its area, else one made from the area's name), and the next number. `--report` lists each one. Imported again onto the space, a row with an empty id keeps the id of the guardrail the space already has on the same thing with the same rule (spaces and line breaks aside), else with the same name; `--report` says which it matched. The same sheets imported twice propose no guardrail again.
- **Everything is graded "proposed"** (its metric, binding, word and guardrails, and, in format 5, its entity, link, action, function and source), as an agent's draft is, but in the name of `--by` (default "person via CLI"): the page stamps it IMPORTED · NOT REVIEWED and `summary` says "5 imported by a person and not reviewed" ("by Priya" with `--by Priya`), never "proposed by an agent". An agent that runs the import may name itself (`--by "assets drafting agent"`), and the grades and `check` say "imported by assets drafting agent". The name is kept as given into a new folder and onto a space with content alike; one that isn't a short plain name (letters, digits, spaces and `. - ' _`, at most 60, without "via") is set aside for "a person", and the import says so. A person accepts it on the page.
- **Owners become teams** in `people.yaml`. An area's owner and reviewer go on the area in `ontology.yaml` too; one that is not a name is left out and said.
- **Credentials are refused.** In the sources sheet and in `params` and `args` cells, a column named like a password, secret, token or connection string, or a value that looks like one (`user:password@host`, a private key, a long token), stops the import in words. `${ENV}` names are fine.

**4. Into a new folder, or onto a space with content.** An import into a new or empty folder is written directly, as above: there is nothing to protect yet. An import onto a space that already has content is **one proposal on its own branch**, `imports/<id>`, from `main`'s tip; `main` and the folder are untouched until a person accepts it. A branch needs the space's own history, and a server started with `--allow-edit` starts it by itself ([§11](#11-keep-the-history-and-share-it)), so start one first (`lorefile serve --dir spaces --allow-edit`, as in [Finding things with Layers](#finding-things-with-layers) below). Then copy the sheets to a folder `more` and add a stand, one row in `more/entities.csv` and its key in `more/fields.csv` (the guardrail with the empty id keeps OPS-002, as the space has it):

```
Stand,Operations / Gates,,,Where an aircraft parks beside a gate.,Gate operations lead,,,,stand_code,,,,,,
Stand,stand_code,string,"The stand's code, e.g. 214",,,true,,,,
```

```
$ lorefile import --from-sheets more --into spaces/airport --report
✓ checked as one with spaces/airport: 2 types · 1 relationships · 2 rules · 1 actions · 1 sources · 0 new errors · 0 new warnings
Queued as one proposal, p-20261128-212210-1 (1 files), on its own branch imports/p-20261128-212210-1. main and the folder are untouched until a person accepts it in the page (Agents › To review, or its lane in History); Accept merges it.
9 things the space already has exactly as the sheets say were left alone.
…
```

The page shows it at once: a card under Agents › To review, "from a person" (or the name given with `--by`); on the Overview, "1 waiting proposal can't be drawn: Review it" (an import is never drawn as ghosts; its review opens on the summary below); and a lane in History, beside `main`. Without the space's own history the import is still one proposal, with no branch, and the message says so.

**A database's column list.** `--from-schema` reads the columns a database exports from `information_schema.columns` (`table, column, type, is_key, comment`) and makes one entity per table, bound to it. Lorefile never connects to the database: you export the list.

```
$ cat columns.csv
table,column,type,is_key,comment
gates,gate_code,varchar,true,The gate's code
gates,terminal,varchar,false,Which terminal it is in
stands,stand_code,varchar,true,
$ lorefile import --from-schema columns.csv --connection ops_db --kind postgres --area Operations --into spaces/ops --report
wrote 5 files into spaces/ops
✓ imported into spaces/ops: 2 types · 0 relationships · 0 rules · 0 actions · 1 sources · 0 errors · 0 warnings
…
left for a person (2):
  · Gate says only "One row of gates.": describe what one row is
  · Stand says only "One row of stands.": describe what one row is
```

**A warehouse's table list** (0.4.22): `--from-schema acme_ads.json` reads the JSON an AI sends to `learn_schema` ([Drafting from a warehouse](#drafting-from-a-warehouse-learn_schema)), with `--by`, `--area`, `--connection`, `--kind` and `--reason`, and makes one `import` proposal; a `.csv` works as above.

**From an agent.** `propose_bundle` sends many files with their full text (up to 500 files and 5 MB) plus a reason. The whole set is compiled and checked as one, then becomes one proposal on its own `imports/<id>` branch. It is never written straight away, even on a server with `--allow-edit`: agents keep reading `main` until a person accepts it. The answer lists the warnings the bundle adds, in words, and an agent sends the corrected files with `replaces: "<id>"` so a person reviews only those ([Modelled so agents can use it](#modelled-so-agents-can-use-it)).

**Larger uploads** (0.4.11, experimental): `lorefile serve --max-upload-mb N` (1 to 100) makes the largest request on the page and the largest bundle N MB, and the largest on `/mcp` 2 × N + 2 MB. Without it they are 4 MB, 5 MB and 12 MB. A request over its limit is refused before it is read. One process holds at most 512 MB of request bodies at once: past that a body is refused, 503 "send it again" while others hold the room, 413 when it could never fit. A body has at most 10 minutes to arrive. Before sign-in a body is at most 16 KB, and a body that goes 30 seconds without a byte is answered 408.

### Drafting from a warehouse: `learn_schema`

New in 0.4.22, experimental ([the spec](specs/2026-12-16-draft-from-warehouse.md)). Your AI reads a warehouse's table list with its own login and hands it to Lorefile, which turns it into entities, fields, keys, joins and one source, as **one** save for a person to look at. Lorefile never connects to the warehouse, never holds a login and never receives a row or query text: there is no field for either, and an unknown key is refused by name.

Priya Shah asks her ChatGPT: "Draft our ads data from BigQuery." ChatGPT reads `acme-data.acme_ads`'s `INFORMATION_SCHEMA` and calls `learn_schema`:

```
ChatGPT   learn_schema { source: {kind: bigquery, project: acme-data, dataset: acme_ads},
                         tables: [6 tables, each {name, comment, rows, columns: [{name, type, key, comment}]}],
                         foreign_keys: [{from: ads.ad_group_id, to: ad_groups.ad_group_id}] }

Lorefile  Nothing saved yet. This would make:
            5 entities   Account, AdGroup, Ad, AdStatsDaily (new) · Campaign (already here: 3 fields added)
            1 source     acme_bigquery (already here: used, not copied)
            5 joins      1 declared by BigQuery · 4 guessed from column names
            left out     tmp_ads_bak (looks like a scratch table: say if you want it)
          Ask Priya:  Which area do these go in? · campaigns looks like Campaign, already here. The same thing?
          Count these first, with your own login (counts, never rows): ads.campaign_id → campaigns.campaign_id … 3 more

ChatGPT   (counts the four joins in BigQuery, asks Priya)
          learn_schema { …the same…, checked: [{from, to, rows, unmatched}, …], answers: {area: Ads} }

Lorefile  Saved to Priya Shah's branch: 4 new entities, Campaign +3; 5 joins (1 declared · 3 counted, all rows
          match · 1 counted, some rows match nothing). 1 open question for Priya Shah.
```

What it drafts, by fixed rules (the same for every AI):

| From | Lorefile makes |
|---|---|
| The source | The one already there (same kind and dataset, or the same name), never a second one; else a new source that says agents query it with their own access. A source marked `proposed` keeps its status, and the answer says to ask. |
| A table (or a view) | One entity, named as a table is (`ad_groups` → `AdGroup`, `ads` → `Ad`), bound to it. Its description is the warehouse's comment, else the AI's words, else empty. |
| A column | One field, typed from the warehouse's type. STRUCT and ARRAY columns are one `json` field. A column named like personal data (`email`, `phone`, `birth`, `ssn`, `address`, `ip`) gets `sensitivity: personal`, said as a guess. |
| `key: true` | The key; several make a composite key; none, and the answer asks which column names one row. |
| A few `values` | An `enum`, only when there are at most 12, each at most 60 characters, `distinct` is how many were sent, and none looks like an email, a number, a date or a secret. Otherwise they are dropped. |
| Daily tables (`events_20261201`, …) with the same columns | One entity bound to `events_*`. |
| `tmp_`, `_bak`, `_backup`, `_old`, `_test`, `_staging` | Left out, and said, with how to bring one in (`answers.tables.<name>.skip: false`). |

**Joins say how they are known.** Each is a `many-to-one` link named after what it points at (`Ad.campaign`), `via` the column:

| Known | When | The link |
|---|---|---|
| Declared | In `foreign_keys` | "Declared in BigQuery as a foreign key; BigQuery does not enforce it." |
| Counted | In `checked`, every row matching | "Counted by ChatGPT for Priya Shah on 2026-12-16: all 48,210 rows match." |
| Counted, rows match nothing | In `checked`, `unmatched` above 0 | Kept, **not checked**: "312 of 48,210 ad_stats_daily rows name an ad that is not in ads. Is that expected?" |
| Seen | In `joins_seen`, 3 queries or more, one side a key | Kept, **not checked** |
| Guessed | The column has the name and type of exactly one other table's key (or `<thing>_id` and that table's key is `id`) | Kept, **not checked** |

"Not checked" is one open question on the link (`decided:` with `status: open`, `source.kind: schema`), asked of the person the AI works for: no new key. `describe` and `where_is` say `unverified` while it is open ("guessed from column names; no row was counted"), the entity's Links tab and Build › Links show a **Not checked** chip and a line under the link, and the question waits in Needs you. Answer it, or have the AI count it and save a decision that `supersedes` it.

**It adds to what is there.** An entity bound to the table gets the fields it lacks, nothing else; one of the same name with no binding is the same thing unless the person names another (`answers.tables.campaigns.entity`); a field with another type, another key, or a field the table no longer has is left as it is and said in `notes`. The same call twice saves nothing.

**Where it goes.** A person's own AI: one save on their branch. Any other caller: one suggestion on its own `imports/<id>` branch. At most 100 tables and 3,000 columns in one call, 200 columns a table; past that, one dataset or one name prefix at a time. From the command line the same JSON runs through the same engine as one proposal: `lorefile import --from-schema acme_ads.json --into spaces/acme --by "Priya Shah" --area Ads`.

**W186** catches the AI that goes around it: a new link between two tables of one database source whose description doesn't say how the join is known and that carries no decision.

### Reviewing a big import

An import, a bundle from an agent, or any proposal of more than 20 files opens on the review screen with a summary first, not one card per change (so does a proposal whose review turns out to hold 50 changes or more). A small proposal keeps the card view.

```
┌ Priya suggests 1,977 changes: Runways, Stands, … · from the command line ─────────────────┐
│ +312 entities · +1,046 links · +514 guardrails · +93 actions · …   0 errors · 41 warnings │
│ BY AREA                                                                                   │
│ Runways   45 entities · 292 changes                             [Open] [Accept]           │
│ Stands    60 entities · 410 changes               [Open] [Accept with Runways]            │
│           Needs Runways: 30 links point at entities in Runways.                           │
│ …                                                                                         │
│ Everything   1,977 changes                                      [Open]                    │
│ ▸ Or by kind of thing                                                                     │
│ LOOK AT THESE FIRST                                                                       │
│ · Blocking guardrails with no rationale: …                                                │
│ · Entities with no key: …                                                                 │
│ [Accept all 1,977]  [Accept Stands (60 entities and what belongs to them) with Runways]   │
│ [Not now]                                                          Show the files         │
└───────────────────────────────────────────────────────────────────────────────────────────┘
```

- **The summary** has the same title as every other screen: who sent it, how many changes and the first things it is about ("Priya suggests 1,977 changes: …", since 0.4.16). An import from `lorefile import … --by Priya` is Priya's, from the command line. Then what it adds by kind, with its errors and warnings (warnings grouped by code); each area with its entities, its changes, **Open** and **Accept**; and **Look at these first**: blocking guardrails with no rationale, entities with no key, and names close to ones the space has (W122). A kind of thing (entities and their links, guardrails, actions, metrics, words) is the other way to cut it.
- **Accept all** takes the whole proposal; so does an app's own review screen, through the library's `Space::accept` (since 0.4.4, [Use it from Rust](#use-it-from-rust)), which accepts an import or a bundle whole and never one area at a time. **Accept** an area (or a kind) takes that group and what belongs to it: an entity's own file and its links, the guardrails on it (on the entity, on one of its links, or on an action), the actions whose input it is, the words that mean it and the metrics that count it. An area with sub-areas takes each of them. A source or a field set goes with the first group that reads it. Accept writes and grades what that group's cards show, and nothing else: what belongs to no area (a function, the space's own keys such as `params:`) waits for **Accept all**, and a group that can't do without it says so.
- **"Needs <area>."** When a group points at things another group adds ("Needs Runways: 30 links point at entities in Runways"), the summary says so before you press anything and the button takes both. Accepting the group alone is refused, naming the groups to take together.
- **What an Accept by group does**: one merge on `main` of that group's files, through the same compiler check as any save, graded "accepted" by you. The rest stays on its `imports/<id>` branch, moved onto the new `main`, still waiting; the last group closes it. Each area you open shows its cards 50 at a page, an entity's card first and then its links, guardrails, actions and words.
- **Shared files.** A file that holds things of several groups (the glossary, `ontology.yaml`'s areas) goes as `main`'s text with only the group's items laid in, written back through the YAML writer in that file's own indentation: comments in that file are lost.
- **Taking it back.** A proposal accepted whole has Take it back. One accepted area by area can't be taken back as a whole: undo each group's merge from History.
- **History of a big commit.** A commit of more than 50 files lists its files first, 200 at a page, each with the lines it added and removed; **Show** one file for its diff. A merge (every Accept and Publish) shows what it brought in.
- **The Picture** (0.4.13, [§7](#7-review-what-it-learned)) draws a large proposal too, its areas folded into blocks that open one at a time; the summary above is its Details tab.
- **An import into a new folder** never waits as a proposal: it lands in the space with everything graded "proposed". Review it area by area with Layers and [Accept this area](#accepting-an-area-you-have-read).

### Finding things with Layers

In a space of 3,000 guardrails, "show me the guardrails" is still 3,000. Layers is how you narrow it down until it is small enough to act on. (Where a definition comes from in a space built on others is something else: its "from" chip, [Spaces](#spaces-one-server-many-ontologies).) Carry on from the import above; if no server is running yet:

```bash
lorefile serve --dir spaces --allow-edit
```

Open the link it prints and give your name (the page asks before it opens). On Home, press **F**, or **Layers** in the drawing's toolbar (when the toolbar has no room, it is under **View ⋯**):

```
┌ Layers ───────────────────────────────────────────────── 8 of 9 ┐
│ SHOW                                                             │
│ [x] Entities      1   only        [x] Guardrails    2   only     │
│ [x] Links         1   only        [x] Areas         2   only     │
│ [x] Kinds         0   only        [x] Metrics       1   only     │
│ [x] Actions       1   only        [x] Sources       1   only     │
│ [ ] Agents        0   only                                       │
│ NARROW TO                                                        │
│ Area     [ any ▾ ]                                               │
│ Kind of  [ any ▾ ]                Owner  [ any ▾ ]               │
│ Grade    (•) any  ( ) not yet accepted  ( ) accepted  ( ) checked│
│ Light    [ ] needs a look   [ ] changed this week                │
│ [ ] Hide instead of dim                                          │
│ VIEWS    [ Everything ▾ ]   [ Save this view ]   [ Copy link ]   │
│ kept for this space, in this browser          Show everything    │
└──────────────────────────────────────────────────────────────────┘
```

Press **only** beside Guardrails. A line under the toolbar says "Guardrails only · Show everything", and the Gate tile now counts its guardrails with the worst severity: "⛉2 · stops". Click the tile: Notes lists "2 guardrails in these layers", OPS-001 and OPS-002, each stamped IMPORTED · NOT REVIEWED. Choose Grade › **not yet accepted** and Notes lists "What the layers show": the guardrails nobody has accepted yet.

- **Show** is the kinds of thing, each with its count and an **only**. Untick Entities and the tiles become dashed outlines that keep their place.
- **Narrow to** filters whatever is shown: an area (and a sub-area), an entity and every kind of it, an owner, a grade (not yet accepted means proposed or ungraded), a light. Each list offers only what has something under the other filters, with its count.
- **Hidden is dimmed**, so the map does not rearrange under you; **Hide instead of dim** removes it and refits. Nothing is hidden without the line under the toolbar saying so.
- **Views**: Everything, Guardrails only, Needs a look and Changed this week ship; **Save this view** keeps one under a name in this browser.
- **The link.** The choice is in the address, so **Copy link** gives something you can send: `#home?show=guardrails&grade=not_accepted` opens on the same view for whoever opens it.
- **Three views, one choice.** The Overview, the Graph and the List (`#list?show=guardrails`) narrow the same way, and the List shows the guardrails as rows.
- **The same question for an agent.** Layers and MCP's `list` share one piece of server code, so a view a person saved is a question an agent can ask:

```
list(kind="guardrail", grade="not_accepted")
guardrails · grade not_accepted: 2 in all, 1–2 shown

- OPS-001 [block] on Gate [UNVERIFIED]: A gate has its code · owner Gate operations lead
- OPS-002 [block] on close_gate [UNVERIFIED]: Only an open gate can be closed · owner Gate operations lead
```

The choice is kept per space in this browser, never in the space's files.

### Accepting an area you have read

An import into a new folder (the airport example: 553 entities, about 3,300 definitions, 13 areas linked to each other in a circle) lands with every definition graded "proposed", "imported by airport drafting agents". **Looks right** grades one at a time; **Vouch for all** skips what was proposed, on purpose; the big review's **Accept** an area works only on a proposal still waiting. An area becomes accepted when a named person has read it, so that is the button: narrow the page to one area, read it, and accept what is not yet accepted there in one change.

Narrow Layers to an area or a sub-area (`#home?area=Baggage&grade=not_accepted` shows what is left to read), or click an area's tile on the Overview to open its card in Notes. Both offer **Accept this area…**, which says what it will do before anything is written:

```
┌ Accept Baggage? ────────────────────────────────────────────────────────────┐
│ Accept 186 definitions in Baggage as read by Vinay: 60 entities’ sources,   │
│ 62 guardrails, 7 metrics and 57 words.                                      │
│ It covers its 7 sub-areas: Bags and tags · Check-in and acceptance · …      │
│ Airport drafting agents imported them. Each becomes accepted by Vinay, in   │
│ one change you can undo from History.                                       │
│ 3 changed since a person graded them are left for a look each (Looks right).│
│ Its 93 links and 14 actions carry no grade of their own.                    │
│                                                   [ Cancel ]  [ Accept ]    │
└─────────────────────────────────────────────────────────────────────────────┘
```

- **What an area holds** is what the big review's area holds, one piece of code for both: an entity's source, the guardrails on it (on the entity, on one of its links, or on an action that takes it), the metrics that count it, the words that mean it. A top area holds its sub-areas; a sub-area alone is just that.
- **What it grades**: everything there that is proposed (by an agent or an import) or ungraded becomes "accepted", by you, dated today. Links, actions, functions and sources take grades of their own in format 5, but Accept this area takes the first four kinds only: the sheet counts the others and leaves them be, to be accepted one at a time (field sets carry no grade).
- **What it leaves**: anything accepted or checked stays as it is. Anything that changed since a person graded it keeps its own rule, a look each with **Looks right**; the sheet says how many and which.
- **What no area holds**: a metric that counts no entity, or a word that means something other than an entity, is in no area, so no area's accept takes it. The sheet says how many there are in the space (57 in the airport); Looks right grades them one at a time.
- **One change**, like Vouch for all: one commit on `main` ("Accepted 186 definitions in Baggage", by you, what it took by kind in its body), never on your draft, and **Undo** in History puts every grade back. It needs your name; an unknown area is refused with the nearest names, and an area with nothing left says so.
- **Only a person.** No MCP tool sets a grade, and `/api/trust` writes need the page's write header, so agents can't do it. `lorefile trust accept --area "Baggage / Screening" --by Priya` does it from the command line; `--dry-run` prints what it would take and leave and writes nothing.

On the airport example, each of the 13 areas in turn on a fresh copy: the sheet's preview answered in about 0.02 s and each accept took 0.6–0.7 s (release build); 3,264 definitions were accepted, the 57 in no area stayed proposed, and `validate` still reported 0 errors and 0 warnings.

**The review board** (Use › Review board) keeps the tally while a team reads, area by area. Each area and sub-area has a row: its stamp (ACCEPTED with who and when once a person stands behind all of it, PART READ with how far, IMPORTED or AGENT WROTE · NOT REVIEWED, or UNGRADED), "0 of 186 accepted" with a bar, what is left (proposed, ungraded, changed since a person graded it, checked against rows), its owner and reviewer, who accepted it and when (from the grades: "by Priya (186), last on 30 Nov"; and the last Accept this area of that area, from the activity log), **Show in Layers** (the Overview narrowed to it) and **Accept this area…**. A top area folds its sub-areas; a box finds an area, owner or reviewer, and Show narrows to the areas with something left, not started, or done. An area holds what Accept this area takes there, counted the same way, so a row's numbers are its sheet's preview (`GET /api/areas`; one area's card `GET /api/area?area=…`). Agents ask the same: `list(kind="area")` gives each area's line with its owner, reviewer and "review: 0 of 186 accepted · 186 imported, not reviewed", `summary(area="Baggage")` opens with who answers for it and its review, and `describe("Baggage")` gives its card. On the airport (release build) the board answers in about 0.015 s once the space is loaded.

## The page, screen by screen

Each screen shows its title and at most one short sentence; the longer explanation sits behind an ⓘ button next to the thing it explains (click, tap or Enter opens it, Esc closes it). Errors, warnings and what you must see before you act stay on screen.

Every Build page, Sources to People, works the same way (0.4.21): a list, the item you picked with only the tabs that have something behind them, and Notes beside it ("About …", then "Look at, in this step"). Every item has an address (`#sources/acme_bigquery`, `#links/Order.placed_by`, `#logic/weekly_spend`, `#logic/fn:forecast_spend`, `#words/POC`), a search hit opens the item itself, and its rare actions sit in the **⋯** of its head. A list holds at most 300 rows and loads 100 at a time. On a phone the list comes first, the Notes fold under "About this …", and Back returns to the list.

| Screen | What it is for |
|---|---|
| **Sources** | Where your data and files live (the page was called "Where things live" before 0.4.19): every place, in one list, because Lorefile never reads or saves there itself; it keeps the addresses, and your AI reads and saves with its own logins. The list groups them by kind of place (Data, Files, Notes, and Websites or AI tools when the space has them; 0.4.21), and a picked place shows About (what it is, where it is, what your AI does there), Feeds (what it holds), Files (a place for files) and YAML, each only when it has something; Notes beside it say who owns it, how far its rows are the truth, and which entities have no data behind them. Each row has an icon by kind, its name, what it holds ("holds the rows of Client and Order", "holds your files; 3 linked") and its marks: **AI reads** on every place, **AI saves here** on a place for files that is the default or has a saving rule, **not confirmed** for a source nobody has confirmed (`status: proposed`). A place for files shows where it is, its saving rule and the connector that saves there ([References](#references-files-kept-in-your-storage)). Data sources: warehouses, files, MCP servers. Each source says who owns it, how far its rows are the truth, who may see them and how long they are kept ([A source](#a-source)); its MCP `server` or files `path`, and its settings by name (an environment variable's name, never a value); for files read here, whether they loaded ("155 tables · 2,153 rows", or which table was not found); **what it holds**, table → entity · key · grade (tool → entity for an MCP server), with Show all; how many of those bindings a person reviewed ("0 of 13 bindings reviewed by a person", Show the unreviewed); how an agent reads it, in the words `where_is` gives, with **Copy the query** for a system Lorefile cannot read; and its rows or a sample's, **Preview** (the first 10, a sample's labelled "sample rows, not the truth") and **Open in Data & SQL** (not in a build without DuckDB). **Look** on any line does the same for that entity. Which entities, links and metrics use it, and which take only sample rows from it. |
| **Entities** | Each noun, opening on **About** (its head's **⋯** holds **Add a more specific type…**, which was the "Make a kind of …" button, and Edit or Open the YAML file; 0.4.21) (an entity whose rows are written in its own file shows them on **Data** as a table: its fields as columns in plain words, a filter, sort by a column, open questions marked on their row, the first 25 rows then Show all, long text in two lines that opens on click, and Open in Data & SQL; 0.4.19): where it sits and where its rows live, its fields and links in one line each, then **Numbers about it** (the metrics that count it), **Rules that hold** (the guardrails on it, its parents and its links, each with its verb: stops, warns, notes; then the conditions for one step, which sit on the actions that take it), **What agents may do with it** (each action: what it takes, how many rules stop it or warn, who signs off, **Try it**), **Words people use**, and the proposals **waiting for review** that touch it ("ChatGPT proposed 2 changes to Bag", Review). Every row opens the thing's own page; `describe` gives an agent the fields, links, rules, actions and metrics (`constraints`, `on_actions`, `actions`, `metrics`) and `list(kind="word", about=…)` the words; what waits for review is the page's own. The Fields and Links tabs hold the full lists with their sentences; empty boxes are highlighted; type into them. A field's other names show under its description, "Also called “point of contact” “POC”", with **+ Add**, which saves the word into your branch (0.4.21). The Data tab says how an agent reads its rows (the `where_is` words, Copy the query) and **which column holds each field** (`Bag.bag_id ← brs.bags.bag_id`, a field read from a column of another name marked), with **Query these rows** where they are read here or a sample. A definition's About tab shows its `extra:` values under "Extra · not read by any check"; a retired one starts with "RETIRED on … Use X." (X a link) and is greyed, with its tag, in every list. |
| **Links** | Every link in one list, under the entity it starts at ("Order → placed by → Customer"; 0.4.21). A picked link shows About (its sentence first, the code names under it), Used by (the guardrails and actions that follow it) and YAML (`#links/Order.placed_by`). **Add a link** opens the builder beside the list. |
| **Logic** | One list, metrics then functions (0.4.21). A metric shows About, How it is counted and YAML; a function About, In and out and YAML (`#logic/fn:forecast_spend`). Each is led by a sentence ("Add up revenue, leaving out lines where refunded is true"), then a line in words saying who stands behind it ("Accepted by Vinay, 27 Nov: agents use it"; checking against real numbers is a quiet, optional link), then the owner, with a box to name one when there is none. The source, formula, kind and file are under Details. An entity's source, also-called words and guardrails carry the same grade line. A grade saved with no name says "a person (no name was given)" and offers Put your name on it, which only ever fills in a missing name. Each metric's name opens **its own page** (`#logic/<name>`, where search, the Graph and the Overview land): what the card shows, plus **what it counts** (the entities and their areas; a model's or a tool's output counts none and is in no area), its basis, grain, owner, caveats and grade, and how it is counted. Folded at the top of the list, **filters**: area (and "in no area"), basis, grain (Per), owner and grade, each choice counted with the others on ("modelled · 23"), with the `list` call an agent makes for the same metrics. |
| **Words** | Every also-called word, A to Z ("“basket” → Order"), the entity it means (one click opens it), or one field: "“POC” → Client · onboarding contact (a field)" opens Client's Fields tab at that field (0.4.21), and that entity's area, its description and its grade with Looks right, a page at a time: 1,104 on the airport. A word written with two meanings is a row per meaning, each flagged "Two meanings: … also means …" as W117 says it (unless a person marked the pair different on purpose). Filters: area (a top area takes its sub-areas), grade and entity, A to Z or as the files have them, and a find box; the line above the rows gives the `list(kind="word", …)` call that answers the same. |
| **Guardrails** | Every rule grouped by what it applies to, a builder that writes the expression, the expression one click away. A rule's severity reads as a verb wherever it shows (**stops**, **warns**, **notes**; the files say `block`, `warn`, `info`). Each says when it is checked and **Checked by**: the actions whose check runs it and why, the ones that skip it with their reason, or "None: no action's check runs it". **Coverage** lists the guardrails no action runs, the actions that check nothing and the entities no guardrail is on, each narrowed by area, the same lists as MCP `list(coverage=…)`. A picked guardrail shows About, Checked by, Decisions (when it has some) and YAML, with who signs off, its severity and its grade in Notes (0.4.21). |
| **Actions** | What agents may do: every guardrail its check runs, grouped by why (from what it takes, when a row is of a kind, listed in checks), what it skips with each reason (**Skip…** asks for one; **Run it again** takes it back), the rules on its inputs' links it leaves out, and **Try it**: each input is picked from the rows read here or the sample (the key, then a few values that tell rows apart), or typed field by field where no rows are here; the answer is one line ("Blocked · 1 rule stops it · 1 warns · sign-off: Support Lead"), then the rules that failed, the ones that passed folded, and what was skipped with its reason: the same check `validate` gives an agent. A picked action shows About, Checks, Try it (its rows are read only when you open it) and YAML, with its approvers in Notes (0.4.21). |
| **Needs you** | For a named person (0.4.23), two tabs: **For you**, what waits for you and why (the reviews people ask of you, your branch when it comes back, and suggestions, open questions, flags and past review dates on what you own or on the areas you own or review; [Who a thing waits for](#who-a-thing-waits-for)), and **Everyone**, the whole list below. With nobody named there is no split. Everything that waits for a person, in one list, with its count in the header: your branch, once, when it holds saves not published (0.4.20, **Review and publish**), the open questions (To settle on the Review board: the first five, each saying what is asked, whose row it is on and who asked, and Show all; from 0.4.19, counted in the header too), agents' suggestions waiting, each a card with the review's own title, who sent it and when, what it adds ("2 areas · 6 entities · 5 links, with 2 rows of data", counted as the review counts) and the agent's own sentence, what is in use and not reviewed (by area, with Accept this area…), numbers nobody owns, guardrails nobody signs off, rules no action checks, words with two meanings, fields no column feeds, answers flagged as wrong (0.4.22, the ones on what you own first, [When an answer is wrong](#when-an-answer-is-wrong)), known questions that need a re-check or are past their re-check date (0.4.22), and **Still needed?** (0.4.23): the definitions no AI has read in 30 days, once counting has been on 30 days, with **Keep** and **Open** ([What AIs read](#what-ais-read)). Each row opens the thing it is about. A space in an older format gets a **Move to format 5** card here ([Moving a space to format 5](#moving-a-space-to-format-5)), and a check whose answer changed since a Lorefile version (W156) gets **Seen, stop asking** ([Announced changes](#announced-changes)). |
| **Known questions** (0.4.22, in place of How to use it) | The questions people ask, each with its recipe and who checked it ([Known questions](#known-questions)): **Try a question** asks `can_answer` as your AI would; a question opens on Recipe (in words, then what your AI runs, with Copy), Uses (each with its grade, and what changed since the check), Checks and YAML, with **Looks right**, **I checked it…** (with a re-check date) and Edit. **Could also answer** lists questions worked out from the definitions. The connect steps moved to the top of **Agents**. With the preview off, a card says how to turn it on and Try a question still answers. |
| **Home** | Three tabs. **Overview**: how things are, entities on an isometric plane with sources below and agents above, a traffic light and its reasons on anything that needs a person, waiting proposals as dashed ghosts, areas you click to rename, describe, reorder or fill, and What to do next on the right. A large space opens on its areas: each a tile with its count and lights ("Baggage · 60 entities · 8 sub-areas") and, when the space keeps grades, how far its review has come ("0 of 186 accepted"), one line between two areas as thick as the links between them, entities as you zoom in, and a corner map of every area with the part on screen outlined. **Graph**: **Everything** draws every entity and every link at once, grouped and coloured by area (far out, the links between two areas are one line), with Find, zoom, and a click to read one in Notes; **Around one entity** puts one entity in the middle, links in on the left and out on the right with their words in their own lanes, its metrics, functions, guardrails and actions above, its source, parent and kinds below; click a neighbour to move there (`#graph/Quote`, so Back works); around a hub the neighbours are grouped by area ("Airfield · 14"). **List**: every entity, guardrail, link, action, metric, source and agent the Layers show, as sortable rows; an entity whose rows are read here has **Query these rows**. **Layers** (`F`) is one choice on all three tabs: what shows, narrowed by area, kind, owner, grade and light, kept in this browser and in the link ([Finding things with Layers](#finding-things-with-layers)). An area's card in Notes says who owns and who reviews it (**Name an owner**, **Name a reviewer**), what it holds (guardrails, how many stop, actions, metrics and words, each opening the List narrowed to it), its links within and to and from other areas, and its review with Open the review board. Narrowed to one area, the line under the toolbar offers **Accept this area…**, as an area's card in Notes does: what is proposed or ungraded there becomes accepted by you, in one change, after a sheet that says what it takes and leaves ([Accepting an area you have read](#accepting-an-area-you-have-read)). |
| **People** | Build step 8 (0.4.21; it was under Use). Everyone named in decisions and as owners, worked out from owners, decisions, grades and history. Not members: no seat, no access (members, who can sign in, are under Members where an app has them). A name a sign-in gives ("priyashah at harborpine.example") is the person it spells ("Priya Shah"), shown once ("signs in as …"), with "(you)" beside the person looking. **Not a person** (in the person's ⋯ menu) keeps an archive, a form or a company someone named in a `by` in `people.yaml` and out of the list (0.4.19). Also: rename or merge spellings, mark a team or someone who left, and give unowned metrics and guardrails an owner in one change. An area's owner and reviewer count as owning ("owns 1 area · reviews 2 areas"), and approvers are counted from each action's `approvals:` ("approves 14 actions", which opens Actions narrowed to them, as MCP `list(kind="action", approver=…)`). Its count is what only a person can settle: "Same person?" pairs, things owned by someone marked as left, and owner spellings W119 flags. Its last line: "People are names in your data: no seat, no access. Who can sign in: Settings › Team", or your app's own page when it sets the `team` item. |
| **Review board** | To settle (the open questions, as Needs you lists them), then area by area: each area and sub-area's stamp, "0 of 186 accepted", what is left, its owner and reviewer, who accepted it and when, Show in Layers and Accept this area… ([Accepting an area you have read](#accepting-an-area-you-have-read)). |
| **Publish** (0.4.20) | Your branch, from the header's **Publish**, Needs you, History or an AI's link (`?publish=s-…`): each save a card (who made it, when, what it changes, Show, **Take out** / **Bring back**), what the branch changes of what agents may do at the top (what lets more through, warned; since 0.4.34 what now stops, each action and the guardrails that stop it; "Nothing here changes what agents may do." when neither), then **Accept all and publish**, **Ask for review** or **Discard the branch…**. A reviewer sees the same cards, with **Not now on this** on each, and **Accept 2 of 3**. |
| **Agents** | To review: proposals waiting for you as short cards with a Review button (more than five are grouped by the agent that sent them; an agent's reported check gets its own card: "Yes, mark as checked"), then what is in use but not reviewed (with Looks right), grouped by area when the space has areas: each top area folded with its count, **Accept this area…** and Show in Layers, an Area filter down to one sub-area, and what is in no area on its own. Recently decided, with Look again. The activity log in words, connect commands, and the tool list with a Call-it-from-here box. |
| **Review** | One proposal by meaning (§7): what it adds, changes and removes (rows it adds or takes out as a small table, five then Show all; a changed row under its name, each field that changed old → new; 0.4.19), what it does to the space's own warnings ("Fixes your 2 warnings. After this: 0 warnings.", or "Leaves 1 warning it didn't cause"; 0.4.19), the questions it raises with inline fixes, Accept, Not now with a why, Take it back, the files, and Show on the graph, which draws the proposal over the Graph. Opened from a card or from `?review=<id>`, the link agents give. An import, a bundle or a proposal of more than 20 files opens on a summary instead: what it adds by kind and by area, Look at these first, Accept all, Accept one area with what belongs to it (and the areas it needs), its cards 50 at a page ([Reviewing a big import](#reviewing-a-big-import)). |
| **History** | Every change, newest first: who (agent or person), when, what. `main` (what agents read) is one line; each suggestion, import or draft is a lane beside it that joins main, ends when set aside, or waits (with Review, or Publish on your draft). Show gives the diff (a commit of more than 50 files lists its files 200 at a page, each file's diff on click); Undo puts it back through the compiler check. Since 0.4.23, **Releases** above the lanes and **Mark a release** at the top, with a flag on main's lane at the change each marks ([Named releases](#named-releases)). |
| **Data & SQL** | One read-only SQL door across the ontology tables and any readable source, for engineers. Each source read here says whether its files loaded; what is not read here lists how an agent reads each entity instead. **Query these rows** (an entity's Data tab, the List) and **Open in Data & SQL** (Sources) arrive here with `select * from "Bag" limit 20` run; only rows read here or a sample, never another system. A build without DuckDB shows neither this screen nor anything that opens it (0.4.21). |
| **YAML files** | Every YAML file with a note on what its folder is for (called Files before 0.4.17); `trust.yaml` is shown to read, never to edit ("Who stands behind what. Written by Lorefile."). Where a space is read-only (a shipped example, or a server without `--allow-edit`), every Edit YAML button on the page becomes View YAML: the file opens to read, copy, or jump to here. |
| **Settings** | Your name (kept in the browser, shown on what you accept and check; every decision on the page waits for one, and the sign-in page asks for it too), the words Lorefile uses, **Previews** (the ones this copy has, each with an On/Off switch: none in 0.4.0), history on or off and why, Share this space (any git address) with Push and Pull, what this server runs with, how agents connect (the stdio and HTTP commands, token masked, Copy), Sign out, Export for other tools (Apache Ossie; OWL, SKOS and SHACL as Turtle or JSON-LD), and **Count what AIs read** (0.4.23, On or Off; Off deletes the counts). |

**Find or jump to…** (the header's search, Ctrl/⌘ K) finds entities, fields, guardrails, actions, links, metrics, functions, sources, also-called words, **areas and sub-areas** ("reclaim" is `Baggage / Arrival and reclaim`, and picking it flies the Overview to it), **field sets** (opening its fields and the entities that include it) and **owners** (opening People at what they own, review and approve). **Narrow to** (Tab from the box) takes a kind, an area, a severity and a grade, the same filters as MCP `search`, which gives the same names; each group counts all its hits. **See all N** opens the List with every hit, narrowed as it was (`#list?find=stop&find_area=Baggage`): each row opens what it found, the Layers do not narrow a search, and the line above says the `search` call an agent makes for the same rows.

A long list whose rows all carry the same stamp (thirty imported metrics, say) says it once in a line above them ("All 30 metrics shown: imported by airport drafting agents on 29 Nov, not reviewed") and the rows carry none; one row that differs brings every stamp back. Above the screens, the header carries your name ("Sam · Change"), **Needs you** with its count while something waits, and, while you have unpublished edits, "Draft · 1 change not published · **Publish** · Discard" ([§11](#11-keep-the-history-and-share-it)). In a space of over 150 entities the page loads in pages: the first answer holds counts, not every row, and each list screen (Entities, Links, Guardrails, Actions, Logic, Sources, Files, the List) asks the server for a page of 100 rows at a time, the next page as you scroll, with a filter box. Forms suggest names from the server as you type instead of offering a list of every entity.

## What an agent can ask

`--tools` (on `lorefile mcp` and `serve`, experimental) narrows the list an agent is offered: `core` is `summary`, `where_is`, `validate` and `propose_patch`, for a small local model.

| The person says | The agent calls | What comes back |
|---|---|---|
| What is an Order, and what do we track about it? | `describe("Order")` | Fields in plain words, links, guardrails, where the rows live |
| What does "basket" mean here? | `describe("basket")` | The entity it means; a word written with two meanings says so (`word.two_meanings`, `also_means`) |
| What was success yesterday? | `describe("success")`, then the data MCP | The recipe, its `basis` and its grade, then the number from the real rows |
| How sure are you about that ROAS? | `describe("blended_roas")` | `trust.say`: "Unverified: an agent proposed this definition on 24 Nov and no person has reviewed it." |
| Shopify says 412 too; note that we checked it | `propose_patch(record_check)` | Queued; a person confirms it in the page and it becomes checked in their name |
| Where does Campaign data live? | `where_is("Campaign")` | Server, tool and params, or warehouse and table, and whether it is readable here; `recipe`: the query or tool call to run, in the words the page shows; `field_columns`: which column holds each field (`customer_id ← wh.orders.cust`) |
| What does brs hold, and how far can I trust it? | `describe("brs")` | `holds`: each table and the entity it feeds, its key and its grade (each tool and its entity for an MCP server); `reviewed`: "0 of 13 bindings reviewed by a person"; owner, authority, sensitivity, retention; settings by name, never a value; `loaded` for files read here; `recipe` |
| Did the reference files load? | `tables`, or `describe("reference_files")` | `sources_loaded`: per source read here, its tables, rows and the ones not found and why |
| What uses Stand? | `describe("Stand")` | `actions` that take it, `metrics` that count it, `functions` that use it; `waiting`: the proposals that touch it |
| Can I cancel order ORD-1007? | `constraints_for`, `validate` | pass, warn, fail (Blocked on the page) or unknown (Can't tell), with reasons and the approver; a rule the action skips is named with its reason ("skipped OR-002: …") |
| What rules apply to orders? | `constraints_for("Order")`, `describe("Order")` | The rules on Order, its parents and its links; then `on_actions`, the ones on the actions that take an Order, which sit on those actions as conditions for one step: "6 more on actions that take an Order: apply_promotion (PR-006), cancel_order (EC-001), refund_order (EC-004, PM-001, RT-004, RT-005). Each action's own: constraints_for("apply_promotion")." |
| Which actions check EC-001? | `describe("EC-001")` | `checked_by`: each action whose check runs it and why, the ones that skip it with their reason, or "Checked by none" |
| Who decided that, and what is still open? | `list(kind="decision", status="open")`, `describe("stripe_mrr")` | Each decision with who, when, where and its statement; `open` lists conflicts too; a definition's own decisions come back with `describe` |
| What would do cancel_order? | `describe("cancel_order")` | `does`: the function, its contract and how its inputs are filled from the action's; Lorefile never calls it |
| Can I pause the connector? We had 12 managed starts | `validate(action="pause_connector", inputs={…}, metrics={"managed_starts": 12}, kinds={…})` | The verdict; a rule that reads `metric("managed_starts")` reads the value you passed and the notes say so; `kinds` names the entity of an input that may be one of several |
| What does cancel_order check? | `describe("cancel_order")` | `checks`: every guardrail its check runs and why (an input's entity, a parent, a link, a kind, listed); `skips`, each with its reason; `not_run`: rules on its inputs' links it leaves out, and why |
| Which rules does no action check? | `list(kind="guardrail", coverage="unreached")` | The coverage list the Guardrails screen shows; `coverage="no_rule"` for entities no guardrail is on, `"checks_nothing"` for actions whose check runs nothing; each narrows by `area` |
| Run the forecast for a £40k week | `describe("forecast_success")`, then the measurement MCP | The contract, then the forecast |
| Remember that "cart" means Order | `propose_patch(add_term)` | Written, or queued for a person; for a person's own AI, saved to their branch, which it reads at once (0.4.20, [My branch](#my-branch-your-ais-build-on-what-they-just-saved)) |
| What's waiting for me in Lorefile? | `needs_you` | The page's Needs you count, then each group in its order: open questions and suggestions waiting with up to five rows each, the rest counted in the page's words, and since 0.4.23 `unread`, the definitions no AI has read in 30 days. For a person's own AI, `for_you`: what waits for that person, and why (0.4.23, [Who a thing waits for](#who-a-thing-waits-for)). Over HTTP, Claude and ChatGPT draw it as a card ([Cards](#cards-in-claude-and-chatgpt)). Experimental (0.4.20) |
| What did the model say when we signed off? | `releases`, then `describe("weekly_impressions", release="december-release")` | The releases, newest first, how far main moved since the newest, and with `name` what changed since one; then the definition as that release had it, starting with `read_from`, or "not in the December release". `release` works on `describe`, `search`, `list`, `summary`, `neighbors` and `path`; checks refuse it. Experimental (0.4.23, [Named releases](#named-releases)) |
| Can you answer "which agreements have an open issue?" | `can_answer(question)` | `verdict` (checked, known, covered, partly or not covered) and a `say` sentence to start with: a known question's recipe and who checked it ("Checked answer. Priya Shah checked this recipe on 1 Dec 2026 …"), or what the space covers and what is `missing`. Never a result: the AI runs the recipe with its own login. Preview `known-questions`, experimental (0.4.22, [Known questions](#known-questions)) |
| Remember how we answer that question | `propose_patch(add_question)`, `propose_patch(set_question)` | `{question, asks, answer, uses, run?, params?, …}`: written, saved to your branch, or queued for a person; only a person's check makes it "checked". Experimental (0.4.22) |
| Test yourself on what this space can answer | `list(kind="question", test=true)`, then `can_answer(question, uses=[…], test=true)` | The checked questions' words, numbered; then what you would use compared with the recipe's `uses` (`same`, `left_out`, `extra`). Nothing is kept |
| Draft our ads data from BigQuery | `learn_schema(source, tables, foreign_keys?, joins_seen?, checked?, answers?)` | Without `answers`, what it would make and what to ask or count first; with them, one save on your branch or one suggestion. Each join says whether it was declared, counted or guessed; one nobody counted is "not checked". Never a row or query text. Experimental (0.4.22, [Drafting from a warehouse](#drafting-from-a-warehouse-learn_schema)) |
| That answer was wrong | the link in `flag_at` (from `describe`, `where_is`, `constraints_for` or `validate`, over HTTP) | The AI gives the person the link; the page asks for one note and the definitions the answer used. Nothing is kept from the chat ([When an answer is wrong](#when-an-answer-is-wrong)). Experimental (0.4.22) |
| Which spaces do you have? | `spaces` | One line per brand with what it holds |
| Set up our customer Globex | `make_space(name, description, builds_on, template?, internal?)` | The space, made now or suggested to a person; who opens it, whether any customer key would read it, and the questions to ask first. Experimental ([Setting up a customer](#setting-up-a-customer-with-your-ai)) |
| It is for reporting, and Globex reads it too | `propose_patch(setup_answers)` | `{answers: {purpose, readers, systems, questions, internal}}`: kept beside the space, no change to it; alone or among other ops. Experimental |
| What should we do next? | `needs_you`, and every save's own `next_steps` | At most three steps with why, the question for the user and the exact call; `propose_patch(not_now)` sets one aside. Experimental |
| [a CSV] How did we do this month? | `match_file` | Same, changed, waiting or new; for a known file, the number that counts, the rows that do not, and who stands behind it |
| [a CSV] Save this to Lorefile | `match_file`, then `learn_file` | The questions to ask, then one proposal: the file's shape, its meaning and its number, never its rows |
| What is in this space? (a large one) | `summary` | A map: counts, each area with its entities and guardrails, the most linked entities, and the calls that go deeper |
| Which of my clients are active? (their notes are in a folder) | `instances(type="Client")` | One row a note, from a `kind: markdown` source: the note's front matter, typed by the entity's fields, with how many notes were skipped and why (0.4.4) |
| I have room for 500 words, and I'm about to refund an order | `summary(task="refund an order", max_words=500)` | What bears on the task, in at most 500 words: the actions it matches with their approver and every blocking guardrail (or their count and the `constraints_for` call, never the action alone), the entities, words, functions and sources one hop out, then `Left out:` and at most three exact calls for more. The header says how many words it used; a task that matches nothing says so and gives the short summary. `max_words` alone cuts the whole space by importance; `summary()` with neither is as before. Experimental (0.3.6). The CLI: `lorefile summary --task "refund an order" --max-words 500`. Under 100 words the answer is compact (one total under `Left out:` with the actions said apart, one call under `More:`, and "Actions: refund_order does not fit here." when the top action is left out); the smallest budget is 40. A task that names a row by its key, `name`, `title` or `id` (whole words that name no definition, so "refund an order" names the action, not a promotion called "first order") gets it first, under `Rows`: `Routine restock-report: Restock report · schedule: every Monday 8am`, up to two long fields under it; the rows holding the most task words, at most three, then how many more with the `instances` call that lists them; only rows read here (inline, csv, Markdown notes, parquet and duckdb with the feature), each read as `instances` reads it (a private field's column left out, a personal value as `•••`); an entity with more than 10,000 rows is not searched, and `Left out:` names it; compact, a row's key and name only, and `Left out:` says the matching rows it leaves out apart (`Left out: 3 actions, 5 matching rows, 18 more.`) (0.4.4, #69). |
| Where do posts live, and which account do I post from? | `where_is("Post")` | For a website source: `open` (where the page's address starts, `https://social.example/acme/posts/`), `matches` (its pattern, `…/acme/posts/*`), `signed_in_as` (the name the site shows, "Acme Shop"), the site's `notes`, `readable_here: false` and a `browse` recipe: open a page that matches with your own browser tool and check the name first. Lorefile never opens a site, and never shows an account, page or setting that looks like a login or a secret |
| The user gave me a screenshot: where do I keep it? | `where_is(file="screenshot of the kickoff thread")` | The places this space keeps files (a GitHub repo, a Drive folder, an Obsidian vault, a bucket), the default first with its saving rule (`save_to`), how to save it with your own connector (`save`) and link it (`then`), and the files already linked whose words match (`found`). Lorefile never stores, uploads or fetches a file ([References](#references-files-kept-in-your-storage)). Experimental (0.4.17) |
| I'm on this page: what is it? | `where_is(url="https://social.example/acme/posts/123")` | Which page of which website source it is, the entities it holds (each with its grade) and the account to be signed in as; the part after `?` or `#`, a login and a `;` part are dropped first and never echoed or kept, and an address nothing covers is never repeated back. Experimental (0.3.6) |
| Remember that scheduled posts are under Publishing tools | `propose_patch(add_site_note)`, `propose_patch(add_site_page)` | Always queued for a person, even when edits are allowed: a site's notes and pages carry no grade, so a person reads each one first. Experimental (0.3.6) |
| Save what this run taught you | `learn_run(run_name, run_at, steps, claims)` | Without `answers`, what it would save and the questions to ask (whose run it was, and a yes for a blocking guardrail or a change of approval); with them, one proposal, each claim beside the step that showed it. Always queued. Experimental (0.3.6) |
| Tell me about Baggage | `summary(area="Baggage")` | That area in full, as a small space's summary reads; a top area with many sub-areas lists them. It opens with who answers for it ("owner Baggage operations manager · reviewer Baggage lead") and its review ("Review of Baggage: 0 of 186 accepted · 186 imported, not reviewed") |
| How far is each area's review? Who signs off Baggage? | `list(kind="area")`, `describe("Baggage")` | Each area's line with its owner, reviewer and review; `owner=` narrows to what someone owns or reviews. `describe` of an area name gives its card: stewards, sub-areas, counts, links within, out and in, and `review` (counts by grade, who accepted it and when) |
| What does the baggage manager approve? | `list(kind="action", approver="Baggage operations manager")` | The actions whose `approvals:` name them, as People counts them |
| Make Priya Baggage's reviewer | `propose_patch(set_area_steward)` | `{area, owner, reviewer}`, names only; written, or queued for a person |
| Which guardrails in Baggage has nobody accepted? | `list(kind="guardrail", area="Baggage", grade="not_accepted")` | One line each, 50 a page, the same set the page's Layers shows |
| Find the stand allocation rules | `search("stand allocation", kind="guardrail", area="Airside")` | The hits, with the total and the call for the next page |
| Where is reclaim? Who looks after passenger services? | `search("reclaim", kind="area")`, `search("passenger services", kind="owner")` | Areas and sub-areas, field sets and owners are hits too; each says the call that opens it (`next`): `summary(area="Baggage / Arrival and reclaim")`, `describe("audit")`, `list(kind="metric", owner="Head of passenger services")` |
| What words do people use for a Bag? Which words in Baggage has nobody accepted? | `list(kind="word", about="Bag")`, `list(kind="word", area="Baggage", grade="not_accepted")` | One line per word and meaning: what it means, its grade, its description, and "TWO MEANINGS: also …" on a word with two; the Words screen's rows |
| Which modelled metrics are in Passengers? | `list(kind="metric", area="Passengers", basis="modelled")` | The metrics the Logic filters show; `grain="hour"`, `owner=` and `grade=` narrow too, and `area="none"` gives what counts no entity (a model's or a tool's output) |
| What does security_queue_within_target count? | `describe("security_queue_within_target")` | `counts`: the entities it counts; `areas`: theirs; its recipe, basis, grain, owner, caveats and grade: the metric's page |
| What touches Flight? (a hub) | `neighbors("Flight")`, `describe("Flight")` | The nearest ring, most linked first, and counts per area; fields in full, 30 links a page |
| Here is the Baggage draft, 300 files | `propose_bundle(files, reason)` | One proposal on its own `imports/<id>` branch, checked as one, waiting for a person |
| Is gross_revenue still the number to use? | `describe("gross_revenue")` | "RETIRED on 3 Nov 2026. Use net_revenue." first, then why, then the old definition for reading old reports; `summary` counts retired definitions without showing them, and `search` and `list` put them last, marked |
| We replaced gross_revenue with net_revenue on 3 Nov | `propose_patch(set_retired)` | `{kind, name, since, use, why}`; written, or queued for a person. Never on a guardrail |
| What is private here? | any tool with `include_private: true` | Everything, each private definition tagged; without it, private definitions are left out and counted ([Private definitions](#private-definitions)). stdio and the agent token may ask; an OAuth connection once a person allows it |
| Keep Client out of what agents read | `propose_patch(set_private)` | `{kind, name, on: true}`; `on: false` always waits for a person |
| Note that Gate is table ZGATE in the ERP | `propose_patch(set_extra)` | `{kind, name, key, value}`: a plain value no check reads, kept, returned by `describe` as `extra` and carried by both exports |
| Turn a preview on for this space | `propose_patch(set_preview)` | `{name, on}`; always waits for a person, since older copies stop reading a space with a preview on. `lorefile preview list` says which this copy has |
| Set when a person looks at something again | `propose_patch(set_review_by)` | `{kind, name, decision?, field?, link?, review_by}` (preview `review-by`); an empty date takes it out; an agent's always waits for a person. Experimental |

**Levels.** Every tool says its level in `tools/list` (`_meta: {"lorefile/level": "stable"}`), and an experimental one starts its description with "[experimental]". Stable in every 0.4.x release ([STABILITY.md](STABILITY.md)): `spaces`, `summary`, `search`, `list`, `describe`, `constraints_for`, `validate`, `where_is`, `match_file`, `learn_file` and `propose_patch`, with `propose_patch`'s ops (0.4.0 adds three: `set_retired`, `set_extra` and `set_preview`). Experimental: `query`, `tables`, `instances`, `neighbors`, `path`, `propose_change`, `propose_bundle`, `learn_run` and the `ontology://` resources. What 0.3.6 added inside stable tools is stable from 0.4.0: `summary`'s `task` and `max_words`, `where_is`'s `url`, the ops `add_site_page`, `add_site_note` and `set_approval`, and `add_source`'s `pages` and `notes`. Every argument, and every op with its fields, is listed with its level in [`stability/mcp.txt`](stability/mcp.txt), and since 0.4.34 the experimental keys a save's answer adds (`stops_more`, `as_yaml`, and since 0.4.35 `parent_says` and `see_also`, which `learn_file` and `learn_schema` carry too). A check answer that read a preview's keys names the previews in `previews` (absent when none).

**In a large space** (over 150 entities) `summary` is a map of a fixed size instead of the full text, and no answer is longer than about 24 KB (6,000 tokens). One that stops early never cuts silently: it ends with what was left out and the exact call for the rest.

```
list(kind="guardrail", area="Baggage", limit=5)
guardrails · area Baggage: 87 in all, 1–5 shown

- AP-00020 [block] on FlightTag: FlightTag needs room · owner Femi Tanaka
…
… 82 more not shown. Next: list(kind="guardrail", area="Baggage", limit=5, offset=5)
```

`describe`, `neighbors`, `constraints_for`, `instances` and `query` take `offset` for the next page; `search` takes the same filters as `list` (`kind`, `area`, `owner`, `grade`, `severity`; its `kind` also takes `area`, `field_set` and `owner`; `list` also takes `coverage`, `approver`, and for metrics `basis` and `grain`); a wrong name gets the eight nearest names, not the whole list. On a 2,000-entity space an agent walks summary → area → list → describe in about 12,600 tokens. Small spaces, the shipped examples among them, answer exactly as before. The names in these examples come from a synthetic test space.

## Standards: Ossie, OWL, SKOS, SHACL

The YAML is Lorefile's own format, because agents write it, people read it and git diffs it. It also speaks the two families of standards the industry uses, both ways, so a company starts from what it already has and nothing is locked in. [docs/standards-explained.md](docs/standards-explained.md) explains all of this with one order, start to finish.

**Every thing has an IRI**, a standard identity written like a web address. Without you doing anything it is the space's namespace plus the name (`https://lorefile.dev/ns/lumen-ecommerce#Order`); set `namespace:` in `ontology.yaml` to use your own. To say "our Order is schema.org's Order", write `iri: schema:Order` on the entity; fields, links, glossary words, guardrails and actions take `iri:` too, and so (format 5) do metrics, functions, sources, areas, sub-areas and field sets, so a renamed area keeps its identity in both exports. Common prefixes (`schema`, `owl`, `skos`, `foaf` …) are built in, and `prefixes:` in `ontology.yaml` adds yours. The compiler resolves every IRI and refuses one IRI on two things (E016) and a prefix nobody declared (E017); fields of different entities may share one, which is how `schema:name` is reused. `describe` shows each IRI; the summary names the namespace.

**Apache Ossie** is the semantic-layer world: Snowflake, dbt, Cube, Atlan, DataHub, Collibra and NVIDIA's Auto Ontology read and write it.

```bash
lorefile export --ossie --dir spaces/brand-one --out ossie/
lorefile import --from-ossie sales.semantic_model.yaml --ontology sales.ontology.yaml --mapping sales.mapping.yaml --into spaces/sales --report
```

Entities with a table become datasets, fields become fields, metrics become SQL, links with key columns become joins, every entity becomes a concept carrying its IRI, and each link's sentence becomes a verbalization. Guardrails, actions, functions, sources, owners and anything else Ossie has no word for ride in a `lorefile` extension that Ossie readers must keep, so an export imported back is identical. A space built on others (`uses:`) exports flat: its packs' definitions come out as its own, under `uses/pack-<name>/` (or `uses/space-<folder>/`) paths, without the variants its params rule out, and comes back as one flat space that means the same. Ossie's own validator accepts the exports of the examples; the packs' exports have no datasets, because their entities come from MCP tools, and the export says so. A word for a field (`means: Client.onboarding_contact`) goes out as `ai_context: { synonyms: [...] }` on that field and comes back in as a word for it (0.4.21); it never joins the dataset's own synonyms.

**OWL, SKOS and SHACL** are the W3C's ontology world: Protégé, GraphDB, Stardog, TopBraid and LinkML read them, and so does any company's existing ontology file.

```bash
lorefile export --rdf --dir spaces/brand-one --out brand-one.ttl          # or --format jsonld | ntriples | rdfxml
lorefile import --from-rdf acme-business.owl --into spaces/acme --report
lorefile import --from-rdf schemaorg.ttl --only schema:Order,schema:Product --depth 1 --into spaces/shop
```

| You can export and import | As |
|---|---|
| The space | an `owl:Ontology`, with its namespace and prefixes |
| Entities | OWL classes with a label and a comment; glossary words as `skos:altLabel` |
| Fields | OWL datatype properties with an XSD type; words for a field as `skos:altLabel` on it (0.4.21) |
| Links | OWL object properties with the sentence as their comment, functional when many-to-one |
| How each entity uses its fields and links | one SHACL shape per entity: name, order, datatype, required (`sh:minCount 1`), allowed values (`sh:in`), at most one |
| Guardrails | SHACL shapes with severity and message. Simple rules (allowed values, required, a number range) are real SHACL checks; every rule also travels as its CEL text in `lorefile:cel`. A guardrail on an action is a condition for that one step, so it is exported switched off (`sh:deactivated`) and a SHACL tool does not flag every delivered order for a cancel rule; one on an entity or a link is true of the thing at any time, so it stays on. Each names the actions whose check runs it (`lorefile:action`, the same list as `checked_by`; an action that skips it is left out) |
| Actions, metrics, functions, sources, owners, data bindings | a small `lorefile:` vocabulary in the same graph: other tools store it, Lorefile reads it back |
| Grades (`trust.yaml`) | `lorefile:trust lorefile:Checked` (or `Accepted`, `Proposed`) on the graded thing, `lorefile:bindingTrust` on an entity for its data binding, and a record that is also a PROV-O `prov:Activity`: `prov:wasAssociatedWith` the person or agent, `prov:endedAtTime`, `prov:used` the thing and the source it was checked against, the note as `rdfs:comment`. In Ossie the whole of `trust.yaml` rides in the `lorefile` extension, and a proposed metric or dataset also says "Unverified: …" in `ai_context.instructions`, where other tools' AI reads it |
| Kinds, area colours, `distinct:` pairs (format 2) | a kind is `rdfs:subClassOf` its parent with its own SHACL shape and `lorefile:where`; an area's colour is `lorefile:color` on its `skos:ConceptScheme`; each pair a person marked distinct is a `lorefile:Distinct` record, restored with `--keep-grades`. A graph that uses any of these says `lorefile:formatVersion 2`, which 0.1.0 does not read. `people.yaml` stays behind: who is who in a team is not part of the ontology |
| Sub-areas, field sets, samples, skips, an area's owner and reviewer (format 3) | an entity in a sub-area is `skos:inScheme` its top area's scheme, which carries the sub-areas as written (`lorefile:areas`); an area's owner and reviewer are `lorefile:owner` and `lorefile:reviewer` on its scheme; a field set is a `lorefile:FieldSet`, and each entity that includes one lists the set's fields in its own shape, marked `lorefile:fieldSet`, with `lorefile:includes` so the import writes `includes:` again instead of copies; `sample:` is `lorefile:sample` beside `lorefile:source`; an action's `skips:`, each with its reason, ride in its `lorefile:definition`, and the guardrail's `lorefile:action` leaves that action out. A graph that uses any of these says `lorefile:formatVersion 3`, which 0.2.0 does not read. Ossie has no word for any of them, so they ride in the `lorefile` extension: another tool sees each entity with its fields in full, and nothing of the rest |

Coming in from another tool's file, classes become entities, datatype properties fields, object properties links, `owl:hasKey` the key, `skos:altLabel` glossary words, and SHACL property shapes guardrails (`sh:minCount`, `sh:in`, ranges, lengths and patterns become CEL). A class hierarchy (`rdfs:subClassOf`) becomes `extends`, with the parents brought along ([Kinds of entities](#kinds-of-entities)); `--no-parents` makes it a tag instead. Statements that exist only for reasoning engines are counted and dropped, and SHACL that has no CEL form (SPARQL, `sh:or` …) is listed for a person. `--report` says what was guessed, dropped or kept. Like every import, nothing is written unless the result compiles, and no existing file is overwritten. Lorefile has no reasoner and no triple store: the Turtle is just a file.

An import starts with every definition ungraded, whatever grades the file claims: a grade is a statement by this team about this copy. The report says how many arrived with a grade, and how many claims it could not read. An object in the file that asks to be written as `trust.yaml` is never written there. `--keep-grades` brings back the grades of a team's own export where each still matches its definition, and lists the ones dropped.

## Your space as notes (Markdown)

**Experimental in 0.4.2.** Many people keep their notes in a Markdown app such as Obsidian. Lorefile can write a space there as one note per entity, action, word and website, linked with `[[links]]` so the app's graph view shows how they connect. When you fix a description in the notes app, the fix comes back as one proposal, and the agents learn it only after you accept it.

```bash
lorefile export --markdown --out ~/vault/Lorefile --dir spaces/sam-consulting
lorefile import --from-markdown ~/vault/Lorefile --into spaces/sam-consulting
```

Sam, a solo consultant, rewrites Project's description in the notes app and types "- job" under "Also called":

```
$ lorefile import --from-markdown ~/vault/Lorefile --into spaces/sam-consulting
read 7 notes in /home/sam/vault/Lorefile (6 unchanged, 1 edited)
  ~ described Project
  + added the word "job" for Project
✓ checked as one with spaces/sam-consulting: 0 new errors · 0 new warnings
Queued as one proposal, p-20261205-101500-3 (2 files) …
```

Nothing in the space changed. Sam opens the page, reads the proposal under Agents › To review, and clicks Accept. Then `lorefile export --markdown` again refreshes the notes.

One entity note, in full:

```markdown
---
lorefile:
  kind: entity
  name: Project
  space: sam-consulting
  hash: "3f9a1c0b7d2e"
  area: Delivery
  base:
    - description 5b1e09aa
    - field project_id 0c2d4e6f
    - field status 91bc22aa
    - field budget 6a0c11d2
    - link for_client 7a61f0d3
    - link billed_to e3b0c442
tags: [clients]
---

# Project

A piece of work with a start and an end.

## A space in one file

**Experimental in 0.4.8.** To give a space to someone, move it to another computer or keep a copy, you used to zip the folder. That folder also holds who may sign in (`.lorefile/`), its git data, and your private definitions. Now one command writes what makes the space, and nothing else:

```
$ lorefile export --dir spaces/acme-shop --to acme.tar
Wrote acme.tar: 14 YAML files, 3 proposals, 220 past changes.
Left out, private: 2 files under private/. Add --include-private to write them.
A past change may still name something deleted from private/ since: nothing here remembers that name, so it can't be masked.

$ lorefile import --from acme.tar --into spaces/acme
Loaded acme-shop into spaces/acme: 14 YAML files, 3 proposals waiting, 220 past changes to read.
Nobody here has approved these definitions yet: the grades and the people list in the file were not loaded (--keep-grades, only for your own export).
```

| | In the file | When it is loaded |
|---|---|---|
| YAML files | as written, comments too | checked together as one change; a space with an error is not loaded |
| Who accepted a decision (`accepted_on`, `approved_by` …) | yes | only with `--keep-grades`: the decision stays, with who it says decided, and those lines are taken out |
| Grades and `people.yaml` | yes | only with `--keep-grades`, for your own export |
| Proposals still waiting | what each would do, why, and who sent it | wait again, as an agent's, for a person here to accept |
| Past changes | when, who, one sentence, file names | a list to read: History › Before this copy |
| Private definitions | only with `--include-private` | as they were |
| Rows (`data/`), sign-in, tokens, git data | never | never |

- **Writing.** `acme.tar` is always a new file, outside any space's folder. With `--include-private`, on a Mac or Linux, only your user on this computer can open it; on Windows, whoever may read the folder it is in can. The files under `private/` stay out, and so does a waiting proposal that touches or would add a private definition. A private name in a description or a comment reads `(private)`. A definition marked `private: true` inside a shared file stops the export and names the file: move it to `private/`, or ask for everything with `--include-private`. A space with errors, or in an older format, is not written.
- **What can't be recognised.** When a definition was deleted from `private/`, nothing here remembers its name, so an old change's sentence may still say it. The export tells you so whenever the space has a `private/` folder.
- **Loading** goes into a new or empty folder only. A file that was cut short by a copy or a download is refused, never loaded in part. The file may come from a stranger, so nothing is unpacked: a link, a path with `..`, a hidden name, or any file Lorefile doesn't write refuses the whole file, and so does one past the limits (256 MB, 20,000 files, 500 proposals, 10,000 past changes). A refused file leaves nothing behind.
- **History.** The loaded space starts a history of its own, with one change ("Loaded acme-shop from acme.tar"), and Undo works from there. When the folder you load into lies directly in a repository of yours, that change goes into that repository instead, and the command says so. The older changes are only a list: they can't be undone, and they prove nothing, since whoever wrote the file could type them. To hand over the real history, share the space's git address ([step 11](#11-keep-the-history-and-share-it)).
- **Into an app's own store**, load the file into a folder, then `Space::load(folder)?.copy_to(store, &Decider::person("Sam"))`. The list of past changes goes along when the store keeps one (`StateStore::put_earlier`).

**What is not in the file**, even with `--include-private`. If `acme.tar` is your backup, keep the folder itself too: a copy of the whole folder has all of this, the sign-in included, so keep that copy to yourself.

- **A draft nobody published.** It is on its own branch, not in the space's files. The export says whose it is: publish it first if it belongs in the file.
- **What was decided about proposals:** the accepted ones and those set aside, the approvals a waiting one has so far, and the steps of the run it came from. The `people.yaml` part of a waiting import stays behind too.
- **The activity log:** who reviewed what and when, and the review dates worked out from it.
- **The real history:** older versions to undo to, branches, the Share address. Of the past changes, the newest 10,000 that touched the space's YAML are listed, each with its author and the first 300 characters of its sentence, not who accepted it.
- **Anything that is not the space's YAML:** rows, sign-in files and tokens, a `README.md`, a `.gitignore`, a YAML file with nothing in it.
- **Another space this one uses** (`uses: {space: base}`). Load that one beside it first.

The export also says when it leaves out a waiting proposal that no longer fits the space.

For other tools, use the standards above: Apache Ossie (`--ossie`) and RDF (`--rdf`).

## Fields

- **project_id** (string, key): Internal id, e.g. P-001
- **status** (enum: open, done)
- **budget** (number, USD): Agreed budget

## Links

- **for_client** → [[Client]] (many-to-one): Who pays for it
- **billed_to** → [[Account]] (many-to-one)

## Also called

- [[gig (word)|gig]]

## Rules

- PER-001 Invoices go to active projects only (block)
- PER-002 A client with unpaid invoices takes no new project (block, on the link for_client)

## Actions

- [[close_project (action)|close_project]]
```

Lorefile's own keys sit under one `lorefile:` map, so they never meet a key of yours. Every other key in the front matter is yours (`tags: [clients]` above, the `aliases:` and properties a notes app adds): export keeps each one as you wrote it when it writes the note again, and import never reads them.

| Key under `lorefile:` | On | What it says |
|---|---|---|
| `kind` | every note | `entity`, `action`, `word`, `site` or `index`. The `lorefile:` map is the marker: a `.md` file without it is yours, and Lorefile never reads it, writes over it or deletes it |
| `name` | every note | the exact name of what the note is about |
| `space` | every note | the space's name |
| `hash` | every note | a short hash of the body as written, so export can tell whether you edited the note |
| `area` | an entity in an area | its area |
| `in` | a word with a scope | where the word means this |
| `private` | a private definition | `true`, only in an export with `--include-private` |
| `base` | an entity | a short hash of each description as it was written, so an old note never undoes a newer edit made on the page |

A note's "Rules" lists what `lorefile rules` lists for the same name: an entity's own rules, its parents' and its links' (each saying where it sits, `on the link for_client`), then a count of the rules on the actions that take it; an action's, every rule its check runs.

**File names.** An entity's note is `entities/Project.md`; the others carry their kind: `actions/close_project (action).md`, `words/gig (word).md`, `sites/client_portal (site).md`, and the index `sam-consulting (lorefile).md` at the top. Characters a disk can't hold become `-`. No two notes share a name, compared without case: a clash gets a number (`Order 2.md`), and so does a name a note of your own already has. A note is found by its front matter, never by its file name, so you can rename it or move it to another folder; export updates it where it is, and links follow its new name.

**What import reads.** Import reads five kinds of edit, all on entity notes:

- The text between the title and the first heading (or rule line) is the entity's description: change it, and that is its new description.
- Changed words after a field are that field's new description.
- Changed words after a link are that link's new description.
- A new line under "Also called" is a new word for the entity.
- A new line under "Links" (`- **paid_by** → [[Account]]`) is a new link; it is many-to-one unless the line says otherwise in brackets.

A description is proposed only when you changed it and the space did not. If both changed since the note was written, import skips it and says so: export again, then make the edit again. Text that looks like a secret (a token, a key, a password, with or without punctuation stuck to it) is never kept. Import never removes a description: emptied in a note, it is skipped with a sentence. The proposal names your notes folder by its own name (`Imported from notes (Lorefile): …`), never by its full path. One import takes at most 100 changes, and the same changes already waiting are not queued twice.

**What import ignores.** Each note with edits import does not read gets one line (add `--report` to list them):

| Ignored | Why |
|---|---|
| A removed line, or a deleted note | Import never removes a field, a link, a word or a definition. |
| A changed title, file name or `name:` | Import never renames. A note is matched by `name:` in its front matter; a name the space does not have is skipped. |
| A new field line, or a changed field name or type | Import never adds or retypes a field. Add fields on the page or in the YAML. |
| A changed target or cardinality on a link that exists | Import never moves a link. |
| Edits under "Linked from", "Kind of", "Rules" or "Actions" | Those lines are views of other definitions. Edit the definition they show. |
| Any edit to an action, word, website or index note | Those notes are read-only in this release. |
| A changed word under "Also called" (other than a new one) | Import adds words; it never changes or removes one. |
| An edited description that still shows `(private)` | The note shows `(private)` where the space's text names a private definition, and can't say which name stood there, so writing it back would put `(private)` over the name. Leave those words as they are, export with `--include-private` to edit them, or edit on the page. A `(private)` you never changed is no edit. |
| Text of your own: a heading of your own and everything under it (until the next of Lorefile's headings), a rule line, a line inside a section that isn't one of its bullets | It stays in your note. It is never sent to the space. A heading of yours ends the section above it, wherever it is: above "## Fields", between two sections, or at the end. It may start with `#` or be underlined with `===` or `---`; a rule line (`---`, `***`) ends it the same way, and so does a line of your own inside a section (`**My notes**`, `My notes:`): the bullets after it are yours. |
| Any front-matter key | Your own keys are kept and never read. Lorefile's `lorefile:` map says which definition a note is about; it is never an instruction either: changing its `private:` or `area:` changes nothing. |
| A note with no `lorefile:` map | It is yours. Import never reads it and export never touches it. |
| A new note you made by hand with a `lorefile:` map for a name the space does not have | Notes never add an entity, an action, a word or a website by themselves. |

**Private definitions.** Export leaves them out and counts them, as the other exports do; `--include-private` writes them with `private: true`, and then the folder holds private text, so keep it out of anything you share or sync. Without `--include-private`, a description that names a private definition shows `(private)` in its place, and the index note says so: leave those words as they are (the table above says why). Import reads notes against the space as the public sees it, so a note about a private definition is treated like a note about a name that does not exist. A definition kept under `private/` is never changed from a note, with or without the flag: a proposal's branch is part of the history, and `private/` never is. Edit it on the page or in its YAML.

**Lorefile never deletes or writes over your notes.** Export writes over a note only when nobody edited it, or when your edits are in the space already, and then it keeps every front-matter key of yours. A note you edited stays as you left it, and export names it; a note whose definition is gone is listed and left alone. Export refuses a folder inside the space (`--out` is yours, and Share pushes the space's folder), and never writes through a symbolic link. A note holds the space's text as it is written, so a space someone else made can put Markdown or HTML (a remote image, say) into your notes app. Notes for metrics, functions, field sets, guardrails, other sources and rows, and editing an action's, a word's or a website's description from a note, are not in this release.

**From Rust** (0.4.4, experimental, no Cargo feature needed): an app that embeds the library writes and reads the same notes in its own process, without shipping the program or starting it ([Use it from Rust](#use-it-from-rust)). A small shop's assistant app offers "Show my lore in Obsidian":

```rust
use lorefile::{Decider, Import, MarkdownOptions, Space};

let space = Space::load("spaces/shop")?;
let done = space.export_markdown("vault/Lore", &MarkdownOptions::new())?;   // done.written, .unchanged, .kept, .left_out
// the owner edits two notes in Obsidian; the app sees the folder change
let queued = space.import_markdown("vault/Lore", &Import::by("Sam").app("assistant"))?;   // one proposal
let waiting = space.proposals()?.into_iter().find(|w| w.id == queued.id).unwrap();
space.accept(&waiting, &Decider::person("Sam").app("assistant"))?;   // accepted whole, in the app
```

```
Lore in your notes
  Folder: vault/Lore   19 notes   last written 2 min ago   [Write again]
  You edited 2 notes  ->  1 proposal waiting            [Review]
```

The notes are the program's, byte for byte, and so are the rules: a note the person edited is never written over (`Exported::kept`), nothing is deleted, a folder inside the space is refused, an import is one proposal of at most 100 changes, and the same changes already waiting are not queued twice (the answer is the proposal that waits). Each refusal is `Error::Refused` with the program's sentence; "Nothing to propose" is one too, followed by each edit that was not read. `markdown_notes` gives the same notes as data (each one's path and text) and writes nothing, for an app or a plugin that stores them itself. Private definitions follow `include_private()`, as every library answer does: without it they get no note (counted in `Exported::left_out`). The import is the person's own edits (`Sam via library (assistant)`), graded as a person's; `Queued::changes` lists what it carries and `Queued::not_read` what it left. On a folder with its own history it waits on `imports/<id>`, and opening that branch runs the folder's `reference-transaction` and `post-index-change` hooks, as `lorefile import` does. Paths come back relative to the notes folder, so your app's logs never say where the vault is. Each call reads the space's folder again, so the notes are the files on disk now.

## Reference

## The file format

```
ontology/
├── ontology.yaml          # name, version, format, areas (and their sub-areas); optional namespace, prefixes, checked_with, preview
├── glossary.yaml          # "vendor" means Supplier (or glossary/<area>.yaml: any file with `terms:`)
├── sources/*.yaml         # connections: csv, parquet, duckdb, postgres, s3 read here; snowflake/… declared; mcp points at another MCP server; from_user is a file a person gives the agent
├── types/**/*.yaml        # one entity per file (`entity:`), or an `entities:` list
├── fields/*.yaml          # field sets: fields many entities include
├── relationships/*.yaml   # relationships with their own properties / edge tables
├── constraints/**/*.yaml  # rules, grouped however you like
├── actions/**/*.yaml      # what agents may do, which rules are checked, who approves
├── logic/*.yaml           # metrics and functions
├── people.yaml            # other spellings, teams, who left; written by Lorefile only
├── trust.yaml             # who stands behind each definition; written by Lorefile only
└── data/*.csv|*.parquet   # optional local rows for csv / parquet sources: reference rows, samples
```

Files are classified by their top key, not their folder (a file whose top key is `entity:` or `entities:` holds entities, wherever it sits), so organise them however suits your team. Two files can't have names that differ only in capitals or in how an accent is written (`constraints/rules.yaml` and `Constraints/Rules.yaml`): some computers take the two for one, so Lorefile refuses a change that would bring the second. A space that has two already still opens. The folders kept their names in format 5: `lorefile migrate` moves no file, and new spaces still keep their entities under `types/`. For a space of hundreds of entities, [the layout for a large space](#the-layout-for-a-large-space) keeps each change to one small file.

### The format number

A space says which format it is written in, in `ontology.yaml` (`format: 5`), and a Lorefile that reads an older format refuses a newer space in words instead of misreading it.

**The format changes only when the first non-zero part of the version does**: 0.3 to 0.4, and later 1.0 to 2.0, the part semver treats as breaking, so npm `^0.3` and Cargo `0.3` never bring in a new format by themselves. 0.3.x is format 4. **Format 5 in every 0.4.x release.** Lorefile 0.4.0 reads and writes format 5, and no 0.4.x release adds a key, a value word, a kind of file or a rule function to it, except as a [preview](#previews) a space turns on by name, or under [`extra:`](#extra-values-no-check-reads), which no check reads. [STABILITY.md](STABILITY.md) says what is stable for every 0.4.x release, what is experimental and what is internal. [`stability/format-5.txt`](stability/format-5.txt) lists every key, every closed set of words the code checks a value against, every kind of file and every rule function of format 5, generated from the code: a test fails if the two ever differ, and CI fails if a released list is edited. Format 4 stays written down in [`stability/format-4.txt`](stability/format-4.txt). A field's `type` and a source's `kind` are read as written, with no closed list. `lorefile --version` says the format it writes:

```
$ lorefile --version
lorefile 0.4.19 (file format 5; history: built-in; previews: extend@1, review-by@1, origin-policy@1)
```

**An older space** (format 4 or less, or no number at all) is read in memory as it would be in format 5 and its own definitions are checked exactly as 0.3.x checked them: an unchanged space gives the same verdicts. Two things reach it before the move. A pack it uses is the release's, so it gets the pack's 0.4.0 definitions at once, approvals chosen by input among them (a check may then answer unknown until the row carries the field the choice reads; W156 names each such action until the space moves, and the CHANGELOG lists the fields). And a `sensitivity` word 0.3.x couldn't read is read as `restricted`, so its values are masked from the first read. Lorefile saves nothing to it until a person moves it with `lorefile migrate` ([below](#moving-a-space-to-format-5)): `validate` says so with W157, and every save (the page, an agent's proposal, `trust accept`, an import into it) is refused with the same sentence. `serve` and `mcp` never move a space by themselves.

```
$ lorefile validate --dir spaces/shop
warn  W157: This space is format 1. Lorefile 0.4.19 reads it as it would be in format 5 and will not save to it. Run `lorefile migrate --dry-run` to see the changes, then `lorefile migrate` to write them as one commit. [ontology.yaml]
✓ valid · 12 types · 13 relationships · 25 rules · 5 actions · 6 sources · 0 errors · 1 warnings
```

**Lorefile 0.3.x refuses a format 5 space** in one sentence (E019), on every path: "This space needs a newer Lorefile (format 5); this is Lorefile 0.3.6, which reads format 4. Upgrade with `npx lorefile@latest` or `cargo install lorefile`." Upgrade every copy that reads a space before you move it.

**A format 5 file takes only format 5's words.** A format 4 spelling in it (`type:` naming an entity, `types:`, `domain:`, `domains:`, an area's `types:`, `requires_approval_from:`) is one sentence naming the new word, never an alias:

```
error E039: types/order.yaml: `type:` is format 4's spelling. Format 5 writes `entity:`. [types/order.yaml]
```

A link's `cardinality` (one-to-one, one-to-many, many-to-one, many-to-many) and a field's `sensitivity` (public, internal, restricted, personal) take only their words, so `sensitivity: persnal` is an error (E042) instead of a value nobody masks. A key Lorefile doesn't read beside `divide_by` in a conversion, or in a param, is refused like any unknown key (E001); a format 4 space read by 0.4.0 keeps W165's warning for it.

| `format:` | Needed when the space uses | Read by |
|---|---|---|
| none or 1 | nothing below | every Lorefile (0.4.x reads it in memory and saves nothing to it until it is moved) |
| 2 | kinds (`extends`, `where`), `distinct:`, area colours, `people.yaml` | 0.2.0 and later |
| 3 | sub-areas (`domain: Top / Sub`; `area:` in format 5), field sets (`fields/`, `includes:`), `sample:` beside `source:`, metrics and functions in one logic file, an action's `skips:`, an area's `owner` or `reviewer` | 0.3.0 and later |
| 4 | `uses:` and `params:` ([Spaces](#spaces-one-server-many-ontologies)), `forbidden:` and a field's `sensitivity` ([An entity](#an-entity)), a word's `in:`, a metric's `time`, structured `grain`, `must_fix`, `window`, `unit`, `events`, `cohort`, `as_of`, `settles_after`, `refreshed`, `derived`, `combines`, a variant's `name` and the new basis words ([A metric](#a-metric)), `time_zone:` ([A rule](#a-rule)), a link's `via:` ([An action](#an-action)), `decided:` and `waivers:` ([Decisions](#decisions-who-decided-when-and-where)), a skip's `by`, `at` and `source`, an action's `does:` and an optional, either-or or value input, or one in its long form (`{ type: Order }`) ([An action](#an-action)), a binding's `filter:` and `convert:`, `copies:`, `rows: kinds`, a link's `resolved:`, a composite key, a binding's `key:` written as a list (of one too) and a path inside JSON in its `columns:` ([An entity](#an-entity)), a rule on a field set, a function's `auth:`, `steps:` or several `writes_back`, `overrides:`, a field's `sensitivity` or `decided` in a field set or on a link; in a guardrail's rule, one of Lorefile's own functions (`today()`, `now()`, `rows()`, `days()`, `overlaps()`, `metric()`, `defined()`, `accepted()`) or a shorthand (`count(xs, x, P)`, `exists(xs, x, P)` and `all(xs, x, P)` written as functions, `duration("7d")`), and a `{{…}}` template in its `sql:` ([A rule](#a-rule)) | 0.3.4 and later |
| 5 | every space, in every 0.4.x release: `entity:`, `entities:`, `area:` and `areas:` in place of `type:`, `types:`, `domain:` and `domains:` ([An entity](#an-entity)); an action's `approvals:` list in place of `requires_approval_from` ([An action](#an-action)); a link's `cardinality` and a field's `sensitivity` as fixed words; `retired:` ([Retired definitions](#retired-definitions)); `extra:` ([Extra](#extra-values-no-check-reads)); `preview:` ([Previews](#previews)); `checked_with:` ([Announced changes](#announced-changes)); `iri:` on metrics, functions, sources, areas, sub-areas and field sets ([IRIs](#iris)); grades for entities, links, actions, functions and sources in `trust.yaml`; the basis words `planned` and `calculated` ([A metric](#a-metric)); `run` as a decision's source kind ([Decisions](#decisions-who-decided-when-and-where)); `filled()` and `round()` in a rule ([A rule](#a-rule)); `app(…)` in a rule (0.4.11, [A rule](#a-rule)); a pipe or a backslash inside a part of a composite key written with a backslash before it; plain YAML ([Plain YAML](#plain-yaml)); `may_be_called_by` on an action, honoured with a function's own list ([An action](#an-action)); and `private: true` and the `private/` folder ([Private definitions](#private-definitions)) | 0.4.0 and later |

In 0.x Lorefile raised the number by itself, in the save that brought in the first thing that needed it, and W118 named a hand edit that used a newer key without it. In 0.4.x there is one number: a new space (`lorefile init`, `lorefile new`, the page, an import into a new folder) is written as format 5, and an older space moves only when a person runs `lorefile migrate`. Lorefile 0.2.0 refused a format 3 space, and 0.3.3 a format 4 one, the way 0.3.x refuses format 5 (E019).

### Moving a space to format 5

`lorefile migrate` moves a space to format 5 as one commit. Run the dry run first, in the space: it writes nothing, and it lists what will change, what wants a person afterwards and every check that may answer differently. This is the e-commerce example as 0.3.6 shipped it (no `format:` line, so format 1):

```
$ lorefile migrate --dry-run --dir spaces/shop
Space lumen-ecommerce: format 1 -> 5  (dry run, nothing written)

Renamed                                                         9 files
  ontology.yaml           format: none -> format: 5   ·   domains: -> areas:   ·   types: -> entities:  (4 times)
  types/catalogue.yaml    types: -> entities:   ·   type: -> entity:  (4 times)
  types/customer.yaml     type: -> entity:
  … 6 more (use --all)

Approvals                                                       5 files
  actions/apply_promotion.yaml
      requires_approval_from: Nobody; Marketing is notified when a code passes 90% of its …
   -> approvals:
        - by: Nobody; Marketing is notified when a code passes 90% of its budget
  actions/cancel_order.yaml
      requires_approval_from: Nobody below $1,000; Support Lead above
   -> approvals:
        - by: Nobody below $1,000; Support Lead above
  actions/refund_order.yaml
      requires_approval_from: Support Lead above $500; Risk if the customer is fraud-flagg…
   -> approvals:
        - by: Support Lead above $500; Risk if the customer is fraud-flagged
  … 2 more (use --all)

Wants you afterwards                                            5 lines
  W160  apply_promotion: `by` reads as a sentence. Split it into entries with `when:` so the check can name the one that applies.
  W160  cancel_order: `by` reads as a sentence. Split it into entries with `when:` so the check can name the one that applies.
  W160  refund_order: `by` reads as a sentence. Split it into entries with `when:` so the check can name the one that applies.
  W160  reroute_shipment: `by` reads as a sentence. Split it into entries with `when:` so the check can name the one that applies.
  W160  restock: `by` reads as a sentence. Split it into entries with `when:` so the check can name the one that applies.

14 files would change. The result compiles: 0 errors, 0 warnings.
This space has no history: the files it changes are copied to .lorefile/migrate-backup/ first.
Run without --dry-run to write it as one commit, "Migrate to format 5".
Lorefile 0.3.x will not read this space afterwards (E019).
```

Then run it. In a space with its own history it is one commit, which History's Undo takes back:

```
$ lorefile migrate --dir spaces/shop
Moved lumen-ecommerce to format 5: 14 files written. Committed as d6b2c3c ("Migrate to format 5"); History's Undo takes it back.
```

- **What it writes.** The renames and the approvals above, word for word: `type:` becomes `entity:` and `domain:` becomes `area:` on an entity, `types:` becomes `entities:` in a list file and in an area, `domains:` becomes `areas:`, and `requires_approval_from: X` becomes `approvals: [{ by: X }]`. A `cardinality` or a field's `sensitivity` it can read is written as the format's word. A `cardinality` it can't read is kept as `extra.cardinality`, a `sensitivity` it can't read is written `restricted` (which masks more, never less), and a source setting named `private`, `retired`, `iri` or `extra` is renamed `x_<name>`; each of those is listed under "Wants you afterwards". Comments and blank lines stay where they were, and no file moves.
- **Grades survive.** A grade in `trust.yaml` that matched its definition before the move still matches after it: its fingerprint is written again where a renamed key changed it. One that already did not match is left as it is, and W113 still says so.
- **`checked_with:`** is set to the version that ran the move, so the changes the dry run showed you are not warned about again ([Announced changes](#announced-changes)).
- **It says what the dry run said.** After the move it prints what wants you afterwards and every check that may answer differently, so `checked_with:` never marks as seen something you were not shown.
- **A result that doesn't compile is refused**, with nothing written, and the dry run then doesn't offer to write it. A move that stops half way puts back what it already wrote (`ontology.yaml` is written last), so the space stays as it was and the move can run again.
- **A key format 4 kept but never read** (W165, beside `divide_by` or in a param) is taken out and listed under "Wants you afterwards": it did nothing, so the space means the same.
- **`requires_approval_from: Nobody`** becomes the kept word, `approvals: [{ by: nobody }]`: afterwards its check answers that no one approves, where format 4 answered `Nobody`.
- **`none`, `n/a` and `no one`** stay as written unless you pass `--nobody-words`: then each becomes `by: nobody` too, and its check names no approver. The dry run lists them under "Approvers written as none, n/a or no one". Without the flag `validate` warns (W160) and the check names the word as the approver.
- **Proposals waiting for review and people's drafts** hold text in the old spelling, so `migrate` refuses while any wait. Accept or set aside each proposal and publish or discard each draft first, or pass `--leave-waiting`, which sets them aside ("written for format 4; propose it again"; a draft left so can't be published after the move).
- **Uncommitted hand edits** to a file the move changes would go into its commit, so the dry run lists them and the move refuses until they are committed.
- **A space with no history** gets the files it changes copied to `.lorefile/migrate-backup/format-<N>-<date>/` first, and the answer says where.
- **A folder of spaces** moves each space, a base before the spaces built on it, one commit each; `--space <id>` picks one. `--all` lists every file in a dry run instead of the first few of each kind. A space already in format 5 answers "Already format 5. Nothing to do."
- **Going down is a report only.** `--to 4 --dry-run` on a format 5 space lists every key format 5 added that the space uses, which format 4 can't hold. Lorefile never writes an older format.

```
$ lorefile migrate --to 4 --dry-run
Format 4 can't hold what this space uses:
  approvals with `when`     actions/refund_order.yaml   (2 entries)
Lorefile never writes an older format. Use History to go back to before the move.
```

On the page, an older space shows a **Move to format 5** card under Needs you, with the dry run behind **See every change** and the move behind **Move to format 5** (one commit, as `lorefile migrate`); every other screen of that space has a banner pointing there. Proposals waiting for review must be set aside first, and the card has a tick box to do it. After the move, upgrade every copy of Lorefile that reads the space: 0.3.x refuses it (E019).

### Plain YAML

YAML is read by `serde_norway` 0.9.42, a maintained fork of `serde_yaml` that reads every plain value the same way, so nothing a file says reads differently from 0.3.x. [`tests/fixtures/plain-yaml/scalars.yaml`](tests/fixtures/plain-yaml/scalars.yaml) holds the table, and a test holds the parser to it: `true`, `True` and `TRUE` (and the same for false) are true or false, while `yes`, `no`, `on`, `off`, `y` and `n` are text; `~`, `null` and an empty value are null; `0x1F` is 31 and `1e3` is 1000.0; `1_000`, `12:30` and `2026-12-01` are text. Format 5 files are plain YAML: one document per file, with no tags (`!x`), no anchors or aliases (`&a`, `*a`) and no merge keys (`<<:`). A file that isn't gets E043, with its line ("types/order.yaml line 12 uses an anchor (`&base`). Format 5 files are plain YAML: write the value out."). `lorefile migrate` writes an anchor's value out for you, and stops at a tag, a merge key or a second document, naming the line, for you to take out first.

### A source

```yaml
connection: brs
kind: postgres                # csv, parquet, duckdb, postgres, snowflake, bigquery, s3, mcp, api …
description: The baggage reconciliation system. Agents query it with their own access.
owner: Baggage systems team   # optional: a person or a team, as owners are elsewhere
authority: system_of_record   # optional: system_of_record | copy | feed | model_output
sensitivity: restricted       # optional: public | internal | restricted | personal
retention: 90 days            # optional, in words
database: BRS                 # any other setting: names of things, never a secret
password_env: BRS_PASSWORD    # a secret is named by its environment variable, never written
```

A **website** a browser agent opens (0.3.6) is a source with `kind: website` and four settings. They are a source's own settings, not keys of the file format: a Lorefile that doesn't know the kind (0.3.5 and earlier) keeps them and says W138.

```yaml
# sources/social.yaml
connection: social
kind: website
description: The brand's page on a social network.
url: https://social.example
account: Acme Shop            # the name the site shows when signed in; never a login
pages:
  posts:      /acme/posts/*   # `*` is one path segment, `**` any number; no regular expressions
  inbox:      /acme/inbox/*
  publishing: /acme/publishing_tools
notes:
  - The account switcher is the avatar, top right. Check the name before posting.
  - Scheduled posts live under Publishing tools, not the feed.
```

An entity names its page with the binding's `table:` (`source: { connection: social, table: posts, key: post_id }`); `filter:` works as for any binding ("Keep only the rows where author is Acme Shop"). Two accounts on one site are two sources, so `where_is` names one account per entity. A pattern is a path from the `url` (or a full address on the site's own host or a sub-domain of it: a look-alike host is W158 and never matched); everything after `?` or `#` and a trailing `/` are ignored, the host's case too; when two patterns cover an address, the longer fixed start wins. A setting named like a session (`cookie`, `session_id`, `otp` …) is W130 and never shown, and a note that looks like a secret hides the notes from agents (W130); anything else not shaped right is W158. Lorefile never opens, reads or signs in to a site, and holds no login for it.

A **folder of Markdown notes** (0.4.4) is a source with `kind: markdown`: each note is one row, its front matter (between its first two `---` lines) the row's values, as a notes app such as Obsidian keeps them. `path` is the folder: inside the space, or a `--data-dir` folder, fenced as a csv file is, and each note in it by where it really is, so a link in the folder never reads past it. The binding's `table` is the glob of the notes that entity reads (`"*.md"`: one folder, no `**`), and it is needed, as for any file (E012). `key_from` is the source's own setting, so a Lorefile that doesn't know the kind (0.4.3 and earlier) keeps it and says W138.

```yaml
# sources/client_notes.yaml
connection: client_notes
kind: markdown
path: notes/Clients            # inside the space, or a --data-dir folder
sensitivity: internal

# types/client.yaml (part)
source: { connection: client_notes, table: "*.md", key: client }
```

```
notes/Clients/Acme Shop.md
---
client: acme-shop
status: active
rate: 90
next_invoice: 2027-01-01
---
Prefers email. Pays in 14 days.
```

A front-matter key is a column: `columns:` maps it to a field as for csv (else the field's own name, capitals ignored), and its value is typed by the field's declared type, never by YAML's guess, so `code: 007` in a text field is "007"; a key no field reads is kept as text (a list or a nested map as its JSON text). `filter:` and `convert:` apply. The key is the field `key:` names; with `key_from: filename` it is the note's file name without `.md`, as written ("Acme Shop"), and wins over a front-matter value under the key field's name. `key_from` takes no other value: another is not read, and `validate` says so (W167). Two entities can read two sets of notes in one folder, each with its own `table`. The body is not read. `instances`, `where_is` ("kind: markdown, readable here, 12 rows", `path: notes/Clients/*.md`) and checks read these rows, and a task summary can name one; `query`'s SQL does not read notes in this release. A note is skipped and counted, never an error, when it has no front matter, front matter that can't be read or isn't `key: value` lines, no key, a key another note already has, more than 1 MB, is not UTF-8, is a link to a file outside the space, is a `.yaml` or `.yml` file (it holds definitions), or comes past the first 5,000 notes: `where_is` and `instances` say "2 notes skipped: no front matter". `validate` warns (W167) only about the ones that are mistakes, each named with its reason and what to do; a note with no front matter (a README, a note of your own) is never a row and needs nothing. `private:` and `sensitivity:` apply as for csv rows. Lorefile never writes to the notes: `set_row` on such an entity is refused ("rows from notes are read in place; edit the note"), and `export --markdown` (and the library's `Space::export_markdown`) refuses a folder a source of the space reads.

A source that doesn't exist yet says `status: planned` (decided, being built) or `status: proposed` (an idea); absent is `live`. Every binding on it says so: `where_is` answers "This system doesn't exist yet (`tracker` is proposed): …", so an agent never goes looking for rows. Like the four fields above, it needs no new format number. `server` names an MCP source's server as each agent has it configured; `path` names a file source's folder. A password written inside either (`postgres://app:…@db`) is shown masked everywhere (`app:***@db`) and warned about (W130). A file source reads only inside its space's folder: an absolute `path`, a `..` or a link that leads out is not read (W132; `where_is`, `instances` and `query` say why), and nothing outside is let through the SQL door. For data kept elsewhere, the person who runs Lorefile names the folder: `--data-dir <folder>`, repeatable, on any command (`lorefile serve --data-dir /srv/extracts`). It is a flag, not a key in the space, so an agent's proposal can never open it. The four optional fields say who answers for the system, how far its rows are the truth (the system of record, a copy of it, a feed, or a model's output), who may see them, and how long they are kept. A spelling like `System of record` is read as `system_of_record`, and `validate` asks for the format's spelling; another word, or an owner that is not a name, is kept and warned about (W129). Saying or changing them keeps the grades of the bindings and metrics that read the source, as its description does: they change no row. They need no new format number: Lorefile 0.2.0 reads a source with them, as plain settings. The page and `describe` show a setting by its name, with the environment variable its value names (`${SNOWFLAKE_ACCOUNT}`, `$PGHOST`, `password_env: BRS_PASSWORD`), never the value; `where_is` and the SQL `sources` table give an agent the values its query needs (`database: BRS`) and never one that could be a password, token, key or connection string, and `validate` names such a setting (W130). An agent sets the four with `propose_patch` (`add_source` takes them, `set_source_info {connection, owner, authority, sensitivity, retention}` changes them, an empty one removes it, and `set_owner` takes `kind: source`); both ops take `status` too (0.4.14), so an agent marks a system nobody has confirmed `proposed`; the sources sheet has a column for each.

### An entity

```yaml
entity: Supplier
description: A company we buy parts from. Tier 1 is strategic and audited yearly.
properties:
  supplier_id: { type: string, key: true, description: "ERP vendor number" }
  tier:        { type: enum, values: [1, 2, 3] }
  status:      { type: enum, values: [approved, probation, suspended] }
  lead_time_days: integer
relationships:
  located_in: { to: Region, cardinality: many-to-one }
source:
  connection: erp_files
  table: suppliers
  key: supplier_id
owner: Procurement team
```

A field may say who may see its values, `sensitivity: personal` (public, internal, restricted or personal, and in format 5 nothing else: E042), so one column of emails no longer marks a whole source. A personal or restricted value is masked (`•••`, an empty one kept empty) wherever rows are listed: `instances`, the page and the SQL door's views, also when its column comes to the file while the server runs, and for a field that a kind adds or marks (in its parent's rows too), or that is on a link; a JSON column it is read from inside is masked whole. Of two marks on one field (its parent's or a field set's, and its own) the stricter holds, and `validate` says when a kind's closes the field in its parent's rows too (W200). When a file can't be read, the answer names the line, the column and what is wrong, never what the row holds. A check reads the value itself; an export leaves it out of inline rows, and `validate` warns about inline rows that hold one (W152). An entity may list fields it must never carry: `forbidden: [subject, body, snippet]` on a pointer to an email thread. Declaring one is E034, and `check` refuses a row passed with one, before any rule runs (format 4).

**A binding that says more** (format 4). A table rarely holds exactly an entity's rows in the entity's units:

```yaml
entity: Subscription
source:
  connection: billing_export
  table: subscriptions
  key: id
  columns: { subscription_id: id, period_end: current_period_end, plan: metadata.plan }   # a path inside JSON
  filter: { metadata.type: workspace_plan }        # only these rows are the entity's
  convert: { amount: cents, period_end: unix_seconds }
copies:                                            # the same rows elsewhere; `source:` is the record
  - { connection: warehouse, table: stripe_subscriptions, key: id, lag: 1h }
```

- `filter:` keeps the rows whose column (or path inside a JSON column) holds one of the values given; `instances`, `check` and the SQL door read only those, and `where_is` puts it in the agent's query.
- `convert:` turns a column into the field: `cents` (divided by 100), `unix_seconds` or `unix_millis` (a time, or a date for a `date` field), or `{ divide_by: 1000 }` (with no other key beside it: format 5 refuses one, E001). A column written `metadata.plan` is the path `plan` inside the JSON in `metadata`.
- `copies:` are further bindings of the same rows (`authority: copy`, how far behind with `lag:`): `where_is` lists each with its recipe and says the record wins when they disagree, so an analyst reading the warehouse copy and an agent reading the system of record know they read one thing.
- `rows: kinds` on a parent says its rows are its kinds' rows: `instances` and SQL read each kind's, a key is looked up in each kind by that kind's own key, and `check` reads the row as the kind it came from, so the kind's rules run.
- A **composite key**: several fields marked `key: true` (`date` and `location` for a modelling day), and the binding's `key: [date, location]`. A row's key is its key fields' values joined with `|` (`2026-11-01|NYC`), which is how `check` and `instances` look one up; `describe` says so.
- `resolved: elsewhere` on a link says no field here holds the other end's key as a plain value (the pairs are kept in another system, in a JSON field, or matched by name; say where in the link's description): a check never reads its rows as "not linked", W135 and W172 stop asking for `via:`, and `rows(x, "Link")` asks for the rows to be passed.

`validate` refuses a conversion of a field the entity hasn't or one Lorefile doesn't know, a copy on an undeclared source, and `rows: kinds` beside rows of its own (E035), and warns about a copy with no key, a lag that is no span, another authority, `rows:` or `resolved:` in another word (W149).

### Kinds of entities

An entity can be a kind of another. A promo sale is a sale: it has every field, link and guardrail a sale has, plus a few of its own.

```yaml
# types/promo_sale.yaml
entity: PromoSale
extends: Sale
description: A sale made with a promo code.
where: { kind: promo }              # optional: its rows are Sale's rows where kind is promo
properties:
  revenue:    { description: What was paid after the promo. }   # Sale's field, described for promo sales
  promo_code: { type: string, description: The code used. }      # its own
```

- **What it gets.** Sale's fields first, in Sale's order, then its own; Sale's key; Sale's links; the guardrails on Sale; Sale's area. `describe` marks each one `from: Sale`, and the page shows them under "From Sale". The file holds only the kind's own fields: Lorefile never writes the inherited ones back.
- **What it may change.** A field it repeats may get a new description, become required, or allow fewer values. It may not change the field's type or unit, widen its values, or pick another key (E021, E022). A link name Sale already has is E023.
- **Rows.** With `where:` the kind's rows are the parent's rows that match (`instances`, `find`, the DuckDB view `PromoSale` for SQL, and the actions check all follow it). `where` is a map of fields to a value or a list of values, never SQL, and it can't sit beside a `source:` (E024). Without `where`, a kind may have a `source:` of its own (a separate table), or none.
- **Agents.** `validate` takes `kinds: {line: PromoSale}`, and a guardrail that needs a PromoSale refuses a Sale that isn't one ("`promo` needs a PromoSale; L-2 is a Sale whose kind is wholesale"). The summary tells agents never to add a kind's numbers to its parent's: the kind's rows are already among them.
- **Limits.** One parent, at most 6 levels, no loops (E020). `extends` names an entity, not a word from the glossary.
- **The format.** `extends`, `where` and `distinct:` arrived in format 2: **Lorefile 0.1.0 refuses to load a space that uses them** ("unknown field `format`"). Every 0.4.x space is format 5 ([The format number](#the-format-number)), and a space newer than the binary gets one sentence saying to upgrade (E019).

**The same thing said twice.** The compiler warns when two metrics have the same recipe (W115), two entities read the same rows, share most of their fields, or pick overlapping rows of one parent (W116), or one word means two things (W117). A parent and its kind are never flagged. When it is on purpose, say so on the review screen or with These are different on the Home card (or `POST /api/trust {op: distinct}`): Lorefile keeps the pair, who said it and why under `distinct:` in `trust.yaml`, and asks again only if either side changes. When three entities share a core of fields, the summary and the review screen suggest making a parent (the rule of three); the `make_parent` op creates it and makes the three kinds of it.

**From other tools.** RDF and SHACL import turn `rdfs:subClassOf` into `extends` and bring the parents along (up to 6 levels, never `owl:Thing`), so `name` on schema.org's `Thing` reaches `Person`; `--no-parents` keeps the old tags. Export writes `rdfs:subClassOf`, own fields only, and a SHACL shape per kind that points at its parent's (`sh:node`). Ossie's `extends` comes in and goes out the same way. When a file has every column of an entity plus a few more, and that entity already has a kind, `match_file` asks whether the file is another kind of it; `answers.kind_of` on `learn_file` learns it as one, with the file as its rows.

### Modelled so agents can use it

An agent connected over MCP (ChatGPT, Claude) learns how to model from Lorefile itself (0.4.14): from what it reads when it connects, from the descriptions of the tools that write, and from what `propose_patch`, `propose_change` and `propose_bundle` answer the moment it suggests. Nobody has to prompt it. Five shapes matter, and four have a warning that answers when a suggestion misses one:

- **Every entity says how its rows are told apart.** A field with `key: true`, or several together (`date`, `location` and `campaign_id`). Fields and no key, its own or its parent's: W171.
- **Where rows live is a source and a binding**, never text fields (nor `extra:`). A table written in a field called `table_name` is invisible: `where_is` answers "no source". The same table as a binding is what `where_is` answers with, and what an agent queries. A system nobody has confirmed yet is a source with `status: proposed` (`add_source` and `set_source_info` take it). An entity with no binding of its own that keeps `table_name`, `full_table_name`, `source_table`, `schema_name` or `database_name` as text, or two of those and `table`, `dataset`, `dataset_name`, `warehouse`, `warehouse_name`, `connection` and `connection_name` together: W173. One ordinary word alone (a shipment's `warehouse`, a connecting flight's `connection`) is not.
- **Every link says how its rows meet.** Fields named as the other end's key are enough (`client_id` on a Brand, for a Client keyed `client_id`; a daily spend row's `date` and `location`, for a daily revenue table keyed by both). Otherwise `via:` names the field, on either end, that holds the other end's key; the link has its own table; or `resolved: elsewhere` says the pairs are kept where a check can't read them (another system, a JSON field, a match by name), and its description says where. None of these: W172. `add_relationship` takes `via` and `resolved`, and `set_relationship_via {type, relationship, via or resolved}` says it for a link that exists.
- **An open question is a decision with `status: open`** on the definition it is about, so it lands in To settle; never a text field saying "Open: confirm …". **Nothing is made up**: a table, a key or a name nobody gave is left out and asked for that way.
- **A question is a question** (0.4.21). `status: open` is only for a question a person must answer, written ending in "?". A rule for how to record things goes in the description of what it is about (W184 catches "Record …", "Keep …", "Never …" saved as open); why something was chosen is a decision already made, `status: decided`, `by` the person who chose it, never a document, a company or a system (W181). A question an AI raises is `by` the person it works for (W185). An open entry that is really a choice a person made is closed with `set_decision_status`.
- **A description says what it is, in a paragraph** (0.4.24). A description is at most 2,000 characters for every op (an area's 600); a longer one is refused with what to do instead: keep the thread or the document behind a link, and save what was decided as a decision (`add_decision`). A hand-written one over 2,000 is W194, a warning. The server's instructions and `propose_patch`'s description say so before an AI writes one.

Tables that share one set of columns, one per client, brand or region, are one entity (the template, with its key) and each table a kind of it (`extends`) with its own source; `where_is` on a kind gives its table. One table holding every brand, with a column saying which, is one entity with that column in its key. A template doesn't say `rows: kinds` when one brand's tables are the same spend at two levels (state and DMA): its rows would count it twice.

```
BEFORE (an agent's real suggestion; 0.4.13 said nothing)   AFTER (0.4.14: what the thread said, and nothing it didn't)
entity: MarketingTableMapping                              # sources/acme_warehouse.yaml
  warehouse:   string     # "BigQuery"                     connection: acme_warehouse
  schema_name: string     # "MediaSpendDaily"              kind: bigquery
  table_name:  string     # "acme.spend_state"             status: proposed
entity: MediaSpendDaily                                    entity: MediaSpendDaily        # the template
  date, location, campaign_id, spend …  (no key)             date, location, campaign_id: key: true
  defined_by_contract: { to: MarketingDataContract }         decided:
                                                               - statement: Which tables hold each brand's spend, and at which levels?
                                                                 status: open
entity: Client                                             entity: Client
  organization_role_status:                                  decided:
    "Open: confirm whether Acme Agency is …"                   - statement: Is Acme Agency the measured business, or a partner?
                                                                 status: open
                                                           LATER, once the client names a table:
                                                           entity: AcmeShopSpendByState
                                                             extends: MediaSpendDaily
                                                             source: { connection: acme_warehouse, table: acme_shop.spend_by_state }
```

What the agent hears back from `propose_bundle` on the BEFORE files (0.4.13 said `"warnings": 0`):

```
"warnings": 5,
"diagnostics": [ W171 entity `MediaSpendDaily` has fields and no key, so nothing says how one row is told apart from another …,
                 W172 link `MediaSpendDaily.defined_by_contract` joins MediaSpendDaily to MarketingDataContract, but no field says which rows go together …,
                 W173 entity `MarketingTableMapping` keeps `schema_name`, `warehouse` and `table_name` as text. This looks like where data lives: use a source and a binding. …, … ],
"fix_first": "5 warnings above. Fix each one you can from what you were told, never by inventing a table or a name: send the corrected files with propose_bundle again, with `replaces: \"p-…\"`, so the person reviews only the corrected one. Tell the user which you left, and why."
```

- `propose_bundle`'s answer lists the warnings the bundle adds in words (`diagnostics`, the first 20; the rest counted in `more_warnings`), with `fix_first`. Before, it gave a count only. `propose_patch` and `propose_change` list the warnings on what they changed, as before.
- **What is still wrong in what you change** (0.4.15). An agent asked to fix a suggestion that a person already accepted may reword it and leave the key missing: each answer listed only what a change adds, so it heard nothing and said all was well. Now `propose_patch`, `propose_change` and `propose_bundle` also list, apart, the warnings an agent can fix (no key, a link that doesn't say how its rows meet, where data lives in text fields, no description) that were already there in what they touch and are still there (`still_open`, the first 20; the rest counted in `more_still_open`), say it in `note` and `fix_first`, and name in one line the same kind waiting in definitions they didn't touch (`elsewhere`), to fix only if the user asked. What they touch: the definition an op changed, or every definition in a file sent whole. Each warning carries how to fix it (`fix`): the change in the file first, then the op (`set_key`, `set_relationship_via`, `add_source` and `set_source`), and never by making something up: a link no row names is dropped, not given a made-up field.
- **Before it writes, too.** `describe` of an entity or a link, and `where_is` of an entity, carry its warnings still there (`open_warnings`, each with its `fix`), and `summary` ends with one line counting them ("Still wrong in how this space is modelled: 2 entities with no key (W171), 2 links that don't say which rows go together (W172), …") with the first few names. An agent whose client never showed it the connect-time text reads them where it looks. For a caller who may not see private definitions, a warning is said only where the whole space has it too.
- `set_key {type, key: [fields]}` (0.4.15) marks the field or fields whose values together name one row (`key: true` on each, off the others), read in the file's order of the fields; a field from a parent is the parent's to mark, a field set never holds a key, and a binding that names its own key column must name the same fields.
- `replaces: "<id>"` on `propose_bundle` names your own earlier bundle that still waits: the corrected one takes its place, and the earlier one reads "replaced by a newer version from the same chat". Only a bundle sent under the same author name (the same connection or app name), still waiting, and looked at again under the decision lock, so a person's Accept meanwhile is never overwritten; anything else is refused and nothing is queued. The answer never repeats the id it was given.
- The review card says each in plain words ("Media spend daily has no key, so nothing says how one row is told apart from another."), and a source's card says when it doesn't exist yet and when its status changes.
- The checks are kept narrow: W171 is not said where W103 already is (a bound entity), on a kind whose parent has no key either, or on a parent whose rows are its kinds'; W172 not where W135 is, nor on a link of a retired entity; W173 only on an entity with no binding of its own (a bound table about tables, like a sync log, is fine).
- The shipped examples and packs say how each of their links meets: `via:` where a field holds the other end's key (an opportunity's `owner_rep_id`, a deal's `stage`), `resolved: elsewhere` where it doesn't (a bill of materials, a targeting spec, discount codes named by code), and in the supply-chain examples a facility's `region` and an assembly's `facility_id`. No check's answer changes. The `links` sheet carries `via` and `resolved` too.

**What a suggestion leaves out of date or says twice (0.4.18).** Many people's agents write to one space, so an agent looks at what is there and extends it before adding anything, and every answer that saves (`propose_patch`, `propose_change`, `propose_bundle`, `learn_file`, `learn_run`) compares the suggestion with the space as it is. Each finding is a warning in `diagnostics`, with its `fix`:

- **W175**: a row, or a description, keeps an open question as text ("Open: pick the first budget decision", "Open. Meta is a candidate, not a selection.", "TBD: who owns each brand"). It never reaches To settle; it is a `decided:` entry with `status: open` on the row, the entity or the field.
- **W176**: a row lists two columns or more with their types as text ("impressions and reach as INT64, frequency as FLOAT64"). A column a table may have is a field of the entity whose rows have it, even when only some tables have it: a field that is not a key may be empty unless `required: true`.
- **W177**: a new decision beside an open question on the same row or definition, and nothing says it answers it. `supersedes` names the question's `id`, or the day it was asked when it has none (`supersedes: 2026-12-12`); a replaced question leaves To settle. A change that takes a question out of To settle always waits for a person, and its review says which question it answers.
- **W178**: a new decision on a source that isn't live yet, whose description and status stay word for word. `set_source_info` takes `description` and `status` (`planned`: agreed, not set up yet).
- **W179**: one link cited as the proof for three facts or more. A link is proof only for what is in it; a fact from an email cites the email.
- **W180**: a new entity that looks like one already there (the same name, or names that hold each other's words and share fields), or a second link between two entities a link already joins through the same field. A kind and its parent, two entities a link joins, and one whose rows name the other's (an order line's `order_id`) are not asked about.

When one entity relates to another in two roles (the client that signs, the agency that supplies its data), each role is its own field holding the other's key and its own link, never a sentence in a text field; whether a system is agreed or live is said once, on its source.

The answer then says to send the corrected suggestion with `replaces` set to its `queued` id, so the person reviews only that one (`propose_patch`, `propose_change`, `propose_bundle`, `learn_file` and `learn_run` all take it; a newer learn of the same file or run replaces the waiting one by itself). W177 to W180 are questions about what the suggestion means: when they are all it hears, the answer says to look at each, correct what is wrong, leave what is right and say why, and never to change something only to make a question go away; on a corrected one, never to send it round again for those alone. W175 and W176 are also `validate` warnings; W177 to W180 are said only to the agent and on the review, small or large. None of them quotes, names or gives away a private definition, field or decision.

The answer also says what the change fixes of the warnings the space already had (0.4.19), so the agent can tell the user: `"fixes": "Fixes 2 warnings the space had (W175, W176)."` (codes only, never a warning's words). The review says the same to a person, counted after the change: "Fixes your 2 warnings. After this: 0 warnings."

**What its new guardrails stop (0.4.34).** A guardrail on an entity runs before every action that takes that entity, so a rule that a step itself makes true (`verified == true` on a Supplier) stops that very step: `OnboardSupplier`, whose job is to check the papers, can't run on a new supplier. Every answer that saves (`propose_patch`, `propose_change`, `propose_bundle`, `learn_run`) says which actions it stops that went through before, each with the rules that stop it, by id and by what they test (`stops_more`, experimental, only when there is any). It says it as the save takes effect: "now stops" for a save written to main, "Once published, …" for one on a person's branch, "Once accepted, …" for a suggestion. To an AI that doesn't see private definitions, a private guardrail is "a private rule", as a check says it, and a private action isn't there. On a shared base, a new guardrail no action there runs is said to run in each space built on it. It is not a warning: Lorefile can't tell a right gate ("shipping stops an unpaid order") from a wrong one, so it says what happens and the AI decides. The server's instructions say to gate only a later step on that action instead (`applies_to: GoLive`, its rule reading the input: `supplier.verified == true`), or, when the rule holds for every other action, to keep it on the entity and let the one step that makes it true leave it out (`add_skip`, with the reason); and never to move or remove a guardrail it didn't write to let its own step through.

```
BEFORE (0.4.33)        AFTER
"warnings": 0          "warnings": 0,
                       "stops_more": ["OnboardSupplier now stops unless SUP-002 (verified == true) passes."]
```

**JSON is written as YAML (0.4.34).** `propose_change` and `propose_bundle` take a YAML file's whole text. An AI that sends JSON (which YAML reads) gets a YAML file: a new one with its kind first (`entity:`, `action:`, `constraints:`), an existing one with its keys in the order the file had them and new ones after, in the file's own indentation, so the diff is the change and not the whole file twice. The answer says so for each file (`as_yaml`, experimental): "types/supplier.yaml came as JSON; it was written as YAML. Send YAML next time." (a save refused for its errors says it "was read as YAML, and nothing was saved"). YAML is never rewritten: its comments and layout stay as sent. JSON nested deeper than any definition, or that would grow several times over as YAML, is kept as sent, and so is a bundle that would pass its size limit as YAML.

**What a save might contradict (0.4.35).** A rule can disagree with one written elsewhere: an AI describes a kind of a shared shape and never reads what the shape says, or writes a rule on a field in one space while another space already says the opposite about a field so called. Every answer that saves (`propose_patch`, `propose_change`, `propose_bundle`, `learn_run`, and `learn_file` and `learn_schema` too) now puts the older rules beside the change, only when there are any (both experimental):

- **`parent_says`**: when the save changes or adds a kind (`extends`), what its parents say, nearest first, two at most, each once however many of its kinds changed: `{entity, space, lead, says}`. `lead` reads "These 9 build on acme-base · DailyOrders, which says:"; `says` is the parent's description, whole when it fits in about 400 characters, else its first sentence and the last ones that fit (rules come after what a thing is) with "(cut: `describe` DailyOrders in acme-base reads all of it)", then its newest decisions in force ("Decided: …"). A save that changes only a kind's binding or rows says nothing of it, and a parent the save changes itself is left out: who reads a shared shape is said already (0.4.33's "is shared" line).
- **`see_also`**: when the save writes about a field of an entity that was there before (a changed description, a decision, or the entity's own words naming the field), up to 3 items elsewhere about a field so called, one per definition, rules before definitions: decisions ("Decided: …") and guardrails' words, then shared shapes, then a field of the same name, then the rest. The field's name is matched as a whole word (`region_code` matches "region code", "regional" doesn't match `region`). Each is `{space, item, says}`, `says` being the sentences that name it, 300 characters at most. Never the field itself, nor what `parent_says` quotes.

The answer's `note` starts with what to do, and the server's instructions say it too: tell the user both rules and ask which is right, never pick one yourself or change a shared shape for one kind, and until they say, add an open question that names both by space and name, never copying another space's words. Neither is a warning: Lorefile can't tell whether two sentences agree, only put them side by side. Neither names a private definition to an AI that doesn't see them (a field it may not read is never looked for, so its name never comes back), nor a space its caller can't open, an archived space, a shipped example, or an internal space into a space that isn't internal, unless the space saved to builds on it; what is quoted holds no character that shows as nothing. An open question, which is what the note asks for, is no new rule: saving one starts neither check again. Each save reads the space once and each other space already loaded on the server once, 50 at most, and says which spaces it couldn't read: "(2 spaces not looked at, initech and umbrella: nobody has opened them since the server started; `search` them for `region` before you go on)".

```
BEFORE (0.4.34)          AFTER (tests/rule_clash.rs, the_incident_end_to_end)
"note": "written to …"   "note": "Before you go on: other rules name this field (`see_also`). If one says the opposite of
                           your change, tell the user both and ask which is right, then fix the wrong one in its own
                           space. Until they say, add an open question on your field that names both. Written to …",
                         "see_also": [{ "space": "acme-base", "item": "DailyOrders",
                           "says": "… Every client sends one or more tables in this shape: a national table, regional
                                    tables, and sometimes a table per sales channel, each with its own region tag. Do not
                                    combine distinct channels merely because they share a region tag." }, …]
```

**A save's card reads like a pull request (0.4.36).** On a person's branch, each save's card on the Publish screen (and in a reviewer's view of it) is headed by what its maker says of it, with Lorefile's own summary under it:

**The whole branch as one change (0.4.38).** Publish opens on **All changes**: what your saves come to against `main`, each definition once, as it ends up, with its sources drawn as source → table → entity, and Files with one difference per file. **By save** beside it keeps the cards. Whoever reviews your branch gets both too. A save you took out isn't in it, and a private definition is shown or hidden as on a save's card.

- **A title and a description.** `propose_patch` (beside the op, or on the first of `ops`), `propose_change`, `propose_bundle`, `learn_file` and `learn_schema` take a `title` (experimental): one line, at most 100 characters, what the save is about in words the user would use. Its `reason` is the description, for the person who publishes it: what changes for people and what to check, in plain words, line breaks and `- ` bullets kept, at most 1,500 characters (a longer one is cut at a sentence end, and the answer says so). A save sent without a title is saved, headed by Lorefile's own sentence as before, and its answer asks for a title next time; a description that names ops or `.yaml` files gets a reminder to say it in plain words. The server's instructions say the same.
- **Kept in the save's commit.** The commit's subject stays Lorefile's own sentence ("Described Supplier"), always on one line; its body starts with `Title: …` alone on its first line, then the description. A correction (`replaces`) that sends a title or a description takes the place of the AI's older one; one that sends neither keeps them. The AI is told to say again what the whole save does, not only what it fixed. Words that read like a title (`Title: …` at the start of a description) are written `· Title: …`, so nobody's text becomes a title by accident.
- **The person can edit them** before publishing: Edit title on the card of one's own branch, a one-line title and a description box. The edit is a commit that changes no file and ends `Describes: s-…` (a line only Lorefile writes, like `Corrects:`); the card then says who edited them. A person's words stay: an AI's later correction never takes their place, and its answer says it kept them. `POST /api/draft/describe {save, title, reason}`.
- **Two tabs.** An opened card has Changes (what it changes, in words, as before) and Files: for each file, what this save alone does to it, GitHub-style: the path, `+added −removed`, both line numbers, three lines around each change, one fold per file in path order (a save of up to three files opens them). Another save on the same file is never part of it (in the rare case where even the branch's own lines clash, Files says the lines may hold another change). The lines are laid on main as Publish would write them. A save that builds on an earlier save of the branch is shown against the branch just before it, and says so; one whose file main changed since is shown the same way and says it can't be published yet. `GET /api/draft/save/files?id=s-…` (`&draft=` for a reviewer once asked): each file's `status` (`added`, `deleted`, `changed`, `same`), `before` and `after`, `shown` (`main`, `branch`, `main_moved`, `mixed`); 50 files at most (`more` counts the rest), a text past 300 KB left out (`too_big`).
- **Main's commit lists them.** The commit Publish (or a reviewer's Accept) makes on main says each save by its title, Lorefile's sentence beside it, and who wrote the words when a person edited them: "s-3f2a91c0d4 (Claude for Sam, words by Sam): Suppliers sign a contract (Described Supplier)". `git log` shows it; the page's History still shows the commit's first line ("Publish 2 saves").

```
BEFORE (0.4.35)                                     AFTER (tests/publish_card.rs, the first save)
☑ 1 Claude for Sam · 17:28                          ☑ 1 Claude for Sam · 17:28              Hide  Edit title  Take out
  Described Supplier                                  Suppliers: under contract                            ← the AI's title
  "Suppliers are under contract now. - Dana…"         Suppliers are under contract now.                    ← its description
                                                      • Dana checks the contract each year
                                                      • an expired one stops new orders
                                                      Lorefile's summary: Described Supplier               ← Lorefile's own
                                                      [ Changes 1 ]  [ Files 1 ]
                                                      types/supplier.yaml                     +1 −1
                                                        @@ −1,5 +1,5 @@
                                                         1  1    entity: Supplier
                                                         2     − description: A company acme buys from.
                                                            2  + description: A company acme buys from, under contract.
                                                         3  3    properties:
                                                         4  4      supplier_id:
                                                         5  5        type: string
```

The first save to a file written by hand may lay its other lines out Lorefile's way (a `{ type: string, … }` field written out line by line), and Files shows those lines as changed.

**Other MCPs as sources: how to reach them, recipes in steps, and when they change (0.4.37).** A business's answers often live behind another system's MCP: a platform's runs, a CRM's deals, a help desk's tickets. Lorefile already said "this lives on that MCP; call this tool". Now it also says how a person connects that MCP, gives a known question as numbered calls a small model can follow, and notices when the other MCP changes. Lorefile itself calls no MCP for this and keeps no login: the AI makes every call, signed in as the person, unless the owner of your server added that MCP to [team tools](#team-tools-your-other-systems-through-lorefile) (0.4.39) ([specs/2026-12-24-mcp-sources.md](specs/2026-12-24-mcp-sources.md)).

```
BEFORE (0.4.36)                                    AFTER (tests/mcp_sources.rs, tests/known_questions.rs)
"Did Globex's latest study finish?"                "Did Globex's latest study finish?"
AI   describe(Study): milestones typed in          AI   can_answer(…): a known question, in steps on `acme-platform`
     by hand, no source                                 1. list_studies {customer: "globex"}
AI   "0 runs recorded"  (wrong: one finished)           2. get_study {study_id: from step 1}
                                                        3. get_diagnostics {study_id: from step 1}
                                                        connect: "If you don't have `acme-platform`, ask the person to
                                                        connect it at https://mcp.acme.example and sign in as themselves."
```

- **How to connect.** An MCP source can say `url`, `sign_in` (`each_person`, `shared` or `none`) and `connect` (one line on how). Every recipe on it (an entity's or a metric's) then carries a `connect` block: what the AI tells the person when it doesn't have that server. `shared` (everyone signs in as one account) is warned about (W198). An address with a login before its host, however it is written, is never shown, and a token in its path is masked. A `connect` line with a sign-in header, a key or a token in it (`Authorization: Bearer …`, `X-API-Key: …`, `api_key=…`, an address with a login, also percent-encoded) is hidden, and so is any other setting whose value looks like a key, a token or a session (W130); `session_timeout: 30m` is a setting and stays shown. An AI saves the three with `add_source` or `set_source_info`, and a key or a token is refused.
- **Known questions in steps** (preview `known-questions@1`): `run.steps`, up to 6 calls in order, each `{tool, params, keep}` and its own `connection` when it calls another MCP. Values pass between steps in words ("from step 1"), never a template language: such a param is a value the AI takes from that step's answer. `can_answer` and `describe` give them numbered, each with its `connect` block, and changing a step makes a checked question need checking again ([Known questions](#known-questions)).
- **When the other MCP changes.** `learn_tools` (experimental) lets an AI that has the MCP connected send its tool list: names, argument names, whether a tool only reads. It may send the server's own tool objects (`inputSchema`, `annotations.readOnlyHint`) and names with its app's prefix (`mcp__acme-platform__get_study`); Lorefile reads the names and the hint and drops the rest, descriptions too, so what one AI read from another server never reaches another AI. It is kept beside the space in `.lorefile/tools.json`, not saved as a change, only for an MCP source on main, and a list sent in a shared base reaches every space built on it. A customer key or a reader may not send one, and a customer key never reads who looked. Needs you then says when a recipe names a tool the server no longer lists, or passes an argument it no longer takes ("Another MCP changed"), and the recipe itself says so (`tools_note`): the AI checks before it calls it, and never guesses another tool or argument.
- **A tool that can change things.** A tool any list marks as not read-only gets one Needs you item until an action `does` a function whose `runs` names it (a function alone is not the rule), or a person marks it "No rule needed". Until then the AI is told not to call it unless the person asks. Lorefile is the rulebook: the action says who may use the tool and what to check first, and the AI calls `validate` before it acts. The other MCP is still the one that enforces: it checks its own permissions for the person signed in, as only it can stop a write.
- **Document databases.** A `mongodb`, `firestore` or `dynamodb` source is read in its own words: the collection, the database and the match, with a document-database MCP in read-only mode. "Any of" is said in the database's terms (MongoDB's `$in`, Firestore's `in`, DynamoDB's `IN`). Connect such an MCP in read-only mode, with a read-only database user, for your own team only, and prefer the platform's own MCP, which applies the business's rules, over the raw database.
- **Point, don't copy.** What another system's runs produce (a run's status, its results, the day it finished) is bound to that system, not typed in; a save whose words read like how a run stands ("initiated 14 Dec", "0 runs recorded") gets one line saying so, and goes ahead.
- **Known issues.** A tool list sent in a space built on a base stays in that space: it reaches neither the base nor the other spaces built on it, so send it in the space that defines the MCP source. A few honest `connect` lines that start with a word like `Authorization:` or `Token:` ("Token: AcmeCloud SSO, then pick your workspace.") are hidden as if they held a secret, with W130: it fails safe, so say it another way. The tools file is kept under 2 MB; once it is full (many large lists over 8 or more MCP sources), one AI that keeps sending lists can push out another person's newest list until that person's AI sends it again. People's "No rule needed" marks are never dropped.

**One customer's definitions in a space of their own (0.4.29).** A business that serves customers (an agency's clients, a software company's tenants, a franchisor's stores) often starts with one space, and its AI adds each customer's tables to it, so the business's own retainers and invoices end up beside `AcmeOrders`, `AcmeRefunds` and ten more. An AI connected over MCP now suggests a better layout on its own, and never makes it unasked:

```
BEFORE: one space, agency-ops                 AFTER, as the AI suggests it (a person accepts each step)
Retainer, Invoice, Engagement                 agency-ops        the business's own side: Retainer, Invoice, Engagement
AcmeOrders, AcmeRefunds, AcmeSessions,        customer-base     what every customer has: Orders, Refunds, Sessions, …
AcmeShipments, AcmeReturns, …                                   its tables read "{{customer_tables}}.orders"
GlobexOrders, GlobexRefunds                                     params: { customer_tables: { default: "<customer_tables>" } }
                                              customer-acme     uses: [{ space: customer-base }]
                                                                params: { customer_tables: <where Acme's tables are> }
                                                                only Acme's bindings and specifics
                                              customer-globex   the same, with where Globex's tables are
```

`customer_tables` is where one customer's tables are, in the warehouse's own words: a dataset (BigQuery), a database or a schema (Snowflake, Postgres), a catalog and schema (Databricks).

- **The AI is told when and how.** The instructions every AI that may suggest gets when it connects say when to suggest it (definitions that belong to one customer, brand, store, region or tenant), what the layout is, to name the base's entities for what they are (`Orders`, not `AcmeOrders`) with where a customer's tables are as a `{{customer_tables}}` param, declared in the base with a `default:` that names no customer (as every pack does, so the base still validates alone), and to only suggest it. The ops that do it, `split_space` for a new space and `move` to one that is there, wait for a person whatever the connection may write; never an add in one space and a delete in another, which makes a second definition and loses who decided it. When the business reads its customers' tables side by side and no customer reads its own, the other shape stays right: one space, each customer's table a kind of one entity (`extends`). Kinds named after one customer, each on a table of its own, still get W195 (0.4.31), as a question: will that customer read its own definitions? Where the workspace already shows it (the space is marked internal, or there is a customer key or a key-making key), `summary` says to suggest a space per customer. The instructions also say that areas are folders: which person or customer key reads a definition is decided per space.
- **W195 says when a space looks like that**: in `lorefile validate`, in `summary` on a line of its own (apart from what is wrong, since nothing in it is wrong), and in the answer of the save that makes it so, each with its `fix`. `summary` says it only to an AI that may suggest in that space: never to a connection that only reads, a Reader or a customer key. Five or more of the space's own entities that start with one word, beside other entities, when the space writes that word as a name (with a capital in the middle of a sentence more often than in lower case, or where their tables are or in a client's row, and never in lower case): "12 entities start with `Acme` (`AcmeCustomers`, `AcmeOrders`, `AcmeRefunds` and 9 more) and their tables are in one place: they look like one customer's (or one brand's, store's or region's), beside the rest of this space. When each customer reads its own, a space for that customer, built on a shared base, keeps them apart (`split_space`); when the business reads them side by side, each can be a kind of one shared entity (`extends`)". Or one shape under two customers' names, each starting two entities or more: "`AcmeOrders` has the same fields as `GlobexOrders`, and 1 more of their entities match the same way: `Acme` and `Globex` look like two customers (or brands, stores or regions) with one shape. Define `Orders` once: when each customer reads its own, in a shared base that each builds on in a space of its own, with where its tables are as a `{{customer_tables}}` param (`split_space`, `move`); when the business reads them side by side, as one entity with each one's table a kind of it (`extends`)".
- **Ordinary first words stay quiet**: an area's word, an entity's name (`Order`, then `OrderLine`), a plain word (`Daily`, `Raw`, `Campaign`, `Client`), a team, a department or a region (`Growth`, `Finance`, `Ops`, `Emea`, `North`), a system the business reads (`Shopify`, `Meta`, a shipped pack, a kind of source, one of the space's own sources), the space's own name (`AcmeOrders` in `customer-acme`), and a word the space writes in lower case (an airport's `GateAssignment`, `GateSchedule` … beside "one gate assignment"). **The business's own side stays quiet too**: a word the space writes as its own ("our Lumen product", "Lumen, our analytics product", "Lumen's own") or the name its own description opens with as somebody's (`description: Lumen's analytics workspace`; "the tables Acme sends us" doesn't make Acme the business's). So do a space of one customer's entities alone, what a base brings, kinds of one entity (`extends`, the shape for reading them side by side), and a retired or private entity, which is never counted or named.
- **A question, never a fix.** Like W177 to W180, W195 is a question for the person: it is never in `still_open`, the answer says to look and never to change something only to silence it, and a corrected suggestion is never sent round again for it alone. When the user says the definitions belong where they are, the AI leaves them and doesn't ask again in that conversation.

### People and areas

An owner is a name: a person (`owner: Vinay Karode`) or a team (`owner: Growth team`), never an e-mail address. Lorefile works out the list of people on every load from owner fields, `trust.yaml`, the activity log and git authors (names only, never emails). Spellings that differ only in capitals, spaces or accents are one person. The page's owner picker offers you first, then the people and teams here; saving shows first what else it does: naming an owner keeps a checked or accepted grade as it was, and accepts an unverified, changed or ungraded metric in your name. Agents set an owner with `propose_patch` and `op: set_owner`.

`people.yaml` at the root of the space holds only what can't be worked out, and only Lorefile writes it, from the People screen:

```yaml
# people.yaml: who is who in this space. Written by Lorefile from the People screen.
# Names only: no emails, no logins.
people:
  - name: Vinay Karode
    also: [Vinay]        # other spellings, from owners and history
  - name: Growth
    team: true
  - name: Sam
    left: 2026-11-27     # not offered as an owner any more; history keeps the name
  - name: Not a person   # from 0.4.19: names someone wrote in a decision's `by` that are not people
    also: [Fennel public ad archive, Harbor intake form]
not_same:
  - [Priya, Priya S]     # "No, two people"
```

**Named in decisions, not members** (0.4.19). The list is everyone a definition names: owners, who decided (`by:`), who accepted. Nobody on it has a seat or access; who can sign in is set apart (Members, where an app runs Lorefile). Two fixes keep it to people, once each:

- **One person, not two.** A name a sign-in gives, an address with its `@` said " at " ("priyashah at harborpine.example"), joins the one person whose name its first part spells once spaces and punctuation go ("Priya Shah"), shown under it as "signs in as …"; the page says "(you)" beside the person looking. Nothing is guessed: only an exact match, a full name (two words or more, never a team), one person who has it and one sign-in that spells it (two accounts spelling one name stay apart). The sign-in is never written to `people.yaml` by a rename, a merge or Not a person: a person decides what is kept.
- **Not a person.** A document, an archive, a form or a company written as who decided something ("Fennel public ad archive", "Harbor intake form", a partner company) is marked **Not a person** from the row's … menu: it goes under the entry `Not a person` in `people.yaml` and leaves the list (said in one line under it, each with "a person after all"). One that owns or approves something is refused until that has a person or a team (and one marked before an owner was written is listed again, with a note). A decision whose `by` is a marked name, or is the same as its own source, gets W181. Agents are told the same: a decision's `by` is the person who said or decided it; a document, an archive, a form or a company goes in `source`, and a question an agent raises for the person it works for names that person. Names never become entities: Lorefile keeps meaning, not data.

Renaming or merging someone rewrites every owner field that says the old name (a one-line edit that keeps comments), an area's owner and reviewer among them, adds the old spelling to `also`, keeps every grade as it was, and is one change you can undo. History and `trust.yaml` keep the names as they were written.

**Areas have an owner and a reviewer** too ([Sub-areas](#sub-areas)); People counts both as owning ("owns 3 guardrails · 1 area · reviews 2 areas"). **Approvers are counted**: the names an action's `approvals:` give, each name in `by` exactly as written (a `by` that still reads as a sentence, moved from format 4, is read up to its condition: "Deal Desk above $250k; VP Sales above 20% discount" is Deal Desk and VP Sales; "Nobody; Sales is notified" is nobody), are on People with what they approve ("approves 14 actions", which opens Actions narrowed to them). A rename leaves `approvals:` as written, since a `by` can hold more than a name; `people.yaml`'s other spellings keep the approvals with the person.

Owner names, and the `by` names on grades, go wherever the ontology goes: into the Ossie and RDF exports and into every connected agent's `summary`. Use the names you would put in a document. `people.yaml` itself goes only into [a space in one file](#a-space-in-one-file), which is the whole space, and is loaded from one only with `--keep-grades`; no other export carries it.

Areas are `areas:` in `ontology.yaml` (`domains:` before format 5), and an area may hold [sub-areas](#sub-areas) one level down. From Home you can add one, rename it, describe it, reorder them, move entities in (written where the entity's area is said: its file's `area:`, its area's `entities:` list, or both) and delete an empty one; agents use the ops `add_area`, `rename_area`, `describe_area`, `move_to_area`, `order_areas` and `delete_area`, each of which takes a path (`Airside / Stands`). A kind with no area of its own follows its parent's. Deleting an entity takes it off its area's list in the same save. An area can say `color:` (blue, teal, violet, pink, slate, sky, green, rose, rust, pine, grape, cyan, wine, ochre); a sub-area has its area's colour. Lorefile writes the colour only when a reorder or a delete would otherwise recolour an area. `people.yaml` and area colours arrived in format 2.

### IRIs

Optional everywhere. `ontology.yaml` may set the base every derived IRI starts with, and short names for other vocabularies:

```yaml
name: acme-supply-chain
namespace: https://ontology.acme.example/supply#     # ends in # or /; default https://lorefile.dev/ns/<name>#
prefixes:
  fibo: https://spec.edmcouncil.org/fibo/ontology/   # schema, owl, rdfs, xsd, skos, sh, dcterms, foaf are built in
```

An entity, field, link, glossary term, guardrail or action may then name its own identity, absolute or `prefix:local`, and in format 5 so may a metric, a function, a source, an area, a sub-area and a field set:

```yaml
entity: Supplier
iri: schema:Organization
properties:
  name: { type: string, iri: schema:legalName }
```

```yaml
# ontology.yaml (format 5)
areas:
  - name: Buying
    iri: fibo:Procurement        # kept when the area is renamed
    entities: [Supplier]
```

Without `iri:`, an entity is `<namespace>Supplier`, a field `<namespace>Supplier.name`, a link `<namespace>Supplier.located_in`, a guardrail `<namespace>SC-041`, an action `<namespace>switch_supplier`, a glossary term `<namespace>term.vendor`, a metric or a function `<namespace>net_spend`, a source `<namespace>source.erp_files`, an area `<namespace>domain.buying`, a sub-area `<namespace>domain.operations.gates` and a field set `<namespace>fieldset.audit`. A derived IRI follows the name, so renaming an area changes it; one written with `iri:` stays, in both exports.

### A rule

Rules are [CEL](https://cel.dev) expressions. `A implies B` is accepted as sugar for `!(A) || (B)`, inside brackets too (`(A implies B) && C`). An integer and a decimal mix in arithmetic as numbers (`max_weight * 1.1`), which plain CEL refuses. A field the entity declares that its rows' file has no column for (another area added it, and `stands.csv` doesn't have it yet) reads as `null`, as an empty cell does, so a rule on it passes or fails on null alone: `validate` names each such field (W133), and a check whose rule reads one says so in its notes ("data/stands.csv has no column apron; read as null (AFD-010 reads it)"). The same goes for a row passed inline to `check` and for an inline `instances:` row that leaves a declared field out: it reads as null, and the notes say so ("`apron` is not in the row passed as `stand`; read as null (AFD-010 reads it)"), so a row need carry only the fields its question is about. A name the entity doesn't declare is still an error, and W104 says so before `check` does, as it does for a call to a function the rule language doesn't have. A field named by a word the rule language keeps for itself (`package`, `in`, `return` …) can't be read bare: write `self.package` (W137). A rule may be up to 4,096 characters long and nest brackets up to 32 deep (each `implies` counts once written out); a longer or deeper one is refused before it is parsed (E009), on every path that takes a rule.

```yaml
constraints:
  - id: SC-041
    name: Safety-critical parts need tier-1 suppliers
    applies_to: supplies          # a relationship: rule sees `supplier` and `part`
    rule: part.safety_critical == true implies supplier.tier == 1
    severity: block               # block | warn | info
    rationale: ISO 26262 and customer contract clause 14.2.
```

**Counting, existence and today** (format 4). A rule can read one row's linked rows with `rows(x, "Link")` and count or test them:

```yaml
- id: RUN-001
  name: No model run while a decision is unsaved
  applies_to: start_run                 # the action takes an `engagement`
  rule: 'count(rows(engagement, "Decision.for_engagement"), d, d.status != "accepted") == 0'
- id: PLAN-004
  name: Past due drops to free after seven days
  applies_to: Plan
  rule: 'past_due_since == null || plan == "FREE" || today() - past_due_since <= duration("7d")'
```

- **Before:** the agent counted the pending decisions and passed `decisions_pending_count`, and an agent that miscounted passed the check. **After:** the check counts. The linked rows are read here (a csv, parquet or duckdb file in the space) and matched by the link (its table, its `via:`, or the key a row names), or the agent passes them in the row under the link's name: `engagement={"id": "E1", "Decision.for_engagement": [{…}]}`. When neither, the answer is `unknown` and says so ("pass them as a list in the row"), never a pass.
- `count(xs, d, P)`, `exists(xs, d, P)` and `all(xs, d, P)` are shorthand for CEL's `xs.filter(d, P).size()`, `xs.exists(d, P)` and `xs.all(d, P)`. `rows()` goes one hop, from a row the rule names (an input, `self`, a link's end).
- `today()` is the date in the space's `time_zone:` (`ontology.yaml`, an IANA name such as `America/New_York`; UTC when absent), `now()` the instant in UTC, both as text that compares with date fields. Two dates subtract to a duration, a date plus a duration is a date, `duration("7d")` works, `days(d)` gives whole days, and `overlaps(a_start, a_end, b_start, b_end)` says whether two spans share a day (an empty end is still running).
- A guardrail's `sql:` is a query over the rows read here that returns the rows that break it: a check runs one that names this check's rows (with `{{input.field}}` filled in), and `lorefile validate --rows` runs every whole-table one (W143), for a group-by rule no action reaches.
- Each of these marks the space format 4 (since 0.3.5): a rule that calls `today()`, `now()`, `rows()`, `days()`, `overlaps()`, `metric()`, `defined()` or `accepted()`, uses one of the three shorthands or `duration("7d")`, or a `sql:` that holds `{{…}}`. Lorefile 0.3.3 read such a rule and failed at check time; from 0.3.5 the save that added one wrote `format: 4`, and in 0.4.x every space is format 5.

**A metric's value, and another space's definitions** (format 4). Some conditions are about a number or about what another space holds:

```yaml
- id: SAL-027
  name: Ten managed starts a quarter
  applies_to: plan_capacity
  rule: 'metric("managed_starts") >= 10'
- id: DEL-009
  name: The client's margin is accepted in its own space
  applies_to: Engagement
  rule: 'accepted(engagement.client_space + ":metric:contribution_margin")'
```

- `metric("name")` reads the value the agent passes with the check: it reads the metric with its recipe, then `validate(action, inputs, metrics={"managed_starts": 7})` (CLI: `--metric managed_starts=7`). Lorefile never computes a metric; without the value the rule can't be evaluated and says which value to pass.
- `defined("space:kind:name")` is true when that space, on this server (a folder beside this one, by folder or by `name:`), defines it; `accepted(…)` when a person also accepted or checked it there (metrics, guardrails, words, an entity's binding). The kind is one of entity, metric, guardrail, action, function, word, source, link, or left out (`acme:Order`). A reference may be a field's value, as above. `validate` reads a written reference and warns when it names no space or no definition (W150), and `metric("x")` naming no metric.

**Has a value, and rounding** (format 5). An empty cell, and a field a row leaves out, read as null, and `null != ""` is true, so a rule written `gate.seal_code != ""` holds for a gate with no seal. `filled(x)` says what was meant: false for null, blank text, an empty list or an empty map, true for anything else (a zero and `false` included, since a person gave them). `round(x, places)` rounds half away from zero, to 0 to 6 places, so money after arithmetic compares: `round(amount * pct / 100, 2) == share`.

```yaml
- id: OPS-003
  name: A gate is sealed before it is closed
  applies_to: close_gate
  rule: gate.seal_code != ""          # holds when the seal is missing
- id: OPS-004
  name: A gate is sealed before it is closed
  applies_to: close_gate_v2
  rule: filled(gate.seal_code)
```

```
$ lorefile validate --dir spaces/depot
warn  W164: OPS-003 compares gate.seal_code with "". A missing value passes that. Write filled(gate.seal_code). [constraints/rules.yaml]
$ lorefile check close_gate gate=A14 --dir spaces/depot
✓ close_gate may proceed: all 2 rules hold.
  ok   OPS-002  Only an open gate can be closed — holds for gate=A14
  ok   OPS-003  A gate is sealed before it is closed — holds for gate=A14
$ lorefile check close_gate_v2 gate=A14 --dir spaces/depot
✗ close_gate_v2 is blocked by OPS-004.
 FAIL  OPS-004  A gate is sealed before it is closed — violated for gate=A14
```

What `==` and `!=` do with null does not change, so no verdict moves by itself: W164 names each rule that compares a field with `""` where a missing value passes, and you write `filled()`. It leaves out a field marked `required: true` and a rule that already handles null (compares the field with `null`, or passes it to `filled()`). It is given in a format 5 space only, since an older one can't use `filled()` until it is moved.

**A function your app gives** (format 5, from 0.4.11). An app that runs Lorefile inside it can give a guardrail its own logic, by name: `app("fraud_score", order.order_id) <= 80`. The app gives the function with `Space::function` (the library) or `ServeOptions::function` (a server it starts); it gets the values after the name and gives back one value. Where the function isn't given, as in `lorefile check`, the guardrail is unknown and the answer says the app must give it (fetching data won't help), and `validate` warns once (W170). An approval's or a step's `when:` may call it too, and W170 warns there as well. A function that fails, panics or takes longer than 2 seconds makes it unknown with its own sentence, and the rule makes no more calls after it; all the calls of one request share 5 seconds, and a function with 4 calls still running past their time isn't called until one ends. It never makes a guardrail pass. An older copy (0.4.0 to 0.4.10) doesn't know `app` and warns (W104): a rule that needs its value is unknown there, but one that can be decided without it, such as `app(…) <= 80 || order.total < 10`, can pass or block there. Lorefile runs no action for it and gives it no file or credential: it is the app's own code.

What a rule can see depends on `applies_to`:

| applies_to | Variables available |
|---|---|
| an entity, e.g. `Supplier` | its properties as top-level names (`tier`, `status`), plus `self` |
| a relationship, e.g. `supplies` | `supplier`, `part` (snake_case of the two entity names), plus `from`, `to`; when the action takes both ends instead of creating the link, each input by name too |
| an action, e.g. `switch_supplier` | each action input by name (`part`, `from`, `to`) |

Where a rule goes: always true of the thing → on the entity; a condition for one step → on the action; a skip is for a real exception, with its reason ([An action](#an-action)).

### A metric

```yaml
# logic/measurement.yaml
metrics:
  - metric: success                 # the conventional name for the one number the business is run on
    description: Paid orders. Not sessions, not the conversions the ad platforms report.
    source:
      connection: shop_bigquery     # a source under sources/ …
      table: orders                 # … and a table, or `tool:` + `params:` for an MCP source
      filter: status in ('paid', 'fulfilled')
      measure: count distinct order_id
    grain: day
    basis: transactional            # one of the basis words below (optional)
    owner: Growth team
    caveats: Platform conversions are attributed, not the same thing; compare, never add.
  - metric: paid_performance
    variants:                       # one definition per condition
      - when: channel == "meta"
        source: { connection: meta_ads, tool: get_insights, params: { level: campaign } }
```

A metric is a named number with its definition, where it comes from and who owns it, so every agent computes it the same way tomorrow. A **function** in the same folder is an operation an agent can run: typed inputs and outputs plus `runs: {kind: mcp, server, tool, args}` (or `http` with a `url`, or `manual`). The ontology never runs it; the agent reads the contract and calls the tool with its own login. `examples/ecommerce/logic/forecast.yaml` points `forecast_success` at the budget optimiser of the marketing-measurement MCP the example declares as a source. `success` is the same name in every space: a store counts purchases, a SaaS product counts trials, a B2B company counts qualified opportunities. `summary` lists metrics, `describe` gives the full recipe, and the Logic step of the page shows them. Derived fields and functions follow in the same folder.

`basis:` says what kind of number a metric is: `transactional` (counted from the business's own records), `attributed` (credit a platform or rule assigns to a channel), `modelled` (an estimate from a model) or `experimental` (read from a controlled test); format 4 adds `self_reported` (what buyers say), `contracted` (what a contract will pay), `scheduled` (what a schedule says will happen), `allocated` (a shared amount split by a rule) and `quoted` (an amount offered or expected, not agreed: a quote, a proposal, an open deal); format 5 adds `planned` (a budget, a target or a forecast a person set, which used to be filed as `modelled`) and `calculated` (counted figures multiplied by an assumed factor, such as emissions from distances). The list is closed: another word is an error. A variant may set its own, which wins. It is optional and nothing warns when it is absent; agents are told never to add numbers of different basis.

**How the number is made, as structure** (format 4). Which timestamp, zone, window and model decide a number used to live in `caveats`, where nothing checked it:

```yaml
- metric: attributed_revenue
  source: { connection: warehouse, table: touch_credits, filter: "credit_model = {{credit_model}}", measure: sum(revenue) }
  time:     { field: order_date, of: TouchCredit, zone: UTC }
  grain:    { per: [order_date, channel], table: [conversion_id, touchpoint_id, credit_model, window_days] }
  must_fix: [credit_model, window_days]
  window:   { param: window_days, values: [7, 30, 90], default: 30, anchor: order_date, direction: before }
  unit:     { currency_from: currency }
```

`must_fix` says what a sum of the table must pin to one value; any recipe that sums, counts or averages that table without pinning each (in its filter, as a parameter, or as its `window`) gets W144, because it adds the same rows several times. `events`, `cohort`, `as_of`, `settles_after` and `refreshed` say the rest; W145 catches a field, zone or default that can't be right.

**A metric made from others**: `derived: { from: ["revenue[collected]", "cost_to_serve[direct]"], op: subtract }` (on a metric or a variant; `name:` on a variant gives it the `[collected]`). Adding or subtracting numbers of different basis warns (W146) unless the metric says `combines: [transactional, allocated]` with the decision behind it in `decided:`, and numbers in different units warn too.

### Decisions: who decided, when and where

A definition says what is true; `decided:` says who settled it, when, and where, so the next analyst doesn't have to find the email. It goes on any metric (and each variant), guardrail, word, entity, field, link, binding, action, function or source, and on an inline row:

```yaml
metrics:
  - metric: revenue
    source: { connection: store, table: orders, filter: "channel != 'staff'", measure: sum(total) }
    decided:
      - by: Head of finance           # a name or a role, as owners are
        at: 2026-11-20                    # when it was decided, not when someone accepted it
        source: { kind: gmail, ref: 7f3e91ab04, link: "https://mail.example/7f3e91ab04" }
        statement: Revenue excludes staff orders.
```

- **Before:** "Decided: client finance lead, 20 Nov, see the thread" sat in a caveat (600 characters, one per metric, gone when someone rewrote it) or in a YAML comment the page dropped. **After:** each decision is its own entry, kept through every rewrite, returned by `describe`, listed by `list(kind="decision")` and the SQL `decisions` table, and shown on the metric's and the guardrail's pages with its link.
- `source.kind` is gmail, slack, call, document, contract, meeting, url, file (from 0.4.17: a file kept in your own storage, [References](#references-files-kept-in-your-storage)) or, in format 5, run, and schema (from 0.4.22: a join a draft from a warehouse made and nobody checked, [Drafting from a warehouse](#drafting-from-a-warehouse-learn_schema)). These are the kinds Lorefile knows by name, listed in [`stability/decision-source-kinds.txt`](stability/decision-source-kinds.txt): not part of the format, so a 0.4.x release may add one, and another word is kept as written with W139. A claim saved with `learn_run` points at the step of the run that showed it: `source: { kind: run, ref: "weekly newsletter, 5 Dec#14" }`. A format 4 space read by 0.4.0 still gets W139 for `run`, worded as expected (nothing needs fixing); a format 5 space gets nothing. The step's own text stays beside the proposal on the computer where it was reviewed, never in a file. Lorefile shows the `link` and never fetches it, and keeps only our own words: a `statement` that looks copied from a message (a mail header, an email address, a quote line, a long quotation) is refused (W139 when written by hand).
- `status: open` is a question asked and not settled; `status: conflict` is two sources that disagree (`source:` then lists both). Both show on the review board under "To settle", and `list(kind="decision", status="open")` returns both.
- An approved exception to a rule for **one row** is a waiver: `waivers: [{ rule: OR-001, row: O-7, by: Founder, at: 2026-11-21, reason: "A launch-partner rate agreed once." }]` on the entity (every action) or on an action (that action only). The check passes that row and says who approved it; every other row still blocks. An agent's waiver of a blocking rule waits for a person. A skip, which turns a rule off for every row an action takes, may say `by`, `at` and `source` too.
- Agents record decisions with any `propose_patch` op (each takes `decided`), and four ops make one op per kind of decision: `add_variant` (a variant on an existing metric), `set_filter` (an existing metric's filter), `set_row` (one inline row, such as a settings value) and `add_decision` (a decision on something that already says it). A person adding a decision keeps a checked grade: it changes no number.
- **The words as written, the facts beside them.** `statement` holds the decision and nothing else: Lorefile never appends a sentence to it. `at` is the day it was decided, never the day a person accepted it. The facts sit in the decision's `extra:` instead, written by Lorefile: `reported_by` (`agent` or `person`: who typed the words), `confirmed_in` (`chat`, `page` or `none`: where a person said yes), `confirmed_by` (who said yes in the chat, as the agent tells it), `accepted_on` (the day a person accepted it) and, under a policy that asks for approvers ([Origin and policy](#origin-and-policy)), `approved_by` (every approver's name). `learn_run` writes the first three; Accept adds `accepted_on`; a decision a person writes through the page's edit route says `reported_by: person` and `confirmed_in: page`. An agent's other decisions (`propose_patch`) carry none of them, so a missing `reported_by` means nobody said. They are display facts no check reads (`extra:`'s rule), so they change no verdict and no grade. An agent can't write them: `set_extra` on one of these names, or a `decided` that carries one, is refused by name, so an agent can't say a person confirmed something on the page. A person may edit them like any `extra`. Sheets don't carry a decision's `extra:`, so these facts don't travel through sheets.

```yaml
decided:
  - by: Sam                        # who accepted it
    at: 2026-12-06                 # the run's day: the day it was decided
    source: { kind: run, ref: "Invoice run, 2026-12-06#4" }
    statement: Invoices for Acme go out on the 1st.
    extra:
      accepted_on: 2026-12-07
      confirmed_by: Sam            # who said yes in the chat, as the agent tells it
      confirmed_in: chat           # chat | page | none
      reported_by: agent           # agent | person
```

### References: files kept in your storage

A screenshot, an email, call notes or a signed PDF is often the proof behind a definition. **Lorefile never stores the file.** It stays in your own storage (a GitHub repo, a Google Drive folder, an Obsidian vault, a bucket), and Lorefile keeps only the map: where your files live, and on each definition a link to the files it rests on, so any AI can find the original later. Lorefile never opens, fetches, previews, uploads or copies a file, holds no login for these places, and runs no connector: an AI saves a file with its own connector, then links it.

- **Before (0.4.16):** an AI saved a client's onboarding from Slack screenshots pasted into the chat. All Lorefile could keep was `source: { kind: slack, ref: "#client-onboarding (screenshot supplied by the user; permalink unavailable)" }`. The screenshot lived only in that chat, so no AI could find it again.
- **After (0.4.17):** the AI asks to keep it, saves it in the space's place for files with its own connector, following the saving rule, and links it to that client. The client's page lists it under References with "Open", and `describe("Client")` gives the link to any AI.

**Where your files live** is a source whose own settings say `holds: references`. A source keeps any setting in format 5, so nothing here is a new key:

```yaml
# sources/client_files.yaml
connection: client_files
kind: github                       # github, google_drive, markdown (an Obsidian vault), gcs, s3, dropbox, onedrive
description: Screenshots, emails and call notes about our clients.
holds: references                  # a place for files, never rows
url: https://github.com/brightline-demo/client-files    # https only, no login, no token
save_to: clients/<client>/<yyyy-mm-dd>-<what>.<ext>     # the saving rule: a path inside the place
default: true                      # new files go here; with none marked, agents ask
```

**A reference** is a decision whose source is the file: `kind: file` (known by name from 0.4.17), its path in that place as `ref`, and its https address as `link`. It goes on the narrowest definition the file settles: a rule for every client on the entity or a guardrail, one client's fact on that client's row. As for any decision, `by` is who decided or said what the file shows, `at` the day the file shows, and `statement` what it settles, in our own words:

```yaml
# types/client.yaml (part)
instances:
  - client_id: juniper-bakery
    name: Juniper Bakery
    decided:
      - by: Ana Ortiz                # who decided it: the client's owner, in the thread
        at: 2026-12-10
        statement: Juniper Bakery gives account access only after the kickoff call and a signed scope.
        source:
          kind: file
          ref: clients/juniper-bakery/2026-12-10-kickoff-thread.png
          link: https://github.com/brightline-demo/client-files/blob/main/clients/juniper-bakery/2026-12-10-kickoff-thread.png
```

- **The page.** Each entity's Notes has a **References** section (in a space with a place for files): each file's name, the place it is in ("in client_files (a GitHub repo)"), who decided what it shows and when, the definition or row it is on, "Open" (a new tab, with `rel="noopener noreferrer"`), and "Kept in your storage, not in Lorefile". Sources ("Where things live") lists each place for files with the other places, marked **AI reads** and, where agents save new files, **AI saves here**, with its address, saving rule and the connector that saves there; its **Files** chip shows them alone. A review that links files is titled so ("An agent wants to link a file to Onboarding step") and says "Adds 1 reference" with each link, so a person can open it before accepting.
- **Agents.** `where_is(file="screenshot of the kickoff thread")` names the places for files (the default first), the saving rule, how to save (`save`) and how to link (`then`: `propose_patch` op `add_decision` with `source: {kind: file, ref, link}`), and the files already linked whose words match (`found`). `summary` has a "Where your files live" section, and `describe` lists a definition's `references`. The instructions every agent gets say: a file whose rows are data goes to `match_file`, a file kept as proof to `where_is(file)`; ask before saving; never invent a link or a path. When the AI can't save it itself, it tells the user where it goes (the place and the path the rule gives) and links it once the user says it is there. In a space with no place for files, it asks the user where they keep such files, then sends the new place and the link together (`add_source` with `holds: "references"`, `url`, `save_to`, `default`, then `add_decision`).
- **A person decides where files go.** Adding a place for files, changing one or making a source one always waits for a person, even when the server lets agents write: one agent can't send everyone's files somewhere else. The saving rule is a path inside the place (no `/…`, `~` or `..`, no address).
- **Only plain links, never a secret.** A `kind: file` link is an `https://` address. For every decision, a `javascript:`, `data:` or `file:` link, a login before the host, or a token, key or signature in the `?` or `#` part is refused by every op (W139 when written by hand), and so is a `ref` that holds one; the refusal names only the kind of address (`javascript:`), never the link. Answers and the page show such a link or path, if one is in a file, as "not shown". A place whose `url` or saving rule isn't right, two defaults, a `holds:` other than `references`, or an entity or metric bound to a place for files is W174; Lorefile never reads a place for files for rows. A host alone never names a place: a Google Docs link is "in call_notes" only when its path follows call_notes' saving rule.
- **Which AI can save a file.** Saving needs a connector that can write there, and the file's bytes. Claude Code, Cursor and the Codex CLI can commit a file that is on disk to a GitHub repo. An AI app with Google Drive or GitHub write tools (for example GitHub's own MCP server added as a connector) can write a file it has the content of, such as notes it wrote. ChatGPT's and Claude's built-in GitHub connectors read only, as far as we know, and a picture pasted into a chat is usually not something the AI can hand to a connector. Then the AI says where the file goes, the user saves it, and the AI links it.

### Origin and policy

A decision's `source` names a channel; with preview `origin-policy` on (`lorefile preview on origin-policy`), it may also say where the fact came from, and the space may say which changes need more than one click:

```yaml
# ontology.yaml
preview: [origin-policy]
policy:
  - when: { origin: web }            # a fact an agent read on a web page
    deny: true
  - when: { entity: Supplier, fields: [bank_account] }
    approvers: 2

# a decision the agent proposed
decided:
  - by: Sam
    at: 2026-12-07
    origin: web                      # person | run | web | system
    source: { kind: url, link: "https://supplier.example/bank" }
    statement: Blue Supplies changed their bank account.
```

- **`origin` comes from who proposed it and what it cites**, never from the word an agent wrote: an agent's decision is `web` when a source is a web address (`kind: url`, or a `document` whose link starts with `http://` or `https://`) or the agent itself said `web`, and `run` otherwise (`learn_run` writes `run`); a decision a person writes through the page is `person`, and a person may set any value there. An agent that writes `origin: person` or `system` is refused by name; an agent's `origin: run` on a fact from a web address is replaced by `web` in an op and refused in a whole file. So `web` and `run` are what the agent reported: an agent that leaves the web page out of `source` is `run`. **To guard a thing against every agent, name the thing** (`entity`, `fields`, `name`), not the origin: in the example, entry 2 is the one that protects the bank account. `reported_by` (in `extra:`) says who typed the words; `origin` says where the fact came from, and `reported_by: person` never makes it a person origin.
- **`policy:`** holds up to 20 entries (W169 for more, for an entry that can't do what it says, and for an entity, field or name the space doesn't have). Each matches by `when: { origin, kind, name, entity, fields }` (every part given must match; `entity` covers its fields, links and binding; `fields` narrows to those fields) and says `deny: true` or `approvers: N`. A field is matched when its definition changes, when an inline row's value for it is added, changed or removed (`set_row`), and when where its rows are read changes (`set_source`: the connection, table or column). A source's own settings (a file source's `path`, a warehouse's project) are the source's: `when: { kind: source, name: shop_files }` guards them. Rows read from files and warehouses are data, and Lorefile never writes them.
- **The policy is a person's.** Any agent change to `policy:` (an entry added, changed or taken out) waits for a person, even with edits on, and its review card says it changes the policy, a bundle's card too: its headline is "An agent wants to remove an entry from the space's policy" (or to take it out, add to it or change it), and so is the commit Accept makes. An agent can't take an entry out and then make the change it guarded.
- **Before:** an agent learned a supplier's new bank account from a web page, and one click made it live. **After:** a denied change waits with the reason on its card ("Policy 1: a change from a web origin may not land in this space by Accept. A person can make it their own decision by editing it on the page."), in the library's `Waiting::blocked`, and as Accept's refusal; it never vanishes. A change that needs 2 approvers: the first person's Accept records them ("Approved by Sam: 1 of 2. It waits for 1 more person.", and on the card "1 of 2: Sam"), the same name again is refused, and a second, different name writes it. **Approvers are counted by typed name**, with case, spaces and punctuation set aside ("Sam", "sam " and "Sam." are one), never by sign-in: the page has one sign-in for everyone, so Lorefile can't tell two people apart beyond their names. An agent never counts. The activity says "Sam approved … (1 of 2)", then "Priya accepted … (2 of 2, with Sam)"; the change that lands keeps every name: in each decision it adds (`extra.approved_by: [Sam, Priya]`), in the `note:` of each grade in `trust.yaml` ("Approved by Sam and Priya (Policy 2: …)") and in the commit. An agent's change that a policy denies tells the agent so: Accept can't land it, and a person can make it their own decision by editing it on the page.
- **What it never does.** A policy never accepts anything by itself, never changes a check's verdict, and governs only proposals: a person's own edit on the page is theirs. An approval in a proposal file that git holds doesn't count, since it could have come with the repository: the proposal still waits, and Accept says how to go on. A bundle or an import part that a policy guards is not accepted by group while the preview lasts. The library's `Accepted` says `written` (false for one approver of several) and `approvers` (`Approvers { have: 1, need: 2 }`). An Ossie export without `--include-private` leaves out a policy entry that names a private definition (in any case, as the policy matches it), and counts it in its notes; the Turtle export carries no policy. "Approvers" here are people accepting a proposal; an action's `approvals:` (who approves an action) is another thing.

### Review dates

A grade says who stood behind a definition and when; a review date says when a person should look at it again. With preview `review-by` on (`lorefile preview on review-by`), any definition but the space and a source, and any decision, may say `review_by:`:

```yaml
# glossary.yaml
terms:
  - term: day rate
    means: Job
    decided:
      - by: Sam
        at: 2026-01-10
        statement: The day rate is 900 dollars.
        review_by: 2026-06-30
```

- **Before:** an accepted price from January read "accepted" in September, and an agent quoted it. **After:** past its date, `validate` says W166 ("decision 1 on word \"day rate\" is past its review date (2026-06-30). Look at it again, then set a new review_by."), `summary` says "Past review (1): day rate (since 30 Jun). Say \"past review\" when you use it." beside the Trust line (an area's summary names only what is in the area; the word-budget form has it in its header) and marks the item's line PAST REVIEW, `describe` adds `past_review` ("Past its review date (2026-06-30): look at it again."), and a check that reads the item adds a note.
- **It never changes an answer.** A review date is about attention, not correctness: no verdict, result, mask or grade reads it, and the trust fingerprint leaves it out, so setting one keeps a checked grade checked. "Today" is the UTC day (`LOREFILE_NOW` sets it, as for every date check).
- **Setting the next one.** On a metric's page, **Reviewed · next in 6 months** sets it, as a person's edit. Agents and scripts use `propose_patch` op `set_review_by {kind, name, review_by}` (`decision` for one decision by its id, `field` or `link` for an entity's); an agent's always waits for a person, since a review date says a person looked again. Accept never moves one: an accepted wording fix is not a review.
- **Where.** An area, an entity, a field (in its long form), a link, a field set, a guardrail, an action, a metric and a variant, a function, a word, and a decision. Not the space, and not a source: a source keeps any other key as a setting, so `review_by:` there stays a setting.

### Who stands behind what: `trust.yaml`

```yaml
# trust.yaml · who stands behind what in this space.
trust:
  metrics:
    success: { grade: checked, by: "Priya via page", at: "2026-11-28", of: "3f9a1c2e70b4", against: "shop_bigquery", note: "412 paid orders for 16–22 Nov, the same as Shopify's own report" }
    blended_roas: { grade: proposed, by: "agent via MCP", at: "2026-11-24", of: "9d02b7c15a11" }
  bindings:
    Order: { grade: accepted, by: "person via page", at: "2026-11-26", of: "77b0e1aa0c3d" }
  actions:
    cancel_order: { grade: accepted, by: "Priya via page", at: "2026-12-03", of: "fd4a34016e15" }
  sources:
    shop_bigquery: { grade: checked, by: "Sam via page", at: "2026-12-03", of: "a7c5a8d539a6", against: "shop_bigquery", note: "Compared the order count with Shopify's", accepted_by: "Priya via page", accepted_at: "2026-12-01" }
```

One line per graded thing, under `metrics`, `bindings` (by entity name), `terms` and `guardrails`, and, in format 5, `entities`, `links` (`From.name`), `actions`, `functions` and `sources`. Accept works on each kind: `lorefile trust accept cancel_order --by Priya` (`--kind entity` grades an entity itself rather than its data binding), and a change to the action afterwards gives W113 like any other. A field is graded with its entity, and a source's grade covers its settings. When a check replaces an accepted grade, `accepted_by` and `accepted_at` keep who accepted it. A check's `unverified` names an action an agent proposed and no person has accepted. **Vouch for all**, `trust accept --all` and Accept this area still grade the first four kinds only; the five new ones are accepted one at a time. `of` is a fingerprint of the definition as compiled (comments, spacing and key order do not count; a binding's covers the entity's name, key and `source:` block). A metric's and a binding's also cover the definition of each source they read, without its description, so pointing `shop_bigquery` at another project or dataset stops the grade of everything that reads it; a word written twice is graded as one thing, every meaning counted. A definition edited behind the grade's back stops counting. The save gate writes it in the same commit as the facts: an agent's save is `proposed`, a person's edit or Accept is `accepted`, a person changing only the words of a checked metric (description, caveats, owner, tags) keeps it checked, and changing the recipe makes it accepted again. Agents cannot write the file (`propose_change` refuses it, edits on or off), and a `grade:` key typed into a fact file is an unknown key. Undo puts the file back with the facts. A copy of a space leaves it behind; imports start ungraded unless `--keep-grades`. `summary` gains one Trust line and marks proposed (UNVERIFIED) and checked lines; `describe` returns `trust` with a ready sentence (`say`); `where_is` returns the binding's `trust`; `validate` keeps its verdicts and adds an `unverified` list, and `grade` on each rule result once the space has a `trust.yaml`. It grades definitions, never answers; it is as tamper-proof as the repository's review.

### Known questions

New in 0.4.22, behind the preview `known-questions@1` (`lorefile preview on known-questions`), experimental ([the spec](specs/2026-12-16-known-questions.md)). A space keeps the questions people really ask, each with the recipe that answers it and who checked it. Lorefile keeps the recipe. It never runs it: the AI runs the query with its own login.

```yaml
# logic/questions.yaml (any file whose top key is `questions:`)
questions:
  - question: open_issues_by_agreement
    asks: Which agreements have an open issue?
    also_asked: [agreements with problems, what is stuck with our partners]
    answer: >
      List every Agreement that has at least one AgreementIssue whose status is open.
      Show the partner's name, the issue and the day it was raised, oldest first.
    uses: [Agreement, AgreementIssue.status, AgreementIssue.raised_on, Partner.name]
    params:
      partner: "Optional. One partner's key, like globex. Left out: every partner."
    run:
      connection: acme_warehouse
      sql: |
        select p.name, a.agreement_id, i.title, i.raised_on
        from agreements a
        join partners p on p.partner_id = a.partner_id
        join agreement_issues i on i.agreement_id = a.agreement_id
        where i.status = 'open' and ({{partner}} is null or p.partner_id = {{partner}})
    owner: Priya Shah
    review_by: 2027-03-01
```

- **Who stands behind it**: the three grades a metric has, in a `questions:` section of `trust.yaml`. An AI's save is **proposed**, a person's **accepted**, and a person's confirmed check (`record_check` with `kind: question`, or **I checked it…** on the page) **checked**.
- **When a check lapses.** The check covers the recipe (`answer`, `uses`, `params`, `run`) and each definition it uses (a metric's or a function's recipe, an entity's binding, a field's type, key and values, a link's target and join). When one changes, the AI says "Was checked by Priya Shah on 1 Dec 2026. AgreementIssue's data changed on 9 Dec, so the check no longer stands", W113 says so and Needs you lists it. Changing only how people ask (`asks`, `also_asked`, `caveats`, `owner`) keeps the check. Past its `review_by` date the grade stays, W166 says so, and the AI no longer says "Checked answer".
- **A recipe in steps** (0.4.37): when the answer takes several calls on MCP servers, `run.steps` lists them, up to 6, in order. Each step is `{tool, params}`, with `keep` (what to pass on, in words), `description`, and its own `connection` when it calls another server than the run's. A param `from step 1` is a value the AI takes from that step's answer, never the words. `can_answer` and `describe` number the steps and give each its MCP source's `connect` block. A copy older than 0.4.37 can't read a questions file with `steps` (W153 says so).

```yaml
questions:
  - question: latest_study_and_trust
    asks: Did a customer's latest study finish, and can we trust it?
    answer: Say when the newest study finished, its fit, and whether its accuracy check passed.
    uses: [Study]
    params: { customer: "The customer's id on the platform, like globex." }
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
```

- **The checks**: E002 (a name another definition has, in any case), E045 (a name in `uses` that isn't here), E046 (`run` on no source, or a `run` that isn't one query, one tool or up to 6 steps), E008 and E012 (a step on a source that isn't here, isn't an MCP server, or names no tool), E047 (a query that doesn't only read), W187 to W193 ([Validation codes](#validation-codes)).
- **The ops**: `add_question` and `set_question` (experimental); `kind: question` on `record_check`, `set_review_by`, `set_owner`, `add_decision`, `set_extra`, `set_private` and `set_retired`.
- **`can_answer(question)`**: before an AI answers a question about numbers or rows, it asks Lorefile. The answer starts with one `say` sentence the AI repeats:

```
can_answer("which agreements have an open issue with Globex?")
  → checked · "Checked answer. Priya Shah checked this recipe on 1 Dec 2026 against acme_warehouse. Re-check by 1 Mar 2027."
can_answer("how many agreements did we sign with Initech this year?")
  → covered · "No known question. Built from Acme's definitions: Agreement (accepted), Partner (accepted). Nobody has checked this recipe."
can_answer("what is our churn by partner?")
  → partly · "Lorefile can't cover this yet. 3 things are missing."   (nothing is called "churn", Partner has no data, …)
```

  `known` is the recipe, never a result; `covers` and `missing` say what the space has and lacks. A question about another span of time ("this year" against "this quarter") is another question, and a retired one is no answer. When a definition the recipe uses has an open flag ([When an answer is wrong](#when-an-answer-is-wrong)), the answer says so after `say` and gives `flag_at`. It reads the space's files only and can't read a row, and takes a question of at most 1,000 characters. A private known question, or one on a private definition or source, is left out for a caller who may not see private definitions. A self-test: `list(kind="question", test=true)` lists the checked questions' words, and `can_answer(question, uses=[…], test=true)` compares what an AI would use with the recipe's `uses`.
- **The page**: **Known questions** takes the place of How to use it under Use, with **Try a question** (it calls `can_answer`, as an AI would), each question's Recipe, Uses, Checks and YAML, and **I checked it…** with a re-check date. Over HTTP, Claude and ChatGPT draw `can_answer` as a card.

### An action

```yaml
action: switch_supplier
description: Move a Part from one approved Supplier to another.
inputs: { part: Part, from: Supplier, to: Supplier }
effects:
  - remove: { relationship: supplies, from: from, to: part }
  - create: { relationship: supplies, from: to, to: part }
checks: [SC-041, SC-042]
approvals:
  - by: Procurement Lead
```

**Who approves** (format 5). `approvals:` is a list of entries, each `{ when, by }`: `by` is a name, a list of names (each of them approves), or `nobody`, and `when` is a rule over the action's inputs. The first entry whose `when` holds applies; an entry with no `when` covers everything else, so it goes last. Format 4's one line, `requires_approval_from: Procurement Lead`, is one entry with no `when`, and `lorefile migrate` writes it so, word for word. A check answers the name that applies in `requires_approval_from` (MCP `validate`, the page's Try it, the CLI's `approval:` line), and the entry in `approval: { by, entry, of, when }`.

```yaml
action: refund_order
description: Give a customer money back on an order.
inputs: { order: Order, amount: number }
may_be_called_by: [support-agent]
approvals:
  - when: amount < 50
    by: nobody
  - when: amount <= 500
    by: Store manager
  - by: Owner                 # no `when`: every other refund
```

```
$ lorefile check refund_order order=O-2 amount=300 --caller support-agent --dir spaces/shop
✓ refund_order may proceed: all 0 rules hold.
approval: Store manager (entry 2 of 3: amount <= 500)
caller: support-agent may call this action (as said)
```

One entry with no `when` answers its `by` exactly as written, so a moved action answers as it did in format 4, and `by: nobody` alone is no approval at all. A `when` the inputs can't settle (a field the row left out, an input not given) makes the check unknown and names what to fetch; Lorefile never skips to a later entry, which could name a lesser approver. Write `has(order.total) && …` when a row without the field is meant to fall through. Nothing is guessed from words: a `by` that reads as a sentence is warned about (W160), and `validate` says when a list can't work (E040) or doesn't say who approves otherwise (W159). People counts each name in `by` exactly ("approves 14 actions"). `describe` gives each entry with its words ("Store manager when amount <= 500") and what agents may do in three words: run, ask first, or never.

**Who may ask** (format 5). `may_be_called_by:` lists the callers, by the names agents give, that may ask for an action; `[nobody]` means no agent may, and a person does it by hand. With no list, any caller may. A check takes `caller` (MCP `validate`; `check --caller` on the CLI): a caller not on the list fails, and a check of a limited action with no caller answers unknown. A function's own `may_be_called_by` counts too when the action's `does:` picks it, in a space that is format 5 on disk: the caller must be on both lists. Over stdio, the CLI and the agent token, `caller` is taken as said (`known_by: "said"`); over an OAuth connection the caller is the name a person sets for it as **Acts as** (on the Allow page, or in Settings › Connections), never the name the app gives itself (`known_by: "connection"`), and a different `caller` is ignored with a note; a connection with none can't ask for a limited action. `lorefile mcp --as support-agent` binds the caller for a stdio launch. An app with its own sign-in can hand Lorefile a caller it verified (the library's `Inputs::verified`, a server's `identify` hook, below in "Use it from Rust"): `known_by: "connection"` too, and the answer says who verified it and when, `verified_by` and `verified_at` (0.4.5, experimental). Lorefile is not the lock: it never runs the action, so the system that does is what stops a caller; `may_be_called_by` is a guardrail for agents that cooperate, like every other rule here. A change to an action's `approvals:` or to who may call an action or a function always waits for a person, whatever the server's edit mode. Private definitions (`private: true`) are a key format 5 reads and keeps, but 0.4.0's checks don't honour it yet.

**Every rule on what an action takes runs by itself.** `check` (the CLI, MCP `validate`, the page's Try it) runs:

- every rule whose `applies_to` is the action;
- every rule on each input's entity, on its parents, and on its links: the set `constraints_for` finds for that entity;
- a link's rule only when the action creates that link (its `effects`), or when both its ends are inputs, one each. One whose other end is not an input is left out, never run as "could not evaluate": nothing tells the check which row is at that end. Nor is one on a link the action removes, since a rule on a link is about the link existing. `describe` lists these under `not_run`, with why. On two inputs no effect links, it runs only when their rows are linked: the link's own table (`source:` with `from_key` and `to_key`), read here, has the pair, or one row names the other by the other's key (`subscription.plan_id` for a Plan keyed by `plan_id`). Rows that say they are not linked mean the rule is about another pair, so it does not apply, and the answer's notes say why ("SP-003 is a rule on the link `Subscription.on_plan`, and `subscription` = SUB-3001 and `plan` = PLAN-ENT are not linked (SUB-3001's plan_id is PLAN-STARTER), so it does not apply here"). Where nothing here can tell (the link's table is not read here, or a row passed inline does not name the other), it runs, and its result says "treated as linked; the link was not looked up". A row's own key never counts as naming the other: when both entities are keyed `id`, only the link can say which field holds the other's key, with `via:` (`for_workspace: { to: Workspace, via: workspace_id }`, format 4), and then `c2`'s `workspace_id` of `ws2` means `c2` and `ws1` are not linked. `validate` warns about a guarded link whose ends are keyed by one name and have no `via:` (W135). A rule that the two inputs must be linked ("the connector paused is this workspace's") is a condition for the step: write it on the action;
- a kind's rule when the input's row is of that kind (its `where` matched, or the agent said so with `kinds`);
- every rule `checks` names, which still adds to the set: a rule on something that is not an input, say.

So `checks: [SC-041, SC-042]` above is needed only for rules on neither the action, a Part nor a Supplier. **Where a rule goes:** always true of the thing → on the entity; a condition for one step → on the action; a skip is for a real exception, with its reason. "Refunds need a paid order" is a condition for refunding, so the ecommerce example writes it on `refund_order` (`order.payment_status == "paid"`), and cancelling an unpaid order never meets it. "Suspended suppliers get no new business" is a condition for the supplier that gets the part, so the supply-chain example writes it on `switch_supplier` as `to.status != "suspended"`: on Supplier it would also run on `from`, and moving a part away from a suspended supplier, the very thing a suspension calls for, would be blocked. A rule true for several steps belongs on the entity, not on one action that the others borrow through `checks`: a new action then runs it without being told, whatever it calls its input. `validate` warns when an action borrows a rule on another action that reads an input name it has not (W134). **An action skips a rule only with a written reason**, when it is the real exception to a rule that is true of the thing, such as the one action that repairs what the rule forbids:

```yaml
action: assign_customer
inputs: { order: Order, customer: Customer }
skips:
  - id: OR-002              # "Every order has a customer", a rule on Order
    reason: "This is how an order without a customer gets one."
```

**An action names the function that does it** with `does:` (format 4). The action is the gate; the function is the operation, and Lorefile never calls it:

```yaml
action: start_model_run
inputs: { run: ModelRun }
does:
  - { when: 'run.kind == "train"', function: train_model, with: { study_id: "{{run.study_id}}" } }
  - { when: 'run.kind == "accuracy"', function: check_accuracy }
```

`does: send_report` is enough when one function always does it. `with:` fills a function input from `{{input}}` or `{{input.field}}`; an input without one is filled by the action input of the same name, or by its one input of that entity. `validate` refuses a `does:` naming no function (E031) or one whose inputs can't be filled (E032), and warns when the function writes back an entity the action doesn't take (W140). `describe(action)` returns each function's contract, so an agent knows what to call once the check passes and approval is given. A function may write back several entities (`writes_back: [{entity: ModelRun}, {entity: Model}]`), be several calls (`runs: {kind: mcp, server: billing, steps: [{tool: create_invoice}, {tool: finalize_invoice}]}`), and say who can make the call (`auth: session_only | api_key | oauth | none`).

**An input that is one of several entities, optional, or a value** (format 4). A decision can come from an email, a chat thread or a call; a proof client may not exist; a deal moves to a stage that is a word, not a row:

```yaml
action: capture_decision
inputs:
  source: EmailThread | ChatThread | CallNote   # one of several
  proof_client: Client?                         # may be left out
  decided_on: date                              # a value
---
action: move_deal
inputs:
  deal: Deal
  target_stage: enum[open, won, lost]
  amount: { type: number, optional: true }      # the long form, kept as `number?`
```

An input that takes one of several entities is read as the one `kinds` names (`--kind source=ChatThread` on the CLI), else the one whose rows read here have the key, else the one that declares every field the row carries; when that leaves more than one, the check asks for `kinds`. The rules on that entity run and the others' do not apply, and the answer says which it was read as. An optional input left out is null to a rule that names it (`proof_client == null || proof_client.anonymised`), and the rules on its entity do not apply. A value input (string, integer, number, boolean, date, datetime or `enum[…]`) takes the value itself (`target_stage=won`); one that is not what it takes refuses the check in words ("`target_stage` takes one of open, won, lost"), and a rule reads it as it is. `describe` gives each input's `input_kinds` and how to pass it. `validate` says when an input names no entity, an enum lists no values or one of several is a value (E005), and an effect's ends stay inputs of one entity each (E007). One action replaces one per source, and a row of nulls for "no decision".

The Google Ads and Meta Ads packs ship one. "Campaigns in a running experiment are frozen" (GA-012, MA-010) is true of a campaign in a test cell whatever changes it, so it is on Campaign, and every change runs it, a new one too. Reading is the exception:

```yaml
action: read_performance
inputs: { account: Account, campaign: Campaign, readout: Readout }
skips:
  - id: GA-012
    reason: "Reading a campaign changes nothing in it, so it cannot spoil an experiment; reporting on a test cell is how the experiment gets its read-out."
```

Each rule in the answer says why it ran (`because`: "`order` is an Order", "it is on the action", "listed in `checks`"). In a space written before format 3, a rule Lorefile 0.2.0 did not run there (not on the action, not listed, not a kind's) also says so with what to do (`upgrade`: "runs since 0.3.0 because `order` is an Order: move it onto the action or add a skip"), on the page's Try it, over MCP and on the CLI.

The answer says so ("skipped OR-002: This is how an order without a customer gets one."), and so do the action's page, the guardrail's Checked by, and MCP `describe`. A skip with no reason is an error (E028) and skips nothing; one naming a rule the check would not run anyway, or no rule, or one `checks` also lists (it still runs), is a warning (W128). A person adds or takes back a skip on the action's page (Skip…, Run it again), an agent with `propose_patch` (`add_skip {action, id, reason}`, `remove_skip {action, id}`), and a sheet in the actions sheet's `skips` column. An agent's skip always waits for a person, even on an `--allow-edit` server: `add_skip`, `remove_skip` and any agent change that alters an action's `skips:` (through `propose_change` or a batch) are queued, because a skip switches a guardrail off for that action. `skips:` arrived in format 3. A guardrail no action's check runs at all gets W127, and the Guardrails screen's Coverage lists it.

- **A link name two entities declare** (`offloaded_from` on PassengerOffload and on CargoOffload) is the one whose start the effect's `from` input is, so each area's action reads its own link and adding a folder never changes how another's action reads. When the inputs can't tell (they fit neither, or both), `validate` names both entities (W107): write the one you mean, `PassengerOffload.offloaded_from`, in the effect. A guardrail's `applies_to` written with the bare name can't tell either (W125); `check` still finds it through the link the action makes.
- **A kind's guardrail** (AnnualLeave's, on an action that takes any Absence), found by itself or listed in `checks`, applies only to an input row of that kind: for a row of another kind it is skipped, and the answer's notes say why, never "could not evaluate". If none of the action's inputs can ever hold that kind's rows, `validate` warns (W126).

### Retired definitions

Over the years of a frozen format, definitions get replaced. Deleting one breaks every space, report and agent that names it; `retired:` keeps it, says since when and what to use instead (format 5):

```yaml
# logic/measurement.yaml
metrics:
  - metric: gross_spend
    description: What we paid suppliers, before credit notes.
    source: { connection: erp_files, table: invoices, measure: sum(amount) }
    owner: Finance team
    retired:
      since: 2026-11-03
      use: net_spend
      reason: Gross counted invoices that were later credited.
```

```
$ lorefile describe gross_spend --dir spaces/acme
RETIRED on 3 Nov 2026. Use net_spend.
Why: Gross counted invoices that were later credited.
(the old definition follows, for reading old reports)

# gross_spend (metric)
…
```

- **Where.** On an entity, a field, a link, a metric, a word, an action, a function or a source; `use` and `reason` are optional. Never on a guardrail: a rule runs or it doesn't, and a skip with its reason is how one action leaves a rule out.
- **It never changes a verdict.** A check of a retired action answers as before, with a note: `note: retired on 3 Nov; use switch_supplier`.
- **Where it shows.** `summary` counts retired definitions without showing them ("3 retired, not shown: `describe` says what replaced each."), `search` and `list` put them last, marked "(retired, use net_spend)", and the page greys them, with the successor as a link.
- **W163** names what doesn't add up: a `use:` that names nothing or something retired, or a definition not retired that still points at a retired one (`word vendor means Vendor, which was retired on 3 Nov 2026: point it at Supplier.`).
- **Agents** propose it with `propose_patch` op `set_retired {kind, name, since, use, why}` (`why` is written as `reason:`; an empty `since` brings the definition back). A shipped pack never removes a definition in 0.4.x: it retires it.

### Extra: values no check reads

Some things about a definition matter to people and to other tools, and to no check: an icon, the table's name in the ERP, a team's own code. `extra:` holds them (format 5):

```yaml
entity: Gate
description: "A door from the depot to the yard: one row per gate."
properties:
  gate_code: { type: string, key: true, description: "The gate's code, e.g. A12" }
extra:
  icon: door
  erp_table: ZGATE
```

- **Plain values only**: text, a number, true or false, or a list of them, up to 20 keys and 2,000 characters on one definition. A map, a 21st key or more text is E038. It is not a place for rows, documents or anything secret.
- **No check reads it.** Nothing under it changes a verdict, a mask, a grade or what a check runs, and the rule language can't reach it. A key spelled like a real key of its definition gets W155, so a rule never hides there: "`extra.severity` on guardrail OPS-004 is not read by any check. If you meant the guardrail's severity, write `severity:` beside `rule:`."
- **Kept and shown.** Every edit keeps it; `describe` returns it as `extra`; both exports carry it; `summary`, `search` and `list` never show or search it. The page shows it on a definition's About tab under "Extra · not read by any check", and may read a few names for display (first: `icon`), which are experimental.
- **Where.** On the space (`ontology.yaml`), an area and a sub-area, an entity, a field (in its long form), a link, a field set, a guardrail, an action, a metric and a variant, a function, a source, a word and a decision.
- **Five names are Lorefile's.** On a decision, `accepted_on`, `approved_by`, `confirmed_by`, `confirmed_in` and `reported_by` say when a person accepted it, who approved it under a policy, who said yes in the chat, where a person confirmed it and who typed its words ([Decisions](#decisions-who-decided-when-and-where)). Lorefile writes them; an agent's `set_extra` on them is refused by name; a person may edit them.
- **Agents and sheets.** `propose_patch` op `set_extra {kind, name, key, value}` (an empty value takes the key out); a sheets column named `extra.<key>` reads into that row's `extra:`.

### Private definitions

A field's `sensitivity` masks values. The words a person writes are another matter: a `Client` entity whose description names a client, or a word "school run" that explains why Mondays are blocked. Format 5 keeps a definition private in one of two ways. Both hide it from agents and exports; they differ in whether Share carries the file.

```yaml
# types/client.yaml: hidden from agents and exports, still in the history
entity: Client
private: true
properties:
  client_id: { type: string, key: true }
  name: { type: string, sensitivity: personal }
```

```yaml
# private/glossary.yaml: never leaves this computer
terms:
  - term: school run
    means: Preference
    description: No calls on Mondays before 9:30.
```

| | `private: true` in a shared file | a file under `private/` |
|---|---|---|
| Agents (`summary`, `search`, `list`, `describe` and the rest) | hidden unless they ask | hidden unless they ask |
| Exports | left out unless asked | left out unless asked |
| Share and Push | travels: it is in the history (W161 says so when there is a remote); Push refuses to send a version the remote doesn't have yet, and Push anyway records who decided | stays on this computer, as long as git ignores it (W161 says so when it doesn't); Push refuses a file git tracks that the remote doesn't have as it is, and Push anyway records who decided |
| History and Undo | yes | no |

- **Where the key goes.** On an area and a sub-area, an entity, a field (long form), a link, a field set, a guardrail, an action, a metric, a function, a source, a word, one entry of `decided:`, and a `uses:` line (`{ pack: personal, private: true }` makes the whole base private). A private area takes its entities; a private entity takes its fields, its links (and links to it), its rows, the words that mean it and the guardrails on it; a private field set takes its fields on every entity that includes it (0.4.35); a private field takes the guardrails whose rule reads it. Nothing else follows: an action that takes a private entity stays, and an agent reads its input as `(private)` (W162 says so, so you can mark the action too).
- **Private changes what is shown, never what a check answers.** A private guardrail runs and counts. Without `include_private`, its line in a check carries the id and the result and holds back the name and the words (`EN-009 fail (a private rule stops this; ask the owner)`).
- **Who may ask.** Every tool that shows definitions takes `include_private: true`. stdio, the CLI (`--include-private`), the agent token and a named token made with `--private` may pass it. An OAuth connection (ChatGPT, Claude) may only once a person ticks "May read private definitions" for it in Settings › Connections; until then it gets the answer without them and a note saying `include_private` is not allowed on this connection.
- **What an agent reads without it.** `summary` leaves private things out and counts them ("Not shown: 1 private entity (4 fields), 1 private word"), and the summary on a budget counts them under `Left out:`, numbers only. `search` and `list` never return one. `describe`, `instances`, `constraints_for`, `where_is`, `neighbors`, `path` and a check (its `kinds` too) answer a private name exactly as they answer a name that isn't there, so a guess is never confirmed; in a space that keeps private definitions each such answer ends "If it may be private, ask with include_private: true on a local connection." An answer says your word back only where it repeats it ("Nothing named 'Client'"); anywhere else a private name reads `(private)`, whatever you sent. A name is hidden where it is written as it is, or as an entity's or word's capitalised plural ("Clients"); in lower case or inside a longer word ("the client", "Clientele") it is an everyday word and is not hidden, so keep private names out of prose you share. `search`, `list`'s `q` and a summary's `task` match a shown definition's text as you read it, a private name in it already `(private)`, so a private name that a description mentions finds nothing there either. A kind that picks its rows by a private field says that it does, never which field or value ("Client's rows where a private field has a certain value"): `instances` and `query` still list them, and where you read the rows yourself `where_is` says to ask the owner; and `query` refuses DuckDB's own copies of a view's text there (`duckdb_views`, `sqlite_master`), which would say it (0.4.39). The SQL door (`query`, `tables`) holds no private definition, view or column, and the `ontology://` resources never hold one. `where_is(url)` never names a private source or what it holds.
- **What an agent may change.** `propose_patch` refuses an op on a private definition by name ("Client is private here. Ask with include_private: true on a local connection."), and so do `learn_run` (before a claim is compared with anything, so `already_known` is never said about one) and `learn_file`. `propose_change` refuses a file that holds a private definition ("use propose_patch"). The op `set_private {kind, name, field|link, on}` marks one; turning private **off** always waits for a person, even on a server that writes clean changes, and so does a `propose_change` that takes the key out, a file moved out of `private/`, a `uses:` line losing `private: true`, or removing or renaming a private definition. A rule, `when`, metric `sql`, `filter` or `measure`, kind `where` or field `column` an agent writes that names a private field is refused the same way. And on a space that keeps any private definition, every change from a connection that may not read private definitions (an OAuth connection with "May read private definitions" off) waits for a person, whatever it touches, even when that connection may write straight in: a change nobody writes can't be read back. For a caller that may read private definitions (stdio, the CLI, the agent token), private is what is shown by default, not a lock.
- **Exports** (Ossie, Turtle and its SHACL shapes) leave private definitions out, with a count in the export's notes; an action that takes a private entity is left out too and named, and a kind that picks its rows by a private field is written without its `where:` and named. A private name that a shown definition's prose mentions (a description, a rationale, a note, a guardrail's name) reads `(private)` in the export, as an agent reads it ("Ask the (private) first."). An enum's values, a rule's expression, a unit, keys and IRIs are written as the space has them, since another tool reads or runs them, so a value that is also a private name shows there; an entity's inline rows keep their values too. The CLI's reads (`summary`, `describe`, `search`, `neighbors`, `rules`, `where`, `check`) write that text the same way unless you pass `--include-private`. `lorefile export --include-private` writes them each marked private, so an import makes them private again (Turtle carries the mark on entities, fields, links, guardrails and words). The Markdown export (`export --markdown`) follows the same rule: private definitions are left out and counted, and a private name a shown note's text mentions reads `(private)`, or with `--include-private` everything is written, each private definition with `private: true` in its front matter. Reading the notes back, an unchanged `(private)` is no edit; an edited description that still shows one is not read, since the note can't say which name stood there (export with `--include-private` to edit it).
- **`private/`** may hold any file, in the usual folders (`private/types/`, `private/glossary.yaml`). Rows may be kept there too (`private/data/orders.csv`, off Share and Push): whoever may read the entity they belong to reads them, so mark it `private: true` when they are private as well. No source reads a `.yaml` or `.yml` file as rows, here or anywhere, so a private definition's text is never shown that way (0.4.39). A new history's `.gitignore` lists `/private/`. In a repository you made yourself, add that line too: `validate` warns (W161) when git tracks a file under `private/` or would add one. The grades of private definitions live in `private/trust.yaml`, never in `trust.yaml`. A shared file may not need a file in `private/` (E041): `validate` compiles the space a second time without that folder, since a teammate opens the shared copy without it.
- **The page** shows everything, each private definition tagged "private". Settings › Share this space says how many files a push carries, which stay on this computer, and which `private: true` definitions will travel with their files. Push refuses to send one the remote doesn't have yet (since 0.4.4): the card lists each with Move to private/, Turn private off and Stop tracking it, and Push anyway… records who decided ([§11](#11-keep-the-history-and-share-it)). Something already pushed can't be unshared: marking it private later hides it from now on.

### Previews

A preview is how a 0.4.x release tries out a new key without changing the format: a space turns it on by name, and may turn it off again. 0.4.0 to 0.4.3 shipped none; 0.4.4 ships `extend@1` ([Add to a used entity](#add-to-a-used-entity)), `review-by@1` ([Review dates](#review-dates)) and `origin-policy@1` ([Origin and policy](#origin-and-policy)); 0.4.22 adds `known-questions@1` ([Known questions](#known-questions)); and [`stability/previews.txt`](stability/previews.txt) lists the ones a release has.

```
$ lorefile preview list
extend@1               since 0.4.4  off  used in 0 places
    Add fields and rows to an entity from a used pack or space (`extend: true` on an entity), without copying it.
review-by@1            since 0.4.4  off  used in 0 places
    A review date, `review_by:`, on a definition or a decision: validate, summary, describe and check say when one is past.
origin-policy@1        since 0.4.4  off  used in 0 places
    Where a decided fact came from (`origin:` on a decision) and a `policy:` in ontology.yaml on which changes an Accept may not land or that need several people.
known-questions@1      since 0.4.22 off  used in 0 places
    Known questions: what people ask, the recipe that answers it and who checked it, in a file of `questions:` (and `questions:` in trust.yaml). MCP `can_answer` finds them.
This space turns on: nothing
```

- **Turning one on.** `lorefile preview on <name>` writes it into `preview:` in `ontology.yaml` (a list of names, each with an optional revision, `<name>@2`; none means `@1`), and `lorefile preview off <name>` takes it out. Settings › Previews has an On/Off switch for each. Only a person turns one on: an agent may propose it (`propose_patch` op `set_preview {name, on}`), which always waits for a person.
- **What it costs.** A copy of Lorefile that doesn't have a preview the space turns on (an unknown name, a newer revision, or one it replaced or withdrew) refuses the whole space in one sentence (E036); it never guesses. W153 says a preview is on (it may change or be withdrawn before the next version that changes the format, 0.5); W154 says one is on and nothing uses it. Shipped packs never use one.
- **Its keys.** A preview's keys are real, strict keys: in a file, one is an error unless the space names the preview (E037), and a space built on a base that uses one must name it too. A check answer that read one lists the preview in `previews`. `lorefile migrate --preview <name>` moves a space from one revision of a preview to the next.

### Announced changes

An unchanged space, asked the same check with the same rows, gives the same verdict in every 0.4.x release. A fix that has to break this is announced in the CHANGELOG under "Checks whose answer changes" and in [`stability/verdict-changes.toml`](stability/verdict-changes.toml), and `lorefile validate` names each place in your space it changes (W156) until you say you have seen it.

0.4.0 announces one: in a format 5 space, a pipe or a backslash inside a part of a composite key is written with a backslash before it (`a\|b`, `a\\b`), wherever a row key is written: a waiver's `row`, a key passed to a check. W156 names each composite-key entity and each waiver whose keys in the files read differently. A format 4 space read by 0.4.0 keeps its verdicts; the change applies once the space is format 5 on disk.

Say you have seen them in one of three ways, each of which writes `checked_with:` in `ontology.yaml`, and W156 then names only changes announced after that version:

- `lorefile validate --seen` ("checked_with: 0.4.0 written to ontology.yaml; W156 now names only changes after it");
- the page's **Seen, stop asking** button, under Needs you and above the diagnostics;
- `lorefile migrate`, which sets it to the version that ran the move.

```yaml
# ontology.yaml
format: 5
checked_with: 0.4.0
```

`checked_with:` changes which warnings show, never a verdict. A space without it has seen nothing.

## Data sources: the DuckDB door

The ontology is small and lives in git; the rows are big and live elsewhere. A `source` says where. Kinds DuckDB reads inside the binary are **readable here**: `validate` checks real rows, `instances` lists them, and `query` joins them. Any other kind (`snowflake`, `bigquery`, …) is declared for agents, which fetch the row with their own connector and pass it inline to `validate`.

| Kind | YAML | What the binary does |
|---|---|---|
| `csv` | `path: data` (folder) | Reads `data/<table>.csv` in plain Rust; also a DuckDB view for SQL |
| `parquet` | `path: data` (folder) | `read_parquet('data/<table>.parquet')`; a table may also be a glob like `parts/*.parquet` |
| `duckdb` | `path: data/erp.duckdb` (file) | `ATTACH … (READ_ONLY)`; table is `name` or `schema.name` |
| `postgres` | `env: ORDERS_PG_URL`, `schema: public` | Loads the `postgres` extension and attaches read-only using the libpq connection string in that env var |
| `s3` / `httpfs` | `path: s3://bucket/prefix` or an `https://…` base | Loads `httpfs`; `read_parquet('<path>/<table>.parquet')` |
| `mcp` | `server: meta-ads` | Nothing is read here. `where_is` tells the agent which tool to call on that MCP server, with which params |
| `from_user` | nothing else | Nothing is read here, ever. The rows arrive as a file a person gives the agent (a chat upload, an export); `where_is` says to read it with the agent's own tools. Made by `learn_file` as `user_files`, one per space |

```yaml
# sources/parquet_files.yaml
connection: parquet_files
kind: parquet
path: data              # Supplier.source.table: suppliers → data/suppliers.parquet
```

```yaml
# sources/orders_pg.yaml — credentials never live in the repo
connection: orders_pg
kind: postgres
env: ORDERS_PG_URL      # export ORDERS_PG_URL='postgresql://user:pw@host:5432/erp'
schema: public
```

```yaml
# sources/lake.yaml
connection: lake
kind: s3
path: s3://acme-erp/extracts
region: eu-west-1       # optional; endpoint / url_style for MinIO or R2
# credentials: AWS_ACCESS_KEY_ID / AWS_SECRET_ACCESS_KEY / AWS_SESSION_TOKEN in the environment,
# or `credential_chain: true` to use the AWS SDK chain (profiles, SSO, instance roles).
```

```yaml
# sources/meta-ads.yaml — the rows live behind another MCP server the agent already has
connection: meta_ads
kind: mcp
server: meta-ads         # the server name as the agent has it configured
url: https://mcp.ads.example     # optional (0.4.37): where a person connects it, never with a login
sign_in: each_person             # optional: each_person (the default), shared (W198) or none
connect: Add it as a connector in your AI app and sign in with your own ads account.   # one line; never a key, a token or a header
```

An entity binds to a source with `source: { connection, table, key, columns }`. `columns` maps property names to column names when they differ; the view renames them so rules and SQL see property names. Relationships bind edge tables the same way with `from_key` / `to_key`.

An entity on an `mcp` source binds with `tool` and an optional `params` map instead of a table:

```yaml
source:
  connection: meta_ads
  tool: get_campaigns
  params: { account_id: "act_<Account.account_id>", limit: 100 }
```

`where_is("Campaign")` then answers `readable_here: false` with `server`, `tool`, `params` and a `hint` that spells out the call: "Call tool `get_campaigns` on the `meta-ads` MCP server with params {…}". The agent fetches the row there and passes it inline to `validate`. The validator requires `server` on every `kind: mcp` source (E011) and a `tool` on every entity bound to one (E012). This is how the [packs](#packs) work.

**What SQL sees.** `query` runs DuckDB SQL over:

- the ontology as tables: `nodes` (types), `properties`, `edges` (relationships), `constraints` (rules), `actions`, `sources` (with each source's `server`, `owner`, `authority`, `sensitivity` and `retention`, and its settings without a value that could be a secret);
- one view per readable type or relationship, named after it: `Supplier`, `Part`, `supplies`, … Inline `instances:` become small tables too.

```sql
-- which rules govern each type, and how many rows each type has
select n.name, n.source_kind, c.id, c.severity
from nodes n join constraints c on c.applies_to = n.name
where n.readable_here order by 1, 3;

-- rules joined to rows: tier-1 suppliers that break the lead-time warning
select s.name, s.lead_time_days, c.id
from Supplier s join constraints c on c.id = 'SC-042'
where s.tier = 1 and s.lead_time_days > 30;
```

Rules of the door: exactly one `SELECT` or `WITH` statement (anything else is rejected before DuckDB sees it), sources are attached read-only, results are capped at 500 rows, and dates, timestamps, decimals and nested values come back as JSON strings, numbers and arrays. Column discovery: `select * from information_schema.columns where table_name = 'Supplier'`, or the `tables` tool. The `postgres`, `httpfs` and `aws` extensions are downloaded from extensions.duckdb.org the first time they are needed (about 20 MB, cached in `~/.duckdb`); `parquet` and `json` are compiled in. A SELECT can still read any file the process can read (`read_csv('/etc/hosts')`), so treat `serve` as a local tool: it binds to 127.0.0.1 only.

**Build notes.** DuckDB is compiled from source by the `duckdb` cargo feature, on by default. On a 12-core Apple Silicon Mac with rustc 1.87: `cargo build` 2m50s and `cargo build --release` 2m57s from a clean checkout (DuckDB's C++ is the bulk of both; incremental rebuilds of this crate take seconds). The release binary grows from about 6 MB to about 40 MB, and still starts and answers a `check` in under 50 ms. `cargo build --no-default-features --features cli` gives a small CSV-only binary in under a minute, with `query` reporting that it was built without DuckDB (with no feature at all, `--no-default-features` builds only the library, [Use it from Rust](#use-it-from-rust)); `cargo test --no-default-features --features cli` runs its tests, each one that needs DuckDB, RDF or `.xlsx` sheets left out ([tests/README.md](tests/README.md)). The crate pins `rust-version = "1.87"` with `resolver = "3"` so cargo picks dependency versions that compile on that toolchain (`duckdb` 1.10506 = DuckDB v1.5.6; `uuid` is pinned in `Cargo.lock` for the same reason). No system DuckDB is needed; if the bundled C++ build ever fails on a platform, `libduckdb-sys` also supports linking a system library via `pkg-config`.

DuckDB is **fenced**, always: once a space's views are built, the catalog may touch only the files those views read, one by one (a pattern such as `orders_*.csv` is the files it finds; one that comes later is in the next answer, and so is a file that wasn't there yet), external access is switched off and the configuration is locked, so a `query` cannot read other files on the machine, install extensions or reach the network. A space whose fence cannot be set gets no SQL door at all. That is why the door reads only local files (csv, parquet, `.duckdb`): Postgres, S3 and HTTP sources are declared so `where_is` can point at them, and agents read them with their own connectors.

## The web page

`lorefile serve --dir ./ontology` opens a guided workspace at http://127.0.0.1:7070. It is organised around putting the ontology in place, not around the data model:

- **Home** is the landing page: the space's entities as tiles on an isometric plane, the sources they read underneath and the agents that wrote here above, with a traffic light on anything that needs a person: ✗ wrong (agents may get wrong answers), ! look at it, ✓ a person stands behind it, and no badge when there is nothing to fix and nobody has graded it. Each tile carries a glyph guessed from the entity's name, its metric, guardrail and action counts, and "no data yet" when nothing is bound. Click a tile for its card (the reasons in words, its source and metrics with their grades, an owner or a description to fill in right there); Enter or double-click opens its page. Waiting proposals are drawn as dashed ghosts with the agent's monogram. Over 60 entities, the fit view shows each area's most important entities and a "+N more" tile, zooming out shows areas, and zooming in shows everything in view. Over 150 entities it opens on the areas themselves: an area with sub-areas is one tile ("Baggage · 60 entities · 8 sub-areas"), lines between areas are bundled into one each, entities appear as you zoom in, and a corner map shows where you are; Find (`/`) flies to an entity, and List (`L`) is the same picture as a table. **Graph** opens on **Everything**: every entity a circle in its area's colour inside its area's disc, every link a line (far out, one line per pair of areas), names as you zoom in, Find to fly to one, and a click for its card; it is the page's own drawing, so it works offline. **Around one entity** puts one entity in the middle and draws everything it touches: links out on the right and in on the left, each in its own row with its name and cardinality in words ("many quotes → one opportunity"), so no two labels overlap; its metrics, functions, guardrails and actions above; its source, parent and kinds below. Clicking a neighbour moves the centre (and the address, so Back and Forward work); more than 12 neighbours are grouped by link name, and around a hub by area; **+ one more step** (`E`) adds the neighbours' neighbours. On a phone, and for screen readers, the same content is rows. Neither ever shows a row value or a metric's value.
- **Panels fold**: the menu to a rail of icons (`[`), the right panel to a strip that names what is selected (`]`), and the list column on Entities, YAML files and Actions. The page keeps the choice in this browser; until then the menu folds below 1100 px. The header stays on one line: counts, then the meter, then Reload and Summary.md (into a "⋯" menu) give way as the window narrows.

- **Build**, eight steps with live status, each a list, the item you picked with its tabs, and Notes beside it (0.4.21): **Sources** (where the rows live), **Entities** (each entity with a plain-English description, its fields, links, guardrails, data and YAML), **Links** (a relationship builder and one sentence per link), **Logic** (metrics: what counts and where the number comes from, each with its own page; functions: what can be run and which tool does it), **Words** (every also-called word and the entity it means, with its grade), **Guardrails** (rules grouped by what they apply to, a builder that writes the expression for you, and the expression itself one click away), **Actions** (what agents may do, with a try-it form that runs the same `validate` an agent runs), **People** (who owns and decides what, and what only a person can settle: two spellings of one person, things owned by someone who left; 0.4.21).
- **Use**: **Agents** (the MCP tools, connect commands, an inbox of changes agents proposed, and an activity log), **Data & SQL** (DuckDB over the ontology and every readable source; not shown in a build without DuckDB).
- One vocabulary, three places: an **entity** on the page is an `entity:` block in YAML (format 4 wrote `type:`), and a type to some MCP tools and ops (`where_is(type=…)`, `add_type`), whose names are stable from 0.4.0. The page and the files use the plain word.
- **Use**: **Known questions** (0.4.22: the questions people ask, their recipes and who checked them, with Try a question; it took the place of How to use it), **Agents**, **History** (every change, Show and Undo), **Data & SQL**, **YAML files** (every YAML file, with a note on what each folder is for) and **Settings** (history and sharing: Share to any git address, Push, Pull, and how many drafts and proposals wait to join `main`; your name, typed and not checked; what this server runs with; how agents connect over stdio or HTTP; Sign out; Export for other tools: Apache Ossie, and OWL, SKOS and SHACL as Turtle or JSON-LD).
- A readiness meter in the header rises as fields get words, links get sentences and entities get tables.

### Editing from the page

Start the server with `--allow-edit` and every description box, link sentence, builder and "Edit YAML" button writes a file. Each change is a small operation (`POST /api/patch`: describe a field, describe a link, add a link, add a guardrail, create a thing, bind a table) that becomes the full new text of one YAML file and goes through the same compiler check as any other write: errors refuse the save and are shown, warnings are allowed. Guardrails are appended as text, so their file keeps its comments; a change to an entity writes that entity's own lines again, in its file's own indentation and list style, and every other line stays. Only when those lines can't be found as text is the whole file written again through the YAML library: key order and indentation kept, comments in that one file dropped. Each accepted change is committed when the space's history is its own (its repository is the space folder or the folder of spaces, which is how a new space starts); there, a person's edits from the page go to their draft branch until they press Publish, so agents never read half-finished work (§11). A space nested inside another project's repository stays uncommitted for `git diff` unless the server runs with `--commit-edits`. `--no-commit-edits` never commits.

Without `--allow-edit` the page is read-only and says so. The login is one shared token, not accounts: on anything reachable from the internet, put HTTPS in front and think about who holds the token before turning edits on ([PRODUCTION.md](PRODUCTION.md)).

### Proposals from agents

An agent calls `propose_patch` with one small fact (`add_source`, `add_type` (with its fields in `properties`, and `key`), `add_property`, `set_source` (with `columns` when a header differs from the field), `add_metric`, `add_function`, `add_term`, `set_property_description`, `add_relationship`, `add_constraint` and the other page operations, or `record_check` to report a check, which is always queued), or with `ops: [...]` for several that depend on each other, planned in order and queued as one proposal with every file in it; or `propose_change` with the full new text of one file, plus a reason; or `learn_file` for a file the user gave it, which builds those ops by fixed rules from the column names. A newer `learn_file` for a file that is still waiting replaces the waiting proposal ("replaced by p-…") instead of queueing a second one. The server's instructions tell agents to offer this the moment the user settles a definition during their work: which event counts as success and where it comes from, which table or tool holds an entity's rows, what a word means. That is the loop: the first report writes the definition down, and the next day's question runs the same way for everyone. When the server allows edits and the change is clean, it is written and logged, and graded proposed; a change to something a person accepted or checked is queued instead. Otherwise it is queued under `<ontology>/.lorefile/proposals/` and shows up on the Agents page; its review screen shows it by meaning (§7), where a person accepts or sets it aside, and accepting writes it through the same checked path. A change with errors is not queued: the agent gets the errors. A proposal made from ops keeps them (or, for `learn_file`, its input without the examples), so it can be applied again to today's files if the space moved on. Over HTTP the result carries `review_at`, a link to its review screen (`accept_at` is the old name, kept). `set_metric` changes a metric's words only (owner, description, caveats, grain, basis). Activity (who changed or proposed what, when) is kept in `<ontology>/.lorefile/activity.jsonl`. The `.lorefile/` folder is local state and is ignored by git.

**Events for a host** (0.4.5, experimental). The activity log is a sentence for a person per line, and a check writes none. A host that keeps an audit log, pings a reviewer when a proposal waits, or counts blocked checks gets the same facts typed, one JSON object per event, beside the log (which stays as it is):

```bash
lorefile serve --events-log ~/acme/events.jsonl      # one line per event, appended; outside the folder, or .lorefile/events.jsonl
```

```json
{"kind":"proposal_created","space":"acme-shop","id":"p-20261207-1402-1","actor":{"name":"support-agent","via":"token","token":"nightly","label":"agent via MCP (token \"nightly\", made 5 Dec)","known_by":"connection"},"files":["types/order.yaml"],"summary":"proposed a note on Order","for":["Sam Lee"],"page":"#review/p-20261207-1402-1","at":"2026-12-07T14:02:11Z"}
{"kind":"check_blocked","space":"acme-shop","action":"refund_order","actor":{"name":"support-agent","via":"token","token":"nightly","label":"agent via MCP (token \"nightly\", made 5 Dec)","known_by":"connection"},"caller":"support-agent","known_by":"connection","verdict":"fail","failed":["RT-002"],"warned":[],"requires_approval_from":"","at":"2026-12-07T14:02:11Z"}
```

| `kind` | When | Beyond `space` and `at` |
|---|---|---|
| `proposal_created` | a proposal is queued (an agent's change, a reported check, a bundle, an import) | `id`, `actor`, `files`, `summary`, `for` (0.4.23: who it waits for, each changed definition's owner, else its area's owner and reviewer; a team is nobody; empty for a private definition), `page` (`#review/p-…`) |
| `proposal_accepted` | a person accepted it and its files were written | `id`, `by`, `commit` (or null), `files`, `partial` (some areas of an import accepted, the rest waits) |
| `proposal_approved` | one of the approvers a space's `policy:` asks for said yes; nothing is written yet | `id`, `by`, `approvals`, `needed` |
| `proposal_dismissed` | set aside ("Not now"); nothing is written | `id`, `by` |
| `proposal_reopened` | a proposal set aside waits again ("Look again"); nothing is written | `id`, `by` |
| `proposal_taken_back` | an accepted proposal is undone ("Take it back"): its files are put back, and it waits again | `id`, `by`, `commit`, `files` |
| `check_blocked` / `check_passed` | a check over MCP, the page or the library: `fail` or `unknown` / `pass` or `warn` | `action`, `actor` (who asked), `caller`, `known_by`, `verdict`, `failed` (blocking guardrails that failed or couldn't be worked out), `warned`, `requires_approval_from` |
| `space_changed` | Lorefile saved the space's files (`outside: false`), or a request found them changed outside it (`outside: true`: then `files` is empty and `by`, `summary` and `commit` are null, since Lorefile doesn't know them) | `files`, `by`, `summary`, `commit`, `outside` |
| `token_used` | a named token, an OAuth connection, or a caller the app's sign-in verified (named by its sign-in): its session's first request, then at most every 300 seconds | `token`, `via` (`token`, `connection` or `host`), `level` (no `space`) |
| `answer_flagged` | a person flagged an AI's answer as wrong (0.4.22, experimental), or added a note to their open flag on the same definitions | `id`, `by`, `about` (each `kind name`; `(private)` for a private one unless private detail was asked for), never the note |
| `flag_closed` | a person closed a flag (0.4.22, experimental) | `id`, `by`, `state` (`fixed`, `right` or `aside`) |
| `review_asked` | a person asked for a review of their branch (0.4.23, experimental) | `id` (`draft-priya`), `person`, `by`, `saves`, `says`, `for` (empty: everyone who may accept but them), `page` (`#publish/of:priya`) |
| `review_answered` | a reviewer accepted it, accepted part of it, or said Not now (0.4.23, experimental); the asker taking it back sends none | `id`, `person`, `by`, `answer` (`accepted`, `part` or `not_now`), `left`, `why`, `for` (the person who asked), `page` |
| `release_marked` | a person marked a release on the page (0.4.23, experimental) | `name`, `id`, `commit` (the commit of main it marks), `by`, `note` (or null) |
| `release_removed` | a person removed a release's name (0.4.23, experimental) | `name`, `id`, `by` |
| `team_tool_called` | somebody's AI, or an app key, called one of the team's other tools, or was refused (0.4.39, experimental; no `space`) | `who`, `app`, `mcp`, `tool`, `ended`, `why`, `args` (their names, never what they held), `ms` |
| `team_tools_changed` | the owner changed something of the team's other tools (0.4.39, experimental; no `space`) | `by`, `said` |

`actor` and `by` are one shape: `name` (the caller a person bound, else the agent's, app's or person's own name), `via` (one word: `token`, `connection`, `client`, `library`, `page`, `cli`, `api`, `host` for a caller the app running the server vouched for, or `other`), `token` (the named token's or connection's name, as `token_used` gives it), `label` (the author as the activity log writes it) and `known_by` (`connection` when a person bound the name, else `said`). So a host joins a proposal, a check and a `token_used` on `via` and `token` without reading the sentence.

**Private definitions stay home by default.** An event reads the space as a caller who may not see private definitions reads it, whoever caused it: the receiver is a log or a collector, not that caller. A file that holds or names a private definition reads `(private)`, a summary that would name one reads "a change to a private definition", a check of a private action names it `(private)`, and guardrails are named by id only. It goes by file: a change to a shown definition in a file that also holds a private one (a private field on a shown entity) reads as private too, so a space that keeps one private field in many files says less in its events. `--events-private` (or `ServeOptions::events_private`, `McpOptions::events_private`, `Space::events_private` in an app) puts the names and words back, in the file and the webhook alike: give it only when whoever reads them may.

Each event is written once the request's answer has been sent, so a slow disk never slows an agent. An `--events-log` that can't be opened stops the start; when Lorefile makes the file it is readable by this user only (a file already there keeps its mode), and it is never written through a link. `lorefile check` on the command line sends nothing. Some things send no event and stay in `activity.jsonl` only: a person's draft (until Publish or Ask for review), a Push (Push anyway too), a check refused before it ran (an unknown action, a missing input), a proposal signed when only its record changes, and a token made or revoked. With the `webhook` Cargo feature, `--events-webhook https://host.example/hook` (or `--events-webhook-file <file>`, for an address with a secret in it, so it stays out of `ps`) POSTs each event as JSON from a thread of its own: no retries, past 1,000 waiting the oldest go and one `events_dropped` event says how many, so the file is the record and the webhook is best effort. Each POST carries `X-Lorefile-Delivery` (`<run>-<n>`, counting up in each run) and `X-Lorefile-Timestamp` (Unix seconds); with `--events-secret-file <file>`, `X-Lorefile-Signature: sha256=<hex>` is the HMAC-SHA256 of `<timestamp>.<delivery>.<body>` with that secret. A receiver recomputes it over the raw body and compares in constant time, refuses a timestamp more than five minutes from its own clock, and drops a delivery id it has seen in that window. The address is HTTPS, or HTTP to this machine. Without the feature the flag is refused, and no event leaves this computer.

**Who asked** (0.4.4). A proposal's author says which agent sent it: `agent via MCP (Claude Code)` over stdio and the agent token, `agent via MCP (token "nightly", made 5 Dec)` for a named token, `agent via MCP (connection "ChatGPT", approved 27 Nov)` for an OAuth connection, `agent via MCP (host "acme-sign-in") as support-agent` for a caller an app's sign-in verified. When a person bound a caller to the connection (`lorefile mcp --as`, `token add --as`, "Acts as" at Allow, or an app's `McpOptions::acts_as`), the author ends with it: `agent via MCP (Claude Code) as Assistant`, so two agents bound to different callers through one client are told apart. The proposal keeps the name in `caller`, and the review shows "checks ran as Assistant". The word "agent" stays first, so the change is graded an agent's, and the commit's author address stays `agent-via-mcp-claude-code@localhost`: the caller is in the name only. A name an agent passes in its own `caller` argument never reaches the author, and a proposal made before 0.4.4 shows as it did.

### Spaces: one server, many ontologies

Point `serve` or `mcp` at a folder that has no `ontology.yaml` of its own and every sub-folder with one becomes a **space**: one ontology per brand, business unit or client. The page gets a switcher at the top (0.4.38: search, spaces under the base they build on, what waits in each, New space); each space has its own URL (`/s/brand-two/`), API (`/s/brand-two/api/…`), DuckDB catalog, proposals inbox and activity log. With `--allow-edit`, "＋ New space…" creates one from business templates ([below](#start-from-a-template)), blank, or as a copy of any other space. An agent's named token, or an app that connects with OAuth, can be limited to some of them (0.4.5, experimental): `lorefile token add nightly --level propose --space acme-shop`, or the boxes on the Allow page; any other space is then 404 to it, as one that isn't there. The folder is one company's **workspace**: its spaces share one login, one team, one set of tokens and connections, and each person opens the spaces the owner gives them, with a role in each ([who opens which space](#who-opens-which-space), 0.4.27, experimental).

**From one space to a workspace** (0.4.27, experimental). A server started on a folder that is itself one space can't hold a second. `lorefile workspace make ./acme-co --from ./acme` moves it, once, into a new workspace folder as `acme-co/acme/`, with the login token, the team, every named token and every connection in `acme-co/.lorefile/`: everybody signs in and connects as before, and the space keeps its id, so `/s/acme/…` and every token's list still match. It copies and checks, and deletes nothing: stop the server on `./acme` first, then serve `./acme-co`, and delete `./acme` when you are happy. The library's `Workspace::make` does the same.

```bash
lorefile serve --dir ./spaces --allow-edit     # spaces/brand-one, spaces/brand-two, …
lorefile validate --dir ./spaces               # checks every space (for CI)
lorefile describe Campaign --dir ./spaces --space brand-two
```

#### Start from a template

Experimental (0.4.27). When you make a space, pick what kind of business it is: **D2C brand** (you sell products online), **SaaS** (customers subscribe to your software), **Services** (managed services, consulting, retainers), **Agency** (you work for brands, and the brands have their own customers), or two of them together. The space starts with the usual entities, each with its key, their links, the business's words, a few guardrails and the questions only you can answer. No made-up company and no rows: everything is yours to rename or delete.

```
New space "sam-co", a software company that also sells managed services
  [x] SaaS   [x] Services
  → 14 entities (Customer and Invoice written once), 7 guardrails, 14 words
    12 questions waiting in Needs you ("Does MRR count annual plans divided by 12?")
    suggested packs: stripe · amplitude · crm (one click each, after)
```

- **What a template is.** Definitions only, in plain format 5 files: every template brings the core (`Customer`, `Person`, `Offer`, the words customer and currency, and a guardrail), its own entities, and the shared parts it needs (`Invoice` with the word revenue; `Engagement`, `Retainer`, `Deliverable` and `TimeEntry` for services and agencies), each written once however many templates you pick. Products, plans and services are kinds of `Offer` (`extends` with `where: {kind: …}`), so a customer can buy both a plan and a service. Revenue means what a shop takes (`Order.total`) or what is billed (`Invoice.amount`, less credit notes), never the price list. Each question is a `decided:` entry with `status: open`, so it lands in To settle and Needs you. Every key's description says to map it to your own system's id (the binding's `columns:`) or rename it, and every link says `via:`, so either is safe; where the rows live is the first thing your AI fills in. The manifest keeps the name you typed, says what the space started from (`extra: {started_from: [saas@1, services@1]}`), and that what the business does is not written yet: a question asks you for it.
- **Copied, not linked.** A template is copied into the space; a pack stays linked (`uses:`), since it describes a tool you don't redefine. A space never changes when a template does.
- **Suggested packs are shown, not added.** After the space is made, its home offers each one ("Use stripe"), added with a prefix where its names would meet the template's (`{ pack: stripe, prefix: Stripe }`).
- **An empty space** (a new one, or one made before) shows "Start from a template" on its home. Picking one there suggests it as one change a person accepts; it never writes straight away, so it works under `--require-review` too.
- **Your AI** reads `list_templates`, and suggests one with `propose_patch {op: add_template, templates: [saas, services], reason}`. That change always waits for a person, even with a `direct` token or edits allowed. On a space that has definitions, what is there wins: the answer lists what it kept (`kept: ["entity Customer"]`) and left out (`left_out: ["guardrail CORE-001 (it is about your Customer)"]`), and the new links point at your `Customer`. In a space with actions the templates' guardrails are left out too, since none of its actions would run them. The agent guidance says to offer the templates before inventing a structure, and an empty space's `summary` says so too.
- **An agency** keeps each client brand in a space of its own (from D2C), so one client's data never sits beside another's: an agency space's home has "Add a client space". Agency and D2C brand picked together means you also sell products of your own, and the page and `list_templates` say so.
- **Elsewhere.** `lorefile templates` lists them; `lorefile init sam-co --template saas,services`; `POST /api/spaces {name, from: "template:saas,services"}`; in Rust, `Template::list()` and `Space::create_from_templates(dir, name, &["saas"])`. An unknown name is refused with the list. How a template is laid out, and how to propose one: [templates/README.md](templates/README.md).

**A space built on others** (format 4). A client space can be the shipped packs plus a shared client layer plus a few values, instead of a copy of all of them:

```yaml
# spaces/acme/ontology.yaml: the whole client space
name: acme
format: 5
uses:
  - { pack: shopify }
  - { pack: meta-ads, prefix: Meta }       # MetaCampaign, meta_pause_campaign, "Meta ROAS"
  - { pack: google-ads, prefix: Google }
  - { space: client-base }                 # a space beside this one
params:                                    # declared by client-base, filled here
  connector_tool: fivetran
  dataset: acme_shop
```

- `{ space: client-base }` names a folder beside this one exactly as the folder of spaces lists it (0.4.29): another case (`Client-Base`), another Unicode form of a letter, a slash (`client-base/`, `./client-base`), a path into it or a hidden folder is no space beside this one, on every computer, even where the disk would open the folder by that spelling.
- **Before:** three packs in one space were nine errors (two `Campaign`s, two `pause_campaign`s, two "ROAS"es), so a client space was a copy with things renamed by hand, and every pack update meant rebuilding each client. **After:** nothing is copied; the used files are read where they are each time the space loads. A `prefix:` renames all of a base's names and every reference to them inside it.
- `{{name}}` takes a param's value in every file (a binding's table `"{{dataset}}.orders"`, a filter, a rule). A variant whose `when` reads only params (`connector_tool == "airbyte"`) and is false here is left out, and `describe` says so. A param nobody filled, or a value the base doesn't allow, is W148. A param's declaration takes `description`, `values`, `default` or `value`; another key (`vlaues:`) is refused in format 5 (E001), and only warned about in a format 4 space (W165).
- A definition the space writes under a used name overrides it, and `validate` says so (W147) with the base version's fingerprint. Recorded on purpose in `ontology.yaml`, `overrides: [{ kind: metric, name: revenue, base: 1a2b3c4d5e6f }]`, it is said no more, until the base's definition changes underneath: then W151 says so, with the new fingerprint to record once the space's is brought up to date.
- **Which one wins** (0.4.4, #75). This space wins; then the first base listed in `uses:`, with every base it builds on, wins over the next. A base brings its own bases with it: when `top` uses `[mid, acme-org]` and `mid` uses `deep`, deep's definitions win over acme-org's, because mid is listed first. When two bases define one name, W147 names both and the path ("entity Lead is in two bases: space deep's (through space mid) is used and space acme-org's is shadowed, because space mid is listed before space acme-org in `uses:`, and a base brings its own bases with it") instead of calling it this space's override; to use the other, list its base first or write the definition here. The order is the one Lorefile always had, now stated: reversing it would change which rule applies in a space whose bases clash. `describe` says where each definition comes from (`comes_from`: "space acme-sales", "space deep (through space mid)", "this space (overrides pack personal)"; the parts are also `overrides`, `shadows` and `same_as`), and so does the page's "from" chip; Settings › Where definitions come from lists the order.
- `lorefile new acme --from client-base --param connector_tool=fivetran --param dataset=acme_shop` makes the client space in one command (`--from pack:shopify` builds on a pack; `lorefile new me --from pack:personal --param owner=Sam` builds one person's space on the personal pack, and with the `extend` preview its rows can be added there too, [below](#add-to-a-used-entity)).

#### Add to a used entity

Preview `extend` (0.4.4, #71). A used definition is read-only, and a space definition with the same name replaces it in full: a one-row `entity: Routine` loses every pack field. With the preview on, an entity that says `extend: true` adds fields and rows to the used entity of the same name instead, and nothing is copied, so the pack's fields, rules and later updates still apply:

```yaml
# ontology.yaml
preview: [extend@1]            # lorefile preview on extend

# types/my-rows.yaml
entity: Project
extend: true                   # adds to pack personal's Project; nothing is replaced
properties:
  rate: { type: number, unit: USD }
instances:
  - { project_id: acme-site, name: Acme Shop site, status: active, rate: 90 }
```

```
$ lorefile validate --dir me
warn  W153: preview `extend@1` is on: it may change or be withdrawn before Lorefile 0.5, …
✓ valid · 7 types · 5 relationships · 6 rules · 4 actions · 0 sources · 0 errors · 1 warnings
  Project: 5 fields from pack personal, 1 added here · 1 row here
```

- No override, so no W147. A rule from the pack runs over the added rows as over its own.
- `set_row` from an agent on a used entity writes into the space's extension file, and makes `types/<entity>.yaml` the first time; `add_property` adds a field the same way. Until the preview is on, it says so ("Project comes from pack personal; turn on the `extend` preview (`lorefile preview on extend`) to add to it here, or copy the entity") instead of a file error.
- `describe` marks each added field (`added_in`, "(added here)") and says what the extension adds (`extension_words`); `instances` says where each row comes from in `row_from`, a list beside `rows` (`pack personal`, or the space's file), so a field of the row's own called `from` keeps its value; `where` names the file.
- Only additive: an extension holds `properties:` and `instances:`. A field or a row key the used entity already has, a key field, any other key (`source:`, `description:` …), an entity no base defines and a second file extending one entity are E044. A row whose key the base reads through a binding readable here (a CSV, parquet or DuckDB file in the space) is left out of every answer, so the base's row is always the one a check finds; `validate --rows` names it (E044), and `set_row` on that key is refused. Rows that stay in a warehouse Lorefile doesn't read can't be compared here: keep an extension's keys apart from the base's there. A base's own extension that finds nothing in that base's `uses:` is E044 there, and never lands on another base's entity of the same name.
- What an extension adds is shown with the entity, so an extension under `private/` of an entity that is shown is E044 and laid on nowhere: put a private field in a shared extension file with `private: true`, or copy the entity into `private/`. Changing or removing a pack field still needs a copy (an override). A later pack version that adds a field of the same name is E044 too, naming both: rename yours, or copy the entity.
- The extension is the space's own file: Share pushes its rows, and a private field it adds is private as any other (W161).

#### Promote a definition to a base

0.4.4, #75. A promote moves one of this space's definitions, or one decided fact of it, up into a space it builds on, as a proposal that waits in that space's inbox for a person there. Nothing changes in either space until they accept it.

```
$ lorefile propose promote --dir sam --term "qualified lead" --to acme-sales
Queued in acme-sales as p-20261207-151000-1 (promote from sam): it waits there for a person; suggested reviewer: Sales lead.
```

- `--entity`, `--term`, `--metric`, `--action`, `--guardrail` or `--function` names it; `--decision <id>` promotes one decided fact as an `add_decision` on the base's own definition of that name. `--to` is a space beside this one that this space uses, found as `uses: {space}` finds it. An agent sends `propose_patch` with `{ op: promote, kind, name, to }`, and the page has a **Promote to …** button on each of this space's definitions; both find the space among the ones the server holds.
- The proposal carries the definition as this space writes it, its decided facts too, and replaces the base's own older definition in place (a diff on its card) or adds a new one. Its card says "promote from sam" and the suggested reviewer: the reviewer of the area it sits in there (`reviewer:` on the area, or its area's for a sub-area), read before the change and after it. Its review names whoever made it ("Sam says: …") and lists each decided fact it brings. It is a suggestion: anyone signed in there may accept it, as for every proposal, until approvals bind a reviewer (#76).
- Refused: into a pack (its definitions are the release's), into a space this one doesn't build on, under a `prefix:`, a definition that comes from a base, and a private definition unless asked with `include_private` (`--include-private`); then it lands private.
- After it is accepted, this space's copy is the same as the base's: W168 says "word qualified lead is the same as space acme-sales's; remove this copy", and the page's **Remove my copy** takes it out through the save gate, so the base's is read here again. It is a change in this space, with its own history, so it is a second step.

The examples and packs ship inside the binary and are listed as read-only spaces whose ids start with `@` (`@ecommerce`, `@supply-chain-parquet`, `@meta-ads`), except to an agent on `--tools core` (`--examples` lists them there too), so you can open one to see how it is done and copy it. They are written out under `<dir>/.lorefile/examples/` at start (that folder hides itself from git), and hold only the files that ship: anything else found in one is moved to `<dir>/.lorefile/not-shipped/`. `--no-examples` leaves them out.

**Large examples, on request.** The list of large examples is compiled into the binary from [`examples.lock`](examples.lock): each one's name, counts, address and SHA-256. **None are published yet**: the examples repository (`lorefile/examples`) does not exist yet and the list is empty, so today `lorefile examples` lists only the built-in ones and ends with "No large examples to download for Lorefile 0.4.17 yet.", and `lorefile examples add airport` answers "no example called airport". What follows is how it works once one is. `lorefile examples add <name>` runs `curl` with fixed arguments (`--fail`, https only, a 60-second limit, a size cap, no config file, no shell) to fetch that one file into `~/.cache/lorefile/<version>/examples/` (`$XDG_CACHE_HOME` if set), checks its SHA-256, and unpacks it into `<dir>/.lorefile/examples/<name>/` as the read-only `@<name>`; one download serves every spaces folder. The New space screen lists the same examples, each with a Download button until it is here; the page sends only the name, never an address. A file that does not match the list is deleted and nothing is written. Unpacking writes only folders and plain files inside the example's own folder: an absolute path, `..`, a symlink, a hard link or a device refuses the whole file; the number of files (20,000) and the size (256 MB) are capped; nothing in it is made executable or run; it unpacks into a new folder that is renamed into place only when it loads, never over an existing folder. `LOREFILE_DOWNLOAD_URL` points at a mirror holding the same files (https, or plain http on 127.0.0.1 only); the checksum still decides.

```bash
lorefile examples                                  # built in, added here, available to download
lorefile examples add ecommerce --copy-to spaces/my-shop        # works today: a built-in example as a space of your own
# once an example is published:
lorefile examples add airport                      # download, check, unpack as the read-only @airport
lorefile examples add ./lorefile-example-airport-0.3.0.tar.gz   # the same from a file, no network
lorefile examples add airport --copy-to spaces/my-airport       # a space of your own, to change
lorefile examples remove airport                   # out of this folder; the download stays in the cache
```

Over MCP, agents name the space in each call. With exactly one space of yours it is implied; with several, every tool takes `space:` (the tool list names them) and a `spaces` tool describes each one. `mcp --space brand-two` dedicates a server to one space. Resource URIs carry the space too: `ontology://brand-two/summary`.

## CLI

```
lorefile validate [--layout] [--all] [--rows] [--area A] [--path P] [--seen]   compile and report errors / warnings (exit 1
                               on errors); --layout adds the large-space layout warnings (W124); --all prints every line
                               of a grouped flood; --rows runs every guardrail's `sql:` over the rows read here (W143);
                               --area and --path show only what is about one area (its sub-areas too) or in files under
                               one path, and exit 1 only on an error there; --seen says you have read every announced
                               change to what a check answers, up to this version: it writes `checked_with:` (W156)
lorefile migrate [--dry-run [--all]] [--leave-waiting] [--nobody-words] [--to N] [--preview NAME]   move a space (each space of a folder,
                               a base first) to format 5 as one commit; --dry-run lists every change and writes nothing,
                               --all lists every file; --to 4 --dry-run reports what format 4 can't hold
lorefile preview [list | on <name> | off <name>]   the previews this copy has (`extend` in 0.4.4), and turning one on or off
lorefile new <name> --from <space> [--param k=v]   make a space built on another (`uses:`), its params filled
lorefile propose promote --<kind> <name> [--decision ID] --to <space> [--by NAME] [--reason "…"]   one of this space's
                               definitions (entity, term, metric, action, guardrail, function), or one decided fact of it,
                               queued in the inbox of a space it builds on, for a person there
lorefile summary               the Markdown agents load into context; --task "refund an order" and --max-words 500
                               (40 or more; compact under 100) give what bears on one task within that many words
lorefile describe <name>       entity / relationship / action / rule / source / metric / function / area
lorefile search <words> [--limit N]
lorefile neighbors <type> --depth 2
lorefile path <from> <to>
lorefile rules <name>
lorefile where <type>
lorefile instances <type|relationship> [--limit N]
lorefile check <action> k=v …  exit 2 when blocked, 3 when it could not be checked; --kind input=Entity says which
                               entity an either-or input is, --metric name=value a metric's value a rule reads
lorefile query "<sql>"         one read-only SELECT/WITH via DuckDB (--limit, max 500; `-` reads stdin)
lorefile tables                what SQL can see: ontology tables, data views, bindings not attached
lorefile mcp [--allow-edit] [--no-history] [--commit-edits | --no-commit-edits] [--as CALLER] [--tools SET] [--examples]   MCP server on stdio;
                               --allow-edit lets propose_patch and propose_change write; --as binds the caller every check
                               carries; --tools all|stable|core|names narrows the tools offered
lorefile serve --port 7070 [--host H] [--allow-edit [--require-review]] [--no-history] [--commit-edits | --no-commit-edits] [--token T --agent-token A | --no-auth [--i-know]] [--events-log FILE] [--events-webhook URL [--events-secret-file FILE]]
               [--bucket gs://BUCKET/FOLDER] [--allow-host NAME] [--no-oauth] [--public-url URL] [--oauth-redirect URL] [--tools SET] [--examples]
               [--menu LINK]... [--replace-item ITEM: LINK]... [--hide-item ITEM]... [--no-mcp-sessions] [--no-mcp-streams] [--max-upload-mb MB] [--no-usage]
               [--team-tools [--team-tools-allow http://NAME:PORT]...]
                               web page and JSON API behind the login token, MCP over HTTP at /mcp behind the agent token;
                               OAuth for ChatGPT's and Claude's connectors on any HTTPS address;
                               --bucket keeps a workspace of spaces in a Google Cloud Storage bucket (experimental);
                               --menu "Help=https://…" or "Your account: Billing=/account/billing" adds a link to the page's
                               side menu, after Use (a path on this site or https:// only; experimental); inside:/account/billing
                               opens it inside the page; --replace-item "how_to_use: Connect AI=inside:/account/connect-ai" and
                               --hide-item agents change the page's own how_to_use, agents, connect_agent, data and team
                               (experimental); --no-mcp-sessions and --no-mcp-streams for several servers at one address,
                               --max-upload-mb for bigger uploads (experimental); --no-usage counts nothing of what AIs read
                               (experimental, 0.4.23); --team-tools lets the owner add other MCPs, which people's AIs then read
                               through this server, and --team-tools-allow names an address inside your own network that may
                               be one (experimental, 0.4.39)
lorefile team add <name>       add a person to this server's page: their sign-in link's token, printed once (experimental);
                               `team list` shows everybody, `team remove <name>` ends their sign-in and their AI apps
lorefile token add <name> [--level read|propose|direct] [--as CALLER] [--private] [--tools SET] [--space ID]...   a named agent token for one tool,
                               printed once; `token list` shows them, `token revoke <name>` cuts one off; `--space` limits it to those spaces
lorefile token add <name> --for "…" --production|--not-production [--holder NAME] [--ends 90d|never] [--mcp ENTRY=read|only:TOOL,…]...   an app
                               key for the team's other tools (experimental); `token replace <name> [--at-once]` gives it a new secret,
                               `token mark <name> --for "…" --production|--not-production` says what an older token is for
lorefile sync [--status] [--keep ours|theirs|both ITEM]... [--forget] [--token-stdin]   Share's Sync (experimental, #66): Pull and
                               Push in one; when both copies changed, your accepted proposals are made again on top of the
                               shared copy's changes and pushed, and only an item both changed is asked (exit 1 until each has
                               an answer); never a force push; --status says what it would do; --forget drops the old states
lorefile init [path]           starter ontology, with its own git history when it is not inside a repository
lorefile init <path> --template saas,services   a space from business templates instead (experimental)
lorefile templates             the business templates, with what each starts a space with (experimental)
lorefile                       on a terminal in a folder with no space: one question (blank, starter or an example), then the page
lorefile examples [list | add <name>|<file.tar.gz> [--copy-to F] | remove <name>]   the examples; large ones are fetched only by name, checked against the SHA-256 built in
lorefile trust [list]          every graded kind (metric, data binding, word, guardrail, entity, link, action, function,
                               source), grouped by grade
lorefile trust accept <name> [--kind K] [--all] [--by NAME]        a person stands behind it (--kind when a name is used by
                               more than one kind; --all: every ungraded metric, binding, word and guardrail)
lorefile trust accept --area <area> --by NAME [--dry-run]          you read an area ("Baggage", "Baggage / Screening"): what is
                               proposed or ungraded there becomes accepted, in one change; --dry-run says what and writes nothing
lorefile trust check <name> --against <source> --note "…" [--kind K] [--by NAME]   you ran it against real rows and it was right
lorefile export --ossie [--out <folder>|<file>.json]          Apache Ossie: semantic model, ontology, mapping
lorefile export --rdf [--format turtle|jsonld|ntriples|rdfxml] [--out <file>]   OWL, SKOS and SHACL
lorefile export --to <file.tar> [--include-private]           the whole space in one new file (experimental)
lorefile import --from <file.tar> --into <new folder> [--keep-grades]   load it back (experimental)
lorefile import --from-ossie <semantic model> [--ontology F] [--mapping F] --into <folder> [--report] [--keep-grades]
lorefile import --from-rdf <file> [--into <folder>] [--only A,B] [--depth N] [--no-parents] [--report] [--keep-grades]
lorefile import --template sheets [--into <folder>]            the empty sheets, one example row each (into ./sheets)
lorefile import --from-sheets <folder>|<file.xlsx> --into <folder> [--by NAME] [--reason "…"] [--report]
lorefile import --from-schema <columns.csv> --into <folder> [--connection C] [--kind K] [--area A] [--by NAME] [--reason "…"] [--report]
                               a new or empty folder is written; a space with content gets one proposal on imports/<id>
```

`--examples` (experimental, `mcp` and `serve`) offers the built-in examples to an agent on `--tools core` too; it can't be given with `--no-examples`. `--data-dir <folder>` (any command, repeatable) lets file sources read a folder outside their space; without it they read only inside it. Below either, nothing whose name starts with a dot is read, and no `.yaml` or `.yml` file (0.4.39). `--allow-host <name>` (on `serve`, repeatable) is for `--no-auth` behind a proxy or in Docker: with no login the server answers only to `localhost`, `127.0.0.1`, `[::1]`, `*.localhost` and its `--host` address, so a web page on another site cannot reach it by pointing its own name here (DNS rebinding); add the name the proxy sends. `--no-history` (on `serve` and `mcp`) leaves a space with no repository as it is; without it, a server with `--allow-edit` starts its history at start-up. `--dir` picks the folder (defaults to `./ontology`, then `.`): an ontology folder, or a folder of spaces. `--space <id>` picks a space when there are several (`@…` for a shipped example); `--no-examples` leaves the shipped ones out. `--json` switches any command to machine output.

Stable in every 0.4.x release ([STABILITY.md](STABILITY.md)): `validate`, `check`, `summary`, `describe`, `search`, `where`, `rules`, `new`, `init`, `export`, `import`, `migrate`, `mcp` and `serve`, and `--json` on `validate` and `check`. Experimental: `query`, `tables`, `instances`, `neighbors`, `path`, `trust`, `examples` and `preview`, `summary`'s `--task` and `--max-words`, `export --to` and `import --from`, `push`, `pull` and `sync`. [`stability/cli.txt`](stability/cli.txt) lists every command and flag.

## Use Lorefile from Python

\[experimental, 0.4.25\] `pip install lorefile` gives a Python agent the library: it asks a space what an agent would ask over MCP, as a function call in its own process, with typed answers. It is the same Rust code the `lorefile` program runs, compiled into the package, not written again in Python, so a check answers in Python as `lorefile check` does for the same inputs. The same install puts the `lorefile` program on the PATH.

**Before.** A Python agent ran the program for each check and read its text, and the program had to be installed some other way first (npm, Docker, a download):

```python
import json, subprocess
card = '{"payment_method_id": "PM-88213", "customer_id": "CUS-0107", "status": "active"}'
out = subprocess.run(
    ["lorefile", "check", "refund_order", "order=ORD-1007", "rma=RET-501",
     f"payment_method={card}", "customer=CUS-0103", "--json", "--dir", "shop/"],
    capture_output=True, text=True)
c = json.loads(out.stdout)          # a process per check, and a dict to dig through
```

**After.** It calls the check itself:

```python
from lorefile import Space

space = Space.load("shop/")                      # the folder holding ontology.yaml
# the card's row, as your app fetched it from the payments warehouse: Lorefile never reads it
card = {"payment_method_id": "PM-88213", "customer_id": "CUS-0107", "status": "active"}
c = space.check("refund_order", order="ORD-1007", rma="RET-501",
                payment_method=card, customer="CUS-0103")
c.verdict                                  # Verdict.FAIL, a str: c.verdict == "fail"
[r.id for r in c.results if not r.passed]  # ['RT-005']: CUS-0103 did not place ORD-1007
c.requires_approval_from                   # '' : nobody has to say yes first
c.to_dict()                                # the answer as JSON, field for field `lorefile check --json`'s
```

What happens inside:

```
 space.check("refund_order", order="ORD-1007", …)     your Python
        │  the package turns the keywords into the library's inputs, and lets go of
        │  Python's lock while Rust works (other threads keep running)
        ▼
 lorefile::Space::check  →  the rules  →  a verdict        the Rust that `lorefile check` runs
        │
        ▼
 Check(verdict=Verdict.FAIL, results=[…], summary="…RT-005…")   a frozen dataclass, back in Python
```

Then do what the verdict says, as in Rust: `pass` or `warn` with nobody in `c.requires_approval_from` may go ahead, and your own code runs the action (Lorefile never does); a name there means ask that person first; `fail` means don't, and `c.summary` names the guardrail; `unknown` means fetch what `c.summary` says is missing and ask again, never read it as a pass.

| Call | Answers |
|---|---|
| `Space.load("shop/")`, `Space.from_files({"ontology.yaml": "…", …})` | a space from a folder, or from files in memory (tests, notebooks) |
| `space.check(action, inputs_dict, caller=…, kinds=…, metrics=…, **inputs)` | `Check`: the verdict `lorefile check` gives. Inputs as a dict, as keywords, or both |
| `space.summary(task=…, area=…, max_words=…)` | the Markdown an agent loads, as MCP `summary` |
| `space.where_is("Order")` | `WhereIs`: where its rows live |
| `space.validate()` | `Report`, with `.ok`, `.errors()`, `.warnings()` |
| `space.plan(ops)`, `space.propose(ops, reason=…, agent=…)` | what a change would write (writes nothing); queue it for a person |
| `space.proposals()`, `space.accept(p, Decider.person("Sam"))` | what waits, and an accept through the page's save gate (refused if the files it writes changed since it was listed; then `space = space.refresh()`) |
| `space.function("fraud_score", f)` | a space whose rules may call `app("fraud_score", …)`: your Python function |
| `space.include_private()`, `space.is_stale()`, `space.refresh()` | as in Rust |
| `space.tool("search", query="refund")` | any of MCP's tools that only read (`search`, `list`, `describe`, `neighbors`, …), as a dict, or a str for an answer in words (`search` with no hit says "No matches for …"); one that writes is refused, and so is `include_private=True` (ask with `space.include_private()`) |

Give `check` its inputs dict by position (`space.check("refund_order", {"order": "ORD-1007"})`) or as keywords; `inputs={…}` is refused, since it would be one input called `inputs`. Values go in as Python's own: a dict is a row, `True` is `true`; a NaN or an infinity is refused. `ops` are the ops MCP `propose_patch` takes: `[{"op": "add_term", "term": "purchase", "means": "Order", "description": "What Support calls an order."}]`. A space is never changed by a call: `include_private()`, `function()` and `refresh()` return another one (`space = space.function("fraud_score", score)`).

Answers are frozen dataclasses named as the Rust types (`Check`, `RuleResult`, `WhereIs`, `Plan`, `Queued`, `Accepted`, …), generated from `stability/api.txt`, with fields named as the Rust answer serializes them (a `Check`'s are MCP `validate`'s) and `to_dict()` for that JSON. `Verdict`, `Severity` and `Level` are `str` enums. Errors are `LorefileError` and its six cases, named as in Rust: `NotFoundError`, `IoError`, `NewerFormatError`, `RefusedError`, `InvalidError`, `ConflictError`, each with `message` (the program's sentence), `code` (`"E019"`, or an `InvalidError`'s first error code) and `diagnostics`.

**A rule that calls your code.** A guardrail can read a Python function of your app's, as in Rust:

```python
def fraud_score(order_id):
    return risk_model.score(order_id)            # your app's own model, in your process

space = Space.load("shop/").function("fraud_score", fraud_score)
space.check("refund", order="O-1")               # rule: app("fraud_score", order.order_id) <= 80
```

A function that raises makes that guardrail `unknown`, never a pass, and the rule's error names the exception's class only (its words may carry what it was reading). Lorefile calls it while the check waits, on a thread of its own, with a time limit. It works a value out and does nothing else: the space's rules decide when it runs and with what, as for a Rust app's function (STABILITY.md, rule 11).

**The program in the same install.** `lorefile --version`, `lorefile serve --dir spaces`, `lorefile mcp --dir spaces` (for an AI app that starts Lorefile over stdio, give the command's whole path, since the app may not see your virtual environment: `claude mcp add lorefile -- /path/to/venv/bin/lorefile mcp --dir /path/to/spaces`) and `python -m lorefile …` all run the program built into the package. Ctrl+C stops it, as it stops the binary. In your own Python, Ctrl+C during a call reaches Python when the call returns (Lorefile's work is Rust's).

**What you get.** One wheel per computer: macOS (Apple silicon and Intel, 11 or newer), Linux (x86_64 and arm64, glibc 2.28 or newer) and Windows (x86_64), each for every Python from 3.10 up. Each holds the library and the program, built with the release binaries' features (DuckDB, so a check reads parquet and duckdb rows; the built-in git), and `THIRD-PARTY-LICENSES.txt`. On another computer pip finds no wheel and says so: use `cargo install lorefile` there. The names of this package are experimental for all of 0.4.x; answer fields follow the Rust library's levels ([STABILITY.md](STABILITY.md), rule 11). The same library for Node: [Use Lorefile from Node](#use-lorefile-from-node).

## Use Lorefile from Node

\[experimental, 0.4.26\] `npm install lorefile` gives a Node agent the library: it asks a space what an agent would ask over MCP, as a call in its own process, with typed answers. It is the same Rust code the `lorefile` program runs, compiled into a native file, not written again in JavaScript, so a check answers in Node as MCP and the Python package answer it for the same values (the command line reads one kind of number otherwise: **Numbers**, below). The same install is the `lorefile` command (`npx lorefile serve`), which runs the program from that native file.

**Before.** A Node agent ran the program for each check and read its text:

```js
const { spawnSync } = require("child_process");
const card = { payment_method_id: "PM-88213", customer_id: "CUS-0107", status: "active" };
const out = spawnSync("npx", ["lorefile", "check", "refund_order", "order=ORD-1007", "rma=RET-501",
  `payment_method=${JSON.stringify(card)}`, "customer=CUS-0103", "--json", "--dir", "shop/"], { encoding: "utf8" });
const c = JSON.parse(out.stdout);           // a process per check, and its text to read
```

**After.** It calls the check itself:

```js
import { Space } from "lorefile";           // an ES module; in CommonJS, require("lorefile") in an async function

const space = await Space.load("shop/");     // the folder holding ontology.yaml
// the card's row, as your app fetched it from the payments warehouse: Lorefile never reads it
const card = { payment_method_id: "PM-88213", customer_id: "CUS-0107", status: "active" };
const c = await space.check("refund_order",
  { order: "ORD-1007", rma: "RET-501", payment_method: card, customer: "CUS-0103" });
c.verdict                                    // "fail"
c.results.filter((r) => !r.passed).map((r) => r.id)   // ["RT-005"]: CUS-0103 did not place ORD-1007
c.requires_approval_from                     // "": nobody has to say yes first
JSON.stringify(c)                            // the answer as JSON, as `lorefile check --json` prints it
```

What happens inside:

```
 await space.check("refund_order", { order: "ORD-1007", … })   your JavaScript
        │  the package writes the inputs as JSON and hands them to a thread of its own,
        │  so Node's JavaScript thread goes on with other work while Rust works
        ▼
 lorefile::Space::check  →  the rules  →  a verdict        the Rust that `lorefile check` runs
        │
        ▼
 { verdict: "fail", results: […], summary: "…RT-005…" }     a plain object, back in JavaScript
```

Then do what the verdict says, as in Rust: `pass` or `warn` with nobody in `c.requires_approval_from` may go ahead, and your own code runs the action (Lorefile never does); a name there means ask that person first; `fail` means don't, and `c.summary` names the guardrail; `unknown` means fetch what `c.summary` says is missing and ask again, never read it as a pass.

| Call | Answers |
|---|---|
| `await Space.load("shop/")`, `await Space.fromFiles({ "ontology.yaml": "…", … })` | a space from a folder, or from files in memory (tests, notebooks) |
| `await space.check(action, inputs, { caller, kinds, metrics })` | `Check`: the verdict `lorefile check` gives |
| `await space.summary({ task, area, maxWords })` | the Markdown an agent loads, as MCP `summary` |
| `await space.whereIs("Order")` | `WhereIs`: where its rows live |
| `await space.validate()` | `Report`, with `.ok`, `.errors()`, `.warnings()` |
| `await space.plan(ops)`, `await space.propose(ops, { reason, agent })` | what a change would write (writes nothing); queue it for a person |
| `await space.proposals()`, `await space.accept(p, Decider.person("Sam"))` | what waits, and an accept through the page's save gate (refused if the files it writes changed since it was listed; then `space = await space.refresh()`) |
| `space.function("fraud_score", f)` | a space whose rules may call `app("fraud_score", …)`: your JavaScript function, plain or async |
| `space.includePrivate()`, `await space.isStale()`, `await space.refresh()` | as in Rust |
| `await space.tool("search", { query: "refund" })` | any of MCP's tools that only read (`search`, `list`, `describe`, `neighbors`, …), as an object, or a string for an answer in words; one that writes is refused, and so is `include_private: true` (ask with `space.includePrivate()`) |

Every call that reads or writes a space returns a Promise and runs on a thread of its own, never on Node's JavaScript thread (at most 256 at once, the rest waiting their turn; a call your app function makes goes straight through); `function` and `includePrivate` only make another space and return it at once. Methods and options are camelCase (`whereIs`, `maxWords`); answers keep the Rust answer's field names (a check's are MCP's: `requires_approval_from`), so `JSON.stringify(answer)` is the answer's JSON. Values go in as JavaScript's own: an object is a row, `true` is `true`. What JSON can't say is refused rather than written as `null`, left out or changed: NaN, the infinities, BigInt, functions, Map and Set, `undefined` or an empty slot inside an array, and any object with a `toJSON` of its own: a `Date`, which JSON would make a UTC timestamp, possibly the day before where your app runs (give a date as text, `"2026-12-01"`), a Buffer, a URL, a Decimal or ObjectId from a database client. A String, Number or Boolean object is its value. A key whose value is `undefined` is left out, as `JSON.stringify` leaves it out. Give an id bigger than 2^53 as text: as a number it has lost digits already. `check(action, { inputs: { … } })`, as an MCP call is written, is refused: give the inputs themselves. `ops` are the ops MCP `propose_patch` takes: `[{ op: "add_term", term: "purchase", means: "Order", description: "What Support calls an order." }]`. A space is never changed by a call: `includePrivate()`, `function()` and `refresh()` give another one (`space = space.function("fraud_score", score)`).

Answers are plain objects. Their TypeScript types (`Check`, `RuleResult`, `WhereIs`, `Plan`, `Queued`, `Accepted`, `Waiting`, …, and `Verdict = "fail" | "pass" | "unknown" | "warn"`) come with the package in `answers.d.ts`, generated from `stability/api.txt`, so a field added in Rust reaches TypeScript in the same change; a field the answer leaves out when it is empty is optional there. A refusal is a `LorefileError` with `kind` (`not_found`, `io`, `newer_format`, `refused`, `invalid`, `conflict`), `message` (the program's sentence), `code` (`"E019"`, or an `invalid` change's first error code), `diagnostics`, and for `not_found` the folder asked for, `dir`.

**Numbers.** JavaScript has one kind of number, and Lorefile reads a whole one as an integer, as it reads an MCP agent's `7` or a Python `7`: `100.0` reaches it as `100`. The command line reads `share=7` as text, and so as the decimal 7.0. Comparisons don't mind, but a rule or an approval's `when:` that divides two whole numbers, or uses `%`, can answer otherwise: `share / 2 <= 3` blocks `share=7` on the command line (3.5) and passes `{ share: 7 }` in Node (3). Write such a rule `double(share) / 2 <= 3` (over a row, `double(invoice.credit_usd) / invoice.total_usd`), or give a `number` input as text (`{ share: "7" }`), which Lorefile reads as the command line does. Not a row's field: a row isn't typed, so a field given as text stays text, and a rule that compares it with a number then answers wrongly.

**A rule that calls your code.** A guardrail can read a JavaScript function of your app's, plain or async:

```js
const space = (await Space.load("shop/")).function("fraud_score",
  async (orderId) => riskModel.score(orderId));   // your app's own model, in your process
await space.check("refund", { order: "O-1" });     // rule: app("fraud_score", order.order_id) <= 80
```

The check runs on its own thread and asks Node's JavaScript thread to call your function, then waits for its value (a Promise is waited for). A function that throws, or rejects, makes that guardrail `unknown`, never a pass, and the rule's error names what was thrown by its class only (its words may carry what it was reading); so does one that takes longer than 2 seconds, or returns a value JSON can't say (a `Date`, NaN, `undefined`), or one whose getter or `toJSON` throws while it is read. It works a value out and does nothing else: the space's rules decide when it runs and with what, as for a Rust app's function (STABILITY.md, rule 11).

**The program in the same install.** `npx lorefile --version`, `npx lorefile serve --dir spaces` and `npx lorefile mcp --dir spaces` run the program from the package's native file, in the process `npx` starts: nothing is downloaded. Ctrl+C stops it, as it stops the binary. An AI app that starts Lorefile over stdio takes `npx -y lorefile mcp --dir /path/to/spaces` as before.

**What you get.** One package for your computer beside `lorefile`, which npm picks: macOS (Apple silicon and Intel, 11 or newer), Linux (x86_64 and arm64, glibc 2.28 or newer: AWS Lambda's Node runtimes, RHEL 8, Debian 11 and newer) and Windows (x86_64), each for Node 18 or newer. Each holds one native file with the library and the program, built with the release binaries' features (DuckDB, so a check reads parquet and duckdb rows; the built-in git), and `THIRD-PARTY-LICENSES.txt`. On another computer `require("lorefile")` says it has no build there: use `cargo install lorefile` for the program. The names of this package are experimental for all of 0.4.x; answer fields follow the Rust library's levels ([STABILITY.md](STABILITY.md), rule 11). No WebAssembly build (for a browser or a phone) is planned for now.

## Use it from Rust

Since 0.4.1 the `lorefile` crate is a library as well as the program: a Rust app loads a space and asks it what an agent would ask over MCP, as a function call, with typed answers. One line in `Cargo.toml`:

```toml
[dependencies]
lorefile = { version = "0.4", default-features = false }
```

`default-features = false` leaves the program out (the command line, the servers, the sign-in) and skips compiling DuckDB; add `features = ["duckdb"]` to read parquet and duckdb rows in a check. Without it, a check that needs those rows answers `Unknown` where the program, built with DuckDB, answers: the library gives the program's verdict when both are built with the same features.

The library carries every shipped pack, so `uses: [{ pack: stripe }]` loads, and none of the built-in examples (they are the program's). An app that uses one or two packs can leave the rest out, about 0.5 MB, with `choose-packs` and one `pack-<name>` feature per pack it keeps:

```toml
[dependencies]
lorefile = { version = "0.4", default-features = false, features = ["choose-packs", "pack-personal"] }
```

Turn it on only in your application's own `Cargo.toml`: Cargo turns a feature on for every crate in the build, so a library that turned it on would shorten every other user's list. A space that uses a pack the build left out is refused at `Space::load`, never read without it: "`uses: {pack: stripe}`: this build of Lorefile left the pack `stripe` out (it was built with the `choose-packs` feature). Add the Cargo feature `pack-stripe`, or build without `choose-packs`. Packs in this build: personal." The program always carries every pack.

**History from your app.** With `features = ["git-builtin"]`, `Space::accept`'s commit, a proposal's branch and W161's reads run in libgit2, compiled in: no git program is started, no hook runs, and on a Mac without the developer tools no dialog opens. Share's buttons come with it, experimental: `Space::push`, `Space::pull`, `Space::share_address` and `Space::set_share_address`. A token your app asks the person for is used for that one call and kept nowhere:

```rust
use lorefile::{PushOptions, Space};

let space = Space::load("lore")?;
space.set_share_address("https://github.com/sam/lore.git")?;
// what the person typed into your app for this push: used once, written nowhere
let said = space.push(&PushOptions::new().token(&typed))?; // "Pushed to github.com/sam/lore"
```

With no token and a git program on the computer, Push and Pull use it, with the person's own sign-in and the folder's hooks, as the page's do. Like the page's, `space.push` first looks at what it would send: a `private: true` definition, or a file under `private/`, refuses it with words that name each one and its fix ("Push refused: 1 private definition…"), and nothing is sent; Push anyway is the page's, where a person types their name. The feature adds about 4.9 MB to a release build on macOS arm64, most of it OpenSSL, compiled in so the program needs none on the computer (CHANGELOG.md); Linux builds it the same way.

**Where the files live.** \[experimental, 0.4.8\] A space need not be a folder on the computer. An app that keeps hundreds of spaces in its own database used to copy each one to a temporary folder for every request, load it, and copy changes back, and two requests at once could lose a change. Now it implements `lorefile::Store` (read a file, list the files, a version token, one commit, and a place for proposals and locks) and opens the space through it:

```rust
use lorefile::{Decider, Space};
use std::sync::Arc;

// before: a temporary folder per request
//   let dir = tempdir()?; db.dump_space("acme", &dir)?; let space = Space::load(&dir)?; … db.load_space("acme", &dir)?;
// after: read through the store, with the answers Space::load gives for a folder of the same files
let space = Space::open(Arc::new(MyDbStore::new(pool, "acme")))?;
let check = space.check("refund_order", &inputs)?;
space.accept(&waiting, &Decider::person("Sam"))?; // one MyDbStore::commit, made by the save gate
```

The files stay YAML, one per path, as in a folder. An accept still goes through the save gate (compiled on today's files, refused on an error) and reaches the store as one `Commit`, written only if the store is still at the version the change was checked on; otherwise it is refused with nothing written, and the person looks again. A proposal lives in the store's `StateStore`, never in a file. `FolderStore` is a folder as a store (`Space::open` on one is `Space::load`), `MemoryStore` keeps a space in memory for tests, and `space.copy_to(store, &Decider::person("Sam"))` moves a space into an empty store, a folder's or your own, as one change (with the list of past changes it came with, when it was loaded from [one file](#a-space-in-one-file)). What only a folder has: branches and drafts (a proposal waits without a branch), `uses: {space: ..}` (a space in a store uses packs only), Push and Pull. Rows in files are read from the folder `Store::rows` names, if any.

**On Rust 1.87 or 1.88**, also say which Rust your app builds with, so Cargo picks dependencies that compile on it (an app has no `Cargo.lock` of Lorefile's, and the newest `uuid` needs Rust 1.89):

```toml
[package]
rust-version = "1.87"
resolver = "3"
```

```rust
use lorefile::{Inputs, Space, Verdict};

let space = Space::load("ontology")?;
// the card's row, as your app fetched it from the payments warehouse: Lorefile never reads it
let card = serde_json::json!({ "payment_method_id": "PM-88213", "customer_id": "CUS-0107", "status": "active" });
let check = space.check("refund_order", &Inputs::new()
    .set("order", "ORD-1007").set("rma", "RET-501").set("customer", "CUS-0107").set("payment_method", card))?;
match check.verdict {
    Verdict::Pass | Verdict::Warn if check.requires_approval_from.is_empty() => {
        // nobody has to approve: your own code refunds the order (Lorefile never does)
    }
    Verdict::Pass | Verdict::Warn => { /* ask whoever check.requires_approval_from names first */ }
    Verdict::Fail => { /* don't: check.summary names the guardrail that stops it */ }
    Verdict::Unknown => { /* fetch what check.summary says is missing, and ask again */ }
}
```

**Reading a `Check`.** It answers two questions. The verdict: `Pass` and `Warn` may go ahead (a `Warn` carries a note; `lorefile check` says "may proceed" and exits 0), `Fail` may not, and `Unknown` means something the rules read is missing, so fetch it and ask again (never read it as a pass). And who must say yes first: `requires_approval_from`, empty when nobody has to. A `Pass` for a fraud-flagged customer names Risk there: the rules hold, and the refund waits for Risk.

`cargo run --example check_refund` runs this against the e-commerce example ([demos/check_refund.rs](demos/check_refund.rs)):

```
CUS-0107: Pass: refund_order may proceed: all 9 rules hold.
  the app may refund now
CUS-0103: Fail: refund_order is blocked by RT-005.
  RT-005 Customer must be the order's customer: violated for order=ORD-1007, rma=RET-501, payment_method=PM-88213, customer=CUS-0103
  the app doesn't refund
```

| `Space::` | Answers as | What it does |
|---|---|---|
| `load(dir)` | | reads and compiles one space folder; `uses:` packs and spaces resolve as in the program; a newer format is `Error::NewerFormat` with E019's sentence |
| `validate()` | `lorefile validate` | every E and W code |
| `summary(&SummaryAsk)` | MCP `summary` | the Markdown an agent loads, without the History line; `.area()`, `.task()` (with the rows the task names, read as the program reads them), `.max_words()` |
| `check(action, &Inputs)` | `lorefile check`, MCP `validate` | the verdict, the guardrails, who approves; rows read where the program reads them, never from a remote system |
| `where_is(entity)` | `lorefile where`, MCP `where_is` | where an entity's rows live |
| `plan(&Change)` | | what a change would write, compiled and checked; writes nothing |
| `propose(&Change, &Note)` | MCP `propose_patch` | queues the change under `.lorefile/proposals/` for a person to accept on the page or in your app; the proposal reads `agent via library (name)` |
| `include_private()` | `include_private: true` | the same space, answering with private definitions shown |
| `is_stale()` | | whether a YAML file of the space, or of a space it uses, changed on disk since it was loaded (names, sizes and times only) |
| `refresh()` | | the space as its files are now: the same space when nothing changed, else read again; the old one keeps its answers |
| `learn_run(&Run)` | MCP `learn_run` | experimental; asks first, then queues one proposal with each claim beside its step |
| `proposals()` | the page's Agents › To review | experimental; what waits for a person, each with what an accept would write today |
| `accept(&Waiting, &Decider)` | the page's Accept, and Accept all | experimental; accepts a proposal, an import or a bundle, whole, for a named person, through the page's own code |
| `dismiss(&Waiting, &Decider)` | the page's Set aside | experimental; sets it aside, with the person's reason |
| `export_markdown(dir, &MarkdownOptions)` | `lorefile export --markdown` | experimental; writes the notes into a folder outside the space, byte for byte the program's, never over a note the person edited ([Your space as notes](#your-space-as-notes-markdown)) |
| `markdown_notes(&MarkdownOptions)` | | experimental; the same notes as data, each one's path and text; writes nothing |
| `import_markdown(dir, &Import)` | `lorefile import --from-markdown` | experimental; reads what a person edited back as one proposal, theirs (`Sam via library`) |

An app that runs its own agent saves what a run taught with `learn_run`, as an agent does over MCP (experimental, like the tool): the first call gives the questions to ask the person, the second, with their answers, queues one proposal.

```rust
let run = Run::new("weekly post, 4 Dec", "2026-12-04")
    .step(2, "click new post", "composer opened under the drafts tab")
    .claim(json!({ "op": "add_site_note", "connection": "social", "note": "New posts start in Drafts.", "evidence_step": 2 }));
let asked = space.learn_run(&run)?;                        // asked.questions: ask the person
let learned = space.learn_run(&run.answers("Sam", []))?;   // learned.queued: waiting on the page
```

An app with its own review screen lists what waits, shows it to the person, and accepts or sets it aside in their name (experimental):

```rust
for waiting in space.proposals()? {
    show(&waiting.summary, &waiting.files);                 // before and after, held back as `plan` holds it back
    if person_says_yes() {
        let done = space.accept(&waiting, &Decider::person("Sam").app("assistant"))?;
        println!("{} ({})", done.summary, done.commit.unwrap_or_default());
    } else {
        space.dismiss(&waiting, &Decider::person("Sam").reason("not how we say it"))?;
    }
}
```

**An import or a bundle, whole.** Since 0.4.4 `accept` takes an import (edits from notes, [Your space as notes](#your-space-as-notes-markdown), or from sheets) and a bundle (MCP `propose_bundle`) as the page's **Accept all** takes it, through the same code: one record, and on a folder with its own history one merge of its `imports/<id>` branch into `main`, the branch closed. The page can also accept one area at a time; the library takes the whole proposal. Before you show a large one, `Waiting::areas` names the areas it touches as the page groups its review, each with how many of the definitions it changes fall there, and `Waiting::definitions` counts those definitions as the page does: an entity with three edited descriptions counts once (an import's `Queued::changes` lists the three edits). A definition in two areas (a top area and one of its sub-areas) counts in both, so the areas can add up to more than the total: show them side by side, as "From notes: 2 definitions, in Delivery". A proposal the accept would refuse is listed with `acceptable: false` and the accept's reason in `blocked`, a file it would write outside the space's folder (or into Lorefile's own `trust.yaml`) included. No size limit is added at accept: what was allowed to wait (a bundle of up to 500 files, an import of up to 100 changes) may be accepted.

```
From notes (2 files)                       waiting.areas: Delivery (2)
  ~ Project: description changed           waiting.definitions: 2
  + word "gig" -> Project
                     [ Accept all ]  [ Dismiss ]
```

**Who is deciding.** `accept` records the name your app gives it (`Sam via library (assistant)`, in the proposal's record, in `trust.yaml` and as the commit's committer) and can't see who pressed the button: putting a person in front of it is your app's job. A name that reads as an agent's or a stand-in (`Claude`, `admin`, `the user`) is refused, which stops the obvious mistakes, not a lie. An accept is the page's Accept, the same code: compiled again on today's files, refused if the space would have an error or changed since you listed it (list again and show the person the new text), written, and committed as one commit when the space's folder is its own git repository. To roll one back, `git revert` its `Accepted::commit`, or press Take it back on the page. When git refuses the commit (a `pre-commit` hook says no), the change is written and staged, `commit` is `None`, and `Accepted::commit_error` says why. **In a folder with no history of its own** (not a git repository, or a space inside your app's own repository) an accept writes the YAML and makes no commit: `Accepted::commit` is `None`, there is nothing to revert, and the page's Take it back restores the files only while nothing has changed them since; after that it can only be undone by hand. **An accept that commits writes the space's git history: with the built-in (`git-builtin`, the default) inside your app's process, running no git hook and starting no program; without it through the git program, so the folder's git hooks and config run inside your app: then accept only in folders you trust.** A proposal that touches a private definition is listed without its text unless you ask with `include_private()`, and only a listing made that way can be accepted.

A `Space` is a snapshot. An app that keeps one for a long time checks it before it answers:

```rust
if space.is_stale() {
    space = space.refresh()?;
}
```

An agent connected to a `Server` you start (below) needs no such check: its session's next answer after an outside change says so, as `lorefile serve`'s does, and its notification stream says `resources/list_changed`.

**What it never does.** It never runs an action. By default it reads no credential but the sign-in of a server you start and, with `git-builtin`, a token your app passes to one `Space::push`, `Space::pull` or `Space::sync`, used for that call and kept nowhere; a server you start with `ServeOptions::bucket` (0.4.10, the `bucket` feature) reads that bucket's key where Google's own tools look for it, and one with `ServeOptions::bucket_pass` (0.4.11) reads no key at all and holds the short-lived pass your app lends in memory only; one with `ServeOptions::team_tools` (0.4.39, the `team-tools` feature) keeps the keys its owner gives it for other MCPs, locked, in `.lorefile/` or where your app says, reads `LOREFILE_LOCK_KEY` and `LOREFILE_MCP_…` from the environment, and calls only the addresses the owner added; a function your app gives with `Space::function` or `ServeOptions::function` (0.4.11) runs in your app's process, and Lorefile hands it no file, no credential and no way to write; built with `default-features = false` the sign-in and token code isn't even compiled in. It writes a space's YAML files in these ways only: the first three through the page's save gate (since 0.4.2; until then it never wrote one), `accept`, for a named person, through the page's Accept and its Accept all; and, for a `Server` you start with `allow_edit(true)` (below), its page, under its sign-in, and its agents, whose clean changes are written straight in, both as `lorefile serve --allow-edit` does; and, with `git-builtin` (since 0.4.8), `Space::pull`, which brings in what the shared copy has, fast-forward only and never over a file changed here, as the page's Pull does. `Space::sync` (0.4.8, experimental, `git-builtin`) is Pull and Push in one: when both copies changed it writes the shared copy's files as that copy's own gate passed them, then makes your changes again on top through the save gate. `Space::copy_to` (0.4.8, experimental) copies a space into an empty store or folder through the save gate, as one change by a named person. With edits off, the default, that server writes no YAML file. No other call writes a YAML file: `propose`, `learn_run` and `import_markdown` queue a proposal, `export_markdown` writes Markdown notes outside the space, and an `McpSession` only queues. It reads rows inside the space's folder only. With `git-builtin` (the default) it starts no process for history: a save's commit, a proposal's or an import's branch and the W161 reads below run in libgit2 and run no hook, and `Space::push` and `Space::pull` start the git program only when given no token and one is on the computer. Without it, besides an accept's own save, which runs the `git` commands the page's save runs (and with them the folder's git hooks), the one process it starts is `git`, read-only, as `lorefile validate` does to say W161: when a private definition sits in a file Share pushes or the space has a `private/` folder, loading, planning and proposing run `git rev-parse --show-toplevel` and `git remote get-url origin` in the space's folder, and for a space with a `private/` folder and a remote, `git -c core.fsmonitor=false -c core.untrackedCache=false -c log.showSignature=false -c protocol.allow=never ls-files --cached --others --exclude-standard -t -z -- private` (with no transport allowed, so the folder's git config starts no program and fetches nothing). A `Server` you start runs the git commands `lorefile serve` runs: its page's History and Share card ask git read-only questions with the same settings off, and with edits on its page has Start history, Push and Pull. Through the git program, an agent's proposal, or an import from notes, that waits on its own branch runs the folder's `reference-transaction` and `post-index-change` hooks, and Push and Pull run its hooks too (the built-in runs none); since 0.4.3 they take every program they start from the person's own git config, never the space's own `.git/config` (Share, above). Read a sent folder's hooks first. **Private definitions** stay out of every answer, exactly as MCP leaves them out for a caller who doesn't ask, unless the app calls `include_private()`; a check still runs every guardrail, and `plan` holds back the text of a file that holds or names one. That is what is shown by default, not a lock: the app can always ask, or read the folder. A value `validate` flags as a possible secret (W130) is never in an answer, asked either way: `plan` shows it as `(not shown)`, an address with `***` for its password, and holds back a file whose flagged setting is a list or a map. What is promised is rule 11 of [STABILITY.md](STABILITY.md), and [`stability/api.txt`](stability/api.txt) lists every public item. The design and its decisions are in [specs/2026-12-03-library-crate.md](specs/2026-12-03-library-crate.md).

### Let other AI apps in, and review in your app

0.4.2, experimental. Your app embeds the library and answers its own agent. To let Claude Desktop, ChatGPT or Open WebUI read the same space, and to give the person the review page, there are two ways, neither a second program beside yours:

```toml
[dependencies]
lorefile = { version = "0.4", default-features = false, features = ["serve"] }   # for Server; McpSession needs no feature
```

```rust
// Lorefile's own server, in your process, on a port the system picks
let server = lorefile::Server::start("me/", &lorefile::ServeOptions::new().allow_edit(true))?;
server.mcp_url();     // http://127.0.0.1:53121/mcp, for other AI apps, with server.agent_token()
server.login_url();   // the review page, signed in: show it to the person
server.stop()?;       // finishes what it is answering, then returns

// or no port at all: your program is a helper command an MCP client starts
lorefile::McpSession::open("me/", &lorefile::McpOptions::new())?.run(std::io::stdin().lock(), std::io::stdout().lock())?;
```

| | `Server` (`serve` feature) | `McpSession` (no feature) |
|---|---|---|
| Other AI apps read and check | yes, over HTTP `/mcp` with the agent token | yes, as a helper command over stdio |
| They suggest changes | yes | yes (unless `read_only`) |
| Changes are written | with `allow_edit(true)`, as the program | never: always queued |
| A person accepts | on the page, in your app's process | in your own review screen, with `Space::accept` (a proposal, an import or a bundle, whole) |
| Remote connectors (ChatGPT, claude.ai) | with `oauth(true)` and an HTTPS address your app provides | no |
| They hear of an outside edit | a note on the session's next answer, and `resources/list_changed` on its stream | a note on the next answer |
| Your app hears what happened | `ServeOptions::on_event`: proposals, checks, saves, outside edits, tokens in use | `McpOptions::on_event`: its client's proposals and checks, outside edits |
| A port | yes, `127.0.0.1` by default | no |
| Cost | `tiny_http`, `getrandom`, the page's HTML | nothing |
| Built-in examples, example downloads, DuckDB | no (DuckDB with the `duckdb` feature) | no |

Connecting an agent, for each way. Over HTTP, as for `lorefile serve` (Claude Code; ChatGPT and claude.ai with `oauth(true)` and an HTTPS address):

```bash
claude mcp add --transport http my-space http://127.0.0.1:53121/mcp --header "Authorization: Bearer <agent token>"
```

As a helper command, in Claude Desktop's `claude_desktop_config.json`:

```json
{ "mcpServers": { "my-space": { "command": "/Applications/Assistant.app/Contents/MacOS/assistant", "args": ["mcp"] } } }
```

**Keep it safe.** The login token is the page's password, and whoever has it can accept: show `login_url()` to the person and never hand it to an agent. Give agents `agent_token()`. Keep the host at `127.0.0.1` unless a proxy in front adds HTTPS. Putting `McpSession::handle` behind a port of your own means the token, Host and Origin checks are yours to write; use `Server` instead.

**Which tools, and who is asking** (0.4.4, experimental). `ServeOptions::tools(ToolSet::Core)` offers every agent the five core tools for a small local model, as `lorefile serve --tools core`; a named token made with a set of its own keeps it, and one that may only read is offered no propose tool. `McpOptions::tools(..)` does the same for one session, and `McpOptions::acts_as("support-agent")` binds the caller every check carries, as `lorefile mcp --as`: an action's `may_be_called_by` is answered for that name with `known_by: connection`, and a `caller` the client passes is ignored with a note. Set it from your app's settings, never from what the client says. `ToolSet::parse` takes the words `--tools` takes, and a `ToolSet` serializes to them, so your settings keep one string:

```rust
use lorefile::{McpOptions, McpSession, ServeOptions, Server, ToolSet};
let server = Server::start("me/", &ServeOptions::new().tools(ToolSet::Core))?;
let helper = McpOptions::new().tools(ToolSet::parse("core")?).acts_as("support-agent");
McpSession::open("me/", &helper)?.run(std::io::stdin().lock(), std::io::stdout().lock())?;
```

**Team tools in your app** (0.4.39, experimental, the `team-tools` feature). `ServeOptions::team_tools` gives a `Server` or a `Host` what `lorefile serve --team-tools` has ([above](#team-tools-your-other-systems-through-lorefile)). Four places can be your app's own, each asked for the workspace a request is about: the lists (`TeamToolsLists`, a database), the lock (`TeamToolsLock`, a cloud's key service), the log (`TeamToolsLog`) and the limits (`TeamToolsLimits`, for several instances). What you don't replace stays in `.lorefile/`. The owner does the rest on the page, with `allow_edit` or without. Your sign-in says who each caller is to the team's tools; a caller you say nothing about gets none:

```rust
use lorefile::{HostCaller, ServeOptions, TeamTools, TeamToolsCaller, TokenLevel, Verified};
let tools = TeamTools::new().workspace("acme").lists(MyLists).lock(MyKeyService).log(MyLog).limits(MyLimits);
let options = ServeOptions::new().team_tools(tools.clone()).identify(|req| {
    let who = my_sign_in(req)?;                                       // your own check
    Some(HostCaller::new(Verified::new(&who.name, "acme-sign-in").ok()?, TokenLevel::Propose)
        .team_tools(TeamToolsCaller::person(&who.id).app("Claude")))   // or owner(), key(id, production).calls(120), none()
});
```

A call is written to your log before it goes out and its line finished after, once, and never while Lorefile holds a lock of yours.

With lists of its own, your app keeps the lines of its own people, keys and spaces in order, since Lorefile doesn't know them. Keep the `TeamTools` you gave the options, and never write what is in a record yourself:

```rust
use lorefile::{Role, TeamToolsGives, TeamToolsWho};
let priya = TeamToolsWho::person("m-7", "Priya");                     // or key(id, name, production), space("shop", Role::Editor), owner()
tools.give("acme", "Dana", "acme-mongodb-qa", &priya, &TeamToolsGives::Read)?;   // what the page would refuse, this refuses
tools.take("acme", "Dana", "acme-mongodb-qa", &priya)?;
```

| When | Call |
|---|---|
| a person leaves, or a key is revoked | `tools.forget(workspace, by, &who)` |
| a space is deleted, or another is about to take its name | `tools.forget_space(workspace, by, "shop")`. Otherwise everybody with a role in the new one gets what was given in the old one |
| a role is given, raised or taken, or spaces are merged | `tools.gains(workspace, person, &before, &after)` first. When it names an MCP, only the workspace's owner may say yes |

When one of them is an error, don't go on with what it was for. `TeamToolsLists::names` tells the page your app's own people and keys: it then shows their names and offers them under Who may use what, and nobody else is given anything. Without it, it shows their ids. `TeamToolsLists::spaces` says which spaces there are: `give` gives to everybody in one of those, and until you say them to no space, since a line for a space that isn't there would open the MCP to whoever makes one of that name.

**Who is asking, as your app verified it** (0.4.5, experimental). When your app has its own sign-in, hand Lorefile the caller it verified instead of a name taken as said. `Verified::new(name, verified_by)` is made by your code, after its own check said yes (`verified_by` is a plain label you choose, such as your sign-in's name); Lorefile reads no token or key to make it, and an agent never sends one. A check with `Inputs::verified(&who)` answers for that name with `known_by: connection`, as for a name a person bound to a connection, and its `caller` says `verified_by` and `verified_at`; a `caller` naming someone else is ignored with a note. `Decider::verified(&who)` accepts as that person, and the record and the activity line say who verified them (`Sam via library (assistant), verified by acme-sign-in`). A plain `Decider::person` stays allowed: your app decides which of its screens sign people in. On a `Server`, `ServeOptions::identify` asks your sign-in first about each request to `/mcp`; a `HostCaller` answers as that caller, with a level, private definitions and tools as a named token has them, and what it proposes reads `agent via MCP (host "acme-sign-in") as support-agent`. Return `None` and the request goes on to the agent token, the named tokens and OAuth. The hook sees the method, the path and up to three headers, never the body, never one of Lorefile's own tokens and never the page's cookie.

Since 0.4.11 the same `identify` is asked about the page's requests too. When your app tells Lorefile who someone is, the page opens as that person, with no name to type: their name on every change and in History, their own draft (`drafts/host--<name>-<mark>`, which no name typed on the page reaches) and Needs you, whatever the browser sends. The level you give decides what the page lets them do: `TokenLevel::Read` reads, `Propose` edits on their own draft and asks for a review, `Direct` does what a person added in Settings › Team does. Return `None` and the page asks for Lorefile's own sign-in, as before. Tell the page and `/mcp` apart with `req.path()`, and sign people in to the page with a cookie of your app's: a page write that carries any `Authorization: Bearer` is refused, so an AI app holding the token your app gave it can't accept on the page:

```rust
use lorefile::{Decider, HostCaller, Inputs, ServeOptions, TokenLevel, Verified};
let who = Verified::new("support-agent", "acme-sign-in")?;            // after your sign-in said yes
let check = space.check("refund_order", &Inputs::new().set("amount", 300).verified(&who))?;
// check.caller: support-agent, known_by connection, verified_by acme-sign-in, verified_at 2026-12-07T14:02:11Z
space.accept(&waiting, &Decider::verified(&Verified::new("Sam", "acme-sign-in")?))?;
let options = ServeOptions::new().identify(|req| {
    if req.path().ends_with("/mcp") {
        let name = acme_user(req.header("Authorization"))?;            // your app's own check
        return Some(HostCaller::new(Verified::new(&name, "acme-sign-in").ok()?, TokenLevel::Propose));
    }
    let (name, level) = acme_person(req.header("Cookie"))?;            // the page: your app's session cookie
    Some(HostCaller::new(Verified::new(&name, "acme-sign-in").ok()?, level))
});
```

The word `known_by` takes stays `said` or `connection` in every 0.4.x release; a `host` word, if it comes, comes with 0.5.

**Named tokens from your app** (0.4.4, experimental, the `serve` feature). `lorefile::Tokens` does what `lorefile token add`, `list` and `revoke` do, on the same file and with the same lock, so your app's own Connections screen can make one without shipping the program. The token is returned once; Lorefile keeps only its hash. A `Server` already running on the folder takes a new token, or refuses a revoked one, from its next request:

```rust
use lorefile::{TokenSpec, Tokens, ToolSet};
let t = Tokens::open("me/")?;
let secret = t.add("lm-studio", &TokenSpec::read().tools(ToolSet::Core))?;   // show it once
for row in t.list()? { println!("{} {:?} {:?}", row.name, row.level, row.last_used); }
t.revoke("lm-studio")?;
```

`TokenSpec::read()`, `propose()` and `direct()` are `--level`; `.private(true)`, `.acts_as("words-bot")`, `.tools(..)` and `.spaces(["acme-shop"])` are `--private`, `--as`, `--tools` and `--space`. A refusal is `Error::Refused` with the command's sentence (a name in use, a bad name, a 101st token, a bad caller). On Lorefile's own page each person of a team makes the tokens of their own AI apps (0.4.10); `TokenRow::person` says whose one is.

**A team from your app** (0.4.10, experimental, the `serve` feature). `lorefile::Team` does what Settings › Team and `lorefile team` do, so your app can add people for you. The token is returned once; show the person the server's address with `/?token=` and the token on the end:

```rust
use lorefile::Team;
let team = Team::open("hr/")?;
let token = team.add("Sam")?;   // show it once
for p in team.list()? { println!("{} {:?}", p.name, p.last_seen); }
team.remove("Sam")?;            // the sign-in and Sam's AI apps are refused from the next request
```

`ServeOptions::require_review(true)` is `--require-review`. It binds the server's page and `/mcp`, not your app's own `Space::accept`.

**Who opens which space, from your app** (0.4.27, experimental). `Access` says which spaces a person opens and their `Role` in each; `Team::add_with` and `Team::set_access` keep it in `team.json`, and a running server takes it from the next request, the person's AI apps too. `TeamRow::access` reads it back.

```rust
use lorefile::{Access, Role, Team};
let team = Team::open("acme-co/")?;
team.add_with("Sam", &Access::only([("acme-dev", Role::Editor)]))?;
team.set_access("Priya", &Access::only([("acme-base", Role::Reader), ("client-globex", Role::Suggester)]))?;
team.set_access("Kit", &Access::every(Role::Reader))?;
```

An app that signs people in itself keeps its own members list and passes each person's access with the identity it already passes, on every request: `HostCaller::new(Verified::new(&name, "acme-sign-in")?, TokenLevel::Direct).access(access)`. Lorefile applies the same rules to it as to its own people: the role table, the 404, an AI that follows its person (pass the same access for that person's AI connection, with the level it was set to), promote and approving. `HostCaller::spaces(ids)` keeps working: a space must be in both. For an app's person an Owner does what an Editor does inside Lorefile; who may change the members list is your app's rule. `Workspace::make(to, from)` is `lorefile workspace make`, and `Workspace::open(dir)` gives `rename(id, name, by)` (a suggestion), `archive(id, by)`, `restore(id, by)`, `delete(id, confirm, by)` and `archived()`.

**Your app's pages in Lorefile's menu** (0.4.11, experimental). `ServeOptions::menu("Your account", [("Workspaces", "/account/workspaces"), ("Billing", "/account/billing")])` adds one more group to the page's side menu, after Use, on every screen; `--menu` is the same for the program. An address is a path on the same site or an `https://` address, and anything else is refused by `Server::start` with a sentence. A label is shown as text. Without it the page is exactly as it is.

**An icon for each link** (0.4.24, experimental). `ServeOptions::menu_with_icons("Your account", [("Members", "inside:/account/members", "people"), ("Billing", "/account/billing", "receipt")])` is `menu` with an icon for each link, one of the page's own glyphs: `bolt`, `book`, `box`, `bucket`, `building`, `calendar`, `chart`, `chat`, `check`, `clock`, `close`, `cube`, `cylinder`, `document`, `flag`, `gear`, `globe`, `home`, `info`, `layers`, `link`, `megaphone`, `paperclip`, `pencil`, `people`, `person`, `pin`, `plug`, `plus`, `receipt`, `repeat`, `search`, `sheet`, `shield`, `star`, `tag`, `target` or `truck`. Any other name is refused at start; a link without one draws the globe, as before. `--menu` and a replaced item take none (a replaced item keeps the page's own icon).

**Your app's pages inside the page** (0.4.12, experimental). Write a path as `inside:/account/billing` and its page opens in the main area, in a frame, with the side menu and the header kept and the link marked; back and forward work (`#app/billing`, a name made from the label). Only a path on the same site, with no `.` or `..` part, opens inside: anything else is refused at start. Clicking the open link again brings back its first page. The frame shows this site alone (`frame-src 'self'`), so a payment page on another site opens at the top on a click (`target="_top"`) or in a new tab. Your page must not refuse its own site: no framing header, `X-Frame-Options: SAMEORIGIN` or `frame-ancestors 'self'` all work, `DENY` doesn't; when a page can't be loaded inside, the page says so and links to it. An app that answers with `Host`, or has a server of its own in front, must pass the page's `Content-Security-Policy` header on as Lorefile gives it, or the `frame-src 'self'` guard is lost. The frame's sandbox (`allow-scripts allow-same-origin allow-forms allow-popups allow-popups-to-escape-sandbox allow-modals allow-downloads allow-top-navigation-by-user-activation`) lets scripts, forms, your sign-in's cookies, new tabs, downloads and dialogs work, and takes the whole tab elsewhere only on a click. Your page and Lorefile's are one site, so each can reach the other as any two pages of a site can; Lorefile's page listens to nothing the frame sends.

**The page's own connection items** (0.4.12, experimental). An app that connects AI apps its own way can put its link in place of the page's "How to use it" (`how_to_use`), "Agents" (`agents`) or "Connect an agent" (`connect_agent`, the footer and the "⋯" menu), or hide them. From 0.4.21 two more: "Data & SQL" (`data`, which a build without DuckDB never shows anyway) and where sign-ins are managed (`team`: People's last line and Settings link to it, Lorefile's own Settings › Team without it). For example: `ServeOptions::replace_item("how_to_use", "Connect AI", "inside:/account/connect-ai").hide_item("agents")`, or `--replace-item "how_to_use: Connect AI=inside:/account/connect-ai" --hide-item agents`. The search box's commands and Home's "How to connect an agent" and "See agents" follow, and the Agents screen shows a person your app signed in your app's way, as Settings does, never Lorefile's own tokens. An item the page doesn't have, or one named twice, is refused at start. Without them, the page is as it is.

`ServeOptions::mcp_sessions(false)` is `--no-mcp-sessions`, and `ServeOptions::mcp_streams(false)` is `--no-mcp-streams`: for an app that runs the server on several machines at one address, or can't hold a thread for each notification stream. `ServeOptions::max_upload_mb(50)` is `--max-upload-mb 50` (0.4.11, experimental). `ServeOptions::view_memory_mb(300)` (0.4.24, experimental): the memory people's own views (My branch) may take together, for the whole process. A view is a whole compiled copy of the space with a person's branch over it, shared by the page and their AIs; the one read longest ago goes first. 300 MB without it: about 10 views of a 1,000-entity space, 64 of a 100-entity one. A host's `close` and `Server::stop` let go of their spaces' views.

**Many spaces in one process** (0.4.11, experimental, the `serve` feature). `Host::new(&options)` once, then `host.answer(space, dir, bucket, Ask::new(method, target).header(..).body(len, reader))` for each request your app's own server takes. It answers as a `Server` on that space would, with no port and no threads of each space's own. `GET /mcp` opens no stream. Spaces open on their first request; `most_open(n)` and `close(space)` bound how many stay open. When 128 requests wait, or one waited 30 seconds for a thread, it answers 503 at once. `HostRequest::space()` tells your sign-in which space a request is for, so it can refuse somebody of another tenant. Its spaces see no space beside them: `defined()`, `accepted()` and `uses:` name none, as for a space kept in a bucket.

**Events for your app** (0.4.5, experimental). `Space::on_event`, `ServeOptions::on_event` and `McpOptions::on_event` take a callback that is told each `lorefile::Event` its calls cause, the same events `lorefile serve --events-log` writes (§ "Proposals from agents"): a proposal queued, accepted or set aside, a check, a save, a change made outside (the library notices one when `Space::refresh` reads the files again), and for a `Server`, named tokens in use. The callback runs on the caller's thread once the write or answer is complete, never inside one of Lorefile's locks (for a `Server`, once the request's answer is sent): queue the event and return. An event leaves private definitions out, even for a `Space` made with `include_private()` or a session that may read them; `events_private(true)` (`McpOptions::events_private()`) puts their names back, for an app whose callback keeps them where only their owner reads.

```rust
use lorefile::{Event, Space};
use std::sync::{mpsc, Arc, Mutex};
let (tx, rx) = mpsc::channel::<Event>();
let tx = Mutex::new(tx);
let space = Space::load("me/")?.on_event(Arc::new(move |e: &Event| { let _ = tx.lock().unwrap().send(e.clone()); }));
// elsewhere: for e in rx { if let Event::CheckBlocked { action, failed, actor, .. } = &e { /* count it, by actor.via and actor.token */ } }
```

`Server` is the server `lorefile serve` runs, with its sign-in always on: the tokens come from `ServeOptions` or `.lorefile/auth.toml` (made on the first start), never from the environment. It prints nothing, so where the program would warn it refuses instead: on an address other than this machine's (`0.0.0.0`, a network address) a login token under 16 characters is an `Error::Refused`. `McpSession` queues what the client suggests, runs no git that writes, and holds private definitions back unless `McpOptions::allow_private()`. `cargo run --example mcp_helper -- examples/ecommerce` and `cargo run --example serve_inprocess --no-default-features --features serve` show each.

## Tests

`cargo test` runs 2852 tests (and keeps 57 slow ones for `--ignored`) in these layers: unit tests inside the modules (paths that cannot escape the folder, the save gate, the DuckDB fence, spaces, patch operations, history, IRI resolution, CEL to SHACL, grades: proposed, accepted and checked through the gate, a hand edit giving W113, Undo taking a grade back, two saves at once both landing their grade, and learning a file: names, types, the key, quoted values left out, same, changed and new, and the saved recipe run in DuckDB against the two promo-sales files), `tests/mcp_loop.rs` (the real binary over stdio: an agent lists tools, reads the summary, saves a metric with `propose_patch`, and the save is queued in words, or written and committed when edits are allowed; a file matched and learned as one proposal, recognised while it waits, replaced instead of piling up, and an example value found in no file and no commit), `tests/mcp_http.rs` (the same over HTTP with the token, and 401 without it; `server/discover` answered as method not found; every tool's `readOnlyHint`), `tests/oauth_http.rs` (OAuth through the real binary with tunnel-style headers and no network: the address rule, register, approve, token, `tools/list`, refresh, revoke, the refusals, one-space tokens that stay in their space, read-only scopes, confidential clients, concurrent refreshes, `offline_access`, a file learned over a connection and accepted on the page, no token next to a forged name, restarts and a changed login token, and plain `http://127.0.0.1` unchanged; unit tests in `src/oauth.rs` cover PKCE, return addresses, resources, the keyed login fingerprint, the store, the flood limits, code replay and the lifetimes on a fake clock), `tests/http.rs` (the server: the login, write headers, a stale proposal, read-only examples, and History, Undo, Share, Push and Pull against a bare repository, no network), `tests/review.rs` (reviewing proposals: the review answer by meaning, Accept fresh, replayed on today's files and refused in words, the fingerprint, the fixes, two Accepts at once, Not now with a why that `match_file` reports, Look again, Take it back with history off and on, a read-only server, errors not queued, `learn_file` asking first, the map, and a review link kept through sign-in; unit tests in `src/review.rs` cover the comparison, renames, removals, metric sentences and warnings), `tests/cli.rs` (every example and pack compiles with no errors and no warnings, and the documented commands answer), `tests/examples.rs` (examples on request through the real binary and a file server on this machine: added by name from a mirror, from a file with no network, a changed file and a mirror sending other bytes refused with nothing written, archives with `..` or a symlink refused even with a matching checksum, never over an existing folder, bare `lorefile` off a terminal printing the help, and the page's list and Download sending only a name; unit tests in `src/examples.rs` cover the list's rules, curl's fixed arguments, every kind of hostile archive entry and the caps), `tests/ossie.rs` (every example and pack through Ossie and back, unchanged; Ossie's own example files import) and `tests/rdf.rs` (every example and pack through Turtle and back, unchanged; JSON-LD, N-Triples and RDF/XML carry the same graph; only a rule on an action is switched off for SHACL, and each names the actions that run it; a slice of schema.org imports; a SHACL shape becomes a guardrail that `check` enforces; one IRI on two things is an error), and for grades: an agent can neither write `trust.yaml` nor overwrite an accepted binding, a reported check waits for a person's click, and grades travel in Turtle (as PROV-O) and Ossie and come back only with `--keep-grades`. For a large space: `tests/format3.rs` (sub-areas, field sets, samples, the new codes and the layout check), `tests/sheets.rs` (the template imported and checked with `--layout`, an import onto a served space as one proposal on `imports/<id>`, a 500-file `propose_bundle`, and the refusals), `tests/layers.rs` (one Layers choice gives the same names on the Overview, the Graph, the List and to MCP `list`), `tests/pages.rs` (the page's first answer, `/api/list` and the plane by area), `tests/mcp_size.rs` (no MCP answer over the ceiling, and every "Next:" followed to the end), `tests/branches.rs` (drafts, proposal and import branches, the folder always on `main`), `tests/freeze.rs` (a slow request or a hung `git` never holds up the others), `tests/checks.rs` (a link name two entities declare read through each action's inputs, a declared field with no column read as null and said (W133, a check's note), and a kind's rule in `checks` applied only to its own rows), `tests/deep_rules.rs` (a rule too long or nested too deep refused in words on every path that takes one, the server alive after), `tests/reach.rs` (every rule on an input's entity, its parents and its kinds runs without being listed; a link's rule only when the action makes the link or takes both its ends; a skip with a reason, without one (E028) and of a rule that would not run (W128); a rule no action runs (W127); `checked_by` in MCP and API `describe`; the coverage lists the same on the page and over MCP; `add_skip` and `remove_skip`; the actions sheet's `skips` column; each result's `because`, and "runs since 0.3.0" in a space before format 3), `tests/sources.rs` (sources and entity data: what a source holds, how much is reviewed, its four fields, whether its files loaded, through the API, the Sources list and MCP `describe` and `list`; `where_is`'s column map and recipe; what uses an entity and the proposals waiting on it; Query these rows only where rows are read here; the four fields through `validate`, `propose_patch`, the sheets, Ossie and RDF, with no new format; and no secret value shown anywhere, the page, the API, MCP, SQL, exports and the CLI), `tests/accept_area.rs` (Accept this area: exactly the big review's area by name and nothing outside it, a sub-area and a top area, what changed since a person graded it left and counted, the refusals, drafts and history as Vouch for all has them, Undo, and the CLI), `tests/areas_review.rs` (areas as people review them: an area's owner and reviewer through the sheets, format 3, `validate` (W131, W118), `describe`, Ossie and RDF, the ops and People's rename; the review board compared with Accept this area's preview for every area before and after accepting a sub-area, and its MCP twins `list(kind="area")`, `summary(area)` and `describe`; "In use, not reviewed" by area; approvers on People and in `list(kind="action", approver=…)`), `tests/words_search.rs` (words, metrics and search: the Words list narrowed by area, grade and entity, a metric's page (`describe`'s `counts` and `areas`) and the metric filters (area, `none`, basis, grain, owner, grade) with their choices, the jump list narrowed by kind, area, severity and grade, See all as the List's rows, and areas, sub-areas, field sets and owners as hits; each against its MCP twin, the same names), `tests/format4.rs` (Lorefile 0.3.4's format 4: a row's own key never read as its link and `via:` naming the one that is (W135, E030), a field a row leaves out read as null and said, a word for a metric followed by `describe`, the new warnings W136 to W138; decisions on every kind of definition, each kind of decision as one op, `list(kind="decision")` and the SQL `decisions` table, a rewrite that keeps them, waivers and skips that say who; `does:` naming the function, its contract in `describe`, and the inputs a `does:` can't fill refused; counts over linked rows read here or passed as a list, `today()` in the space's time zone, date arithmetic, `overlaps`, and a guardrail's `sql:` in a check and in `validate --rows`; a metric's time, `must_fix` and window as structure and an unpinned sum warned, the new basis words, derived metrics and the basis rule across them; the three packs composed into one space with prefixes and nothing copied, a client space filling its base's params, overrides and unfilled params said, and `lorefile new`; a planned source said on its bindings, a word scoped to an area, forbidden fields and a field's sensitivity; inputs that are one of several entities, optional or a value, read and checked as each says; a binding's filter, conversions and JSON paths read here and in SQL, copies in `where_is`, a parent's rows as its kinds', and a link resolved elsewhere; a rule reading a metric's value, another space's definition and whether it is accepted, overrides recorded with their base, and the time zone through Ossie and Turtle; a composite key found by every key field; personal values masked where rows are listed and left out of exports, read by checks; a rule on a field set run on each entity and include; `validate` narrowed to an area or a path), `tests/ontology_review.rs` (the 0.3.0 review's ontology fixes on the shipped examples: moving a part, an account or a parcel away from a suspended supplier, a rep who left or a suspended carrier passes, and onto one blocks; qualifying a supplier on probation no longer warns it is not approved; each one-step rule on its action; the packs' freeze on Campaign with `read_performance`'s skip; W134; a link's rule on two inputs only when their rows are linked, in its own table or by key, and "treated as linked; the link was not looked up" when nothing can tell; SP-002 and SP-003 back on `on_plan`; a word with two meanings as a row per meaning, flagged, on the page and over MCP; `describe` and `constraints_for` pointing at the rules on an entity's actions) and `tests/examples.rs`. The format guard (0.3.5, [STABILITY.md](STABILITY.md)): unit tests in `src/surface.rs` generate `stability/format-4.txt` from the structs the loader parses and fail when it differs from the checked-in list, compare each strict struct's keys with serde's own, check that every parsed struct is listed, that the keys each hand-written parser takes are its shape's, that every rule function the evaluator registers and every closed word set the code checks is listed, that the format follows the major version, that `tests/fixtures/format4-everything/` uses every line of the list, and that `stability/mcp.txt`, `cli.txt` and `codes.txt` equal the code (every code in `review.rs` and in the table below); unit tests in `src/format4.rs` keep the text check and the compiled check naming the same features; `tests/format_guard.rs` checks one function deciding the format (every fixture, example and pack gets 0.3.4's number, through Turtle and Ossie too), every save writing the number the whole space needs (a rule on a field set through `add_constraint`, a hand edit, a draft, `propose_bundle`, sheets into a space and into a new folder), the everything fixture validating and surviving Ossie and Turtle, the fields each read tool answers with (`stability/answers.txt`), the 100 pinned verdicts in `tests/fixtures/verdicts/` and their announced changes (a pin that moved, was dropped or was re-aimed since the last release needs its line), each pin file's hash of its space and the bases it uses (an edit to them with no bless fails), CI's format guard in scratch repositories (an edit, an edit on its own release tag, a removal, a frozen list held to its first copy with no release tag or a bad one, a tag moved off `main` or naming no commit, a release tagged off `main`, a tag named `origin/main` standing in for nothing, a shallow clone made whole), the first frozen copy the script names and no workflow setting its test-only variables, `--version`, and STABILITY.md's files; `tests/fixes_0_3_5.rs` checks the release review's fixes (a space or a base in a newer format, or with a `format:` that is no whole number, refused by every command, MCP tool, page request, save, import and `lorefile new`, and a Turtle graph that says so; every format 4 spelling asking for the number and the next save writing it; the raise never written into a line that only looks like the key; two waiting changes that each raise it both accepted; a rule that names a field whose conversion is refused answering unknown; a param's `{ default: … }` held to the base's values); `tests/format4.rs` has one test per family of rule spellings that mark format 4, and the ones that don't. For 0.3.6's agent features: `tests/summary_task.rs` (`summary` with no new argument answering as before; "refund an order" on the e-commerce example naming the action, its approver and its blocking guardrails; the word budget held on every shipped example and pack at 100, 300, 600 and 2,000 words, the header's count the real one; the 600-word default, a task that matches nothing, the refusals, and the CLI printing what the tool answers; unit tests in `src/task.rs` cover the stop list, the prefix rule, the tiers, an action never shown without its rules and the unverified marks), `tests/website_source.rs` (a website source validating clean and only a warning to a copy that doesn't know the kind; `where_is` by entity and by address, the query never echoed or logged; `instances`, `describe` and `summary`; W158 and W130; two accounts on one site; `add_site_page` and `add_site_note` always queued, and the refusals; a Turtle round trip keeping the settings; unit tests in `src/site.rs` cover the globs, the ranking and each check), `tests/learn_run.rs` (a dry run with its questions; one proposal with each decision pointing at its step and no step text in any file after Accept; a claim with no step, a blocking guardrail with no yes, a run with no person; addresses, long numbers and copied passages refused; already known; the same run queued once and a changed one replacing it; refused on a shipped example; Leave out, and a kept claim that needs a left-out one refused; `set_approval` keeping the file's comments; unit tests in `src/run.rs` cover each check), `tests/personal_pack.rs` (the pack copied and built on, its guardrails, a forbidden field, and beside `meta-ads` under a prefix) and `tests/fixes_0_3_6.rs` (the release review's fixes: an approver or a website's settings changed only by a person on every route, over stdio and HTTP; a page write refusing the agents' token; no planted secret of a website source in any answer, page endpoint or export; a space written for 0.3.5 keeping its settings; addresses, session names and grades through the tools; Leave out refusing a bad list and keeping a left-out claim out of history; a decision naming who accepted it; already known by meaning; the personal pack's invoice rule; and the polish after the review: a reworded guardrail already known and two waiting runs adding it once, the page refusing an agent's name as who decides, one day for a decision and its grade, Sign out ending a copied cookie, a short agent token refused, Leave out updating the list, and the README's script flow run as written; and after the review of that polish: two guardrails in one save both written, a `true` rule, another place, a first rationale or owner not taken as wording, every page write refusing an agent's name, a page on another origin signing nobody out, and a damaged sign-out file signing everyone out with a warning) and `tests/guard_hardening.rs` (the 0.3.5 reviews' follow-ups: a file whose lines end in CRLF keeping CRLF on each save, the manifest a save raises included, and one with LF keeping LF; a `sql:` that reads a refused field through a column pattern, a parent's view or a kind's view, and a rule that reads it over a link to the parent, answering unknown, and the same queries and rules answering from the rows when the divisor is one Lorefile reads). `tests/scale.rs` holds the speed budgets at 500, 2,000 and 5,000 entities as ignored tests, on spaces `tests/support/synth.rs` generates: `cargo test --release --test scale -- --ignored --test-threads=1` ([ARCHITECTURE.md §23](ARCHITECTURE.md#23-ready-for-a-large-space)). For 0.4.0's format 5: `tests/format5_read.rs` (an older space read in memory as format 5, warned about with W157 and never saved to; E039 and E042 in a format 5 file), `tests/migrate.rs` (the same table applied to text, comments and layout kept, a dry run that writes nothing, one commit, grades kept, refused when the result would not compile or proposals wait, the backup folder, bases first, going down as a report), `tests/previews.rs`, `tests/extra.rs`, `tests/retired.rs`, `tests/checked_with.rs`, `tests/grades5.rs` (Accept and Mark as checked for the five new kinds, W113, `accepted_by`, and 0.3.6's grades still matching after `migrate`) and `tests/ui_format5.rs` (the page's Move to format 5 card), `tests/approvals.rs` (approvals by input: the entry that applies, a field a `when` needs and wasn't given, the right, wrong and no caller, an OAuth connection's name winning, a function's own list in format 5 only, and every route a change to who approves or who may call waits on) and `tests/private.rs` (every pinned verdict the same with a definition public, private by key and private by folder; no private name in any tool's answer, export or resource without `include_private`; who may pass it; E041, `private/trust.yaml` and pushes), and the review of 0.4.0's tests, `tests/review27_*.rs` (what a caller without `include_private` reads and writes; a move that stops half way, drafts, W165 keys, going down, a grade over a renamed setting, brackets nested past 64; the split pack approvals and their pins, the new approval inputs, `by: nobody`); unit tests in `src/surface.rs` generate `stability/format-5.txt` and hold `tests/fixtures/format5-everything/` to every line of it, and `src/plainyaml.rs` holds the parser to the scalar table. For 0.4.1's library: `tests/library.rs` (each `Space` function against the binary on every shipped example and pack: `validate`'s report, MCP's summary word for word, `check`'s verdict and lines, `where`'s answer; E019 and `NotFound`; `uses:` packs and spaces; private definitions left out of every answer and the same verdict either way; `plan` holding back a file that names one, masking a source's secrets and refusing in `propose`'s words; `validate()` holding back a private file's words; a pair of "said twice" sides; `plan` writing nothing; a proposal from the library listed on the page, refused to the agent token and accepted by a person; W157 on a format 4 space; the demo program, which waits for a fraud-flagged customer's approver), `tests/library_alone.rs` (what needs no program: private definitions left out of every answer, `plan`'s held-back text and secrets, what `propose` refuses, RT-005's cases), `tests/library_pins.rs` (every pinned verdict through the library, and each whole answer against `lorefile check --json`), four doc tests, and unit tests in `src/surface.rs` that generate `stability/api.txt` from `src/api.rs` (every kind of public item and its serde names; a `pub use`, a `pub mod`, a macro call or a `cfg_attr` there stops it, and no module exports a macro), hold it to the 0.4.1 baseline, and check that nothing else is exported, no internal type leaks and `Space` is `Send + Sync`. A test that runs the program says `#![cfg(feature = "cli")]`, and one that needs DuckDB, RDF or `.xlsx` sheets says so too ([tests/README.md](tests/README.md)), so `cargo test --no-default-features` runs the library's own tests alone and each feature set's suite passes on its own. `.github/workflows/ci.yml` runs the same on every push, builds, lints and tests the library alone (`--no-default-features`) and with its server (`--features serve`), runs the small program's tests (`--no-default-features --features cli`) and compiles those of a build with RDF and no DuckDB (`--features rdf`), then `cargo clippy -- -D warnings`. A `.mcp.json` in the repository gives any Claude Code session opened here the ontology MCP server, pointed at `spaces/`.

## Validation codes

| Code | Meaning |
|---|---|
| E000 | The space has no entity: no `types/*.yaml` file (or no file with `entity:` or `entities:`; `type:` or `types:` in an older space) |
| E001 | A YAML file did not parse |
| E002 | Duplicate entity, rule id, action, or source |
| E003 | Relationship points to an unknown entity |
| E004 | Rule `applies_to` is not an entity, relationship, or action |
| E005–E007 | Action input type, check id, or effect relationship unknown; an enum input with no values, a value among an input's several entities, or an effect on an input that is not one entity |
| E008 | Unknown connection, also a known question's step that names one (0.4.37) |
| E009 | Rule does not parse, or is longer than 4,096 characters or nested more than 32 brackets deep ([A rule](#a-rule)) |
| E010 | An area in `ontology.yaml` lists an unknown entity |
| E011 | `kind: mcp` source has no `server` |
| E012 | An entity's or a metric's binding has no `table` (or no `tool`, for an `mcp` source). Also a known question's step (0.4.37) on a source that is not an MCP server, or that names no `tool` |
| E013 | Metric says nothing about where it comes from (no `source`, `variants` or `sql`) |
| E014 | Function `runs` is incomplete, or names an MCP server no `kind: mcp` source declares |
| E015 | One name, two kinds (a metric or function named like an entity or action) |
| E016 | One IRI names two things (fields of different entities may share one) |
| E017 | An IRI, namespace or prefix that does not resolve (an undeclared prefix, a namespace not ending in `#` or `/`) |
| E018 | A grade in `trust.yaml` that makes no sense: `checked` without `against`, `by` or `at`, `against` that is no source, a word marked checked, an empty `of` |
| E019 | The space needs a newer Lorefile: its `format` (in `ontology.yaml` or `ontology.yml`), or the `format` of a base it uses, is newer than this binary reads, or is no whole number (`5.0`, `"5"`), so this binary can't tell which format it is in. It replaces the unknown-field errors, and every other command, MCP tool, page request, save and import into the space answers with its one sentence instead (a Turtle graph with a newer `lorefile:formatVersion` too) |
| E020 | `extends` names nothing, a word, itself, two entities, a loop, or more than 6 levels |
| E021 | A kind changes a parent's field: its type, unit, wider values, or makes it the key |
| E022 | A kind picks a different key from its parent's |
| E023 | A kind adds a link whose name already comes from its parent |
| E024 | A `where` that can't work: no `extends`, beside a `source:`, a field the parent lacks, or a value the field can't hold |
| E025 | An area that doesn't fit two levels: a third level, a sub-area named twice, a sub-area name holding ` / `, or an area with sub-areas whose own name holds ` / ` |
| E026 | A field set that can't work: unknown, used twice under one prefix, a key in a set, a bad prefix, a set with no fields, named like another thing, or written twice |
| E027 | One field from two places: two field sets, a set and a parent, or a set's field whose type the entity changes |
| E028 | An action skips a rule without a reason (or without an id), so its check still runs it: `skips: [{ id: OR-002, reason: "…" }]` |
| E029 | A binding's (or a sample's) `key:` is neither one of its entity's fields nor a column its `columns:` reads a field from (case aside) |
| E030 | A link's `via:` names a field neither of its ends has |
| E031 | An action's `does:` can't be read, names no function, or has a `when` that doesn't parse or reads something other than the action's inputs |
| E032 | An action's `does:` names a function whose input the action's inputs can't fill: add `with: { input: "{{action_input.field}}" }` |
| E034 | An entity declares a field its own `forbidden:` list names |
| E035 | A binding's `convert:` names a field the entity hasn't or a conversion Lorefile doesn't know, or divides by a number that is no finite number above 0 (the field then reads as null, and every rule that names it, and every `sql:` that names it, picks it with a column pattern (`columns('am.*')`) or reads a view its rows sit under (that entity's, a parent's or a kind's), answers unknown), a copy names an undeclared source, or `rows: kinds` sits beside rows of the entity's own |
| E033 | A derived metric names a metric or `metric[variant]` there is not, has fewer than two inputs, or an `op` that is not add, subtract, multiply, divide or ratio |
| W101 | Missing description |
| W109 | Metric has no owner |
| W111 | Function does not say where it runs |
| W102 | Blocking rule without a rationale |
| W103 | Type bound to data but no `key: true` property |
| W104 | Rule references a name not available on its `applies_to`, calls a function the rule language doesn't have, or reads a field the thing it reads has not (`bag_drop_unit.max_weight_kg` on a link is checked on BagDropUnit, with its parents', field sets' and kinds' fields) |
| W105 | An enum with no `values` |
| W106 | CSV / Parquet / DuckDB file not found, or a pattern that finds none |
| W107 | An action's effect runs a link the wrong way round for its inputs, or names a link two entities declare and its inputs fit neither (or both), so it can't tell which: the warning names both entities |
| W108 | A glossary term means something that does not exist. A word means an entity, a link, an action, a metric, a function, a guardrail, a source or a field set, or one field written `Entity.field` (0.4.21); when a link and a field share the name, the word means the link |
| W112 | Two things get the same derived IRI; set `iri:` on one |
| W113 | A graded definition changed since it was graded; a person has to accept it again |
| W114 | `trust.yaml` grades something that no longer exists |
| W115 | Two metrics with the same recipe |
| W116 | Two entities that read the same rows, share most fields, or pick overlapping rows of one parent (two kinds that pick their rows by different fields, a transfer bag and an out-of-gauge bag, are not flagged; fields from a field set don't count) |
| W117 | One word meaning two things (both files named when they are two), unless each says the area it means it in (`in:`), or a word that is another entity's name. The Words screen and MCP `list(kind="word")` give such a word a row per meaning, each flagged |
| W118 | The space uses what a newer format brought and `ontology.yaml` says an older one: kinds, `distinct:`, area colours or `people.yaml` without `format: 2`; sub-areas, field sets, `sample:`, one logic file of metrics and functions, an action's `skips:`, or an area's owner or reviewer without `format: 3`; anything in the format table's format 4 row (a new key, even written empty; a binding's `key:` as a list, an input's long form, a path inside JSON in `columns:`; one of Lorefile's own rule functions or shorthands, a `{{…}}` template in a guardrail's `sql:`, a rule on a field set) without `format: 4`. It names each, says whether an older copy stops at the file or loads it and answers `unknown` for those rules, and the next save through Lorefile writes the number. Lorefile 0.x only: in 0.4.x an older space gets W157 instead |
| W119 | An owner (an area's reviewer too) written as another spelling of someone in `people.yaml` (lights nothing) |
| W120 | An area that doesn't add up: an entity names an area or sub-area `ontology.yaml` doesn't list, is listed under one area but says another, or an area's colour isn't one of the fourteen (lights nothing) |
| W121 | `people.yaml` contradicts itself: one spelling under two people, a `left` that isn't a date, a `not_same` pair naming one person |
| W122 | Two names of one kind that differ only by case, plural or underscore (`Bag` and `Bags`, `BagTag` and `Bag_Tag`): agents call things by name |
| W123 | An action lists a guardrail on a link in `checks` but neither creates that link nor takes both its ends, so `validate` can't tell which inputs are its two ends |
| W124 | Only with `validate --layout`: the files stray from [the layout for a large space](#the-layout-for-a-large-space) (areas listed in `ontology.yaml`, several entities in one file, an entity outside `types/<area>/<sub-area>/`, a field set outside `fields/`, more than 50 guardrails in a file) |
| W125 | A guardrail applies to a link name two entities declare, written without the entity (`offloaded_from`, not `PassengerOffload.offloaded_from`), so `describe`, its area and W104 can't tell which link it guards |
| W126 | An action checks a guardrail on a kind none of its inputs can hold rows of (AnnualLeave's rule on an action that takes only a Flight), so it never applies |
| W127 | A guardrail no action's check runs: no action takes what it is on, creates (or takes both ends of) its link, or lists it in `checks`, or every one that would skips it. A space with no actions gets none |
| W128 | An action skips a rule its check would not run anyway, a rule that does not exist, or one its `checks` also lists (which then still runs) |
| W129 | A source's `authority`, `sensitivity` or `status`, or a field's `sensitivity` in a space older than format 5 (where it is E042) or on a field that comes from a parent or a field set (0.4.39), is not one of the format's words (or is another spelling of one), or its `owner` is not a person's or a team's name ([A source](#a-source)) |
| W130 | A source's setting could be a secret: a value that looks like a password, token, key or connection string, or a setting named for one with a value that is not an environment variable's name. Lorefile never shows it; name an environment variable instead. Also a password inside `server` or `path` (`postgres://app:…@db`), which Lorefile shows masked (`app:***@db`). On an MCP source (0.4.37): a `url` with a login before its host, however it is written (never shown), or a part that looks like a token or a key (shown as `***`, or left out with the query); a `connect` line with a sign-in header, a key or a token in it, or an address with a login or a token, also percent-encoded (never shown); or any other setting whose value looks like a key, a token or a session (a session-named setting is judged by its value: `session_timeout: 30m` is shown). Lorefile never keeps one, as each person signs in in their own AI app |
| W131 | An area's `owner` or `reviewer` is not a person's or a team's name: an address, an agent, or characters a name doesn't use ([Sub-areas](#sub-areas)) |
| W132 | A csv, parquet or duckdb file, or a folder of notes, a binding names is not read: it is outside the space's folder (an absolute path, `..`, or a link that points out), or its name, or a folder's it is in, starts with a dot (`.lorefile`, `.git`, `.env`: those hold logins and keys), or it is a `.yaml` or `.yml` file (it holds definitions, maybe private ones). Or a pattern (`day_*.csv`) matches such files or links beside the ones it reads: it says how many. Keep it in the space, in a folder with a name of its own, or start Lorefile with `--data-dir <folder>` ([A source](#a-source)) |
| W133 | A field an entity declares has no column in the csv, parquet or duckdb table its rows are read from here, so it reads as null in every row and a rule on it never sees a value. Add the column, or name it with `columns:` ([A rule](#a-rule)) |
| W134 | An action borrows, through `checks`, a guardrail on another action, and the rule reads an input name this action has not (`campaign` where it says `cmp`), so its check can't evaluate it. Write the rule on the entity it is about, so every action that takes one runs it, or on this action in its own input names ([An action](#an-action)) |
| W135 | A link with guardrails, no `via:` and no table of its own, whose two ends are keyed by one name (both `id`), so a check can't tell whether two rows are linked: say `via: <field>` |
| W136 | A guardrail's name breaks the one rule `add_constraint` uses too: one line, starting with a letter or digit, at most 160 characters, no `<`, `>`, backtick or control character |
| W137 | A field named by a word the rule language keeps for itself (`package`, `in`, `return` …): a rule reads it as `self.package`, never bare |
| W139 | A decision that doesn't say who or when, has a date that isn't one, a `status` other than decided, open or conflict, a conflict with one source, a source kind or link Lorefile doesn't know (`run` is known in format 5, and expected in a format 4 space), a `supersedes` naming nothing, or a statement that looks copied from a message; a waiver of a rule that doesn't exist |
| W140 | An action's `does:` names a function that writes back an entity the action doesn't take, or fills an input the function has not, or a placeholder the action can't fill |
| W142 | `time_zone:` in `ontology.yaml` is not a time zone name (an IANA name such as `America/New_York`); `today()` reads UTC until it is |
| W143 | Only with `validate --rows`: a guardrail's `sql:` finds rows that break it (how many, the first few), or can't run because its tables aren't readable here |
| W144 | A recipe sums, counts or averages a table a metric declares `must_fix` for without pinning each of those columns (in its filter, as a parameter, or as its `window`) |
| W145 | A metric's `time`, `window` or `cohort` can't be right: a field its entity lacks, a zone that is no zone, a default outside its values, a direction other than before/after, a span that isn't one |
| W146 | A derived metric adds or subtracts numbers of different basis without `combines:` those bases, or of different units; or `combines:` with no `decided:` behind it |
| W147 | A definition this space writes under a name a used pack or space already defines: this space's overrides it, and a change to the base's won't reach it (record it in `overrides:` with the base's fingerprint). Two bases that define one name: the first listed in `uses:` is used and the other is shadowed, named both |
| W148 | A `{{param}}` in a binding or a metric's recipe that nobody filled, or a param's value (plain, `{ value: … }` or `{ default: … }`) the base that declares it doesn't allow |
| W149 | A copy with no key, a `lag:` that is no span or an authority other than `copy`; `rows:` or a link's `resolved:` in another word, or `resolved: elsewhere` beside a `via:` or a table of its own; a composite key whose binding names another number of columns than the entity has key fields |
| W150 | A rule's `defined()` or `accepted()` names a space not beside this one, a definition that space hasn't, or is no reference; `metric("x")` names no metric |
| W151 | A used definition this space overrides changed in its base since the override was recorded, or a recorded override the space no longer makes |
| W152 | An entity's inline rows hold values of a field marked personal or restricted |
| W141 | A function's argument names a `{{placeholder}}` that is not one of its inputs (or a field that input's entity has), or its `auth:` is not session_only, api_key, oauth or none |
| E036 | The space turns on a preview this copy doesn't have: an unknown name, a newer revision, or one this copy has replaced or withdrawn ([Previews](#previews)). Said in place of the unknown-key errors that would follow; an import that names such a preview is refused the same way |
| E037 | A file uses a preview's key and the space doesn't name the preview in `preview:` (or a base it uses needs a preview this space doesn't name) |
| E038 | `extra:` holds what it can't: a map under a key, more than 20 keys, or more than 2,000 characters ([Extra](#extra-values-no-check-reads)) |
| E039 | A format 5 file uses a format 4 spelling: `type:` (an entity's name; format 5 writes `entity:`), `types:`, `domain:`, `domains:`, an area's `types:`, `requires_approval_from:`. One sentence naming the new word ([The format number](#the-format-number)); the file still loads, so nothing else is said about it |
| E040 | An action's `approvals:` or `may_be_called_by:` (or a function's) that can't work: a `when` that doesn't parse or reads something other than the action's inputs, an entry with no `by`, `nobody` beside a name, more than 20 entries |
| E041 | A shared file that needs a definition kept in `private/`, so the shared copy would not compile without that folder |
| E042 | A word outside a closed list (format 5): a link's `cardinality` is one of one-to-one, one-to-many, many-to-one, many-to-many; a field's `sensitivity` one of public, internal, restricted, personal (on a field that comes from a parent or a field set it is W129). A format 4 space read by 0.4.0 is moved in memory instead, as `migrate` would write it |
| E043 | YAML that format 5 doesn't read: a tag, an anchor or alias, a merge key, or a second document in one file, with its line ([Plain YAML](#plain-yaml)) |
| E044 | An entity that says `extend: true` (preview `extend`) and can't add to the used entity: no pack or space in `uses:` defines it; a field or a row key the used entity already has; a key field; a key other than `properties:` and `instances:`; or two files extending one entity ([Add to a used entity](#add-to-a-used-entity)) |
| E045 | A known question's `uses` (preview `known-questions@1`, 0.4.22) names something that isn't here, or is empty: "known question wrong_field uses `AgreementIssue.state`: no field `AgreementIssue.state`. Did you mean `status`?" Name the entities, fields (`Entity.field`), metrics or functions its recipe reads |
| E046 | A known question's `run.connection` is not a source here, or its `run` has both `sql` and `tool`, or neither. Name a source under `sources/`; keep one of the query or the tool. Since 0.4.37 also a `run` with more than 6 `steps`, or with `steps` beside `sql`, `tool` or `params` |
| E047 | A known question's `run.sql` is not one statement that only reads (it starts with `select` or `with`, is one statement, and holds no word that writes). Lorefile keeps the query and never runs it; the AI that runs it uses its own login |
| W153 | A preview is on: it may change or be withdrawn before the next version that changes the format (0.5), and copies older than the one it arrived in will not read this space (for `known-questions@1`, 0.4.37 when a known question has `run.steps`) |
| W154 | A preview is on and nothing in the space uses it: take it out of `preview:` so older copies read the space again |
| W155 | A key under `extra:` is spelled like a real key of that definition (`extra.severity` on a guardrail): no check reads it, so a rule written there does nothing |
| W156 | A check in this space answers differently since a Lorefile version newer than its `checked_with:` (a change announced in the CHANGELOG under "Checks whose answer changes"; in 0.4.0, a pipe or a backslash inside a part of a composite key), naming each place, until a person says they have seen it: `lorefile validate --seen`, the page's Seen button, or `lorefile migrate` ([Announced changes](#announced-changes)) |
| W157 | The space is in an older format (4 or less, or no number): Lorefile reads it as it would be in format 5, with the verdicts 0.3.x gave, and refuses every save to it until `lorefile migrate` moves it ([Moving a space to format 5](#moving-a-space-to-format-5)) |
| W158 | A website source (`kind: website`) that is not shaped right: no `url` or one that is not an http(s) address, `pages` that is not a map of name to pattern or a pattern with regex characters, a binding whose `table:` names no page, `notes` that is not a list of one-line texts, or an `account` with an `@`, a `?` or a `#` in it (an account is the name the site shows, not a login). Also an MCP source (`kind: mcp`, 0.4.37) whose `sign_in` is not one of each_person, shared, none (it is kept as written, and answers read it as each_person), whose `url` is not an http(s) address, or whose `connect` is not one line of text |
| W159 | An action's `approvals:` that doesn't say what happens otherwise (its last entry has a `when`), or has an entry that can never apply (it follows one with no `when`) |
| W160 | An approver (`by`) that reads as a sentence, an address or an agent's name, or a caller name that is an address. `lorefile migrate --dry-run` lists an approver that reads as a sentence under "Wants you afterwards" too; `lorefile migrate --nobody-words` writes `none`, `n/a` and `no one` as `nobody` during the move |
| W161 | Something private travels with a push, in a space whose history has a remote: a `private: true` definition in a file Share pushes, or a file under `private/` that git tracks or does not ignore. Anyone who can read the repository can read it. Since 0.4.4 Push refuses to send what W161 names once a commit holds it and the remote doesn't have it yet, unless a person pushes anyway and gives their name |
| W162 | Something visible that leans on a private definition and would show `(private)` in its place (an action's input, a `does:`) |
| W163 | `retired:` that doesn't add up: `use:` names nothing or something retired, or a definition not retired still points at a retired one, such as a word that means a retired entity ([Retired definitions](#retired-definitions)) |
| W164 | A rule compares a field that may be empty with `""` (`x != ""`), which a missing value passes: write `filled(x)` ([A rule](#a-rule)). Not for a field marked `required: true`, a rule that already handles null, or a space older than format 5 |
| W165 | A key Lorefile doesn't read where format 4 keeps it instead of refusing it: beside `divide_by` in a conversion (`{ divide_by: 100, roundd: 2 }`), or in a param (`vlaues:`, which leaves the param with no allowed list). The key does nothing; format 5 refuses it (E001), so W165 is only said of an older space |
| W166 | A review date is past (`review_by:`, preview `review-by`): look at it again, then set a new one ([Review dates](#review-dates)). Also said of a `review_by:` that is no date. It never changes a verdict |
| W167 | A folder of Markdown notes (`kind: markdown`) that can't be read as it says: notes skipped by mistake (front matter that can't be read or isn't `key: value` lines, no key, a key another note already has, more than 1 MB, not UTF-8, a link to a file outside the space, past the first 5,000), each of the first three named with its reason, and what to do; a glob this release doesn't read (`**`); or a `key_from` other than `filename`. A note with no front matter is counted by `where_is` and `instances`, never warned about |
| W168 | A definition this space writes that is the same, word for word, as the one a used pack or space defines (after a promote, say), and not recorded in `overrides:`: remove this copy, and the base's is read here. It takes W147's place for such a copy; a copy recorded on purpose, to pin it, stays silent ([Promote a definition to a base](#promote-a-definition-to-a-base)) |
| W169 | A `policy:` entry that can't do what it says (preview `origin-policy`, [Origin and policy](#origin-and-policy)): past the 20th (not read), neither `deny` nor `approvers` or both, `approvers` under 2, `fields` with no `entity`, a `kind` a policy doesn't match, an empty `when` (it matches every change), or an entity, field or name the space doesn't have (it guards nothing yet) |
| W170 | A rule, or an approval's or a step's `when:`, calls `app("name", …)`, and this copy of Lorefile was given no function by that name (the program never is), or calls `app()` without the name in quotes first: a check answers unknown for it here ([A rule](#a-rule)) |
| W171 | An entity has fields and no key, its own or its parent's, so nothing says how one row is told apart from another: mark the field that names one row `key: true`, or the fields whose values together name one row; never make one up. Not said where W103 is (a bound entity), on a kind whose parent has no key either, or on a parent whose rows are its kinds' ([Modelled so agents can use it](#modelled-so-agents-can-use-it)) |
| W172 | A link that no field connects: no `via:`, no table of its own, not `resolved: elsewhere`, and no fields of one end named as every field of the other's key (a row's own key doesn't count), so no row says which row it is linked to. Not said where W135 is, nor on a link of a retired entity ([Modelled so agents can use it](#modelled-so-agents-can-use-it)) |
| W173 | An entity with no binding of its own keeps where data lives in text fields: one of `table_name`, `full_table_name`, `source_table`, `schema_name` or `database_name`, or two of those and `table`, `dataset`, `dataset_name`, `warehouse`, `warehouse_name`, `connection` and `connection_name`. That belongs in a source and a binding, where `where_is` finds it ([Modelled so agents can use it](#modelled-so-agents-can-use-it)) |
| W174 | A place for files (a source with `holds: references`) that is not shaped right: a `url` that is not a plain https address (a login, a `?` part, a token), a `save_to` that is not a short path inside the place (no `/…`, `~` or `..`, no address, nothing secret), a `default` that is not true or false, two places marked `default: true`, a `holds:` other than `references`, `save_to` or `default` on a source that holds no references, or an entity or a metric bound to a place for files, whose files Lorefile never reads for rows ([References](#references-files-kept-in-your-storage)) |
| W175 | A row, or an entity's or field's description, keeps an open question as text: it starts "Open:", "Open." followed by words (0.4.19; a bare "Open." is a status word), "TBD", "TBC", "To confirm", "To be decided", "Pending:" (rows only) or the like. Text never reaches To settle, so nobody is asked: write it as a `decided:` entry with `status: open` on the row ([Modelled so agents can use it](#modelled-so-agents-can-use-it)) |
| W176 | A row, or an entity's description, lists columns with their types as text (`reach as INT64`), and no entity has a field by that name. A column a table may have is a field of the entity whose rows have it, even when only some tables have it: a field is optional unless `required: true` ([Modelled so agents can use it](#modelled-so-agents-can-use-it)) |
| W177 | Said to an agent and on the review, never by `validate`: a suggestion adds a decision beside an open question on the same row, field or definition, and nothing says it answers it, so the question stays in To settle. `supersedes` names the question's `id`, or the day it was asked when it has none ([Modelled so agents can use it](#modelled-so-agents-can-use-it)) |
| W178 | Said to an agent and on the review, never by `validate`: a suggestion adds a decision to a source that is not live yet, and leaves its description and status word for word as they were. `set_source_info` takes `status` and `description` ([Modelled so agents can use it](#modelled-so-agents-can-use-it)) |
| W179 | Said to an agent and on the review, never by `validate`: a suggestion cites one link or file as the proof for three facts or more. A link is proof only for what is in it ([Modelled so agents can use it](#modelled-so-agents-can-use-it)) |
| W180 | Said to an agent and on the review, never by `validate`: a suggestion adds an entity that looks like one already there (the same name, or names that hold each other's words and share fields), or a link between two entities a link already joins. Many people's agents write to one space: extend what is there first ([Modelled so agents can use it](#modelled-so-agents-can-use-it)) |
| W181 | A decision's `by` names where it was said, not who said it: it is the same as its own `source`'s `ref` (`by: Harbor intake form`, `ref: Harbor intake form`), or a name a person marked **Not a person** on People (0.4.19), or the space's own name or a source's name (0.4.21), unless People has that name. `by` is the person or team who said or decided it, or the person who recorded it when nobody is named; the document, form or company stays in `source`. Nothing is guessed about which names are companies. Never on a private decision. |
| W182 | A row fills a text field with words saying it doesn't apply ("Not in scope for this partnership record", "Not applicable", "N/A", "Does not apply", "No partner feed established") instead of leaving it empty (0.4.19). A field that is not a key may be empty unless `required: true`; if why matters, say it once in a decision on the row. A field typed as one of a few values (`enum`) is never asked about: its words are its own ("Not started"). Its `fix` says to leave the fields empty. |
| W183 | A field declared `type: string` whose rows hold typed values (0.4.19): one named for a date (`date`, `*_date`, `*_on`) whose every value is a date, or a status, priority, stage or kind field whose rows repeat a few short values. Its `fix` says to declare `type: date`, or `type: enum` with `values:` the values the rows hold; if nobody said the list is complete, to ask; and if a person says it stays text, to say why in the description and record their choice as a decision already made (0.4.21). A decided entry or a real open question on the field quiets it; an AI's rule saved as an open entry (W184) does not. Warning only: the format is unchanged, and a sentence-long status stays text. |
| W184 | An open `decided:` entry reads as a rule, not a question (0.4.21): no "?" anywhere, and it starts with an instruction (Record, Keep, Treat, Use, Store, Model, Track, Capture, Preserve, Leave, Never, Always, Do not, Don't, Avoid, Ensure, Represent, Maintain, Retain, Note that) not followed by an asking word ("Record whether …" and "Keep or drop …" stay questions). When in doubt it says nothing: a choice anywhere in it (" or "), an instruction word used as a noun (Record, Store, Model, Track, Use, Capture and Leave count only before the, a, each, every, all, only and the like: "Store 14 is missing" is a question) and not knowing yet ("Don't know …", "Never heard …") stay questions. Never on a conflict, a private entry or one a later decision answers. Needs you groups these apart, counted once. Its `fix`: a rule goes in the description of what it is about; a choice someone made is `status: decided` (`set_decision_status`), `by` the person who chose it; a real question ends in "?". |
| W185 | Said to a person's own AI only, never by `validate`: a question it raises (`status: open`) is `by` a name nobody here goes by: not the person it works for, no owner, nobody in `people.yaml`, no team member (0.4.21). Asked once a name; a question about what it means, so the AI may leave it. |
| W186 | Said to an agent and on the review, never by `validate` (0.4.22): a suggestion adds a link with `via` between two entities bound to one database source (bigquery, snowflake, postgres, mysql, redshift, databricks), with no decision on it and a description that doesn't say how the join is known (declared, counted or guessed). Say it in the description, ask it as an open question on the link, or send the tables with `learn_schema` ([Drafting from a warehouse](#drafting-from-a-warehouse-learn_schema)) |
| W187 | A known question's `asks` is not a question people ask (0.4.22): no "?", no question word, or it starts with an order ("Record …", "Keep …"). A request for data ("List …", "Show …") counts as a question. Put a rule in a description or a guardrail, and something a person must settle in `decided` with `status: open` |
| W188 | A known question has no recipe: no `run`, no metric in `uses`, and an `answer` under 12 words. Say which rows, which filter and what to show, give the query, or name the metric it reads |
| W189 | Two known questions ask the same thing. Keep one, with the other's words under `also_asked` |
| W190 | A known question's recipe uses `{{name}}` and `params` doesn't say what it is, or `params` has one the recipe never uses |
| W191 | A known question's query reads another source than the one the entities it uses are bound to. Run it on theirs, or say why in `caveats` |
| W192 | A known question's recipe, or how people ask it (`asks`, `also_asked`, `caveats`), holds an email address, or a value that looks like a password, a token or a key. Make a value a parameter; never put a secret in a recipe |
| W193 | A known question uses a retired definition; the message says what replaced it. Change `uses` and the recipe, or retire the question too |
| W194 | A description longer than 2,000 characters, written by hand (every op refuses one): an entity's, a field's, a link's, a guardrail's description or rationale, an action's, a source's, a word's, a metric's or a variant's, a function's, a field set's, a known question's answer, an area's (an op refuses one past 600) or the space's. Say what it is in a paragraph, keep the thread or the document behind a link, and save what was decided as a decision |
| W195 | Definitions that look like one customer's (or one brand's, store's, region's or tenant's), beside the rest of a space: five or more of the space's own entities whose names start with one word that names nothing else (not an area's word, an entity's name, a plain word, a team, a department or a region, a system it reads, the space's own name, or one the space calls its own) and that the space writes as a name, or one shape defined under two customers' names (`AcmeOrders` and `GlobexOrders` with the same fields). A kind (`extends`) counts when it reads a table of its own that no other entity of the space reads (since 0.4.31), and then the warning asks the user whether that customer will read its own definitions. Suggest a space per customer, built on a shared base, when each customer reads its own, or kinds of one entity when the business reads them side by side (`split_space`, `move`, `extends`); a question for the person, never fixed by an AI alone |
| W196 | An entity whose inline rows name the tables that three or more other entities of the space are bound to (0.4.31): a catalog of where rows live, kept twice, as rows and as bindings, so the two can drift apart. Put what the rows add (grain, coverage, whether it was checked) on those entities, then retire the catalog when nothing else reads it; a question for the person, never fixed by an AI alone |
| W197 | A shared shape, an entity other entities are kinds of, whose description or a field's names one customer: a word two or more of its kinds start with, that the space writes as a name (0.4.33). Every kind reads that text, and once the shape is in a shared base, every customer does. The fix puts the customer's own words on its kinds; a shape from a base is fixed there. A warning |
| W198 | An MCP source (`kind: mcp`) with `sign_in: shared` (0.4.37): everyone reads it as one account, so the server can't tell who asked, and its own access rules and audit see one person. Use `sign_in: each_person` when each person can sign in as themselves. A warning, never an error |
| W199 | Where data lives, saved as a note (0.4.38): an entity whose own rows, fields or description list the business's warehouses, sheets or datasets as text ("BigQuery project globex-data; two Google Sheets"), while the space has no source for one of them. Nothing reads a note. The message says which systems it names and which calls to send instead: `add_source` for each, then `set_source` on the entity its rows are; a table nobody named is asked for, never made up. Once every system and table it names is recorded it stops, and the note is offered to be taken out, naming first what is still only there. The entity's name or description must say it is a list of sources, systems, connections or tables, and a row must name a data store or a table (two fields that agree, when only the description says it is a list): an ordinary row that mentions a system, a supplier or a "source" is not one. A warning, never an error |
| W200 | A kind marks a field `sensitivity: personal` or `restricted`, or `private: true`, and its parent, which has the field too, doesn't (0.4.39). The kind's rows are among its parent's, so the field is masked, or left out, in the parent's rows as well. Nothing shows that shouldn't: mark it in the parent too when every row of it is to be closed, and the warning goes |
| W138 | Declared only: a source of a kind Lorefile doesn't know, or a placeholder (`TODO`, `TBD`, `FIXME`, `XXX`, `placeholder`) in a source's kind, a binding's table or tool, or a function's tool, server or url |

## Packs

An ontology pack is a ready-made folder for one data source an agent already has an MCP server for. The data MCP returns rows; the pack says what they mean, which rules apply, and what the rows cannot tell you. Load both in the same agent. Every pack is compiled into the program and the library; an app that embeds the library can keep only the ones it uses ([Use it from Rust](#use-it-from-rust), `choose-packs`). Each pack has a `README.md` with the Claude Desktop config and three worked questions, a source naming the MCP server, or the warehouse it reads, and validates with zero errors and zero warnings.

| Pack | Entities | Rules | Actions | What it fixes |
|---|---|---|---|---|
| [`packs/meta-ads`](packs/meta-ads) | Account, Campaign, AdSet, Ad, Creative, Audience, Placement, Insight, Conversion, AttributionWindow, LiftStudy, BudgetChange | 16 | pause_campaign, change_budget, create_lookalike, read_performance, compare_conversions | Conversions are attributed counts under one window (7-day click, 1-day view by default), booked on the click day, modelled and late on iOS; awareness campaigns are not judged on CPA; CBO ad-set budgets are advisory; geo breakdowns stop at region/DMA and are not incrementality; test cells are frozen |
| [`packs/google-ads`](packs/google-ads) | Account, Campaign, AdGroup, Keyword, Ad, ConversionAction, BiddingStrategy, Audience, GeoTarget, Readout, BudgetChange, TargetChange | 16 | pause_campaign, change_budget, change_bid_target, read_performance, compare_readouts, audit_conversion_action | `conversions` counts primary actions under each action's model (data-driven by default), by click date; counting rules per category; CPM/CPV strategies are not judged on CPA; geo segments are matched location, not presence; shared budgets and experiment arms |
| [`packs/shopify`](packs/shopify) | Shop, Order, LineItem, Product, Variant, Customer, Fulfillment, Refund, DiscountCode | 15 | cancel_order, refund_order, create_discount_code, attribute_order, count_line_item | Test and cancelled orders are not revenue; `processed_at` and the shop currency are the reporting basis; financial versus fulfillment status; `source_name` is the sales channel, not attribution; codes are proof of use; a gift card purchase is not a sale |
| [`packs/stripe`](packs/stripe) | StripeCustomer, StripeProduct, StripePrice, StripeCoupon, StripePromotionCode, StripeSubscription, StripeSubscriptionItem, StripeSubscriptionMirror, StripeInvoice, StripeInvoiceLine, StripeInvoiceItem, StripePaymentIntent, StripeCharge, StripeRefund, StripeBalanceTransaction | 36 | stripe_issue_invoice, stripe_refund_charge, stripe_cancel_at_period_end, stripe_count_payment, stripe_count_invoice, stripe_count_in_mrr, stripe_reconcile_mirror | Amounts in minor units; only a succeeded PaymentIntent is money; a renewal invoice's period is the previous period; past_due and retries; send_invoice needs a due date; an app's webhook copy of a subscription is reconciled against Stripe, which wins; MRR (contracted), revenue billed and collected, AR overdue, next bill (scheduled) |
| [`packs/gcp-billing-export`](packs/gcp-billing-export) | GcpBillingLine, GcpResourceLine, GcpBigQueryJob, GcpCostShare | 14 | gcp_count_usage_cost, gcp_quote_cost_share | Credits are negative beside a gross cost; tax, adjustments and rounding are not usage; invoice month against usage month; no row key; a shared BigQuery bill splits by bytes on demand (slots under a reservation), and only by an agreed rule |
| [`packs/fivetran`](packs/fivetran) | FivetranConnection, FivetranDestination, FivetranIncrementalMar, FivetranShopifyOrder, FivetranShopifyOrderTag, FivetranShopifyTagRule | 9 | fivetran_count_shopify_order, fivetran_count_paid_mar, fivetran_check_freshness | A copy a sync behind; `_fivetran_deleted` rows stay; Shopify tags are rows of `order_tag` (an anti-join, never a JOIN); only PAID MAR is billed, initial syncs free, per UTC month and connection |
| [`packs/airbyte`](packs/airbyte) | AirbyteWorkspace, AirbyteSource, AirbyteDestination, AirbyteConnection, AirbyteJob, AirbyteShopifyOrder, AirbyteShopifyTagRule | 12 | airbyte_count_shopify_order, airbyte_count_sync_volume, airbyte_check_freshness | Tables carry the stream prefix; a deleted order is an empty record with `deleted_at`; Shopify tags are one string, matched as whole tags (never LIKE); volume is rows or GB by source type, the first sync and every full refresh billed |
| [`packs/vercel`](packs/vercel) | VercelProject, VercelDeployment, VercelCronJob, VercelCharge, VercelCostShare | 11 | vercel_check_deployment, vercel_count_cost, vercel_quote_tenant_share | READY is not live until promoted; crons run on production only; FOCUS charges per project, grouped by SKU id; usage is per project, never per tenant, so a tenant's share needs the app's own driver and an agreed split |
| [`packs/amplitude`](packs/amplitude) | AmplitudeProject, AmplitudeEvent, AmplitudeGroup, AmplitudeQuery | 8 | amplitude_count_event, amplitude_quote_count | Charts use `event_time`; exports are UTC and keyed by ingestion time; days are the project's time zone; an event property is not a group; anonymous events count devices; staff and QA traffic is left out |
| [`packs/crm`](packs/crm) | CrmDeal, CrmPipelineStage, CrmStageChange, CrmContact, CrmCompany, CrmConsent | 14 | crm_move_deal_stage, crm_count_won_deal, crm_check_marketing_consent | Any CRM: a deal's stage is not its history; stage history only from when it was kept; open pipeline is quoted, bookings are not revenue; a stage move is a gated write-back; only granted consent is permission |
| [`packs/google-sheets`](packs/google-sheets) | SheetsSpreadsheet, SheetsTab, SheetsAppend | 10 | sheets_read_tab, sheets_append_row | A tab is a table with a header row and a key column (row numbers move); values follow the locale; an append follows the header, inserts rows and never writes a formula by accident; on an MCP server or by hand |
| [`packs/agency-client-starter`](packs/agency-client-starter) | ClientSettings, ClientProfitRead, ClientChannel, ClientControlVariable, ClientModellingDay | 12 | client_report_incremental_profit, client_prepare_model_input | A starting space for a measurement agency's client: settings, success by business model, revenue per connector copy, channels and controls with who agreed them, incremental profit from a holdout and a forward-tested model side by side, never added; profit only with a signed-off margin |
| [`packs/personal`](packs/personal) | Person, Preference, Project, Account, Folder, Routine, Site | 6 | send_message, send_invoice, publish_post, run_routine | One person's work, not a business (0.3.6): projects, accounts by name (an `Account` can't declare a password, a token or a code), where files live, routines and preferences. Every action needs `{{owner}}`'s yes; a message or an invoice about one project never goes out from another project's account (PER-002, PER-006), a post goes out from the account the site signs in with (PER-003), and a routine that needs review is reviewed first (PER-004). Rows are reference meaning, kept in your files and history: no health details, passwords or other people's private contact details. Copy it (New space, from `@personal`) so agents can add your rows, or build on it with `lorefile new me --from pack:personal --param owner=Sam` |

Packs load together. Every entity in the packs added in 0.3.4 carries its vendor's name (`StripeCustomer`, `FivetranShopifyOrder`) and every action, metric and function its prefix (`stripe_`, `crm_`), so they never clash with each other or with Shopify's `Customer` and `Refund`. The Meta Ads and Google Ads packs share five entity names and three action names, so a space that wants both uses them under a prefix: `uses: [{ pack: shopify }, { pack: meta-ads, prefix: Meta }, { pack: google-ads, prefix: Google }]` ([Spaces](#spaces-one-server-many-ontologies)).

```bash
lorefile validate --dir packs/meta-ads
```

```bash
lorefile mcp --dir packs/meta-ads
```

The three read-out guards (`read_performance`, `compare_conversions`, `attribute_order` and their siblings) are actions with no side effects: an agent calls `validate` on them before quoting a number, and gets the same block / warn / info verdict it would get before a write. Where a platform detail was uncertain the YAML says `# TODO verify` rather than guessing. Tool names in the bindings follow the common open-source MCP servers for each platform; change `tool:` in an entity's file if yours differ.

## Roadmap

1. **Core** (done) — format, compiler, graph, CLI, MCP, UI, CSV data door.
2. **Doors** (this) — DuckDB inside the binary: Parquet, `.duckdb`, Postgres, S3/HTTP; `query(sql)` and the ontology as SQL tables; SQL box in the UI. Editing from the page and `propose_change` for agents, both compiler-checked. Still open: MySQL, `init --from <db>` to draft types from an existing schema, opening a PR from an edit.
3. **Any MCP is a source** — designed in [ARCHITECTURE.md §17](ARCHITECTURE.md#17-phase-3-design-any-mcp-is-a-source-the-ontology-keeps-what-matters). Built: `propose_patch`, metrics and functions in `logic/`, the Logic step, the offer-to-save instruction, and `does:` on actions (format 4). Left out of format 5 on purpose: derived fields and `mutable: false` on entities, which a preview may bring in 0.4.x ([specs/2026-12-02-format-5.md](specs/2026-12-02-format-5.md)). Still to come: a table browser and `init --from` for warehouses. A hosted version is no longer planned. The ontology never executes, and holds no credential unless its owner switches on [team tools](#team-tools-your-other-systems-through-lorefile).
4. **Ecosystem** — Apache Ossie and OWL / SKOS / SHACL import and export are built. Kinds of entities (`extends`) are built for 0.2.0, so imported class hierarchies come in as what they are. Packs for Stripe, the GCP billing export, Fivetran, Airbyte, Vercel, Amplitude, a CRM, Google Sheets and an agency client starter are built (0.3.4). Next: more packs (TikTok Ads, GA4, Klaviyo), Python/TS SDKs, LinkML, dbt/LookML import.
5. **Ready for a large space** (built for 0.3.0, from [specs/2026-11-28-readiness-build-spec.md](specs/2026-11-28-readiness-build-spec.md)) — validation, the page and saves that stay fast at 2,000 entities; nothing freezes the server; answers sized for agents; the page in pages; Layers; format 3 (sub-areas, field sets, samples); import from sheets and column lists; drafts, proposal and import branches; reviewing a big import by area ([Reviewing a big import](#reviewing-a-big-import)); examples on request. Still to come: the examples repository and its first large example, an airport of about 1,500 entities built through the import and review path.
6. **A frozen format** (0.4.0, from [specs/2026-12-02-format-freeze.md](specs/2026-12-02-format-freeze.md) and [specs/2026-12-02-format-5.md](specs/2026-12-02-format-5.md)) — format 5 for every 0.4.x release, [STABILITY.md](STABILITY.md), `lorefile migrate`, previews, `extra:`, `checked_with:` and W156, `retired:`, tool levels. A check names the one approver an action's `approvals:` picks for its inputs, and who may call an action or a function (`may_be_called_by`, and `caller` on `validate`). Still to come: private definitions (`private: true` and the `private/` folder). Format 5 already has their keys, so they need no new format.

## License

Apache-2.0, see [LICENSE](LICENSE). Use it, change it, host it, sell what you build on it; keep the notice ([NOTICE](NOTICE)). Why Apache-2.0 and not MIT, AGPL or a source-available licence is in [PRODUCTION.md](PRODUCTION.md#6-licence).

The release archives carry `THIRD-PARTY-LICENSES.txt`: the licence of every crate compiled in, DuckDB's (MIT), and for the built-in git libgit2's (the GNU GPL version 2 with a linking exception that allows linking it into any program, this one included) and, on macOS and Linux, OpenSSL's (Apache-2.0).

Built by the team at [Stella](https://stellaheystella.com).
