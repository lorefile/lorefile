# Spec: a first draft from a warehouse

Written 2026-12-16 for Vinay to decide on. **Status: Decided 2026-12-16 by Vinay: every recommended answer accepted ("accept all"). Not built; ships in 0.4.22.**

**Base:** `main` at `8a27a08` (0.4.20). Item 10 of the next release.

**Builds on:** [My branch](2026-12-15-my-branch.md) (a person's own AI saves to their branch), `learn_file` (a file is learned, never stored), `lorefile import --from-schema` (README, "Bringing a large model in: sheets") and the self-checks W177 to W180.

**In one line:** your AI reads the warehouse's table list with its own login and hands it to Lorefile. Lorefile turns it into entities, fields, keys, joins and one source, as **one** save for you to review. It says which joins the warehouse declares and which it guessed, and it adds to what the space already has.

**Standing rules, unchanged:**
- Lorefile never connects to the warehouse, never holds a login, never receives a row.
- Nothing reaches `main` without a person: Publish, or an Accept.
- Format 5 gets no new key (see "Format" below).
- Lorefile calls no model. The guessing is fixed rules, the same for every AI.

---

## The idea in one picture

```
Acme's BigQuery                    Priya's ChatGPT                         Lorefile
dataset acme_ads                   (its own BigQuery login)                (no login, no rows)

 campaigns   ─┐
 ad_groups    │  INFORMATION_SCHEMA   table names, column names,     learn_schema
 ads          ├──────────────────────▶ types, comments, keys,   ────────────────────▶  6 tables in
 ad_stats_…   │  (and a few COUNTs)    declared foreign keys,                          5 entities, 38 fields,
 accounts     │                        counts. Never a row,                            1 source, 5 joins
 tmp_ads_bak ─┘                        never query text.                               = ONE save on
                                                                                       Priya's branch
                                                                                            │
                                                              Priya reads it, presses Publish once
```

---

## Before and after, on Acme

Acme's space has one entity typed by hand, `Campaign` (4 fields, no binding), and one source, `acme_bigquery` (BigQuery, project `acme-data`, dataset `acme_ads`, `status: proposed`). Priya Shah asks her ChatGPT: "Draft our ads data from BigQuery."

**Before (today).** There are three ways, and each falls short.

```
1. ChatGPT writes YAML itself and sends propose_bundle
     → 5 files of its own invention. It adds a second "Campaigns" entity (W180 says so,
       after the fact). Joins are stated as facts. Another AI would model it another way.

2. Priya exports a CSV and runs  lorefile import --from-schema columns.csv
     → not possible on lorefile.dev (no command line). On a laptop: one entity per table,
       each "One row of acme_ads.ads.", no joins at all, and a second Campaign file.

3. ChatGPT sends 40 propose_patch ops
     → refused past 40 ops in one batch; several saves; joins stated as facts.
```

**After.**

```
ChatGPT   learn_schema  { source: bigquery acme-data.acme_ads, tables: [6 tables …],
                          foreign_keys: [ads.ad_group_id → ad_groups.ad_group_id] }

Lorefile  Nothing saved yet. This would make:
            5 entities   Account, AdGroup, Ad, AdStatsDaily  (new)
                         Campaign  (already here: 3 fields added, nothing changed)
            1 source     acme_bigquery  (already here: used, not copied)
            5 joins      1 declared by BigQuery · 4 guessed from column names
            left out     tmp_ads_bak  (looks like a backup: say if you want it)
          Ask Priya:  1. Which area do these go in?
                      2. tmp_ads_bak is left out. Right?
          Count these first, with your own login (send the counts, never rows):
                      ads.campaign_id → campaigns.campaign_id   (rows, and rows with no match)
                      … 3 more

ChatGPT   (runs 4 COUNT queries in BigQuery, asks Priya the 2 questions)
          learn_schema  { …the same…, checked: [ {ads.campaign_id → campaigns.campaign_id,
                          rows: 48210, unmatched: 0}, … ], answers: { area: "Ads", by: "Priya Shah" } }

Lorefile  Saved to Priya Shah's branch as s-7c1e90ab42 (1 save not published).
          5 joins: 1 declared · 3 counted, all rows match · 1 counted, 312 rows match nothing.
          1 open question for Priya: "312 of 48,210 ad_stats_daily rows name an ad that is
          not in ads. Is that expected?"
```

Priya opens the page:

```
┌ Your branch · 1 save not published ───────────────────────────────  [Publish] ─┐
│ ChatGPT for Priya Shah · Draft from BigQuery acme_ads                           │
│ +4 entities · +38 fields · +5 links · 0 errors · 4 warnings                     │
│                                                                                 │
│ Ads   4 new entities · Campaign: 3 fields added                    [Open]       │
│                                                                                 │
│ JOINS                                                                           │
│  Ad → AdGroup              declared in BigQuery (not enforced there)            │
│  Ad → Campaign             counted: all 48,210 rows match                       │
│  AdGroup → Campaign        counted: all 6,104 rows match                        │
│  Campaign → Account        counted: all 1,840 rows match                        │
│  AdStatsDaily → Ad         NOT CHECKED · 312 of 48,210 rows match nothing   (?) │
│                                                                                 │
│ LOOK AT THESE FIRST                                                             │
│  · 4 descriptions were written by ChatGPT, not taken from BigQuery              │
│  · customer_email is marked personal (a guess from its name)                    │
│ [Accept all and publish]   [Take one out]                                       │
└─────────────────────────────────────────────────────────────────────────────────┘
```

One chat, one save, one Publish. The same answer from Claude or ChatGPT, because Lorefile does the drafting.

---

## What is true today

Checked on `main` at `8a27a08`:

| Question | Today |
|---|---|
| Is there a draft from a column list? | Yes, on the command line only: `lorefile import --from-schema columns.csv` (`sheets::schema_book`, `src/sheets.rs`). It reads `table, column, type, is_key, comment`, makes one entity per table bound to it, singular names (`entity_name`), types (`sql_type`). |
| Does it make joins? | No. `schema_book` writes no row to the `links` sheet. It has no input for foreign keys. |
| Does it add to an entity the space has? | No. The sheets importer writes an entity's file whole (`Ctx::single`): the same file is replaced when it holds only that entity, else "left for a person". A field row for an entity not in the sheet is an error. A table named like an entity already there gets a second file. |
| Can an AI reach it? | No. No MCP tool reads sheets or a column list. lorefile.dev has no command line. |
| What can an AI send instead? | `propose_bundle`: up to 500 files and 5 MB, each file's full YAML written by the AI (`bundle::MAX_FILES`, `MAX_BYTES`, `Server::propose_bundle`). Or `propose_patch`: at most 40 ops in one batch (`patch::plan_many_over`). |
| What does `learn_file` do? | One file becomes one entity, by fixed rules, as patch ops (`learn::draft`, `learn::plan`), so files are edited in place and nothing already there is lost. At most 200 columns, 5 example values per column, never stored (`MAX_COLUMNS`, `MAX_EXAMPLES`). It takes `row_count` and each column's `distinct` and `empty` counts already. Without `answers` it saves nothing and returns questions. |
| Where does a person's AI save? | To their branch, one commit per save (`Server::save_mine`, 0.4.20). Other callers: one suggestion on `imports/<id>` (`bundle::queue_within`). |
| What catches a duplicate? | W180, after the fact (`self_check::twice_over`): a new entity with the same name, or a name that holds the other's words plus two shared fields; and a second link between two entities a link already joins. |
| How is "not sure" written? | A decision with `status: open` on the thing (a link takes `decided:`). It shows under To settle and in Needs you (`needs.rs`, group `open_questions`). W177 says so when a later decision sits beside it unanswered. |
| A source nobody confirmed? | `status: proposed` on the source; `where_is` then says the system doesn't exist yet. |

---

## Part 1 · How the AI hands it over

### The review of the four ways

| Way | Verdict |
|---|---|
| Extend `propose_bundle` | **No.** The AI writes every line of YAML. That is modelling by prompt: each AI does it differently, none marks a guessed join, and 5 MB of YAML through a chat model is slow and costly. It stays as the escape hatch. |
| Extend `learn_file` | **No.** Its contract is one file, one entity, one number ("which number counts?"), from a file a person hands over. A warehouse is many tables, joins and a real source. Folding both into one tool makes its description longer and its "no number without the user's word" rule muddy. |
| Extend `import --from-schema` only | **Not enough.** It can't be reached from a chat or on lorefile.dev. |
| **A new tool, `learn_schema`** | **Yes.** It is `learn_file`'s sibling: the same two-step shape, the same "never rows", one engine. The command line gets the same engine (Part 6). |

### The tool

`learn_schema`, marked `[experimental]` as `learn_run` is. One tool, two steps, like `learn_file`: without `answers` nothing is saved and the plan and questions come back; with `answers` it is saved.

```json
{
  "source": { "kind": "bigquery", "project": "acme-data", "dataset": "acme_ads" },
  "tables": [
    { "name": "ads", "comment": "One row per ad.", "rows": 48210,
      "columns": [
        { "name": "ad_id",       "type": "STRING", "key": true },
        { "name": "campaign_id", "type": "STRING", "comment": "" , "description": "The campaign the ad runs in." },
        { "name": "status",      "type": "STRING", "distinct": 3, "values": ["ACTIVE", "PAUSED", "REMOVED"] }
      ] }
  ],
  "foreign_keys": [ { "from": "ads.ad_group_id", "to": "ad_groups.ad_group_id" } ],
  "joins_seen":   [ { "left": "ad_stats_daily.ad_id", "right": "ads.ad_id", "queries": 212 } ],
  "checked":      [ { "from": "ads.campaign_id", "to": "campaigns.campaign_id", "rows": 48210, "unmatched": 0 } ],
  "answers":      { "area": "Ads", "by": "Priya Shah", "tables": { "tmp_ads_bak": { "skip": true } } }
}
```

- `comment` is the warehouse's own words, kept as written. `description` is the AI's reading, used only where there is no comment. The review says how many of each.
- `foreign_keys` is what the warehouse declares (BigQuery: `TABLE_CONSTRAINTS`, `KEY_COLUMN_USAGE`, `CONSTRAINT_COLUMN_USAGE`).
- `joins_seen` is from query history (BigQuery: `INFORMATION_SCHEMA.JOBS`): the two columns and how many queries joined them. **Counts only.** There is no field for query text, because query text holds customer values.
- `checked` is the AI's own count of one join: how many rows, how many match nothing.
- An unknown key is refused by name. A key or value that looks like a credential is refused (`sheets::secret_column`, `secret_value`, as the sources sheet does).

The first answer (no `answers`): `would_make` (entities new and extended, the source, joins with how each is known), `left_out`, `questions`, `count_first` (the joins to count, as pairs of columns in words), `notes`, and `saved: false`.

### Where the save goes

| Caller | Where |
|---|---|
| A person's own AI (My branch applies) | **One save, one commit**, on that person's branch, through `save_mine`. |
| Any other caller | **One suggestion** on its own `imports/<id>` branch, through `bundle::queue_within`. It opens on the big-import summary. |
| A caller who may not see private definitions | Matched only against what it is shown, as `learn_file_hidden` does. A plan that would touch a private definition is refused. |

The same input sent twice saves nothing the second time ("9 things the space already has were left alone"), as sheets do today. `replaces` works as for every save.

---

## Part 2 · What Lorefile drafts, by fixed rules

| From | Lorefile makes |
|---|---|
| The source | One source, or the one already there (Part 4). New: `kind`, `project`, `dataset`, and the words "Agents query it with their own access." |
| A table | One entity, named as `entity_name` does today (`ad_groups` → `AdGroup`), bound to the table. Its description is the comment, else the AI's, else nothing (W101 then asks). |
| A view | An entity too; `notes` says it is a view. |
| A column | One field, typed as `sql_type` does today. `comment`, else the AI's `description`. A name that isn't a plain field name gets `column:`. |
| `key: true` | The entity's key. Several: a composite key. None: no key, and the question "which column names one row of ads?" |
| A STRUCT or ARRAY column | One `json` field. Its inner paths are not made into fields; `notes` says so. |
| Tables `events_20261201`, `events_20261202`, … with the same columns | One entity bound to `events_*`; `notes` says "31 daily tables read as one". |
| Two tables with the same columns (`ads_eu`, `ads_us`) | Two entities, and the question "one thing or two?" |
| Names like `tmp_`, `_bak`, `_backup`, `_old`, `_test`, `_staging` | Left out, said in `left_out`, with how to bring them in. |
| A column's few `values` | An `enum` field with those values, under the rule in decision 5. Otherwise the values are used to check the type and then dropped. |
| A column named like personal data (`email`, `phone`, `birth`, `ssn`, `address`, `ip`) | `sensitivity: personal` on the field, said as a guess (decision 6). |

Everything is graded "proposed", as every import is.

**What it never makes:** a metric, a guardrail, an action, a word. A metric is a number someone stands behind (`learn_file`'s rule: no number without the user saying so). A draft from table names can't know that.

---

## Part 3 · Joins: declared, counted, guessed

### Where a join comes from

| How it is known | The rule | What the link says |
|---|---|---|
| **Declared** | It is in `foreign_keys`. | "Declared in BigQuery as a foreign key. BigQuery does not enforce it." No open question. |
| **Counted, clean** | It is in `checked` with `unmatched: 0` and `rows` above 0. | "Counted by ChatGPT for Priya Shah on 2026-12-16: all 48,210 rows match." No open question. |
| **Counted, not clean** | In `checked`, with `unmatched` above 0. | The link is kept, **not checked**, with the open question below. |
| **Seen in queries** | In `joins_seen` with 3 queries or more, and one side is its table's key. | **Not checked.** "Joined this way in 212 queries." |
| **Guessed from names** | A column that is not its table's key, with the same name and type as exactly one other table's single key (`ads.campaign_id` and `campaigns.campaign_id`); or `<thing>_id` where exactly one table is that thing and its key is `id`. | **Not checked.** "Guessed: the column has the same name and type as Campaign's key." |

Two candidates for one column: no link, and `notes` says "left for a person". A join over several columns: the link is made without `via` and its description names the columns.

Each link is `many-to-one`, from the table that holds the column, `via` that column, named after the entity it points at (`Ad.campaign`).

### How "not checked" is written (no new key)

A link that is not checked carries **one open question**, in the keys format 5 already has:

```yaml
# types/ads/ad_stats_daily.yaml (part)
relationships:
  ad:
    to: Ad
    cardinality: many-to-one
    via: ad_id
    description: Each daily row is for one ad; ad_id holds the ad's key.
    decided:
      - by: Priya Shah                 # who is asked
        at: 2026-12-16
        status: open
        source: { kind: schema, ref: "acme-data.acme_ads" }
        statement: 312 of 48,210 ad_stats_daily rows name an ad that is not in ads. Is that expected?
```

- `status: open` is the mark. It is the format's own word for "asked and not settled".
- `source.kind: schema` is one new word in the list of source kinds Lorefile knows by name (`stability/decision-source-kinds.txt`). That list is not part of the format and may grow in a 0.4.x release; an older Lorefile keeps the word and says W139.
- `by` is the person the AI acts for (My branch knows), else the area's owner, else `answers.by`, which is then required.
- The statement is always a question a person can answer. This fits item 2 of this release (Needs you holds only real questions).

**What reads the mark:**
- `describe` of the entity or the link, and `where_is` when its recipe uses the link, add `unverified: "guessed from column names; no row was counted"` (worked out from the open question, never stored).
- The page: a "Not checked" chip on the link in the entity's Links tab and a dashed line in the Graph.
- Needs you: these questions sit in one row, "4 joins nobody has checked in acme_ads", that opens the list, so ten guesses are not ten items.

**How it is settled:** as any open question is today. Priya answers on the page (Yes: the question closes; No: the link is retired). Or her AI counts it later and saves a decision with the counts; W177 already tells it to say that the decision answers the question.

### Before / after

Before: an AI writes `Ad → Campaign` into a bundle as a fact. Next month another AI joins on it and reports spend for ads whose campaign was deleted, and nobody knows the join was a guess. After: the link says "Not checked", every AI that reads it hears so, and Priya has one question to answer.

---

## Part 4 · It adds to what is there

`learn_schema` plans patch ops (`add_source`, `add_type`, `add_property`, `set_source`, `add_relationship`, `add_decision`), as `learn_file` does, so a file already there is edited in place: its comments, descriptions, decisions and owners stay. The 40-op limit is the agent's; the tool's own plan goes through the same planner without it.

| The space has | Lorefile does |
|---|---|
| A source of the same kind, project and dataset (or the same connection name) | Uses it. Never a second one. If it says `status: proposed`, a note: "acme_bigquery is marked proposed, and your AI has just read it. Ask Priya whether it is live." Its status is not changed. |
| An entity bound to this table | It is that entity. Missing fields are added. Nothing else changes. |
| An entity with the same name and no binding (`Campaign`) | The question "campaigns looks like Campaign, already here. The same thing?" Yes (the default the plan shows): fields added, the binding added. No: `answers.tables.campaigns.entity: "AdCampaign"`. |
| A field with another type (`budget: string`, the warehouse says NUMERIC) | Left as it is. `notes`: "Campaign.budget is text here and NUMERIC in BigQuery: left for a person." |
| Another key | Left as it is, noted. |
| The entity reads its rows from another source | No binding added. `notes`: "Campaign reads crm.campaigns. If acme_ads.campaigns is a copy, say so (`copies:`)." |
| A link between the two entities already | No second link (W180's rule, applied before the save, not after). |
| A field the warehouse no longer has | Left as it is, noted: "Ad.old_score is not in ads any more." |

W180 still runs on the result, as on every save. With this matching it should have nothing to say; a test proves it.

---

## Part 5 · Size limits

| Limit | Value | Why |
|---|---|---|
| Tables in one call | 100 | One save a person can read. Past it: "send one dataset, or one name prefix, at a time", with the prefixes found. |
| Columns in one table | 200 | `learn::MAX_COLUMNS`. |
| Columns in one call | 3,000 | Keeps the request under 1 MB and the review under about 3,000 changes. |
| A comment or description | 600 characters, cut with a note | As a caveat is. |
| `values` per column | 12, each at most 60 characters | An enum, not a data sample. |
| `foreign_keys`, `joins_seen`, `checked` | 500 each | |
| The request | the server's bundle limit (5 MB, or `--max-upload-mb`) | One rule for every large save. |

A call over a limit is refused in words before anything is planned, and nothing is saved.

---

## Part 6 · The command line, the guidance and one check

**Command line.** `lorefile import --from-schema acme_ads.json` reads the same JSON as the tool and runs the same engine, with `--by` and `--reason`. A `.csv` keeps today's behaviour, unchanged. This is also how the tests drive the engine.

**Guidance.** One sentence in the MCP server instructions and in `summary`'s "how to save": "To draft from a database or a warehouse, read its table list with your own login and call `learn_schema`. Never send rows or query text."

**A check, so any AI does it right alone** (the next free W-code when built; W186 here). When an agent's save adds a link with `via` between two entities bound to one database source (bigquery, snowflake, postgres, mysql, redshift, databricks), and the link has no decision and its description doesn't say how the join is known:

> W186: link `Ad.campaign` joins two tables of acme_bigquery and nothing says how the join is known. Fix: say it in the description (declared in the warehouse, or counted: N rows, M unmatched), or add an open question on the link, or send the tables with `learn_schema`.

It is a self-check on what the save adds (`self_check::of_change`, beside W177 to W180), heard by the agent when it saves, never raised on what the space already had.

---

## NVIDIA Auto Ontology: what to copy and what not

Read from github.com/NVIDIA/auto-ontology (Apache-2.0) on 2026-12-16.

| What it does | Lorefile |
|---|---|
| Reads the catalog: tables, columns, keys, views | **Copy**, through the person's AI. |
| Uses declared keys as they are | **Copy.** Say that BigQuery doesn't enforce them. |
| A model proposes foreign keys; a link is kept "only when the data confirms it" | **Copy the idea, change who does it.** Lorefile guesses by fixed rules. The AI counts with its own login and sends counts. A link not counted is kept and marked, because a draft with no joins is what `--from-schema` gives today. |
| Profiles and samples row values, and stores them | **Don't copy.** Counts only. A few values of a status column become an enum, under decision 5. |
| Writes column descriptions with a model | **Don't copy inside Lorefile.** The person's AI writes them, and the review says which words are the warehouse's and which are the AI's. |
| Terms with synonyms, each mapped to its columns | Already here: entities, fields, `column:`, also-called words. Synonyms on fields are item 12. Not made from a table list. |
| Groups copies of one schema into a family | **Copy, small:** daily tables become one entity; twins become a question. |
| Suggests metrics as SQL from query history | **Not now.** A number needs a person. It belongs with item 11 (learning from usage). |
| Tags personal data by looking at values | **By name only**, said as a guess. |
| Embeddings in pgvector, Postgres storage, `ask_question` that runs SQL | **Never.** Plain files; the AI runs the query. |
| `check_answerable` | Item 9. |

---

## Lorefile's rules kept

- **Keeper, not executor.** Lorefile opens no connection and holds no login. It receives names, types, comments and counts. It has no field for a row or for query text, and refuses unknown keys.
- **People decide.** The draft is one save on a person's branch or one suggestion. Everything is graded "proposed". No token publishes it.
- **Format 5.** No new key. "Not checked" is an entry encoded in existing keys (`decided:` with `status: open`), as "Not a person" lives in `people.yaml`. A preview switch was the other way; it is not needed, and a preview would make every older copy refuse the space (E036). The one new word, `schema`, is in a list the format doesn't own.
- **Made-up names only** in docs, examples and tests: Acme, `acme_ads`, Priya Shah.
- **Fixed in Lorefile, not in prompts.** The drafting is Lorefile's, and W186 catches the AI that goes around it.

---

## Decisions for Vinay

| # | Decision | Recommendation |
|---|---|---|
| 1 | How the AI hands the tables over | **A new tool, `learn_schema`**, experimental. Not a longer `learn_file` or `propose_bundle`. |
| 2 | One tool with two steps, or a read-only `match_schema` plus `learn_schema` | **One tool.** The tool list is already 31 tools long. The cost: ChatGPT may ask "allow?" for the first, dry step too. |
| 3 | A guessed join: keep it marked, or leave it out until counted (NVIDIA's way) | **Keep it, marked "Not checked"**, with one open question. The first answer tells the AI to count first, so few stay guessed. |
| 4 | How "Not checked" is written | **An open question on the link** (`status: open`, `source.kind: schema`). No new key, no preview. |
| 5 | May a few values of a column be stored as an enum's values? | **Yes, narrowly:** at most 12 values, each 60 characters at most, the column's `distinct` equals the number sent, and none looks like an email, a number, a date or a secret. `learn_file` stays as it is (never stores a value). |
| 6 | Mark personal columns by name? | **Yes**, `sensitivity: personal`, said as a guess in "Look at these first". Needs `add_property` to take `sensitivity`. |
| 7 | Accept the AI's counts (`checked`) as proof? | **Yes, as the AI's word**, written in the link's description with who counted and when. It is still graded "proposed" and a person reviews it. |
| 8 | Query history | **Counts of joins only** (`joins_seen`). No query text, ever. Suggested metrics wait for item 11. |
| 9 | Limits | **100 tables, 3,000 columns** a call; past that, one prefix at a time. |
| 10 | The command line | **Yes:** `--from-schema file.json` runs the same engine. CSV unchanged. |
| 11 | The new check W186 (a join nothing vouches for) | **Yes.** |
| 12 | Page work now or later | **Phase A now** (tool, engine, check, `unverified` in answers; the open questions already show in Needs you). **Phase B** (the chip, the dashed line, the one grouped row in Needs you, the Joins block on the review) right after, in the same release if the Build-pages work (item 1) lands first, since it touches the same Links tab. |

---

## Build steps

**Phase A (the engine and the tool)**
1. `src/warehouse.rs`: parse and limits; `draft` (tables to entities and fields, reusing `sheets::entity_name` and `sql_type`, made `pub(crate)`); daily tables, twins, left-out names.
2. Matching (Part 4): source, entity by binding, entity by name, fields, links.
3. Joins (Part 3): declared, counted, seen, guessed; the open question.
4. `plan`: patch ops through the planner without the 40-op limit (`patch::plan_many_over` gets an inner entry the MCP `ops` path doesn't use). `add_property` takes `sensitivity`.
5. MCP: `learn_schema` in `tool_list`, its annotations, the two steps, `save_mine` or `bundle::queue_within`, the hidden-caller path, `replaces`. The card (`card.rs`) gets its line.
6. `unverified` in `describe` and `where_is`; `schema` in `stability/decision-source-kinds.txt` (blessed by `cargo test surface`).
7. W186 in `self_check.rs`; its line in `review.rs` and the README's code table.
8. CLI: `--from-schema` with a `.json`.
9. Guidance line; README (a new part under "Bringing a large model in"), CHANGELOG.

**Phase B (the page)**
10. Links tab: "Not checked" chip. Graph: dashed line.
11. Needs you: one grouped row for open questions whose source is `schema`, per source.
12. The review summary and the Publish screen: the Joins block and two "Look at these first" lines.

**The app:** no change expected. Step 5 includes checking that lorefile-app lists the library's tools as given and that its request limit lets a 1 MB call through.

## Tests that prove it

- Acme's six tables in: 4 new entities, Campaign extended by 3 fields with its description, decisions and comments untouched, one source, 5 links. Golden files.
- The same call twice: the second saves nothing.
- Each join kind: declared (no question), counted clean (no question, counts in the description), counted with orphans, seen, guessed (one open question each, `by` set, statement ends with "?").
- Two candidate tables for one column: no link, one note.
- W180 says nothing about the result. A bundle that adds a bare join gets W186; the same link with "counted: …" in its description doesn't.
- Without `answers`: nothing on disk, no branch, no proposal.
- A person's AI: one commit on their branch. An agent token: one proposal on `imports/<id>`.
- Refused: 101 tables; a 201-column table; a key named `sql` or `query`; a value shaped like a token; a private entity for a hidden caller.
- Enum rule: 3 clean values kept; 3 emails dropped; `distinct` 40 with 12 sent dropped.
- `describe` and `where_is` say `unverified` while the question is open and stop when it is settled.
- An older binary reads the saved space: W139 for `schema`, nothing refused.
- Format guard (`tests/format_guard.rs`) unchanged: no new key.

## Size

**L, about 9 days.** Phase A: M, 6 days (engine 2.5, tool and saves 1.5, check and answers 1, CLI and docs 1). Phase B: S to M, 3 days.

## Risks

- **A wrong guess gets published.** The mark stays on the link until a person answers, and every AI that reads the link hears it. Strict rules (one candidate, same type) keep guesses few.
- **The AI makes up counts.** Lorefile can't check them. They are written as the AI's word with its name and the day, and stay "proposed".
- **Personal data in `values` or comments.** The enum rule drops emails and numbers; comments are the warehouse owner's own words. The tool's description tells the AI not to send values of columns about people.
- **Needs you fills up.** One grouped row per source, and counted joins ask nothing.
- **A 100-table save is a lot to read.** The big-import summary already cuts it by area; the first answer suggests prefixes.
- **The tool list grows** (31 to 32). `--tools core` is unchanged.
- **Clash with item 1** (Build pages): both touch the entity's Links tab. Phase B waits for it.
- **Clash with item 2** (only real questions in Needs you): the statements are written as questions; the two specs should share one test.

## Left out

- Snowflake, Postgres and Databricks wording. The tool takes any `kind`; the README example and the "not enforced" sentence are BigQuery's. Other kinds get a neutral sentence.
- Suggested metrics from query history (item 11).
- Fields inside STRUCT and ARRAY columns.
- Watching the warehouse for changes. Running `learn_schema` again adds what is new and notes what is gone.
- Any connection from Lorefile to a warehouse. Not now, not later.
