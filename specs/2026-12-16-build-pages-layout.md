# Spec: Build pages, People, and plain names

Written 2026-12-16 for Vinay to decide on. **Status: Decided 2026-12-16 by Vinay: every recommended answer accepted ("accept all"). Not built; ships in 0.4.21.**

**Base:** `main` at `8a27a08` (0.4.20).

**Covers** items 1, 3, 4, 5 and 6 of the next-release list, the page fixes:

| Item | In one line |
|---|---|
| 1 | Every Build page works like Entities: a list, the picked item with tabs, and Notes. |
| 3 | People becomes Build step 8. Members stays where it is, in the app. |
| 4 | "Make a kind of ContractTerm…" leaves the page head and goes into a ⋯ menu as "Add a more specific type…". |
| 5 | A build without DuckDB shows no Data & SQL and no "Open in Data & SQL". |
| 6 | "Your branch → main" and "ChatGPT for Priya Shah" in place of git names and sign-in labels. |

**Builds on:** [2026-12-15-my-branch.md](2026-12-15-my-branch.md) (Your branch, Publish), [2026-12-15-chat-cards.md](2026-12-15-chat-cards.md) (the Build counts worked out in Rust), [#112 menu links](2026-12-11-issue-112-menu-links.md) and #137 (an app replaces or hides the page's own items).

**Standing rules, unchanged:**
- Lorefile keeps the ontology. It never executes, never holds credentials, never fetches a client's rows.
- People decide. Nothing here accepts, publishes or merges.
- **No file changes at all.** None of the five items adds or changes a YAML key. Format 5 is untouched.
- Every example name below is made up: Harbor & Pine, Acme, Globex, Priya Shah, Sam Lee.

---

## What I found when I read the code

Five things the list of items did not say, each checked in `src/ui/index.html` and the Rust beside it:

1. **Two Build pages are already list + detail.** Guardrails (`renderRules`) and Actions (`renderActions`) draw `listCol(…) + main(…)`, the same two columns as Entities. They lack tabs and the Notes panel. Only Sources, Links, Logic and Words are flat. So item 1 is four pages to convert and two to finish, not six to rebuild.
2. **Every list is already loaded a page at a time.** All seven pages read `GET /api/list` through `lstOpen` (100 rows a page, the first pages let go as you scroll). One row with its detail comes from the same door (`rowOf(kind, name, true)`). So the big-space question needs no new server door: the new layout draws *less* than today, because it draws one item's detail in place of 100 full cards.
3. **The raw AI name is one bug in one function.** `mine::who` (`src/mine.rs`) returns the first thing in quote marks in a save's author. For an app's caller, `agent via MCP (host "priyashah-via-chatgpt") as priyashah at harborpine.example`, that is the label `priyashah-via-chatgpt`. The rest of Lorefile already reads that label as "ChatGPT" (`review::host_app`, `review::agent_label`, since 0.4.16). The Publish screen and the Publish commit message use `mine::who`, so only they show the raw label.
4. **Lorefile already knows "priyashah at harborpine.example" is Priya Shah.** Since 0.4.19, People folds a sign-in name into the one person whose full name spells it (`people::fold_signins`). "ChatGPT for Priya Shah" needs no new data, only one lookup.
5. **Without DuckDB, the AI is offered SQL too.** The MCP tool `query` is listed in every build (`src/mcp.rs`), and in a build without DuckDB it answers "this binary was built without the `duckdb` feature; rebuild with default features to use query" (`Data::query`, `src/data.rs`). ChatGPT on lorefile.dev can call it and gets an instruction no user can follow. Hiding the page link alone leaves that in place.

---

## Item 1 · Every Build page: list | detail with tabs | Notes

### Before and after

Harbor & Pine has one source, `acme_bigquery`, which feeds three entities.

**Before.** Sources is one long page: every source as a full card, one under the other, with its settings, what it feeds and its preview buttons all open. Links is one long page grouped by entity. Logic is every metric card, then every function card. Words is one row per word. Nothing can be picked, so nothing has an address: a search hit for a source opens the list and scrolls to it.

```
BEFORE  (Sources)
┌ Contents ┐┌──────────────────────────────────────────────────────┐┌ Notes ──────┐
│ 1 Sources││ BUILD · STEP 1 OF 7                                  ││ Look at     │
│ 2 Entities│ Sources                              [+ New source]  ││ Brand has   │
│ 3 Links  ││ [All 3] [Warehouses 1] [Files 2]                     ││ no data     │
│ …        ││ ┌ acme_bigquery · bigquery · not readable here ────┐ ││ behind it   │
│          ││ │ settings… feeds… preview… (everything, open)     │ ││             │
│          ││ └──────────────────────────────────────────────────┘ ││             │
│          ││ ┌ call_notes · files your AI saves ────────────────┐ ││             │
│          ││ │ settings… saving rule… (everything, open)        │ ││             │
│          ││ └──────────────────────────────────────────────────┘ ││             │
└──────────┘└──────────────────────────────────────────────────────┘└─────────────┘
```

**After.** The same three columns as Entities, on every Build page.

```
AFTER  (Sources)
┌ Contents ┐┌ Sources ──────┐┌──────────────────────────────────────┐┌ Notes ──────────┐
│ 1 Sources││ [+ New source]││ BUILD · SOURCES · sources/acme_bq.yaml││ About           │
│ 2 Entities│ Filter…       ││ Acme's warehouse                  [⋯]││ acme_bigquery   │
│ 3 Links  ││ WAREHOUSES    ││ acme_bigquery · BigQuery             ││ Owner  Priya Shah│
│ 4 Logic  ││ ▸acme_bigquery││ "Daily spend and revenue for Acme."  ││ Truth  the record│
│ 5 Words  ││ FILES         ││                                      ││ Seen by everyone │
│ 6 Guardr.││  call_notes   ││ [About] [Feeds 3] [YAML]             ││ Grade  proposed  │
│ 7 Actions││  screenshots  ││ ──────────────────────────────────── ││                 │
│ 8 People ││               ││ Where     project acme-data, dataset │││ Look at, in     │
│          ││               ││           marketing                  ││ this step       │
│          ││               ││ Your AI   reads it with its own login││ Brand has no    │
│          ││               ││ Lorefile  keeps the address only     ││ data behind it  │
│          ││               ││                                      ││ [Bind a table]  │
└──────────┘└───────────────┘└──────────────────────────────────────┘└─────────────────┘
```

### What is true today

| Page | Function | List column | Detail | Tabs | Notes panel |
|---|---|---|---|---|---|
| Entities | `renderThings` | yes, by area | one entity | About, Fields, Links, Data, Graph, YAML | yes, `entityNotes` |
| Guardrails | `renderRules` | yes, by entity, with severity chips | one guardrail | none | none |
| Actions | `renderActions` | yes | one action, with "Try it" | none | none |
| Logic | `renderLogic`, `renderMetric` | none | a metric has its own page (`#logic/<name>`); a function has none | none | "Look at" only (`pageNotes`) |
| Sources | `renderSources` | none | none | none | "Look at" only |
| Links | `renderLinks` | none | none | none | "Look at" only |
| Words | `renderWords` | none | none | none | "Look at" only |

The pieces exist: `listCol`, `main`, `asidePanel`, `pageHead`, `phoneBack`, `lstOpen`, `lstBox`, `lstHead`, `lstFoot`, `rowOf`, `describe`. Each page calls them in its own way, which is why they drifted.

### The design

**One helper draws the frame.** A new `buildPage({ kind, list, head, tabs, body, notes })` in `src/ui/index.html` does what `renderThings` does by hand today: the list column, the head with its ⋯ menu, the tab strip, the tab's panel, the Notes panel on a desktop and the folded "About this …" line on a phone, and the phone's Back. Entities moves onto it first, with no change a person can see. Then each page is a short description of its list rows, tabs and notes.

**Tabs only where there is something behind them.** A tab that would be empty for every item is not drawn. No page gets six tabs to match Entities.

| Page | List rows, grouped by | Tabs | Notes: about the item | Notes: look at, in this step |
|---|---|---|---|---|
| **Sources** | kind of place (the chips of today become the groups) | **About** (the sentence, where it is, what your AI does there, setting names) · **Feeds** (the entities it feeds, and those it gives sample rows to, each with Preview) · **Files** (only for a place that holds files: the saving rule, what was saved) · **YAML** | owner, how far its rows are the truth, who may see them, how long they are kept, grade | entities with no data behind them |
| **Entities** | area | as today | as today | (new) entities with fields not described |
| **Links** | the entity each starts at; a row reads `Order → placed by → Customer` | **About** (the sentence, both ends, how many, the columns that join them) · **Used by** (guardrails, actions and metrics that follow it) · **YAML** | both ends as links, grade, retired or private | links with no sentence |
| **Logic** | two groups in one list: Metrics, Functions | Metric: **About** (the sentence, caveats) · **How it is counted** (from, formula, per, variants) · **YAML**. Function: **About** · **In and out** · **YAML** | owner, basis, grade, Check again… | metrics with no owner |
| **Words** | A to Z; a row reads `"POC" → Contact` | **About** (what it means, the entity, the description) · **YAML**. A word with two meanings shows both on About, side by side. | area, grade, came from | words with two meanings |
| **Guardrails** | as today | **About** (why, when it is checked, how it is written) · **Checked by** (the actions that run it, those that skip it) · **Decisions** · **YAML**. "Coverage" stays a button at the top of the list. | signs off, severity, grade | guardrails with no sign-off, guardrails no action runs |
| **Actions** | as today | **About** (what it does, who may ask, who approves, then) · **Checks** (the guardrails before it happens, skips) · **Try it** · **YAML** | approvers, done by, grade | actions that check nothing |
| **People** | see item 3 | **About** · **Answers for** | see item 3 | see item 3 |

**Addresses.** Every item gets one, so a search hit, a chat card and a link in Needs you open the item itself: `#sources/acme_bigquery`, `#links/Order.placed_by`, `#logic/weekly_spend` (as today), `#logic/fn:forecast_spend`, `#words/POC`. The `SEEK` table (open the list and scroll to the row) goes away.

**With nothing picked,** a desktop opens the first item, as Entities does today. A phone shows the list. An empty step shows today's empty state in the middle, with its one "New …" button.

**Adding one.** "Add a link", "New source", "New metric" and "New function" open in the middle column, as "New entity" and "New guardrail" do today. The Links page's fold-out "Add a link" card goes.

### How the airport example (about 1,500 entities) stays fast

Three rules, all of which today's code already half keeps:

1. **The list column never holds more than 300 rows.** It loads 100 at a time from `/api/list` (`lstOpen`), fetches the next 100 as you scroll, and lets the first go. Its filter box is answered by the server. A list row is 3 to 5 elements, where a flat card today is about 36 (the comment in `renderLogic` counts them), so 300 rows cost less than 30 of today's cards.
2. **The middle draws one item.** One `rowOf(kind, name, true)` and, where there is more, one `describe`. A tab's own content (a source's Feeds, a link's Used by, an action's Try it, the YAML) is fetched when its tab is opened, never before.
3. **Opening an item never reads the whole list.** A deep link to the 4,000th link asks the server where it sits (`&count=1&at=<name>`, which `lstOpenAt` uses today) and loads the page around it.

