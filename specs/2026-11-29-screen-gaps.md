# What each screen is missing (2026-11-29)

**Status:** a list for Vinay to choose from. It is not approved and nothing in it has been built.
**Method:** three agents read the newest build (`claude/readiness-build`, page at `src/ui/index.html`). Each one looked at a group of screens from an ontologist's point of view, using the airport as the test case. They checked every item against the existing specs and BACKLOG, so items already built are left out and items already planned say so.
**Verified by hand:** the first three bugs below. Every other item comes from the agents' reading of the code.

P = priority (must / should / nice). S = size (S small, M medium, L large).

---

## 1. Your Sources questions, answered

| You asked | Answer |
|---|---|
| Should there be a preview? | **Yes, but an honest one.** Show rows only where Lorefile can read them: local CSV/Parquet files, or a source's sample file. For api, postgres, kafka or mcp sources, show what an agent would run instead (the table, the key and the query), plus the sample rows if there are any. A live connection would break "Lorefile never calls other systems". |
| A shortcut to Data & SQL? | **Yes, for readable tables only.** "Open in Data & SQL" fills in `select * from <view> limit 20`. For other sources the button becomes "Copy the query for your agent". |
| What else would an ontologist want? | **What each source holds** (its tables, and which entity each table feeds), **whether its files loaded**, **who owns it and how far to trust it** (system of record, copy or model output), and **how many of its bindings a person has reviewed**. |

**Before:** one source row in the airport today.
```
brs  postgres  declared · agents fetch rows                       [Edit YAML]
The baggage reconciliation system...
Used by Bag, BagTag, BagLeg, ...
```

**After:**
```
brs  postgres  lives in the airport's systems · not readable here  [Edit YAML]
The baggage reconciliation system...
Owner: Baggage systems team · System of record · Restricted · keeps 90 days
Holds 13 tables
  bags      → Bag     key bag_id    ✓ checked
  bag_tags  → BagTag  key tag_no    proposed
  ...
Reviewed: 9 of 13 bindings checked                 [show the 4 unreviewed]
How an agent reads it: query brs.bags (key bag_id) with your own postgres connector
Sample rows: sample_day.bags (412 rows)  [preview]  [Open in Data & SQL]
```

---

## 2. Bugs found while looking (all small)

| # | Bug | Airport effect | Checked |
|---|---|---|---|
| B1 | A source's "Used by" counts only `source:`, never `sample:` (`page.rs` `used_by`) | `sample_day` says "Not used by anything yet", but 198 entities take their sample rows from it | **verified** |
| B2 | An entity's Data tab shows rows only when `readable_here` is true. A format-3 sample is reported under `sample`, so its rows never appear | Bag, Flight and about 300 others have sample rows nobody can see | **verified** |
| B3 | The page says a guardrail applies "whenever an action touches a Bag". In fact `validate` runs an entity's own rules only when the action lists them in `checks` (`rules.rs` `evaluate_all`) | The agent counts about 270 airport entity rules that no action runs, 146 of them "stop". `offload_bag` never runs BAG-001. This is the same question as DECISIONS.md's "check skipping an entity's own rules" | **mechanism verified**, count not |
| B4 | In large spaces (over 150 entities, as the airport is), search results look up lists the page no longer holds. Guardrail hits show only an id, with no name or severity, and entity hits show no area | Searching "BAG-0" gives bare ids | agent |
| B5 | Search hits for a metric, function, link or source open the chapter's first page, not the item | Metrics are 202 entries across 7 pages | agent |
| B6 | The Graph's action card leaves out the action's `checks` | `accept_bag` shows none of BAG-010, 011 or 014 | agent |

**Recommendation:** fix B1, B2 and B4–B6 straight away. Decide B3 first: either `validate` runs an input's own rules automatically, or the page and `describe` say plainly "checked by: none" (see section 3, theme C).

---

## 3. Seven themes across all the screens

