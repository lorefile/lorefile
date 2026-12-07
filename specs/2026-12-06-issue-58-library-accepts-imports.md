# Library: accept an import or a bundle as one full proposal (#58)

Status: build spec, written 2026-12-06 against main at a798749 (Lorefile 0.4.3, format 5). Covers issue #58 and its open question. Same lane as #59 (both touch `Space` and the Markdown import). Decisions are recommended defaults for the owner to confirm at the pre-tag reviews.

Examples are made up (Sam, a solo consultant, and an assistant app with its own review screen).

## Why

`Space::accept` (`src/api.rs:472-514`) refuses three shapes of proposal before it reaches the save gate: an import (a notes import from `lorefile import --from-markdown`, a sheets import), a bundle, and a large proposal (`review::big::large_by_shape`: kind `import` or `bundle`, or more than 20 files; or 50 or more changes). The refusal is `blocked: "<id> is an import, which the page accepts area by area. Accept it on the page (lorefile serve, Agents › To review)."` (`accepted_on_the_page`, `api.rs:669-681`), and the listing sets the same `blocked` on `Waiting` (`api.rs:579-583`).

The page itself has no such limit: its "Accept all N" button (`bgAcceptAll`, `src/ui/index.html:5884`) posts `/api/proposals/accept`, which is `decide::accept` (`src/decide.rs:47-266`), the same function the library calls. That function already does everything the issue asks for: the save gate (`edit::apply_many`: compile on today's files, refuse on error, write, one commit), the merge of the `imports/<id>` branch when the folder has its own history (`decide.rs:194-203`), `close_branch`, one `mark_accepted` record and one activity line. The refusal is library-only.

So an app with its own review screen can accept one agent change but not the change a person makes most often: edits from their own notes. Sam edits two notes in Obsidian, the app shows the proposal, Sam taps Accept, and the app has to say "open Lorefile to finish". Issue #31 set out to avoid exactly that.

Rules kept: rule 11 (the library writes YAML only through the save gate, only for a named person: unchanged, one more shape goes through the same door); private definitions: the existing gate stays (an import that touches a private definition needs `include_private()`); format 5 unchanged; same verdicts.

## Before and after

```
From notes (2 files)
  ~ Project: description changed
  + word "gig" -> Project
                     [ Accept all ]  [ Dismiss ]
```

Before: `space.accept(&w, &Decider::person("Sam").app("assistant"))` → `Refused("… is an import, which the page accepts area by area …")`.

After: the same call → `Accepted { commit: Some("a1b2c3d"), … }`: one merge commit on `main` from `imports/<id>`, the branch closed, one record "Accepted: Import from notes: 2 files, by Sam via library (assistant)". Without history on the folder: the two files written, no commit, a snapshot kept so the page's Take it back still works.

The page keeps accepting area by area; nothing there changes.

## 1. The change

- `Space::accept`: drop the `large` gate (`api.rs:486-488`), and remove `fn large` (`api.rs:683`) and `accepted_on_the_page` (`api.rs:669`) with it, since the listing stops using them too and CI runs clippy with `-D warnings`. Everything else in the decision path stays in order: the decider's name check, the decision lock and reload, the format gate, the private gate, the "waits on its own branch in a history this folder doesn't hold" gate (`api.rs:490-492`), then `decide::accept` with `AcceptAsk { seen }` so a proposal whose space changed since the listing is still refused as stale.
- `Space::waiting`: `blocked` is no longer set for size or shape (`api.rs:579-583`); `detail` keeps `big::slim` for a large one.
- `Waiting` gains two experimental fields, both `Option`, filled for an import or a bundle:
  - `areas: Option<Vec<WaitingArea>>` with `WaitingArea { pub name: String, pub things: usize }` (`#[non_exhaustive]`), the page's groups (`area:<Name>`, sub-areas folded into their top), in the page's order;
  - `changes: Option<usize>`, the review's total.
  They come from `big::get` compiled once per listing, as the page compiles once per version; when the proposal is stale against today's files they are `None` and `acceptable` is false with the stale sentence, as today.
- `Space::dismiss` is unchanged (it never refused by size).

## 2. Decisions

1. **A size limit at accept time?** (Issue question 1.) Chosen: none new. The limits that let a proposal in stay the only limits: a bundle is 500 files and 5 MB at `bundle::queue`, a Markdown import is 100 changes (`markdown::MAX_CHANGES`), MCP's deep-proposal refusal before parsing. Alternative: refuse above 50 changes unless the `Decider` says `whole()`. Reason: a proposal that was allowed to wait is a proposal a person may accept; the app sees `areas` and `changes` and decides what to show first. The page's "Accept all" has no second limit either.
2. **Accept by area from the library?** Out of scope, as the issue says; the fields above are for showing, not for choosing.
3. **Where the area count comes from.** Chosen: `big::get` in `waiting()` for import and bundle kinds only (the two shapes that have areas), with the compile shared across the proposals of one listing. Alternative: a new `Space::review(&Waiting)` call that compiles on demand. Reason: the issue asks for the count on `Waiting`, and an app lists before it shows; the compile is the one the page does for the same proposal.
4. **`Waiting.files` stays whole** (before and after text of every file, up to 5 MB); an app that only wants the list can ignore it. Alternative: thin it for large proposals. Reason: a stable-looking field should not change shape by size.
5. **Who accepts.** Unchanged: a `Decider::person` with a real person's name; `via` is "Sam via library (app)".

## 3. Tests

- `tests/markdown.rs:1116` `the_library_calls_a_notes_import_an_import` becomes `the_library_accepts_a_notes_import_whole`: the import lands as one merge commit, `imports/<id>` is closed, `git log --first-parent` grows by one, and the files equal what the page's Accept all writes on a copy of the space (`tests/library.rs` already has `the_library_and_the_page_accept_alike` for a plain proposal; add the import case).
- `tests/library_alone.rs`: a bundle of three files accepted whole without history writes the three files, makes no commit and keeps a snapshot; a stale import is refused with the stale sentence; an import touching a private definition is refused without `include_private()`; `Waiting.areas` names the two areas of a two-area import and `changes` counts its changes; a proposal of 25 small files (large by file count) is accepted.
- `tests/review_big.rs`: the page's area-by-area path is unchanged (its tests pass untouched).
- `stability/api.txt` regenerated (two new experimental lines on `Waiting`, one type).

## 4. Docs

- README "Use it from Rust" (the `accept` row: "a proposal, an import or a bundle, whole") and "Let other AI apps in, and review in your app"; "Reviewing a big import" says the library accepts whole, the page by area.
- STABILITY.md rule 11: "`Space::accept` … is the page's Accept, the same code" gains "and its Accept all".
- ARCHITECTURE.md §23.10 and §24; CHANGELOG ("Changed", library).

## 5. Build steps

1. Remove the two gates; change the one test that asserted the refusal; the suite stays green otherwise (the save gate was always there).
2. `WaitingArea`, `areas`, `changes` in `api.rs` from `big::get`; tests; `api.txt`.
3. Docs. Then #59 on the same branch, then one PR.

## 6. Watch out

1. `decide::accept` sets `owners_as_teams = p.kind == IMPORT` (`decide.rs:206`) so `people.yaml` may be written by an import; that stays, and the library must not pre-check files against a stricter list.
2. The branch gate at `api.rs:490-492` uses `edit.commit && edit.own`; an import queued by the CLI on a folder whose history is the parent folder's is refused today and stays refused (the merge would land in the wrong repository).
3. `big::get` is a full compile; cache it per `(id, version)` across one `proposals()` call, never across calls (the space may change in between), and skip it for plain proposals.
4. The page's "Accept all" closes the branch after `apply_many`; make sure the library path does too (it does, through `decide::accept`), and the `an_accept_runs_the_folders_git_hooks` test in `library_alone.rs` still holds for an import on a branch (`reference-transaction` runs).

## 7. Out of scope

Accept by area, or part of a proposal, from the library. A new size limit. Changing the page.