For a large space (`O.paged`, over 150 entities) `/api/summary` stays the small first answer it is today. Nothing here adds to it.

**The number to hold:** on the airport example, any Build page shows its list and one item within 1 second on this Mac, and the page holds under 2,000 elements. `tests/scale.rs` already builds a large space; the build adds these checks to it.

### What would go wrong

- **Thin pages.** A word is one line. Its detail page would be nearly empty. That is acceptable only because the list stays beside it; if it reads as waste when built, Words can keep its rows wider and its detail shorter without leaving the frame.
- **Lost overview.** Today Sources shows everything at once, which suits a space with three sources. The list column must say enough per row (name, kind, one status mark) that a person rarely needs to open each.
- **The step's own notes move.** "3 entities have no data behind them" is about the step, not the picked item. It goes under "Look at, in this step" in Notes, below the item's own facts. On a phone it folds under one line, as `pageNotes` does today.

### Size

**L, 6 days.** Helper and Entities onto it: 1. Sources: 1. Links: 1. Logic: 1. Words: 0.5. Guardrails and Actions tabs and Notes: 1. The scale checks: 0.5.

---

## Item 3 · People becomes Build step 8

### Before and after

**Before.** Priya opens the sidebar. Under **Use** she sees People. Under **This workspace**, which the hosted app adds, she sees Members. Both list names. She can't tell which one gives Sam access.

