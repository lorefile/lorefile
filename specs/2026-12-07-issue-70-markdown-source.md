# A folder of Markdown notes as a read-only data source (`kind: markdown`) (#70)

Status: build spec, written 2026-12-07 against main at a798749 (Lorefile 0.4.3, format 5). Covers issue #70 and its two open questions. Lane R with #69, built second. Decisions are recommended defaults for the owner to confirm at the pre-tag reviews.

Examples are made up (Sam keeps one note per client).

## Why

Many people keep records as Markdown notes with front matter in a folder a notes app opens. Lorefile reads rows from `csv` (and `parquet`/`duckdb` with the feature) only (`sources::readable_kind`, `src/sources.rs:371-374`); `KNOWN_KINDS` (`:622-630`, 59 kinds) has no Markdown kind. Sam's `Client` entity cannot read the clients folder; the rows must be copied into a CSV or written again in YAML.

What exists and what the rules say: source kinds are *not* part of the frozen format (STABILITY.md rule 1: `stability/source-kinds.txt` may grow in 0.4.x; a copy that does not know a kind keeps it with W138 and never refuses it), so `kind: markdown` needs no preview. A source's settings beyond the format keys live in `config` (the website kind's `url`, `pages`, `notes` are the precedent); `SourceDef.path` exists; the entity's binding is `TypeDef.source: TypeSource { connection, table, key, columns, … }`; csv files are fenced inside the space or a `--data-dir` folder (`sources::fence`, W132); `markdown::parse_note` already parses front matter (`src/markdown.rs:780`) and its module header says a note without a `lorefile:` map is "the person's own, and Lorefile never reads it", a stance this issue narrows to "unless a source names its folder".

Rules kept: the ontology is not the data (notes are rows, read in place, never written, never copied); rule 10 (`private:` and `sensitivity:` apply to these rows through the same door as csv rows); rule 1 (a new source kind is allowed; no new key); same verdicts for every existing space (none has a markdown source).

## Before and after

```yaml
# sources/client_notes.yaml
connection: client_notes
kind: markdown
path: notes/Clients            # inside the space, or a --data-dir folder
glob: "*.md"                   # kept in config, like a website source's settings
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

$ lorefile instances Client --limit 2
client     status  rate  next_invoice  (from client_notes)
acme-shop  active  90    2027-01-01
blue-cafe  paused  75    -
```

Before: `instances Client` has no rows. After: each note is a row; `where_is Client` says `kind: markdown, readable here, 12 rows (2 notes skipped: no front matter)`; a check on a client's status reads the note.

## 1. The change

- `markdown` joins `KNOWN_KINDS` and `stability/source-kinds.txt`; `readable_kind` and `DataLayer::is_local` say yes for it.
- Settings: `path` (the folder; relative to the space, or inside a `--data-dir` folder; fenced like csv), `glob` in `config` (default `*.md`, one level, no `**` in this release; the binding's `table`, when given, is the glob for that one entity and wins, so two entities can read two subsets of one folder), `key_from: filename` in `config` for the stem as key, `encoding` not needed (UTF-8; a note that is not UTF-8 is skipped with a count).
- `markdown_rows(def, binding)` in `src/data.rs` beside `csv_rows`: for each file matching the glob, parse the front matter with `markdown::parse_note`'s reader (YAML between the first two `---` lines, at most `FRONT_MATTER_LINES`); the front-matter keys are the columns, mapped to fields through `binding.columns` (default: the field's name, case-insensitive, as csv does), coerced by field type with `filter:` and `convert:` applied; the key is the field `key:` names, or the file's stem when the source's `config` says `key_from: filename` (`key:` keeps its stable meaning, a field name, so a front-matter key called `file` stays reachable); the body is ignored (out of scope); rows are sorted by file name so answers are stable.
- A note without front matter, with front matter that is not a map, or with a duplicate key is **skipped and counted** (decision 1): `where_is` and `instances` say "N notes skipped: no front matter / not a map / duplicate key", and W167 lists the first three file names in `validate` (a new code, registered in `stability/codes.txt`).
- `private:` on the source or the entity, `sensitivity:` on fields, `hidden_keys` and `mask_rows` apply as for csv rows; the `table` is the glob, shown in `where_is` as "notes/Clients/*.md".
- Lorefile never writes to the folder; `set_row` on an entity bound to a markdown source is refused: "rows from notes are read in place; edit the note".

## 2. Decisions

1. **A note with no or bad front matter: skip with a warning, or stop?** (Issue question 1.) Chosen: skip and count, with W167 naming the first three. Alternative: an error. Reason: a notes folder always has a README or a scratch note; one stray file must not take every client offline. A check that needs a skipped note's row answers unknown for it, as a missing csv row does.
2. **Is `notes` a second word for `markdown`?** (Issue question 2.) Chosen: no; `notes` is already a setting on website sources and the kind should name the file format. Reason: one word, one meaning.
3. **The key.** Chosen: a front-matter key named by `key:`, or the file's stem with `key_from: filename` in `config`. Reason: both appear in real vaults, the stem is what a wiki link uses, and `key:` stays a field name as everywhere else.
4. **The body.** Out of scope, as the issue says; a later `body_field: notes` setting could expose it without a format change (a `config` key).

## 3. Tests

- `tests/sources.rs` (or a new `tests/markdown_source.rs`): the issue's two notes → two rows with typed values; `key_from: filename` uses the stem; a binding `table` narrows the source's `glob`; a README without front matter is skipped and counted in `where_is` and W167; a `--data-dir` folder works and a path outside the fence is W132; `filter:`/`convert:` apply; a private field's column is hidden and a personal value masked for a plain caller; a check reading `status` passes/fails from the note; `set_row` is refused with the sentence; `stability/source-kinds.txt` gains `markdown`; an older Lorefile reading the space gives W138 and keeps the source (the format-guard fixture test pattern).
- `tests/markdown.rs` (the notes *view*) unchanged: a folder that is both a source and an export target is refused by the export ("that folder is a source of this space").

## 4. Docs

README sources section (a `markdown` entry with the two YAML blocks), "What an agent can ask" (`instances` from notes), the W167 row, `src/markdown.rs` module header (the narrowed stance), CHANGELOG ("Added", a new source kind; "Validation codes": W167).

## 5. Build steps (after #69 on the lane R branch)

1. The kind, `source-kinds.txt`, `readable_kind`, `is_local`; `markdown_rows`; `where_is`; tests.
2. Skips, counts, W167; masking tests; the `set_row` refusal; the export refusal.
3. Docs.

## 6. Watch out

1. `csv_rows` keeps undeclared columns as strings; `markdown_rows` must do the same for parity, and both must go through `hidden_keys` before any answer (see #69's watch-out 1).
2. Front matter is YAML: a value like `2027-01-01` parses as a date, `90` as a number; coerce by the field's declared type as csv does, never by YAML's guess.
3. The notes view (#41/#59) writes `.md` files with a `lorefile:` map into an export folder; a markdown *source* folder must never be an export target, or the export would overwrite rows.
4. File names with spaces and unicode are keys with `key_from: filename`; keep them as written, no slugging.

## 7. Out of scope

Writing to notes (#41, #59 are the ontology side); the body as a field; `[[links]]` and tags; a `**` glob.