| | Theme | What it means |
|---|---|---|
| A | **The server already knows more than the page shows** | It already has column maps, sample readability, file history, whether files loaded, the actions and functions per entity, the extra RDF formats, and agent names. Most "must" items below only need to be displayed (size S). |
| B | **One "how an agent reads this" block, the same everywhere** | Rows when they are readable here or a sample; otherwise the exact recipe an agent runs. It uses the same words as MCP `where_is`, so a person and an agent see the same thing. It goes on Sources, the entity Data tab and Data & SQL. |
| C | **Show the ties, not only the things** | Source → tables → entities. Entity → actions and metrics. Field → the rules and metrics that read it. Rule → the actions that actually run it. Area ↔ area (click a bundled line to list its links). These ties are what an ontologist reviews, and today they are the least visible. |
| D | **Areas everywhere** | The airport is owned and reviewed area by area, but the inbox, People, History, Data, Files and How to use it have no area grouping or filter. Areas also have no owner. |
| E | **Grades and editing stop early** | Grades exist only on data bindings, so descriptions, fields, links and sources stay "ungraded". Editing stops at the sentence: there is no way to change a link's cardinality or a field's type without YAML. Each new edit op serves both the page and an agent's `propose_patch`. |
| F | **Agents' reads leave no trace** | Only writes are logged. A search that found nothing ("TOBT") is the ontologist's best to-do list, and it is lost. |
| G | **Every new view gets an MCP twin** | `checked_by` in `describe`, coverage and `between` filters in `list`, history and proposal outcomes over MCP. Agents come first. |

---

## 4. Screen by screen

### Sources
| # | Wanted | Why (airport) | P | S | Status |
|---|---|---|---|---|---|
| 1 | Fix "Used by" (B1) | `sample_day`, `reference_files` (55 shown, 154 real) | must | S | bug |
| 2 | **What it holds:** table → entity · key · grade; for MCP sources, tool → entity. Also in `describe(source)` | `brs` holds 13 tables, `aodb` 20 | must | M | new (`bound_to_table` exists) |
| 3 | **Honest preview:** first 10 rows for readable or sample tables, labelled "sample, not the truth"; otherwise the agent's recipe | see the "after" example above | must | M | partly built |
| 4 | "Open in Data & SQL" (readable only); "Copy the query" otherwise | `reference_files` → `select * from Gate limit 20` | should | S | new |
| 5 | Whether the files actually loaded ("4 tables · 1,240 rows" or "✗ not found") instead of a guess from the kind | `/api/tables` already knows | should | S | new |
| 6 | Show `server` (MCP), `path` (files) and config key names (env variable names only, never values) | 12 MCP sources only work if the name matches the agent's own config | should | S | new |
| 7 | Owner, authority (system of record, copy, feed, model output), sensitivity, retention as fields | all four sit in prose today | should | M | new YAML keys |
| 8 | Totals of reviewed bindings, which filter to the unreviewed ones | "9 of 13 checked" | should | S | new |
| 9 | Filter chips by kind and reach | 49 api, 12 mcp, 4 kafka… | nice | S | partly built |
| 10 | Edit the sentence in place; a small New-source form | — | nice | S–M | new |

### Entities (list and entity page)
| # | Wanted | Why (airport) | P | S | Status |
|---|---|---|---|---|---|
| 1 | Sample rows on the Data tab (B2) | Bag, Flight… | must | S | bug |
| 2 | Which column holds each field | `Bag.bag_id ← brs.bags.bag_id`; agents get this wrong when names differ | must | S | partly built (`where_is` has `columns`) |
| 3 | **Used in:** actions, metrics and functions | Stand → `allocate_stand`, `confirm_stand_fit` | must | S | partly built (Graph tab only) |
| 4 | Where one field is used: the rules, metrics and actions that read it, before a rename | `Flight.scheduled_off_block` | should | M | new |
| 5 | Its own warnings in "Look at", including look-alikes, with "These are different" | `Complaint` vs `NoiseComplaint` | should | S–M | specced (BACKLOG) |
| 6 | Waiting proposals that touch it | "ChatGPT proposed 2 changes to Bag" | should | S | new |
| 7 | More per field: required, IRI, tags (e.g. `personal`); edit type, unit and values without YAML | `Booking.locator` is personal, and the page never says | should | S / M | specced (BACKLOG) |
| 8 | Grades on the description, fields and links | — | should | M | specced (evidence grades) |
| 9 | Rows that break a rule, and values with no row (local or sample rows only) | sample SH-0105 breaks CGO-003 | should | M | specced (BACKLOG) |
| 10 | History of this entity | `/api/git/log?file=` exists | nice | S | partly built |
| 11 | Links tab split into "out" and "in" | — | nice | S | new |