**After.**

```
BEFORE                        AFTER
Home                          Home
BUILD                         BUILD
 1 Sources                     1 Sources
 2 Entities                    2 Entities
 …                             …
 7 Actions                     7 Actions
USE                            8 People            2   ← named in the data
 Needs you                    USE
 Connect AI                    Needs you
 Review board                  Connect AI
 People          ← was here    Review board
 History                       History
 …                             …
THIS WORKSPACE                THIS WORKSPACE
 Members                       Members                ← who can sign in (the app's)
 Billing                       Billing
```

The People page, in the frame of item 1:

```
┌ People ──────────┐┌─────────────────────────────────────────┐┌ Notes ─────────────────┐
│ Find a person…   ││ BUILD · PEOPLE                          ││ About Priya Shah       │
│ PEOPLE           ││ Priya Shah (you)                    [⋯] ││ A person               │
│ ▸Priya Shah      ││ Named 14 times: owns 3, decided 9,      ││ Last named 15 Dec      │
│  Sam Lee         ││ signs off 2.                            ││ Signs in as priyashah  │
│ TEAMS            ││                                         ││  at harborpine.example │
│  Growth team     ││ [About] [Answers for 5]                 ││                        │
│                  ││ ─────────────────────────────────────── ││ Look at, in this step  │
│ Not people: 2    ││ Owns      weekly_spend, Client, Brand   ││ Same person? "Sam Lee" │
│                  ││ Signs off INV-001, INV-004              ││ and "Sam L."           │
│                  ││ Reviews   Client Onboarding             ││ [Yes, merge] [No]      │
│                  ││ Approves  refund_order                  ││ Nobody owns 2 metrics  │
│                  ││                                         ││ [Give them owners]     │
│                  ││ People are names in your data: no seat, ││                        │
│                  ││ no access. Who can sign in: Members ›   ││                        │
└──────────────────┘└─────────────────────────────────────────┘└────────────────────────┘
```

