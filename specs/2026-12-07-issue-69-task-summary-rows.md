# Task summary: include the rows the task names (#69)

Status: build spec, written 2026-12-07 against main at a798749 (Lorefile 0.4.3, format 5). Covers issue #69 and its two open questions. Lane R with #70 (both read rows through `DataLayer`), built first. Decisions are recommended defaults for the owner to confirm at the pre-tag reviews.

Examples are made up (Acme Shop on the personal pack, with a Routine row).

## Why

`summary --task` matches the task's words against definitions only: `task::summary(ont, ask, ceiling)` (`src/task.rs:64`) takes no `DataLayer`, the module header says it reads no file, `Item` (`:224-234`) has eight kinds and no row, and `rank` (`:892-1036`) scores names, also-called words, tags and descriptions. A task that names a row by name gets no row. Seen on 0.4.3: a task named a Routine row; the summary used 113 of 150 words, said "Nothing here is named for: upload, today" though "upload" is in the row's name, and the run had to call `where` and then `instances` to find the steps.

What exists: `DataLayer::instances` (`src/data.rs:879-923`) reads inline rows, then csv (`csv_rows`, `:815-876`), then parquet/duckdb with the feature; `DataLayer::find` (`:926-949`) matches a key, then a `name` or `id` field; `DataLayer::is_local` (`:683-698`) says which sources are readable here; masking is `data::mask_rows` for `sensitivity: personal|restricted` fields and `private::hidden_keys`/`strip_hidden` for private fields (`src/private.rs:2247-2305`), and `csv_rows` keeps undeclared columns as strings, so a public view alone does not hide a private field's column (watch-out 1).

Rules kept: rule 10 (private fields and personal values never reach a caller who may not see them: `hidden_keys` then `mask_rows`, exactly as `instances` does); same verdicts (a summary changes no check); the ontology is not the data (rows are shown as what a source holds, never written).

## Before and after

```
# acme-shop · for: "run the restock report"   (113 of 150 words)              (before)
Actions
  run_routine(routine: Routine, reviewed: boolean)   approval: Sam
Nothing here is named for: restock, report.
More: constraints_for(run_routine), describe(run_routine)

# acme-shop · for: "run the restock report"   (131 of 150 words)              (after)
Rows
  Routine restock-report: Restock report · every Monday 8am
    steps: 1. Export low stock. 2. Email the supplier. 3. Log the order.
Actions
  run_routine(routine: Routine, reviewed: boolean)   approval: Sam
    checks: PER-004 (block) A routine that needs review is reviewed first
Left out: 6 entities, 3 actions, every other row.
More: instances(type="Routine", key="restock-report")
```

## 1. The change

- `task::summary` takes the `DataLayer` (callers: `src/cli.rs:1058`, `src/mcp.rs:2102`; the private MCP wrapper at `mcp.rs:1807-1815` passes the public view's layer).
- `Item::Row { entity, key }`, a `Rows` section first (the wireframe's order), its own `Tally` so `Left out` can say "every other row", a hop from a matched entity to its rows at half the entity's score, and tier 1 for a row the task names (with actions).
- **Matching:** for each entity that is readable here (`is_local`), the task's words against the row's key and then a `name`, `title` or `id` field (`DataLayer::find`'s rule plus `title`), whole words, case-insensitive; at most 3 rows per summary (decision 1), then "and N more rows: instances(type=…)".
- **What a row shows:** `Entity key: name · <the next short fields>` on one line, then up to two long fields on their own lines (decision 2), each cut to fit the budget with "…"; `hidden_keys` and `mask_rows` applied first; a field over 200 characters is cut at a word.
- **Budget:** a row counts like any item; under `FULL_WORDS` (compact answers) a row shows its key and name only; `Left out` counts rows; `More:` gains `instances(type, key)` for the first row shown.
- A row that the task names only through a description (no name hit) is not shown (the same rule as definitions: `:1057-1062`).

## 2. Decisions

1. **How many rows?** (Issue question 1.) Chosen: up to 3 that match, best first, then a count and the `instances` call. Alternative: one. Reason: "the three Acme routines" is a real task; thirty rows is a search, which is out of scope.
2. **Which fields first when the budget is small?** (Issue question 2.) Chosen: the key, then the name field, then the entity's declared field order with short fields (under 40 characters) on the first line and up to two long fields below; a per-entity field set is not added (no new key in format 5). Alternative: a `summary_fields:` key. Reason: no format change, and the declared order is the author's order.
3. **Readable rows only.** Inline and csv always; parquet and duckdb when the feature is on, as `instances` reads them; a source an agent reads with its own access never (out of scope in the issue).
4. **Private and personal.** The same door as `instances`: hidden columns stripped, personal values shown as `•••`; a caller with `include_private` sees them as `instances` would. The issue says personal fields "stay out"; showing the mask instead tells the agent the field exists without its value, as every row answer does. Alternative: drop the field from the line. The owner confirms.

## 3. Tests

- `tests/summary_task.rs`: the issue's Routine case (inline rows) shows the row with `steps`; a csv row matched by name; three matches cap with the "and N more" line; a row named only in a description is not shown; the compact form (`--max-words 60`) shows key and name only; `Left out` counts rows; `More:` has the `instances` call; a private field's column and a personal value are hidden/masked for a plain caller and shown with `include_private`; a parquet source without the `duckdb` feature contributes nothing and the summary says so in `Left out`.
- `src/task.rs` unit tests for the matcher and the budget accounting.
- The library's `Space::summary` with a task (`tests/library.rs`) equals the CLI byte for byte.

## 4. Docs

README "What an agent can ask" (`summary --task` reads rows the task names), the library row, CHANGELOG ("Sentences agents read that changed": the new section and `Left out` wording; "Added").

## 5. Build steps

1. The `DataLayer` parameter and the two callers; no behaviour change; tests green.
2. `Item::Row`, matching, the section, tally, budget; tests.
3. Masking through the shared door; private tests.
4. Docs. Then #70 on the same branch.

## 6. Watch out

1. **`csv_rows` keeps undeclared columns** (`data.rs:865-872`); a private field's column must be stripped with `hidden_keys` before any text is built, and the row's text must be built from the masked map, never from the raw row.
2. The task summary runs inside MCP's size ceiling and the word budget; a 500-row csv must not be read whole for one match: match on the key column and the name column while streaming, stop at 3 hits plus a count.
3. `task::summary`'s header says it reads no file; the header, ARCHITECTURE and the module doc change together.

## 7. Out of scope

Full-text search over rows; rows from sources the agent reads with its own access; a per-entity field set.