### Links
| # | Wanted | Why (airport) | P | S | Status |
|---|---|---|---|---|---|
| 1 | **Which key carries the link** (`via:`), join tables, composite keys | 885 of 1,040 links name no key, so agents guess the join for `Bag departs_on Flight` | must | M–L | specced (BACKLOG F5) |
| 2 | Both readings in words: "each Bag departs on one Flight · a Flight has many Bags" | — | should | S | part of F5 |
| 3 | The link's own guardrails on its row | SEC-080 sits on a link and runs on no action | should | S | new |
| 4 | Filters: cardinality, area, crosses areas, no sentence | review the 19 many-to-many links first | should | S–M | partly built |
| 5 | Change cardinality, rename, delete without YAML (a new op, which agents can use too) | — | should | M | new |
| 6 | Path finder: "how does Bag reach Airline?" | MCP `path` exists; the page has nothing | nice | S | partly built |
| 7 | Edge sources and edge fields shown | desk → belt through its own table | nice | S | new |

### Logic (metrics and functions)
| # | Wanted | Why (airport) | P | S | Status |
|---|---|---|---|---|---|
| 1 | **A Words screen:** term → entity, description, grade, filters | 1,104 glossary words and nowhere to review them | must | M | new (API exists) |
| 2 | A page per metric (`#logic/<name>`), so search, Graph and Overview land on it | today they land on page 1 of 202 | must | S | new |
| 3 | Lineage: the entity it counts, the fields it reads, whether its source is readable, metrics built from metrics | `aeronautical_revenue_forecast` = `passengers_forecast` × tariff | should | S / M | partly built |
| 4 | Pairs across basis, side by side (never added) | `forecast_movements_per_hour` beside `movements_per_hour` | should | M | new |
| 5 | Filter by area, basis, grain, owner, grade | "modelled metrics in Passengers" | should | S | partly built |
| 6 | Grain as structure, not free text | — | should | L | specced (BACKLOG) |
| 7 | Preview number from local or sample rows | `short_shipped_bags` on the sample day | nice | M | specced |

### Guardrails
| # | Wanted | Why (airport) | P | S | Status |
|---|---|---|---|---|---|
| 1 | **An honest "Checked by":** which actions run this rule, or "none". The same in MCP `describe` | B3: about 270 entity rules run nowhere | must | S | new |
| 2 | **Coverage view:** entities with no rule, actions that check nothing, rules no action runs | 117 of 553 entities have no rule; 9 actions check nothing | must | M | new |
| 3 | Show the description, tags and `sql`; mark rules the rule language can only approximate | 119 such rules | should | S | new |
| 4 | Try one rule on an example (a key from local rows, or typed JSON) | today only possible through an action | should | M | new |
| 5 | Run a rule over sample rows: "3 of 412 tags break BAG-005" | evidence for the "checked" grade | should | M | new |
| 6 | Related rules: same fields read, rules that restate another, the same expression on many entities | BAG-041 says "See BAG-001" | should | M | new |
| 7 | Filter by area, owner, grade, kind of target; severity in Layers | "Stop · Baggage · not accepted" | should | S | partly built |

### Actions
| # | Wanted | Why (airport) | P | S | Status |
|---|---|---|---|---|---|
| 1 | **Rules on its inputs that it doesn't run**, with "add to checks" (goes to a draft or proposal) | `offload_bag` checks nothing, so BAG-001 never runs | must | S | new |
| 2 | Inputs as a signature: each entity linked, with where its rows live | — | should | S | new |
| 3 | Pick a real key for each input from readable rows | sample-day bag ids | should | S | new |
| 4 | Saved examples with the expected verdict, re-run on save and in CI (keys into sample files, not rows in the ontology) | "`load_bag`, unscreened bag → blocked by BAG-041" | should | M | new |
| 5 | Group by area; filter by the entity it takes | 297 actions in one list | should | S | partly built |
| 6 | Graph action card shows `checks` (B6) | `accept_bag` | should | S | bug |

### Home (Overview, Layers, Graph)
| # | Wanted | Why (airport) | P | S | Status |
|---|---|---|---|---|---|
| 1 | Click a bundled line to list the links between two areas (and the same over MCP) | "Baggage – Flight operations · N links" | should | M | new |
| 2 | Review progress on the area tiles, and "colour by" grade, coverage or severity | "Baggage · 69 rules · 0 accepted" | should | M | partly built |
| 3 | Coverage filters in Layers: no rule, no source, not described, not linked | — | should | S | partly built |
| 4 | Path between two entities on the Graph | Flight → BagLoad | should | S | partly built |
| 5 | Graph centred on an action or a metric | inputs → entities → checks | should | L | new |
| 6 | Area card: rules, actions, metrics, words, links in and out, owner | area owners are lost: an area has no owner field | nice | S + format | new |

