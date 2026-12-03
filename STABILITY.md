# Stability

Lorefile is at 0.3. This page says the little every 0.3.x release promises,
and what may still change in one.

**The file format changes only when the first non-zero part of the version
changes**: 0.3 to 0.4, and later 1.0 to 2.0. That is the part semver calls
breaking, so npm `^0.3` and Cargo `0.3` never bring in a new format by
themselves. 0.3.x reads and writes format 4; format 5 comes once, in 0.4.0.

## Promised in every 0.3.x release

- **The file format stays at format 4.** Lorefile 0.3.4 and every later 0.3.x
  release read and write format 4. No 0.3.x release adds a key, a value a key
  may take, a kind of file, or a function to the rule language. The list is
  in `stability/format-4.txt`, generated from the code: every key, every
  closed set of words the code checks a value against, every kind of file,
  and the rule functions and shorthands. A test fails if the code and the
  list differ, and CI fails if a frozen list is edited or removed: it is
  compared with its first frozen copy, a commit on `main` the guard names,
  and with the last release's, and a release tag on a commit `main` doesn't
  have fails the guard instead of being trusted. Three
  values are read as written rather than against a list, and no 0.3.x release
  changes how any of them is read: a field's `type` (with aliases such as
  `int`), a link's `cardinality`, and a source's `kind`. The kinds of source
  Lorefile knows by name (`stability/source-kinds.txt`) are not part of the
  format and may grow, as `website` did in 0.3.6: a source's kind says where
  its rows live, and any MCP server or system can be one. A copy that doesn't
  know a kind keeps the source with W138 ("declared only") and never refuses
  it. A source's own settings are open by design, and
  two places keep a key Lorefile doesn't read with a warning (W165) instead
  of refusing it: beside `divide_by` in a conversion, and in a param.
  Format 5 refuses those keys.
- **An older copy never misreads a newer space.** A copy that can't read a
  space's format refuses it in one sentence (E019) on every path: `validate`
  says it, and every other command, every MCP tool, the web page, every save
  and every import into the space answer with that sentence instead of an
  answer. So does a space whose base (`uses: [{ space: … }]`) says a newer
  format, a `format:` that is no whole number (`5.0`, `"5"`; this copy can't
  tell which format that is), and a Turtle graph that says a newer
  `lorefile:formatVersion`. A
  space says the format it needs, and every save through Lorefile writes the
  number the space needs, saying so in its answer (W118 asks for it after a
  hand edit).
- **A fix that changes what a check answers is announced.** It is in the
  CHANGELOG under "Checks whose answer changes", with its direction (stricter
  or looser), and `lorefile validate` names each check it changes in your
  space; where no such search is possible, the check's own answer says so
  each time it runs. Every announced change is listed in
  `stability/verdict-changes.toml`, and the checks pinned in
  `tests/fixtures/verdicts/` keep their checks and give the same answers in
  every release unless a change there names them. Each pin file keeps a hash
  of its space's files and of the bases it uses, so a space under a pin
  can't change without the pin file changing too.
- **Guardrail ids never change.** Names can.
- **A pack is part of the release that ships it.** A space that says
  `uses: [{ pack: stripe }]` reads the pack inside whichever Lorefile opens
  it, so two copies of different 0.3.x versions can read different rules from
  the same files, and an upgrade can change a space's rules with no file
  changing. A pack's definitions may change in a 0.3.x release; each change is
  in the CHANGELOG, and every shipped pack has a pass, a fail and an unknown
  pinned, so a change to what one of its checks answers is announced like any
  other. A space that must read exactly the same rules pins its Lorefile
  version, or copies the pack into its own files.

## May still change in a 0.3.x release

- MCP tools, their arguments and their answer fields. Every change is in the
  CHANGELOG. `stability/mcp.txt` is the list as it stands, and
  `stability/answers.txt` the fields each tool answers with.
- CLI commands and flags (`stability/cli.txt`).
- The meaning of an E or W code. New codes are added often
  (`stability/codes.txt`); a code is never removed or used for something
  else, and E036 to E038 and W153 to W157 are kept for format 5. "Meaning"
  is what a code says and when: it may say more, or less often, never
  something else.
- The wording of every message and tool description.
- The web page, its `/api/*`, everything under `.lorefile/`, and the layout
  of `trust.yaml` and `people.yaml` (Lorefile writes those two itself).
- The `lorefile:` vocabulary in Turtle and the Lorefile part of an Ossie
  export.

## Format 5, in 0.4.0

Format 5 comes once, in 0.4.0, with `lorefile migrate` to move a space to
it. A 0.3.x copy refuses a format 5 space in one sentence (E019, above).
0.4.0's own page says what 0.4.x promises. A later 1.0 may keep format 5;
nothing here promises what 1.0 contains.

The plan, and why, is in `specs/2026-12-02-format-freeze.md`.
