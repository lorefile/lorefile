# Stability (Lorefile 1.x)

Three levels:

- **Stable**: not removed, not renamed, and its meaning does not change,
  until Lorefile 2.0. Things may be added beside it.
- **Experimental**: may change or go in any 1.x release. The CHANGELOG says
  when.
- **Internal**: not for building on. No notice is given.

## The rules

1. **The file format is format 5 in every 1.x release.** No 1.x release adds
   a key, a value, a kind of file or a rule function, except as a preview
   (rule 4) or under `extra:` (rule 5). `stability/format-5.txt` is the full
   list, generated from the code; a test fails if the two differ, and CI
   fails if a released list is edited. Format 4 is still written down in
   `stability/format-4.txt`.
2. **Same space, same verdict.** An unchanged space, asked the same check
   with the same rows, gives the same verdict in every 1.x release. A fix
   that has to break this is listed in the CHANGELOG under "Checks whose
   answer changes", with its direction (stricter, looser, or neither: a key
   that reads differently), and `lorefile validate` names each place it
   changes in your space (W156) until you say you have seen it
   (`lorefile validate --seen`, the page's "Seen" button, or
   `checked_with:` in `ontology.yaml`). Every announced change is in
   `stability/verdict-changes.toml`, and the checks pinned in
   `tests/fixtures/verdicts/` give the same answers in every release unless
   a change there names them.
3. **An older copy never misreads.** It refuses in one sentence: E019 for a
   newer format, E036 for a preview it doesn't have. Lorefile 0.3.x refuses
   a format 5 space with E019 on every path.
4. **A preview is opt-in and may change.** A space turns one on by name in
   `preview:` (`lorefile preview on <name>`; only a person does). A preview
   may change shape, or be withdrawn, in any 1.x release. A copy that can't
   read the shape a space uses refuses the space; it never guesses. Shipped
   packs never use one. 1.0 ships none; `stability/previews.txt` lists them.
5. **`extra:` is never read by a check.** Lorefile keeps it, shows it and
   exports it. Nothing under it changes a verdict, a mask, a grade or what a
   check runs.
6. **Stable things leave only at 2.0**, and the last 1.x release before 2.0
   warns about each one a space or a caller still uses.
7. **Answers grow.** A stable answer field is never removed and never
   changes type. New fields may appear in any release: ignore the ones you
   don't know. Where a field takes one of a fixed set of words, the set is
   listed below and does not grow in 1.x.
8. **A format 4 space keeps its verdicts.** 1.x reads a space in an older
   format through `lorefile migrate`'s steps in memory and checks it exactly
   as 0.3.x did. It never saves to it (W157) until a person runs
   `lorefile migrate`, which moves it as one commit. The changes that come
   with format 5 apply only once a space is format 5 on disk.
9. **A pack is part of the release that ships it.** A space that says
   `uses: [{ pack: stripe }]` reads the pack inside whichever Lorefile opens
   it. A pack's definitions may change in a 1.x release; each change is in
   the CHANGELOG, and every shipped pack has a pass, a fail and an unknown
   pinned, so a change to what one of its checks answers is announced like
   any other. A pack never removes a definition in 1.x: it retires it
   (`retired:`, with what to use instead).

## Stable

File format
  Every key, value word and rule function in `stability/format-5.txt`.
  Guardrail ids.

MCP tools
  spaces, summary, search, list, describe, constraints_for, validate,
  where_is, match_file, learn_file, propose_patch

  Each tool's arguments, and each `propose_patch` op with its fields, are
  listed with their level in `stability/mcp.txt`; at 1.0.0 that list is
  kept as mcp-1.0.txt beside it, and a test fails if a later list loses a
  stable line, retypes it, drops a word from a word list, makes an optional
  argument required, or adds a required one. Every tool says its level in
  `tools/list` as `_meta: {"lorefile/level": …}`.

  validate arguments   space, action, inputs, kinds, metrics
  validate answer      verdict       one of: pass, warn, fail, unknown
                       summary
                       results[]     id, name, severity, passed, message,
                                     because, error
                       requires_approval_from
                       suggestions[] input, replace_with, label
                       unverified[]
                       notes[]
                       skipped[]     id, name, severity, reason
  Answer fields        every field `stability/answers.txt` lists for a
                       stable tool

CLI
  validate, check, summary, describe, search, where, rules, new, init,
  export, import, migrate, mcp, serve
  Exit codes: `validate` 0 clean, 1 an error was found; `check` 0 pass or
  warn, 2 fail, 3 unknown; a command written wrong exits 2 before it runs.
  `--json` on validate and check answers with the fields above.
  `stability/cli.txt` lists every command and flag.

Codes
  An E or W code keeps its meaning and is never used for something else.
  New codes may be added. A release never gives an unchanged space a new
  error, except under rule 2. `stability/codes.txt` lists them.

## Experimental

MCP tools    query, tables, instances (the data door), neighbors, path,
             propose_change, propose_bundle, learn_run, the
             `ontology://` resources. Each says "[experimental]" first in
             its description.
Within stable tools
             summary's `task` and `max_words`, where_is's `url`, the
             propose_patch ops add_site_page, add_site_note and
             set_approval, and add_source's `pages` and `notes`: each says
             "[experimental]" first, and is marked so in
             `stability/mcp.txt`.
CLI          query, tables, instances, neighbors, path, trust, examples,
             preview; summary's `--task` and `--max-words`
Previews     every preview, and every key it adds
Display      the names the web page reads from `extra:` (first: `icon`)
Exports      the `lorefile:` vocabulary in Turtle; the Lorefile part of an
             Ossie export. The portable parts follow their own standards.

## Internal

Everything under `.lorefile/`. The layout of `trust.yaml` and
`people.yaml`. The web page and its `/api/*`. The SQL names behind the data
door's views. The wording of every message and every tool description.

## Not covered

A Rust library. Lorefile ships as a program; if a library crate is ever
published it will have its own page and start as experimental.

The plan, and why, is in `specs/2026-12-02-format-freeze.md` and
`specs/2026-12-02-format-5.md`.
