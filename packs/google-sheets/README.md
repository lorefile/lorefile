# Google Sheets ontology pack

Teams run real things in spreadsheets: a delivery tracker, a decision log, a budget, a list of who agreed what. A Sheets MCP server lets an agent read and append cells. It does not tell the agent which row is the header, that row 14 is a different record after someone sorts the tab, that "1.234" means a different number in a German sheet, that a read leaves trailing empty cells out, that an append can land in the middle of a table with a blank row in it, or that a value starting with `=` becomes a formula. This pack does, for any tab used as a table.

## What it adds on top of the data MCP

- **What makes a tab a table.** SheetsSpreadsheet (locale and time zone), SheetsTab (header row, key column, merged cells, protection), SheetsAppend (the row an agent is about to add, made by the agent).
- **Rules for reading.** One header row names the columns; a record is found by its key, never its row number; merged cells break the table (warn); formatted values follow the sheet's locale (info); the tab is in the file you mean (block). The read-out guard `sheets_read_tab` runs them.
- **Rules for appending.** The row goes to the tab it names and follows its header (block); nothing is written as a formula by accident: append RAW, or the rule blocks values starting with `=`, `+`, `@` or `-` before a letter (block); insert rows, don't overwrite (warn); a protected table refuses most writers (info). The write action `sheets_append_row` runs them.
- **The append as a write-back, two ways.** `sheets_append_values` on a Sheets MCP server (RAW, INSERT_ROWS), and `sheets_append_row_by_hand` (`runs: manual`, `auth: session_only`: only a person signed in, in a browser) when no server can write to the file: the agent prepares the row and a person pastes it as values. One gate for both: the action's `does:` names `sheets_append_values`, and the by-hand path stays in its words, since no field of the row says which path is open. `sheets_read_values` reads a range unformatted, with dates as strings.
- **10 rules, two actions, three functions, a glossary** (spreadsheet, tab, header row, A1 range, serial number date, append, USER_ENTERED).

The pack holds no data and never calls Google. Tool names (`get_values`, `append_values`, `get_spreadsheet`) are placeholders in the Sheets API's shape, with the API path beside each; change `tool:` to your server's names.

## Bind your own entity to a tab

The pack describes tabs; your space describes what is in them. Bind an entity to its tab on the same source, with the tab's key column as its key:

```yaml
type: Decision
description: One decision agreed with a client, as the team logs it.
properties:
  decision_id: { type: string, key: true, description: "Column A" }
  decided_on:  date
  statement:   string
  decided_by:  string
source:
  connection: google_sheets
  tool: get_values
  params: { spreadsheet_id: "<id>", range: "'Decisions'!A1:H", value_render_option: UNFORMATTED_VALUE }
```

A tab nobody can reach yet (the tracker is still being set up) goes on a source of its own with `status: proposed` (or `planned`), so `where_is` says that system doesn't exist yet.

## Load both in Claude Desktop

```json
{
  "mcpServers": {
    "google-sheets": { "command": "...", "args": ["..."] },
    "sheets-ontology": {
      "command": "/absolute/path/to/lorefile",
      "args": ["mcp", "--dir", "/absolute/path/to/packs/google-sheets"]
    }
  }
}
```

Use any Google Sheets MCP server under the name `google-sheets`, or set `server:` in `sources/google_sheets.yaml` to yours.

## Three questions, and what the agent does

**"Log this decision in the tracker."**

```
google-sheets    get_values(spreadsheet_id, "'Decisions'!1:1")       → the header row: decision_id, decided_on, statement, ...
sheets-ontology  validate("sheets_append_row", {tab: {...}, append: {values: [...], matches_header: true,
                 value_input_option: RAW, insert_data_option: INSERT_ROWS}})   → ok GS-020 … GS-024
google-sheets    append_values(..., value_input_option: RAW, insert_data_option: INSERT_ROWS)  → updated_range 'Decisions'!A42:H42
```

**"Add the subject line from this email to the log."** The subject starts with `=HYPERLINK(`. With USER_ENTERED, GS-022 blocks; the agent appends it RAW instead.

**"What's the total in the budget tab?"**

```
sheets-ontology  validate("sheets_read_tab", {spreadsheet: {locale: de_DE, ...}, tab: {...}})   → info GS-004
google-sheets    get_values(..., value_render_option: UNFORMATTED_VALUE)
```

The agent reads numbers, not formatted text, so "1.234,50" is 1234.5.

## Validate

```bash
lorefile validate --dir packs/google-sheets
```

It validates with zero errors and zero warnings.