### Find or jump to… (header search)
| # | Wanted | P | S | Status |
|---|---|---|---|---|
| 1 | Fix the rows in large spaces (B4) | must | S | bug |
| 2 | Open the item itself (B5) | must | S | bug |
| 3 | Narrow by kind, area, severity, grade (MCP search already can) | should | S | partly built |
| 4 | "See all N", opening the List with the query | should | S | new |
| 5 | Areas, sub-areas, field sets and owners as hits ("Reclaim" flies to that sub-area) | should | S–M | new |
| 6 | From a field hit: "3 rules and 2 metrics read `Bag.screening_status`" | should | M | new |

### How to use it
| # | Wanted | Why (airport) | P | S | Status |
|---|---|---|---|---|---|
| 1 | Competency questions: saved questions, the tools each should use, re-run after a change | "Can I move XD011 to stand B22?" should still name AFD-012 | should | M | new |
| 2 | Questions per area, with an area picker | 13 areas; today the cards come from one sample entity | should | S | partly built |
| 3 | The space's README / "start here" on first open | airport spec Part 8 | should | S | specced |
| 4 | Answers shown with their grade stamp, not raw text | — | nice | S | new |

### Agents
| # | Wanted | Why (airport) | P | S | Status |
|---|---|---|---|---|---|
| 1 | **Question log:** agent, tool, term, hits; a "found nothing" list with "add this word". Kept on this machine, terms only (no whole prompts), with an off switch | "TOBT" found nothing = a missing word | must | M | in BACKLOG (privacy decision pending) |
| 2 | "In use, not reviewed" grouped by area, with filter and **Accept this area** | about 2,400 proposed items in one flat list | must | S | partly built |
| 3 | One list of connected agents: name, last seen, proposals and outcomes | Claude Code vs ChatGPT at a glance | should | S | partly built |
| 4 | Activity filtered by agent, person or area, each line linked | plain text today | should | S | new |
| 5 | Proposal outcomes on the page and over MCP | — | should | S | specced (BACKLOG) |

### Review inbox and Notes
| # | Wanted | Why (airport) | P | S | Status |
|---|---|---|---|---|---|
| 1 | **Area review board:** each area and sub-area with proposed / accepted / checked counts, who accepted it and when, what's left | 13 areas, 40–50 hours of reading; today the lights are the only progress signal | must | M | new |
| 2 | Notes per card that go back to the agent; "send these back" as a second import | — | should | M | specced |
| 3 | The reviewer's checklist (airport Part 7's six questions) beside the area, recorded with the accept | — | should | S | new |
| 4 | More in "Look at these first": no owner, no approver, a rule filed under another area | TER-012 sits in `flight-operations.yaml` | should | S | partly built |
| 5 | Find inside a large proposal | BAG-0xx | nice | S | new |

### People
| # | Wanted | Why (airport) | P | S | Status |
|---|---|---|---|---|---|
| 1 | **Area stewards:** an owner and a reviewer per area | who signs off Baggage? | must | M | new (format change) |
| 2 | Review load per person | "Baggage operations manager: 69 guardrails, none accepted" | should | M | partly built |
| 3 | Approvers counted from `requires_approval_from` | all 297 actions name one; People ignores them | should | S | new |
| 4 | "See what they own" grouped, with exact links | metric links open the top of Logic | should | S | partly built |

### History
| # | Wanted | Why (airport) | P | S | Status |
|---|---|---|---|---|---|
| 1 | **History of one definition:** its commits plus its grade events | who changed BAG-001, and who accepted it | must | M | partly built (file history exists; guardrails share files) |
| 2 | Filter by person, agent, area, file, date; page past 100 | — | should | S | new |
| 3 | Compare two points | "what changed in Baggage since it was accepted" | should | M | new |
| 4 | A Review button on import branches | — | should | S | new |
| 5 | MCP `history` tool | — | should | S | specced |
| 6 | Named points ("Baggage reviewed") | — | nice | S | new |

### Data & SQL
| # | Wanted | Why (airport) | P | S | Status |
|---|---|---|---|---|---|
| 1 | Sample rows, labelled as samples | same root as B2 | must | S | partly built |
| 2 | "Query these rows" from an entity, a source or a list row | — | should | S | new |
| 3 | A view's columns set against the entity's fields, mismatches flagged | `ast-assets.csv` has 57 columns | should | M | new |
| 4 | Rows that break a guardrail | SH-0105 / CGO-003 | should | M | specced |
| 5 | Saved queries kept with the space, visible to agents | — | should | M | new |
| 6 | Copy or download results as CSV | — | nice | S | new |