### What is true today

- The sidebar's Build rows are a list of seven in `renderNav`; People is the fifth row of `use`. Each Build page's crumb says "step N of 7" (`stepHead`).
- The seven Build counts are worked out in Rust, `needs::build` (`src/needs.rs`), so the page, the MCP `summary` and the chat cards say the same numbers. A test pins seven: `the_build_counts_are_seven_steps_in_the_pages_order`.
- People is `renderPeople` and `peopleHtml`, fed by `GET /api/people` (`src/people.rs`): each name with what it owns, reviews and approves, other spellings, the sign-in names folded into it, "Same person?" pairs, what nobody owns, and the names marked "Not a person". Each row has a ⋯ menu: Rename or merge…, This is a team, Left, Not a person, See what they own.
- Members is not Lorefile's. The app adds it with `ServeOptions::menu("This workspace", [("Members", "inside:/_app/members?inside=1"), …])` (`src/lore.rs` in the app). Lorefile's own sign-in list is Settings › Team (#108).
- The page can't link to Members: it doesn't know which menu link that is.

### The design

**Step 8, last.** People fills itself from steps 1 to 7: owners, who signs off, who decided. So it reads last. Every crumb becomes "step N of 8".

**Its count** (the orange number in the sidebar) is what a person should look at: "Same person?" pairs, plus things owned by someone marked as left, plus owner spellings that W119 flags. `needs::build` gains the eighth step with that count and the words "2 to look at" or "everyone named once". Its test becomes eight.

**The page** moves into the frame, as drawn above. Tabs: **About** (person or team, other spellings, sign-in names, last named) and **Answers for** (owns, signs off, reviews, approves; each opens the item). The row's ⋯ menu moves to the head's ⋯ menu, unchanged. "Not people" is one line at the foot of the list. "Same person?" and "Nobody owns …" are the step's Look at.

**The link to Members.** A third item an app may replace joins `how_to_use`, `agents` and `connect_agent`: `team`. The app says `.replace_item("team", "Members", "inside:/_app/members?inside=1")`. Then People's last line links to it, and Settings shows that link in place of Lorefile's own Team card. Without it, People links to Settings › Team as the hint does today. This is one line in the app, written by whoever owns the app; this spec changes nothing there.

**Chat cards.** The summary card draws eight Build rows. The MCP `summary` answer's `build` list has eight entries; it is a list, so nothing stable changes shape.

### Lorefile's rules kept

People stays names only: no emails asked, no access given, nothing new in `people.yaml`. Members stays the app's.

### Size

**M, 2 days.** The move and the count: 0.5. The page in the frame: 1. The `team` item and its tests (`tests/menu_links.rs`): 0.5.

---

## Item 4 · "Make a kind of…" moves into a ⋯ menu

### Before and after

```
BEFORE
 types/contract_term.yaml
 ContractTerm                         [Make a kind of ContractTerm…]

AFTER
 types/contract_term.yaml
 ContractTerm                                                   [⋯]
                                          ┌──────────────────────────────┐
                                          │ Add a more specific type…    │
                                          │ Open the YAML file           │
                                          └──────────────────────────────┘
```

Pressing "Add a more specific type…" opens the same form as today, with plainer words:

```
A more specific type of ContractTerm
Like RenewalTerm: it has everything a ContractTerm has, plus what is only its own.
Call it   [ e.g. RenewalTerm ]
```

### What is true today

`renderThings` puts the button in the head: `tools: … newTypeForm(d.name) … Make a kind of ${d.name}…`. `newTypeHtml` titles the form "A new kind of ContractTerm" and its help says "say which of ContractTerm's rows are its (`where:` in the YAML)". The save is `add_type` with `extends`. No entity page has a ⋯ menu today; People's rows and the header do (`icon('more')`).

### The design

- `pageHead` gains a `menu` list. `buildPage` (item 1) draws it as one ⋯ button with the same menu markup People uses, so every Build page's rare actions live in one place.
- On an entity it holds **Add a more specific type…** and **Open the YAML file**. A read-only page shows only the second.
- The form's title and first line change as above. The `where:` sentence goes behind ⓘ.
- **Reading words stay.** The crumb "a kind of ContractTerm", the list's "↳" and the Notes row "A kind of" already read as plain English and say what is true. Only the button was jargon.
- This can ship before item 1: it needs `pageHead`'s `menu` only.

### Size

**S, half a day.**

---

## Item 5 · No Data & SQL where the build has no DuckDB

### Before and after

lorefile.dev is built without DuckDB, on purpose (`lorefile = { default-features = false, features = ["serve", "bucket"] }` in the app's `Cargo.toml`).

```
BEFORE                                        AFTER
USE                                           USE
 History                                       History
 Data & SQL     ← opens "SQL is unavailable    YAML files
 YAML files       in this build"               Settings
 Settings

Client · Data tab                             Client · Data tab
 ROWS · 12          Open in Data & SQL         ROWS · 12
 (pressing it shows: this binary was built     (no link)
  without the `duckdb` feature; rebuild
  with default features to use query)

ChatGPT calls query → the same raw error      ChatGPT is not offered query. If it calls
                                              it anyway: "This server has no SQL. Call
                                              `where` for how to read these rows with
                                              your own login."
```

### What is true today

- The page has no way to know. `/api/summary` carries `version` and nothing about what the build can do. `renderData` learns it by failing: `/api/tables` errors and it prints "SQL is unavailable in this build."
- The sidebar row (`renderNav`, `use`), the jump list (`screens`), and four buttons lead to it: "Open in Data & SQL" on a source's entity (`srcDetail`), in a source's Preview (`srcLook`), over an entity's rows (the records table), and "Query these rows" (`readsHtml`). All go through `openSql`.
- The MCP tool `query` is listed in every build and fails with the raw message (finding 5 above).
- The page also guesses what is readable: `renderSources` calls a `parquet` or `duckdb` source "readable here" from a list typed into the page (`readable(k)`), while the server knows better (`sources.rs`: only with the `duckdb` feature).
- An entity's rows still show without DuckDB when they come from CSV or from the file itself. That part works and stays.

### The design

- **The server says what it can do.** `/api/summary` gains `"can": { "sql": true | false }`, from `cfg!(feature = "duckdb")`. One place to add the next such switch.
- **The page follows it.** With `sql: false`: no Data & SQL row in the sidebar or the jump list; `openSql`'s four buttons are not drawn; the page head of Data & SQL, reached by an old link (`#data`), says one plain line, "This server reads no rows with SQL. Your AI reads them with its own login." and nothing else. No raw error is shown anywhere.
- **"Readable here" comes from the server.** The page uses the row's `reach` and drops its own list of kinds.
- **The AI is not offered what can't work.** In a build without DuckDB, `tools/list` leaves `query` out and the server instructions don't mention it. A call to it anyway answers with the sentence in the wireframe. `instances` keeps working for what is readable; its description stops promising parquet and duckdb in such a build.
- **An app may also hide it by choice.** `data` joins the items `hide_item` knows, for an app that has DuckDB and still wants no SQL page. Small, and the same switch on the page.

### Lorefile's rules kept

This is "fix it in Lorefile, not in prompts": no AI needs telling that SQL is off, because it is never offered.

### Size

**S, 1 day.** The risk is `stability/mcp.txt`: it lists `query` as a stable tool. The line stays (it describes the default build); the test that compares it must run with default features only, as tests that need DuckDB already say (`tests/README.md`).

---

## Item 6 · Plain names on Your branch

### Before and after

Priya signs in to the hosted app as priyashah@harborpine.example. Her ChatGPT made three saves.

```
BEFORE
 USE · YOUR BRANCH
 Publish your branch        drafts/host--priyashah-at-harborpine-example-9a6dcbd866ef5653 → main
 3 saves, from priyashah-via-chatgpt (3), since 16 Dec 10:12.
 ☑ 1  priyashah-via-chatgpt · 10:12   Client gets a contact field      [Show] [Take out]

AFTER
 USE · YOUR BRANCH
 Publish your branch                                          Your branch → main  ⓘ
 3 saves, from ChatGPT for Priya Shah (3), since 16 Dec 10:12.
 ☑ 1  ChatGPT for Priya Shah · 10:12   Client gets a contact field     [Show] [Take out]
```

Sam, reviewing it, sees "Priya Shah's branch → main" and the same card words.

### What is true today

| Where | What shows | Why |
|---|---|---|
| Publish head | `drafts/host--…` | `drawPublish` prints `r.branch` from `/api/draft/saves` |
| Publish cards and the "from …" line | `priyashah-via-chatgpt` | `mine::who` takes the first quoted text (finding 3) |
| The Publish commit on `main` | `s-3f2a… (priyashah-via-chatgpt): …` | `mine::publish_some` writes `s.who` into the message |
| The header pill's tooltip, and the "Throw away your branch?" question | `… are on drafts/host--…` | `d.branch` in the page |
| A suggestion's review | "on its own branch proposals/p-20261216-1" | `r.branch` in the review's meta line |
| History lanes, Needs you rows, chat cards | "ChatGPT" (already right), but never whose | `branch::who_words` → `review::agent_label` → `host_app` |

So the AI app's name is right in most places and wrong in two; the person is missing everywhere for an app's caller; the git name shows in four places.

### The design

**One function says who.** `review::who_for(via, people) -> String` in Rust:

| The save's author, as written | Says |
|---|---|
| `agent via MCP (host "priyashah-via-chatgpt") as priyashah at harborpine.example` | ChatGPT for Priya Shah |
| `agent via MCP (connection "ChatGPT", approved 27 Nov, for Sam Lee)` | ChatGPT for Sam Lee |
| `agent via MCP (token "Claude", made 5 Dec, for Sam Lee)` | Claude for Sam Lee |
| `agent via MCP (Claude Code)` | Claude Code |
| `agent via MCP (host "priyashah-via-notes-bot") as priyashah at …` (an app Lorefile doesn't know) | An AI app for Priya Shah |
| `Priya Shah via page` | Priya Shah |

The app's name comes from `host_app` and `agent_label`, as now. The person comes from the label's "for …" (`person_behind`) or the caller's name after " as ", looked up in People: the person a sign-in name is folded into (`fold_signins`), else the name as the sign-in gives it ("ChatGPT for priyashah at harborpine.example"). When that happens, the Publish screen adds one quiet link, "Which person is this?", to People's Rename or merge…, which is where a person ties the two today. Lorefile guesses nothing more.

`mine::who`, `branch::who_words` and `review::sender` all call it, so the Publish screen, its commit message, History, Needs you, the review screen and the chat cards (`src/card.rs`) say the same words.

**One function says which branch.** `mine::branch_words(branch, me)`: "Your branch" for your own, "Priya Shah's branch" for another person's, "a suggestion" for `proposals/…`, "an import" for `imports/…`. The answers that carry `branch` today (`/api/draft`, `/api/draft/saves`, a review) gain `branch_words` beside it; the page prints the words. The git name moves behind the ⓘ beside it ("In git: `drafts/host--…`"), for the person who pulls the repository. The refs themselves don't change (my-branch decision 11).

**Everywhere it shows:** the Publish head, cards and "from" line; the header pill and its tooltip; the "Throw away your branch?" question; History's lanes and "Joined main" lines; Needs you's "Your branch" and "Asked of you" rows; a suggestion's review ("on its own branch", with the name behind ⓘ); the summary and Needs you chat cards.

**History already written stays as written.** A Publish commit from 0.4.20 keeps "priyashah-via-chatgpt" in its message. The page's own lines are worked out afresh from each commit's author, so they read right; only the raw message text, shown under "Show", keeps the old label.

**MCP answers** already say "Saved to your branch". Any that still name `drafts/…` in their note use the words; the `branch` field keeps the git name, since `stability/mcp.txt` may pin it.

### Lorefile's rules kept

Nothing is written to `people.yaml` by this. No name is guessed beyond the exact match People already makes.

### Size

**S to M, 1.5 days.** Most of it is finding every place and pinning each with a test.

---

## Decisions for Vinay

| # | Question | Options | Recommended |
|---|---|---|---|
| 1 | Same tabs on every page, or only real ones? | A. Only tabs with something behind them (2 to 4 a page, table in item 1). B. Six on every page, to match Entities. | **A.** An empty Graph tab on a word teaches people to stop pressing tabs. |
| 2 | Logic: one list or two pages? | A. One list with two groups, Metrics and Functions. B. Split Logic into two steps. | **A.** A second step for functions renumbers everything, and most spaces have few. |
| 3 | With nothing picked, what shows? | A. The first item, as Entities does. B. A page about the step. | **A.** One behaviour everywhere; the step's "Look at" is always in Notes. |
| 4 | The speed promise | A. Airport example: list and one item within 1 second, under 2,000 elements, held by a test. B. No number. | **A.** Without a number the next page added breaks it quietly. |
| 5 | Where does People sit in Build? | A. Step 8, last. B. Step 3, after Entities. C. In Build with no number. | **A.** It fills from owners and decisions made in steps 1 to 7. |
| 6 | What does People's number count? | A. Same-person pairs, things owned by someone who left, owner spellings to fix. B. Nothing (no number). | **A.** Those are the three things only a person can settle. |
| 7 | Does the chat card show People as a Build row? | A. Yes, eight rows. B. Seven on cards, eight on the page. | **A.** The cards and the page must say the same numbers (chat-cards spec). |
| 8 | How does People link to Members? | A. A new item `team` the app can replace, one line in the app. B. Words only: "the app you signed in with". | **A.** It is the link that ends the People-or-Members question. |
| 9 | Words in the ⋯ menu | A. "Add a more specific type…". B. "Add a sub-type…". | **A.** As you said it. |
| 10 | Do "a kind of ContractTerm" reading lines change too? | A. No: they stay. B. Change all to "a more specific type of". | **A.** They read as plain English; the button was the jargon. |
| 11 | Without DuckDB, is the AI still offered `query`? | A. No: left out of the tool list, with a plain answer if called. B. Listed, with a plain answer. C. As today. | **A.** An AI that never sees it never wastes a turn on it. |
| 12 | May an app hide Data & SQL by choice? | A. Yes, `hide_item("data")`. B. Only the build decides. | **A.** Half an hour, and the same switch. |
| 13 | Where does the git name of a branch go? | A. Behind ⓘ beside "Your branch → main". B. Nowhere on the page. | **A.** Someone who pulls the repository needs it once. |
| 14 | On your own branch: "ChatGPT for Priya Shah" or "Your ChatGPT"? | A. "ChatGPT for Priya Shah" everywhere. B. "Your ChatGPT" on your own screens. | **A.** One function, and a commit message can't say "your". |
| 15 | When People can't tie a sign-in to a person | A. Show the sign-in name, with "Which person is this?" leading to People. B. A new library word so the app passes a display name. | **A.** People is the one place names are tied; B would need the name kept in history's author line, which is a format risk. |
| 16 | Ship order | A. Items 5, 6 and 4 first (3 days, no risk), then 1 and 3 together. B. All at once. | **A**, inside one release: the small three are done and tested before the large one starts. |

---

## Build steps

1. **Item 5.** `can.sql` in `/api/summary`; the page's switch; `query` out of `tools/list` without DuckDB; `reach` from the server; `hide_item("data")`.
2. **Item 6.** `review::who_for` and `mine::branch_words`; `mine::who`, `who_words` and `sender` call them; `branch_words` in the answers; the page prints words; ⓘ holds the git name.
3. **Item 4.** `pageHead` takes `menu`; the entity's ⋯; the form's words.
4. **Item 1a.** `buildPage`; Entities onto it with no visible change (its tests must pass untouched).
5. **Item 1b.** Sources, Links, Logic, Words onto it, one commit each; addresses; `SEEK` removed; search hits and chat-card links open the item.
6. **Item 1c.** Tabs and Notes for Guardrails and Actions.
7. **Item 3.** People as step 8: `needs::build`, `renderNav`, `stepHead`, the page in the frame, the `team` item.
8. README (the page tour says "seven steps"), ARCHITECTURE's page section, CHANGELOG.

## Tests that prove it

- **Frame:** for each of the eight pages, the served page with a picked item has a list column, a tab strip with exactly the tabs in the table, and a Notes panel (`tests/ui_handlers.rs` style, reading `src/ui/index.html` and the live server).
- **Addresses:** `#sources/acme_bigquery`, `#links/Order.placed_by`, `#logic/fn:forecast_spend` and `#words/POC` each open that item after a reload; a search hit for each kind does too.
- **Scale:** on the large space of `tests/scale.rs`, the list answers hold at most 100 rows a call, a deep item's page is found with `at=`, and no Build page asks for a whole list.
- **People:** `needs::build` has eight steps, People last, with the count from a fixture holding one same-person pair and one owner who left. The MCP `summary` and its card show eight.
- **`team` item:** with `replace_item("team", …)` People and Settings show the app's link; without it, Settings › Team (`tests/menu_links.rs`).
- **No DuckDB** (`--no-default-features --features cli`): `/api/summary` says `can.sql: false`; `tools/list` has no `query`; a call to `query` answers the plain sentence and never the word "binary"; the page text for `sql: false` has no "Data & SQL". With DuckDB: all as today.
- **Names:** `who_for` on each author in the table of item 6; an end-to-end case with an app's caller where `/api/draft/saves` says "ChatGPT for Priya Shah" and `branch_words` "Your branch"; the Publish commit message carries the plain name; no answer the page prints contains `host--` or `-via-`.
- `cargo test` passes; `stability/mcp.txt` loses no stable line.

## Size, all five

| Item | Size | Days |
|---|---|---|
| 5 Data & SQL hidden | S | 1 |
| 6 Plain names | S to M | 1.5 |
| 4 ⋯ menu | S | 0.5 |
| 1 Build pages | L | 6 |
| 3 People as step 8 | M | 2 |
| **Total** | | **11** |

## Risks

- **`src/ui/index.html` is one file of 8,300 lines** and every item touches it. One lane, in the order above; two lanes would collide.
- **Other reviewers' items land on the same pages** (Needs you in item 2, known questions in item 8 may add a tab or a step). The `buildPage` helper should go in first so they add a tab to it, not a new layout.
- **Tests that read the page's text** (`tests/clearer_pages.rs`, `tests/ui_*.rs`) pin words like "step 1 of 7" and "Make a kind of". They change with the words, on purpose; each is listed in the commit that changes it.
- **The tool list differs by build** after decision 11. Anything that compares tool lists across builds must know.
- **A thin Words page** (see item 1). If it reads badly once built, it is tuned inside the frame, not taken out of it.

## Not in this spec

- New tabs for features not built yet (known questions, usage, other names on fields): their own specs add them to the frame.
- A Graph tab on anything but an entity.
- Changing branch refs, commit author lines or anything in `people.yaml`.
- Members itself, or any change to the app beyond the one `replace_item("team", …)` line it may add.
- Adding DuckDB to lorefile.dev (decided 2026-12-16: it stays out).
- Items 2 and 7 (what belongs in Needs you) and items 8 to 15: other specs.
