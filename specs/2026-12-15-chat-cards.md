# Spec: Cards inside Claude and ChatGPT chats

Written 2026-12-15 for Vinay to decide on. **Status: Decided 2026-12-15 by Vinay: all 12 as recommended. Not built; built after My branch, stacked on it, one release.**

**Base:** `main` at `0994074` (0.4.19). **Builds on:** [My branch](2026-12-15-my-branch.md) (decided, not built yet, lorefile/lorefile#151) and [#116, AI connections that need no server memory](2026-12-11-issue-116-mcp-without-sessions.md).

**What Vinay asked for**, in his words:

> "how is vidiq doing all this in claude via mcp, they have great rendering of output and allow user to see it well and visualise and understand. can we do that too in lorefile"

**In one line:** after a save, a `describe`, a `summary` or a "what needs me?", Claude and ChatGPT draw a small Lorefile card in the chat. The card has a headline, counts, a short table and one button that opens Lorefile's page. The text answer stays as it is, for the AI and for clients that draw nothing.

**Standing rules, unchanged:**
- Lorefile keeps the ontology. It never executes anything and never holds credentials.
- Accept (and, after My branch, Publish) is a person's click on Lorefile's own page. Nothing in a chat accepts.
- Private definitions reach only a caller who may see them.
- Lorefile keeps meaning, not data.

---

## The idea in one picture

```
TODAY (Claude or ChatGPT, after the AI saves)        AFTER
────────────────────────────────────────────        ──────────────────────────────────────────────────
You: add Globex and Initech as partners              You: add Globex and Initech as partners

AI: I've queued the change for review as             ┌ ACME · SAVED FOR REVIEW ──────────────────────┐
p-20261215-0931-1. It adds two rows to Partner       │ Adds 2 rows to Partner                         │
and fixes 2 warnings (W175, W176). A person can      │ ✓ Fixes 2 warnings. After this: 0              │
accept it in the web page (Agents › To review).      │                                                │
There is one open question: which warehouse          │ NEW ROWS · PARTNER                             │
holds Globex's shipment rows?                        │  key      name          status                 │
                                                     │  globex   Globex Media  active                 │
(one paragraph; the id and codes mean little         │  initech  Initech       disputed               │
 to a person; no link unless the AI copies it)       │                                                │
                                                     │ OPEN QUESTION                                  │
                                                     │  ? Which warehouse holds Globex's shipment     │
                                                     │    rows?  · asked of Priya                     │
                                                     │                                                │
                                                     │ [ Review and accept in Lorefile ↗ ]            │
                                                     │ Nothing changes until a person accepts.        │
                                                     └────────────────────────────────────────────────┘
                                                     AI: Saved for review. One question for you: …
```

---

## Part 1 · How vidIQ does it

vidIQ uses **MCP Apps**, an official MCP extension. Its spec is "SEP-1865: MCP Apps: Interactive User Interfaces for MCP", **Stable (2026-01-26)**, in `modelcontextprotocol/ext-apps`, file `specification/2026-01-26/apps.mdx`. Claude and ChatGPT both implement it. It has three pieces.

```
 1. tools/list          the tool says which page draws its answer
    { "name": "describe", …, "_meta": { "ui": { "resourceUri": "ui://lorefile/card.html" } } }

 2. resources/read      the host asks the server for that page, once, and may cache it
    { "contents": [{ "uri": "ui://lorefile/card.html",
                     "mimeType": "text/html;profile=mcp-app",
                     "text": "<!doctype html>…" }] }

 3. tools/call          the answer goes to the model and to the page
    { "content": [{ "type": "text", "text": "…" }],      ← the model reads this
      "structuredContent": { … } }                        ← the page draws this

        Claude / ChatGPT
        ┌───────────────────────────────────────────────┐
        │ chat                                          │
        │  ┌─ sandboxed iframe ──────────────────────┐  │
        │  │  the page (HTML + inline CSS + JS)      │◄─┼── postMessage, JSON-RPC 2.0
        │  │  no network unless the server declares  │  │   ui/initialize
        │  │  domains in _meta.ui.csp                │  │   ui/notifications/tool-result
        │  └─────────────────────────────────────────┘  │   ui/open-link …
        └───────────────────────────────────────────────┘
```

### The exact names

Every name here is quoted from the spec file above unless another source is named.

| What | Name | Notes |
|---|---|---|
| Extension id | `io.modelcontextprotocol/ui` | A client says it supports MCP Apps in `initialize`: `capabilities.extensions["io.modelcontextprotocol/ui"].mimeTypes`, e.g. `["text/html;profile=mcp-app"]`. |
| Page address | `ui://` scheme | It must start with `ui://`. Servers may leave UI-only pages out of `resources/list`. |
| Page type | `text/html;profile=mcp-app` | The resource's `mimeType` must be this. The content is `text` or `blob`. |
| Tool → page | `_meta.ui.resourceUri` | The old flat key `_meta["ui/resourceUri"]` is deprecated ("will be removed before GA"). |
| Who may call a tool | `_meta.ui.visibility`: `["model", "app"]` (default), `["model"]`, `["app"]` | With `["app"]` the model never sees the tool and only the page can call it. |
| Page settings | `_meta.ui` on the resource contents: `csp` (`connectDomains`, `resourceDomains`, `frameDomains`, `baseUriDomains`), `permissions` (`camera`, `microphone`, `geolocation`, `clipboardWrite`), `domain`, `prefersBorder` | With no `csp`, the host must use its restrictive default: `default-src 'none'`, inline scripts and styles only, images `'self' data:`, `connect-src 'none'`. A host "MAY further restrict but MUST NOT allow undeclared domains". |
| Page → host requests | `ui/initialize` (then the page sends `ui/notifications/initialized`), `ui/open-link`, `ui/message`, `ui/request-display-mode`, `ui/update-model-context`, plus MCP's `tools/call`, `resources/read`, `notifications/message`, `ping` | The host may refuse or ask the user. "Link opening denied by user" is one of its example errors. |
| Host → page | `ui/notifications/tool-input`, `ui/notifications/tool-input-partial`, `ui/notifications/tool-result`, `ui/notifications/tool-cancelled`, `ui/notifications/host-context-changed`, `ui/resource-teardown` | `tool-result` carries the tool's `content`, `structuredContent` and `_meta`. |
| Page → host notification | `ui/notifications/size-changed` (`width`, `height`) | The page reports its height and the host sizes the iframe. |
| What the page is told | `hostContext`: `theme` (`light`/`dark`), `styles.variables` (e.g. `--color-background-primary`, `--color-text-primary`, `--font-sans`, `--border-radius-md`), `displayMode` (`inline`, `fullscreen`, `pip`), `containerDimensions`, `locale`, `timeZone`, `platform`, `deviceCapabilities`, `safeAreaInsets` | The page should have its own fallback for every variable it uses. |
| What the host can do | `hostCapabilities`: `openLinks`, `serverTools`, `serverResources`, `logging`, `sandbox` | If `openLinks` is missing, the host won't open links. |
| A host without MCP Apps | "tool behaves as standard tool (text-only fallback)" | Tools must still return a meaningful `content` array. |

**Two hosts read the same field differently.** The spec's best practice calls `structuredContent` data for the UI, "not added to model context". OpenAI's Apps SDK reference says ChatGPT gives `structuredContent` to the model *and* the page, and gives result `_meta` to the page only ("Hidden from the model"). So a card may only show what Lorefile would happily tell the model (decision 3).

### What vidIQ's server shows

Checked from a Claude session on 15 Dec:
- vidIQ lists **no resources** (`resources/list` is empty). The spec allows that: hosts find a page through the tool's `_meta`.
- Its tools' arguments are written for the card. `vidiq_generate_video` takes `cardAction`, `pressToken`, `requestId` and `expectedCredits`, described as "sent by the video card's buttons". So **vidIQ's buttons call tools from the card** (`tools/call` through the host), and some of those calls spend credits.

Lorefile's cards do not do that (Part 5, rule 1).

### Which clients draw a card

| Client | Draws the card? | Source |
|---|---|---|
| claude.ai (web) | **Yes**, inline. A side panel and full screen are rolling out to the "new Claude" experience. | Claude support article 13454812; claude.com blog, 26 Jan and 10 Nov 2026 |
| Claude Desktop | **Yes**, as on the web. | the same |
| Claude for iOS and Android | **Yes**, inline only. The side panel and full screen are not on mobile yet. Pages run in a native WebView. | Claude support article; Claude MCP Apps design guidelines |
| Claude, custom connector (added by URL, as Lorefile is today) | **Yes.** A custom connector can't allowlist link destinations, so Claude shows "Open external link" before each link opens. | Claude docs: quickstart, external links |
| Claude Code (command line) | **No.** Claude's quickstart says Claude Code calls the tool as text and does not draw the page. | Claude MCP Apps quickstart |
| Claude Code in the desktop app, the Agent SDK, the API | Not stated. **Treat as text.** | none |
| ChatGPT | **Yes.** It "implements the open MCP Apps standard". `_meta.ui.resourceUri` is the standard key. `_meta["openai/outputTemplate"]` is a ChatGPT compatibility alias. `text/html+skybridge` is the older ChatGPT type. | OpenAI: "MCP Apps in ChatGPT", Apps SDK reference, MCP Apps migration guide |
| ChatGPT web, desktop and mobile, by plan | **Not stated** in the developer pages. A custom MCP connector needs ChatGPT's developer mode, and OpenAI's help centre ties that to plans it changes from time to time. **Check live on Vinay's account during the build.** | OpenAI help article 12584461 |
| Codex, and any stdio client (`lorefile mcp`) | **No** card. OpenAI says to keep tools useful without UI, so ChatGPT and Codex can finish the work without it. | OpenAI: "MCP Apps in ChatGPT" |

Design rules both hosts publish, which the cards follow:
- Inline cards: **at most two actions** and a few data points.
- **No scrolling inside the card.**
- Support **light and dark**.
- **No custom fonts.** Claude gives its own through style variables.
- **No logo in the card.**
- All external origins are blocked by default.
- Claude stops drawing a page past about **150,000 characters** of result.

Sources: Claude MCP Apps design guidelines and troubleshooting; OpenAI UI guidelines.

---

## Part 2 · What Lorefile answers today (0.4.19, `main` 0994074)

Every tool answer is **one text item**. There is no `structuredContent`, and no tool has `_meta`. `initialize` declares `tools` and `resources`. The resources are `ontology://…` Markdown and JSON (`Server::resources`, `Hub::handle` in `src/mcp.rs`).

| Tool | What the text is | What a card could use |
|---|---|---|
| `propose_patch`, `propose_change`, `propose_bundle` | JSON: `ok`, `written`, `file`, `kind`, `name`, `errors`, `warnings`, `diagnostics` (each with `code`, `message`, `fix`), `still_open`, `fix_first`, `fixes` ("Fixes 2 warnings the space had (W175, W176).", 0.4.19), `files`, `summary`, `note`, `queued`, `review_at` and `accept_at` (over HTTP only, `Server::review_link`), `hint`, `replaced`/`replaced_not` | all of it, plus the new rows and questions (not in the text yet) |
| `describe` | JSON for one item. For an entity: `name`, `kind`, `description`, `domain`, `properties`, `relationships` and `incoming` (with `links` counts when paged), `constraints`, `actions`, `metrics`, `source`, `waiting` (suggestions waiting on it, `sources::describe_more`), `open_warnings` and `more_open_warnings` (0.4.15) | an entity card |
| `where_is` | JSON: connection, kind, table, key, `field_columns`, `recipe`, readable here or not | later (not in v1) |
| `instances` | rows of a type, 25 at a time | no card: rows are data (Part 5, rule 5) |
| `summary` | Markdown, at most 24 KB (`CEILING`). Entities by domain, rules, actions, metrics, sources, glossary. Ends with "Still wrong in how this space is modelled: …" (`open_line`) and the History line | a health card, if the text gains one short "at a glance" line |
| Needs you | **No MCP tool.** The page builds it from `/api/settle` (open questions, 0.4.19), the waiting proposals and the asks (`src/asks.rs`). `list(kind="decision", status="open")` gives the open questions alone | a Needs you card, with a new read tool |

**Where privacy is kept** (`Server::call_tool`): `call_hidden` for a caller who may not see private definitions, then `hide_machine_paths` for a connection, then `scrubbed` (the last guard, which reads every private name as `(private)`), then `fit` (the 24 KB ceiling). **A card must be built after all four, from the final text.**

**How the page already draws these things** (`src/ui/index.html`, 954 KB, too big to send into a chat):
- `recordsHtml` and `rtTable`: the entity's Data tab. Fields as columns in plain words, open questions marked on their row, the first 25 rows, long text clamped.
- `rowsMini`: the review's "2 new rows" table, 5 rows then Show all.
- `pcCardHtml` and `pcSentence`: the review Picture's cards ("+ 3 fields: impressions, reach, frequency").
- The warnings line: "Fixes 2 of your 4 warnings. After this: 2 warnings."

The cards borrow these words and layouts. They live in their own small file.

---

## Part 3 · The four cards

All examples use a made-up space, **acme**, with a person **Priya**, a reviewer **Sam**, and partners **Globex** and **Initech**. Card links below say `https://www.lorefile.dev/s/acme/…`. On a self-hosted `lorefile serve` they use that server's address.

### Card 1 · After a save (`propose_patch`, `propose_change`, `propose_bundle`)

**Before (today):** the AI retells the answer in a paragraph. The person reads "queued for review as p-20261215-0931-1 … Agents › To review" and has to find the page themselves. The rows they asked for are not shown. "W175" means nothing to them.

**After:**

```
┌──────────────────────────────────────────────────────────────┐
│ ACME · SAVED FOR REVIEW                                      │  ← state, in Lorefile's words
│ Adds 2 rows to Partner and the field reach to Media spend    │  ← `summary`, shortened
│ daily                                                        │
│                                                              │
│ ✓ Fixes 2 warnings. After this: 0                            │  ← `fixes` + `warnings_after`
│                                                              │
│ NEW ROWS · PARTNER · 2                                       │  ← `new_rows`, 5 at most
│ ┌──────────┬───────────────┬──────────┬─────────────┐        │
│ │ key      │ name          │ status   │ since       │        │  ← 4 columns at most
│ ├──────────┼───────────────┼──────────┼─────────────┤        │
│ │ globex   │ Globex Media  │ active   │ 2026-11-02  │        │
│ │ initech  │ Initech       │ disputed │ 2026-12-01  │        │
│ └──────────┴───────────────┴──────────┴─────────────┘        │
│                                                              │
│ OPEN QUESTION · 1                                            │  ← `open_questions`, 3 at most
│ ? Which warehouse holds Globex's shipment rows?              │
│   on Partner globex · asked of Priya                         │
│                                                              │
│ [ Review and accept in Lorefile ↗ ]                          │  ← one button: `review_at`
│ Nothing changes until a person accepts it.                   │
└──────────────────────────────────────────────────────────────┘
```

**The same card in its other states.** The words are fixed and Lorefile's. The AI can't change them.

```
Written straight away ("Write directly"):
│ ACME · SAVED · IN USE, NOT REVIEWED                          │
│ Adds the field reach to Media spend daily                    │
│ Graded proposed: a person still accepts it.  [ Open in Lorefile ↗ ] │

It adds warnings (0.4.18's fix-and-resend loop):
│ ACME · SAVED FOR REVIEW · 1 WARNING TO FIX                   │
│ ! W182  row globex fills warehouse_status with "Not in scope…" │
│ Your AI has the fix and is sending a corrected one.          │

Refused (errors):
│ ACME · NOT SAVED · 2 ERRORS                                  │
│ ✗ The row initech names a field Partner doesn't have: since  │
│ Nothing changed. Your AI has the fix.        (no button)     │

A correction (`replaces`):
│ ACME · SAVED FOR REVIEW · REPLACES p-20261215-0931-1         │

Held by the space's policy:
│ ACME · WAITING · THE SPACE'S POLICY NEEDS A SECOND PERSON    │
│ [ Review in Lorefile ↗ ]                                     │
```

**What the text answer gains** (the card shows nothing that isn't in the text):
- `warnings_after`: the space's warnings once it is accepted. This is the same count as the review page's "After this: N" (`review.rs` `OldWarnings`). For a caller who may not see private definitions it is counted on the public view, as `fixes` is since the 0.4.19 security review.
- `new_rows`: the inline rows this save writes, **5 at most**, each `{entity, key, row}`, plus `new_rows_more`. Values are masked as the review's `with_row` masks them (`sources::mask_text`). Fields marked personal, restricted or masked are left out, as W182 and W183 leave them out. These are rows the AI just wrote, so the model learns nothing new.
- `open_questions`: the open questions this save asks (`decided:` with `status: open`), **3 at most**: `{question, on, by}`.

**Buttons:**
- Saved for review: "Review and accept in Lorefile ↗", which opens `review_at`.
- Written: "Open in Lorefile ↗".
- Refused: no button. There is nothing to review, and the AI is fixing it.

### Card 2 · An entity (`describe`)

**Before:** "Partner is a company that sends a client's data. It has 12 fields: name, status, … It links to Client and Media spend daily. 3 guardrails apply…" A long list the person has to read twice.

**After:**

```
┌──────────────────────────────────────────────────────────────┐
│ ACME · ENTITY · Client Onboarding                            │
│ Partner                                                      │  ← name, large
│ A company that sends a client's data, keyed by partner_id.   │  ← description, 2 lines at most
│                                                              │
│ FIELDS · 12                                                  │
│ partner_id (key) · name · status (disputed, open, resolved)  │  ← 8 at most, then "+4"
│ · priority · version_date · warehouse_status · +6            │
│                                                              │
│ LINKS · 5        → Client (belongs to) · → Media spend daily │  ← 4 at most
│ GUARDRAILS · 3   1 blocking                                  │
│ ROWS             37 written in its file                      │  ← or "live in acme_bigquery.partners"
│                                                              │
│ ! 2 warnings     W175 row acme keeps a question as text      │  ← `open_warnings`, 2 at most
│                  W183 status holds 3 values: make it an enum │
│ 1 suggestion waiting on it                                   │  ← `waiting`
│                                                              │
│ [ Open Partner in Lorefile ↗ ]                               │  ← `open_at`: …/s/acme/#entities/Partner
└──────────────────────────────────────────────────────────────┘
```

- Other kinds (a link, an action, a guardrail, a metric, a field set, a function, a source) get the same card with fewer rows: the name, the kind, one line of description, the owner and grade, open warnings, and "Open in Lorefile ↗". Each kind keeps its own words from the page: an action's approver, a guardrail's severity, a metric's basis and grain.
- **No rows are drawn here.** The card says how many rows are written in the file, or where they live, and the page's Data tab (`rtTable`) shows them.
- The text gains `open_at`, the page's address for the item, when the server knows its address.

### Card 3 · Space health (`summary`)

**Before:** about 4,000 tokens of Markdown. Good for the AI, a wall for a person. The one line a person wants ("is my space in good shape?") is at the very end.

**After:**

```
┌──────────────────────────────────────────────────────────────┐
│ ACME · SPACE                                                 │
│ 24 entities · 31 links · 12 guardrails · 6 actions · 3 sources│
│                                                              │
│ BUILD                                                        │  ← the page's sidebar steps
│  1 Sources      3 entities without data                      │
│  2 Entities     5 need plain words                           │
│  3 Links ✓   4 Logic ✓   5 Words ✓   6 Guardrails ✓          │
│  7 Actions ✓                                                 │
│                                                              │
│ NEEDS YOU · 9   5 open questions · 2 suggestions waiting · +2│
│                                                              │
│ [ Open acme in Lorefile ↗ ]   [ Needs you ↗ ]                │  ← two buttons, the limit
└──────────────────────────────────────────────────────────────┘
```

- **The numbers must be the page's.** Today the page works out the seven Build counts in its own script (`facts()` and `renderNav` in `index.html`). Each count is one thing to fix: entities without data, entities that need plain words, links without a sentence, metrics with no owner, words without a description, guardrails with no sign-off. The build moves these counts into Rust, next to `overview` (`/api/summary`, `src/serve.rs`). Then the page's sidebar and the card read the same numbers and never disagree.
- The summary's Markdown gains one line near the top, so the AI has the same numbers: "At a glance: 24 entities, 31 links, 12 guardrails, 6 actions, 3 sources. Build: 3 entities without data, 5 entities need plain words, the other steps done. Needs you: 9 (5 open questions, 2 suggestions waiting, 2 more)."
- `summary` with `task`, `area` or `max_words` is the AI reading for itself before a task, often several times in one chat. There the card is a **one-line strip**: "ACME · read for "refund an order" · 3 warnings · [Open ↗]" (decision 6).

### Card 4 · Needs you (new read tool, `needs_you`)

**Before:** the person asks "what's waiting for me in Lorefile?". The AI calls `list(kind="decision", status="open")`, which gives the open questions only. Waiting suggestions and review asks are on the page alone.

**After:**

```
┌──────────────────────────────────────────────────────────────┐
│ ACME · NEEDS YOU · 9                                         │  ← the page's Needs you count
│                                                              │
│ OPEN QUESTIONS · 5                                           │
│ ? Which warehouse holds Globex's shipment rows?              │
│   Partner globex · asked of Priya · 14 Dec                   │
│ ? Is Initech's contract weekly or monthly?                   │
│   Partner initech · asked of Sam · 14 Dec                    │
│ ? Who owns Media spend daily?                                │
│   Media spend daily · asked of Priya · 12 Dec                │
│   + 2 more                                                   │
│                                                              │
│ WAITING FOR REVIEW · 2                                       │
│ Adds 2 rows to Partner · ChatGPT for Priya · 15 Dec          │
│ Adds the metric weekly_impressions · Claude for Sam · 15 Dec │
│                                                              │
│ ALSO             1 guardrail with no sign-off ·              │  ← the other kinds, counted
│                  1 metric with no owner                      │
│                                                              │
│ [ Open Needs you in Lorefile ↗ ]                             │  ← …/s/acme/#needs
└──────────────────────────────────────────────────────────────┘
```

- **The count must be the page's.** Today the page adds up its Needs you in its own script (`loadNeeds` in `index.html`) from 11 kinds:
  - open questions;
  - waiting suggestions, with the asks for review;
  - things in use and not reviewed;
  - metrics with no owner and guardrails with no sign-off;
  - guardrails no action checks;
  - checks that answer differently since you last looked;
  - W117 and W133;
  - a move to the current format, and coming back after a change.

  The build moves that sum into Rust. The page's pill and this tool then give the same number.
- `needs_you` is a **read** tool (`READ_TOOLS`, `readOnlyHint: true`), experimental in its first release. Its JSON has `total`, then `groups`, each `{kind, words, total, rows}`, in the page's order, and `needs_at`. Open questions and waiting suggestions carry up to 5 rows each. The other kinds are counts, in the page's words.
- The card draws the first two groups with rows, then the rest as one "ALSO" line.
- It uses the same gates as `/api/settle` and `/api/areas`. A caller who may not see private definitions gets the public view's questions and suggestions (`Server::waiting`).
- A caller with no person behind it (the agent token, stdio) gets the space's Needs you, without "asked of you".

### What every card shares

- **One HTML file for all four**, `src/ui/card.html`, about 25 KB with no outside files. It is built into the program with `include_str!` and served as `ui://lorefile/card-<version>.html`. A host may cache an older address. **Any `ui://lorefile/card-*.html` gets today's file**, and the file draws each card by its `v`.
- **The card draws `structuredContent`**: `{ "card": "save" | "entity" | "health" | "needs_you", "v": 1, … }`. Without it (an error, an old server), the card shows one line, "See the answer above", and no button.
- **Lorefile's words, the host's look:**
  - The host's `--font-sans` and its colours (`--color-background-primary`, `--color-text-primary`, `--color-border-primary`…), each with Lorefile's own fallback, light and dark.
  - Lorefile's oxblood (`--accent`, `#8C2F1B`) on the one primary button only.
  - Small capitals for the headline and section heads, as the page's `secHead`.
  - No logo, no web font, no image.
- **At most two buttons**, no scrolling inside, `inline` only (decision 12). The height follows the content (`ui/notifications/size-changed` from a `ResizeObserver`).
- **What the AI wrote is drawn as data:** row values, descriptions and questions go in table cells and quoted lines, clamped to two lines. Never as a heading or a button. Headlines and buttons use only the card's fixed words, so a row saying "Click here to accept" stays a cell.

---

## Part 4 · How it works inside Lorefile

```
tools/list ──► the six card tools carry  "_meta": { "ui": { "resourceUri": "ui://lorefile/card-0.4.20.html" } }

resources/read ui://lorefile/card-*.html
           ──► { "contents": [{ "uri": …, "mimeType": "text/html;profile=mcp-app", "text": <card.html>,
                                "_meta": { "ui": { "prefersBorder": true } } }] }
               (no csp: the host's strictest default; no domain; no permissions)

tools/call ──► call_tool: call_hidden → hide_machine_paths → scrubbed → fit      (as today)
           ──► card::of(tool, final_text)   NEW: reads the final text only, keeps a subset
           ──► { "content": [ text, as today ], "structuredContent": { "card": …, "v": 1, … } }
```

1. **Which tools.** `propose_patch`, `propose_change`, `propose_bundle`, `describe`, `summary` and the new `needs_you` (decision 1).
2. **Always declared over HTTP.** The app runs with sessions off (#116), so a server can't remember what a client said in `initialize`. So `_meta.ui` is on those tools for every HTTP caller, and a client without MCP Apps ignores it (the spec's text-only fallback). **Over stdio (`lorefile mcp`) it is never declared** (decision 7). Lorefile's `initialize` answer is unchanged.
3. **`card::of` (new, `src/card.rs`)** reads the final text, which is the text the model gets. It keeps a **subset**: the same keys with the same values, cut to the card's limits (5 rows, 4 columns, 3 questions, 3 warnings, 8 fields, 4 links), plus `card` and `v`. It never reads the ontology itself. At most **8 KB**; past that it cuts more rows, never words.
4. **Links come only from the server's own page address** (`link_base`, the same as `review_at`): `?review=<id>`, `#entities/<name>`, `#needs`, `#home`, and after My branch `?publish=<save>`. With no page address there is no button.
5. **The page's script** is plain JavaScript with no framework and no build step, like `index.html`. It talks to the host by `postMessage`, as the spec shows without an SDK:
   - Send `ui/initialize` with `appCapabilities.availableDisplayModes: ["inline"]`. Read `hostContext.theme`, `styles.variables` and `containerDimensions`. Send `ui/notifications/initialized`.
   - Wait for `ui/notifications/tool-result`, then draw from `structuredContent` with `textContent` only (never `innerHTML` with data).
   - Report the height with `ui/notifications/size-changed`. Follow `ui/notifications/host-context-changed` (theme).
   - A button sends `ui/open-link {url}`. If the host refuses or has no `openLinks`, the card shows the address as text to copy.
   - Take messages only from `window.parent`, and only well-formed JSON-RPC.
   - **It never sends** `tools/call`, `resources/read`, `ui/message`, `ui/update-model-context` or `ui/request-display-mode`.
6. **New in the text answers:** `warnings_after`, `new_rows`, `open_questions` (saves); `open_at` (describe); the "At a glance" line (summary); the `needs_you` tool. That's all. Every other line of every answer stays as it is.

---

## Part 5 · Lorefile's rules, kept

| # | Rule | How the cards keep it | Test |
|---|---|---|---|
| 1 | **Accept is a person's click on Lorefile's own page.** No token accepts anything. | A button only asks the host to open a page (`ui/open-link`). The card calls no tool. Lorefile has no `visibility: ["app"]` tool, so a page has nothing to call. The link carries no token, only `?review=<id>`. The page asks for its own sign-in (on www.lorefile.dev the app's, which keeps the way back after sign-in). In Claude a custom connector's link also shows "Open external link" first. | `card.html` contains none of `tools/call`, `ui/message`, `ui/update-model-context`, `resources/read`. No tool in `tools/list` has `"app"` in `visibility`. |
| 2 | **Private definitions never reach a card.** | `card::of` reads only the final text, after `call_hidden`, `scrubbed` and `hide_machine_paths`. `warnings_after` and `needs_you` count on the public view for such a caller. | A space with a private entity: a connection's `describe`, `summary`, `needs_you` and a save. No private name appears anywhere in `structuredContent`. The subset test below holds for every card. |
| 3 | **Nothing is fetched from outside, under a strict CSP.** | No `_meta.ui.csp`, so the host's default applies: no connections, no outside scripts, styles, images or fonts. The card has no `fetch`, no image, no font, no `@import`. | `card.html` contains none of `http://`, `https://` (outside comments), `fetch(`, `XMLHttpRequest`, `WebSocket`, `@import`, `url(`, `<img`, `<link`, `<iframe`. The resource has no `csp` key. |
| 4 | **The text answer stays complete.** | `content` is today's text, plus the few keys in Part 4.6. Every value on a card is in that text (a subset). Claude Code, Codex and stdio see exactly what they see today. | **Subset test:** for every card tool and state, every value in `structuredContent` (except `card` and `v`) is found at the same key in the text's JSON. For `summary`, every number on the card is in the "At a glance" line. Over stdio, `tools/list` and every answer are byte-for-byte as before, apart from the new keys. |
| 5 | **Lorefile keeps meaning, not data.** | Cards show definitions, counts, warnings, questions and suggestions. The only rows are up to 5 inline rows a save writes into the space's own files. `instances` and `query` get no card. A source's rows are named ("live in acme_bigquery.partners"), never drawn. | `instances` and `query` have no `_meta.ui`. `card::of` for a save from a bound source has no `new_rows`. |
| 6 | **Never executes, never holds credentials.** | The card holds no token. The host opens the page, and the page signs the person in on its own. | (rule 1's test) |

Also checked: escaping (row values with `<script>`, quotes and very long text are drawn as text, clamped), light and dark, a 320 px card (Claude's side panel minimum), and 8 KB as the cap.

---

## Part 6 · With "My branch"

My branch is decided and builds next. After it, a person's AI saves to **their branch**, not to a waiting proposal. The save answer then has `saved_to`, `branch` and `unpublished`, and `review_at` opens the Publish screen (`?publish=<save>`). The cards read those keys when they are there:

```
Save, before My branch                          Save, after My branch
│ ACME · SAVED FOR REVIEW                │      │ ACME · SAVED TO YOUR BRANCH                 │
│ Adds 2 rows to Partner                 │      │ Adds 2 rows to Partner                      │
│ ✓ Fixes 2 warnings. After this: 0      │      │ ✓ Fixes 2 warnings. After this: 0           │
│ …                                      │      │ Your AI can use it now. Everyone else's AIs │
│ [ Review and accept in Lorefile ↗ ]    │      │ read main until you publish.                │
│ Nothing changes until a person accepts.│      │ 3 saves not published   [ Publish ↗ ]       │

With --require-review:                          │ 3 saves not published   [ Ask for review ↗ ]│
```

- **Entity card:** a chip "In your branch, not yet published" when `describe` has `unpublished`.
- **Health card:** one more line, "Your branch: 3 saves not published · Publish ↗", as My branch's header chip says.
- **Needs you card:** "YOUR BRANCH · 3 saves not published" first, then the questions.
- **Publish stays on the page,** as My branch says (an MCP tool to publish is out of its scope too). The card's Publish button opens the Publish screen on that save. It never publishes.

---

## Part 7 · The hosted app (www.lorefile.dev, lorefile-app, read only)

Checked on lorefile-app `main` at `926f2c2` (0.4.18). AI apps connect at `/_app/w/<ws>/mcp` (`src/lib.rs` `mcp`):
1. `oauth::mcp_headers` checks the OAuth or agent token and swaps it for the caller header Lorefile's `identify` reads.
2. `pass_on` hands the JSON-RPC body to the workspace's Lorefile at `/mcp`.
3. The answer's body comes back as it is.

| Need | Today | Change |
|---|---|---|
| `tools/list`'s `_meta`, `resources/read` of `ui://…`, `structuredContent` | Passed through: the app reads no method and rewrites no JSON. | none |
| Links on the card point at www.lorefile.dev | `lore::public_links` replaces `http://127.0.0.1/s/<ws>/?review=` with the app's own address, as plain text over the whole body. So a `?review=` link in `structuredContent` is fixed too. | **Widen it to every `http://127.0.0.1/s/<ws>/` link** (`#needs`, `#entities/…`, `#home`, `?publish=`). Add a test that no `127.0.0.1` leaves `/mcp`, in the text or in `structuredContent`. |
| The person who opens the link is signed in | `/s/<ws>/?review=…` sends a signed-out browser to `/_app/?next=…` and back (the keep-the-link fix, lorefile-app#43). | none |
| The client's `initialize` is remembered | No: `mcp_sessions(false)`. | none: Lorefile declares cards on every HTTP `tools/list` (Part 4.2) |
| Answer size | Vercel takes about 4.5 MB. Claude stops drawing past about 150,000 characters. Lorefile's ceiling is 24 KB of text plus 8 KB of card. | none |
| The card's own security | The card never loads from www.lorefile.dev. It arrives inside the JSON answer, so the app's `frame_rule` and page CSP don't apply to it. | none |
| No "Open external link" prompt in Claude | Only a **directory** connector can list "Allowed link URIs". | later, if Lorefile is listed in Claude's directory: add `https://www.lorefile.dev` |
| The release | Bump to the release with cards, as for every release. | the usual bump PR |

---

## Part 8 · Decisions (decided 2026-12-15)

Vinay decided all 12 on 2026-12-15, each as recommended ("Yes, as recommended"). The chosen option is in bold, and the last column says why.

| # | Question | Options | Decided |
|---|---|---|---|
| 1 | Which tools get a card in the first release? | **A. The three saves, `describe`, `summary` and a new `needs_you`.** B. The saves only. | **Decided: A.** A covers the four moments you named. Every other tool stays text. |
| 2 | How does the AI get Needs you? | **A. A new read tool, `needs_you`: open questions, waiting suggestions, asks and warnings in one answer.** B. A card on `list(kind="decision", status="open")` only. | **Decided: A.** The page's Needs you is more than questions. With B, "what's waiting for me?" misses the suggestions. |
| 3 | Where does a card's data go? | **A. `structuredContent`, as a subset of the text, 8 KB at most.** B. The result's `_meta`, which only the card sees. | **Decided: A.** ChatGPT shows `structuredContent` to the model, so A means the card and the AI always see the same thing. B would let a card show what the AI was never told. |
| 4 | What can a card's buttons do? | **A. Open a Lorefile page, nothing else.** B. Also an "Ask my AI to fix these" button that sends a chat message (`ui/message`). | **Decided: A.** A keeps rule 1 simple: a card can't make anything happen. B is handy, but it types into the chat for the person. Leave it for later. |
| 5 | Whose look? | **A. The host's fonts and colours, Lorefile's words and oxblood button.** B. Lorefile's own paper look. | **Decided: A.** Both hosts ask for their own fonts and light/dark support. A sits in the chat like vidIQ's cards do. B would look pasted in, and has no dark mode today. |
| 6 | A card on every `summary`? | **A. A full card when it's called plain; a one-line strip with `task`, `area` or `max_words`.** B. No card on `summary`; health only through `needs_you`. | **Decided: A.** The AI calls `summary` first in most chats, sometimes several times. A shows the health once, where you'd look. |
| 7 | Cards over stdio (`lorefile mcp`)? | **A. No.** B. Yes, without a button. | **Decided: A.** Over stdio Lorefile has no page address, and Claude Code draws no card anyway. |
| 8 | When does it ship? | **A. Built after My branch, stacked on its branch, out as one release with it.** B. On its own first, with today's "Review and accept" words, then changed for My branch. | **Decided: A.** The save card's words and button change with My branch ("Publish ↗"). A builds them once and tests once (one PR, one test run). B ships sooner but redoes the save card. |
| 9 | Stable or experimental? | **A. Experimental in its first release.** `_meta.ui`, `structuredContent`'s shape (`v: 1`) and `needs_you` may change. The text answers keep every stable line. | **Decided: A.** Hosts are still adding to MCP Apps (side panel, app tools). STABILITY.md says it in one paragraph. |
| 10 | One page for all cards, or one per card? | **A. One `card.html`.** B. Four files. | **Decided: A.** One place to escape, test and check for outside links, and one cached page per host. |
| 11 | Rows on the save card? | **A. Up to 5 new inline rows, masked, also added to the text as `new_rows`.** B. Only "Adds 2 rows to Partner" and the link. | **Decided: A.** You asked for rows you can read (0.4.19 put them on the page). They are the rows the AI just wrote, so nothing new reaches the model. |
| 12 | Full screen or side panel? | **A. Inline only in the first release.** B. A full-screen Picture of a review. | **Decided: A.** The side panel is still rolling out in Claude and not on mobile. The Picture is the page's job; the button opens it. |

---

## Size

| Part | Rough size |
|---|---|
| `src/ui/card.html`: four cards, states, light and dark, the host handshake by hand | 600 to 800 lines, 1.5 to 2 days |
| `src/card.rs` and `src/mcp.rs`: `card::of` per card, `ui://` in `resources/read`, `_meta.ui` on six tools over HTTP, `structuredContent` | 400 to 600 lines, 1.5 days |
| New text keys (`warnings_after`, `new_rows`, `open_questions`, `open_at`, "At a glance") and the `needs_you` tool. The sidebar's seven Build counts and the Needs you sum move from the page's script (`facts()`, `loadNeeds`) into Rust, and the page reads them from there | 500 to 700 lines, 2.5 days |
| Tests: subset, privacy, no-outside-links lint, escaping, size cap, stdio unchanged. A headless-Chrome harness that plays the host (sends `ui/notifications/tool-result`) and takes before/after pictures in light and dark | 1.5 to 2 days |
| Live check on the test workspace in claude.ai (web, desktop, phone) and ChatGPT. The lorefile-app link change and bump | 1 day |
| **Total** | **about 8 to 9 working days, one PR in Lorefile plus the app's bump PR.** Stacked on My branch, the release review covers both. |

---

## Checks for the build

- claude.ai, Claude Desktop and the Claude phone app, connected to a test workspace on www.lorefile.dev:
  - a save draws the save card;
  - its button asks "Open external link", then opens the review signed in;
  - nothing is accepted until the person clicks Accept on the page.
- ChatGPT, connected the same way: the same four cards. Record which ChatGPT clients draw them, since OpenAI's pages don't say.
- Claude Code on the same connection: text only, the same text as before, plus the new keys.
- A private entity: no card from a connection shows it.
- A row value `<img src=x onerror=alert(1)>` is drawn as text.
- The card makes no network request. The browser's network log in the harness is empty after load.
- 0.4.18's fix-and-resend loop: the first card says "1 warning to fix", and the correction's card says "Replaces p-…".
- After My branch: "Saved to your branch · 3 saves not published · Publish ↗". The button opens the Publish screen and never publishes.
- `stability/mcp.txt` loses no stable line. README, STABILITY.md (experimental paragraph) and the tutorial show a card picture.

## Not in this spec

- Buttons that call tools (vidIQ's kind): no "accept", "publish", "fix" or "retry" from a card.
- `ui/message` and `ui/update-model-context`.
- Cards for `where_is`, `validate`, `constraints_for`, `learn_file`, `learn_run` and `search`. `validate` is a good next one: pass, warn or fail, with who approves.
- A Claude directory listing (link allowlist, Verified badge) and ChatGPT's app directory.
- ChatGPT-only keys (`openai/outputTemplate`, `openai/widgetDescription`, `openai/toolInvocation/*`, `window.openai`). The standard keys are enough for both hosts.
- Full screen, the side panel, picture-in-picture.