### Files
| # | Wanted | P | S | Status |
|---|---|---|---|---|
| 1 | Per file: what it declares, its warnings, who changed it last, its history | should | S | partly built |
| 2 | Group by sub-folder (`types/baggage/`) | nice | S | new |
| 3 | README, `data/reference` and `data/sample`, read-only | nice | S | new |

### Settings
| # | Wanted | Why (airport) | P | S | Status |
|---|---|---|---|---|---|
| 1 | Export as sheets, whole space or one area | a department lead edits in Excel; the agent re-imports | should | M | partly built (empty template only) |
| 2 | Edit the space's name, description and namespace | YAML only today | should | S | new |
| 3 | Export one area; N-Triples and RDF/XML links | the API already serves both | nice | S | partly built |
| 4 | Archive a space | — | nice | S | new |

### New space
| # | Wanted | Why (airport) | P | S | Status |
|---|---|---|---|---|---|
| 1 | Upload sheets, a schema CSV, Ossie or RDF, landing as a proposal | the airport needed `lorefile import` in a terminal | must | M | partly built (command line only) |
| 2 | Join a shared space by cloning a git address (with the person's own git login) | — | should | M | new |
| 3 | Description, namespace and first areas at creation | — | nice | S | new |

### Footer bar
| # | Wanted | P | S | Status |
|---|---|---|---|---|
| 1 | "Agents read main @635a960 · you see main + your draft (3)" | should | S | partly built |
| 2 | "2 proposals · 1 import waiting", opening History › Branches | should | S | partly built |
| 3 | "3 not pushed · 1 behind" | nice | S | partly built |

---

## 5. Rule clashes, and the version that fits

| Idea | Why it clashes | The version that fits |
|---|---|---|
| Live rows or "test connection" for api, postgres or mcp sources | Lorefile never calls other systems or holds their logins | Table list, the agent's recipe, sample rows |
| Show a source's config | Could leak secrets | Env variable names only, never values |
| "Query these rows" or saved queries on `brs` | Not readable here | Run local files and samples only; offer "copy the query" otherwise |
| Saved action examples with inline records | Puts rows in the ontology | Keys into the sample or reference files, plus the expected verdict |
| Email or Slack notifications | Outbound calls and credentials | A "since you last looked" list, or a local feed people's own tools read |
| Import from a Google Sheets or warehouse URL | Needs a credential | Upload a file or give a local path |
| Question log | Prompts may name passengers | Terms and counts only, kept in `.lorefile/`, with an off switch |
| Pairs across basis | Numbers of different basis are never added | Two columns, no total |

---

## 6. Suggested order

| Batch | What | Size | Why first |
|---|---|---|---|
| 1 | Bugs B1, B2, B4, B5, B6 | S each | Small, and the airport review runs into them on day one |
| 2 | **Decide B3**, then "Checked by", "rules on its inputs it doesn't run", and the coverage view | S + M | Lorefile's promise is "agents check before they act"; today a third of the airport's entity rules are never checked |
| 3 | Sources: what it holds, honest preview, Open in Data & SQL, files loaded; Entities: column map, Used in | M | Your Sources question, done in a way that keeps the rules, for all 72 sources |
| 4 | Area review board, area stewards, "In use, not reviewed" by area | M | Makes the 40–50 hours of airport review something you can track |
| 5 | Words screen, a page per metric, search narrowing and "see all" | S–M | 1,104 words and 202 metrics need somewhere to land |
| Later | Question log (privacy call first), link keys (F5), grades beyond bindings, edit ops, history compare, saved queries, competency questions | M–L | Larger, or need a format decision |

## 7. Decisions only you can make

1. **B3:** should `validate` run an input's own rules automatically, or only the ones an action lists in `checks`? This is airport DECISIONS.md item 14. Recommendation, the same as there: run them automatically, and have `validate` warn about any rule that no action can reach, so "whenever an action touches a Bag" becomes true.
2. **New source fields** (owner, authority, sensitivity, retention): add them to the format?
3. **Area owners:** give areas an owner and a reviewer in the format?
4. **Question log:** keep a local log of agent searches (terms only, off switch)?
