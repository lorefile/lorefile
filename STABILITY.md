# Stability

Lorefile is at 0.x. This page says the little that is promised before 1.0,
and what will be promised from 1.0.

## Promised until 1.0

- **The file format stays at format 4.** Lorefile 0.3.4 and every later 0.x
  release read and write format 4. No 0.x release adds a key, a value a key
  may take, a kind of file, or a function to the rule language. The full
  list is in `stability/format-4.txt`, generated from the code; a test fails
  if the code and the list differ, and CI fails if a released list is edited.
- **An older copy never misreads a newer space.** A copy that can't read a
  space's format refuses it in one sentence (E019). A space says the format
  it needs, and every save through Lorefile writes the number the space
  needs (W118 asks for it after a hand edit).
- **A fix that changes what a check answers is announced.** It is in the
  CHANGELOG under "Checks whose answer changes", with its direction (stricter
  or looser), and `lorefile validate` names each check it changes in your
  space; where no such search is possible, the check's own answer says so
  each time it runs. Every announced change is listed in
  `stability/verdict-changes.toml`, and the checks pinned in
  `tests/fixtures/verdicts/` must give the same answers in every release
  unless a change there names them.
- **Guardrail ids never change.** Names can.

## May still change before 1.0

- MCP tools, their arguments and their answer fields. Every change is in the
  CHANGELOG. `stability/mcp.txt` is the list as it stands, and
  `stability/answers.txt` the fields each tool answers with.
- CLI commands and flags (`stability/cli.txt`).
- The meaning of an E or W code. New codes are added often
  (`stability/codes.txt`); a code is never removed or used for something
  else, and E036 to E038 and W153 to W157 are kept for format 5.
- The wording of every message and tool description.
- The web page, its `/api/*`, everything under `.lorefile/`, and the layout
  of `trust.yaml` and `people.yaml` (Lorefile writes those two itself).
- The `lorefile:` vocabulary in Turtle and the Lorefile part of an Ossie
  export.

## What 1.0 will bring

Format 5, once, with `lorefile migrate` to move a space to it. Every 1.x
release stays on format 5. This page then lists what is stable,
experimental and internal.

The plan, and why, is in `specs/2026-12-02-format-freeze.md`.
