# Leave the folder clean when a bucket start fails (#118)

Build spec, 2026-12-11, against `release-0-4-11` at 173e1da (0.4.10). Lane C of 0.4.11. The issue is the contract; this says how.

## What went wrong

A start of an empty folder fills it from the bucket. Before it changes anything it writes `.lorefile/bucket/trying.json` ("I am filling this folder; this is what was here before"). If the fill fails, it empties the folder again and takes the note away.

Three things could leave a folder half full:

1. **The emptying stopped at its first failure** and gave only its own error. A process out of open files fails the fill and then the emptying too, so the folder stayed half full, and the person saw "could not be emptied again" instead of why the start failed.
2. **The note could be forgotten.** A start that could not read `trying.json` (out of open files again) took that as "nothing was changed yet", deleted the note, and the half-full folder then looked like a person's own: "has a history but no space: give --dir an empty folder".
3. **Two emptyings in the same second** moved files into the same `kept-<time>` folder, and the second one failed with "Directory not empty". Retries a moment apart, as a host makes them, hit this.

## Before / After

```
BEFORE                                            AFTER
start runs out of open files halfway              start runs out of open files halfway
  -> folder half full                               -> folder empty again (tried 3 times)
  -> "could not be emptied again …"                 -> "writing …: Too many open files (os error 24)"
next start: same error, or "give --dir             still out of files while emptying?
  an empty folder"                                  -> "…: Too many open files … could not be emptied
                                                        again yet (…): the next start empties it first."
                                                  next start: empties it first, fills, opens
```

## What changed (`src/bucket/home/meet.rs`, `src/bucket/home.rs`)

- `empty_again` tries every step even when one fails, three times with a short wait (a process out of open files may have some again a moment later), and returns the first reason. `trying.json` goes only once the folder is empty again.
- It forgets the bucket first (`known.json`), so a half-emptied folder never looks like a working copy.
- `fill`'s error puts its own reason first. When the folder could not be emptied, it adds that, and that the next start empties it first.
- `meet` keeps the fill's reason when putting the folder back fails too.
- `recall`: a note that says "filling" means a half-filled folder, whatever else is there: it is emptied and filled again. A note that is there and can't be read stops the start with the reason; it is never deleted unread.
- `aside()` gives each emptying a folder of its own (`kept-<time>`, then `kept-<time>-2`, …).
- A file the fill brought into `private/` is moved aside when `private/` was there before (rows in `private/data/`), so the folder is as it was.

## What "as it found it" means

The space's files, the history, the lists of who may come in, the cards, the activity log and `known.json` are gone. What stays is Lorefile's own: `.lorefile/.gitignore` (one line, `*`, so git never takes in `.lorefile/`), and in `.lorefile/bucket/` the lock it holds while it runs (deleting it while another server waits on it could let two servers in), its copies of the bucket's files, and the `kept-<time>` folders with what it moved aside.

Nothing a person had there before is touched: it is in `had`, and stays word for word. What came is moved aside, not deleted, unless it is one of Lorefile's own files in `.lorefile/` (the lists, the cards, the log), which the person can't have put there during the fill: `team` and `token` commands wait while `trying.json` is there.

## Tests

- `src/bucket/tests.rs`, with a fault a test sets (`Faults`: the process "runs out of open files" at step N of a fill, and in the first M tries to empty it):
  - `a_fill_cut_off_at_any_step_leaves_the_folder_empty`: every step in turn (before the history, after it, before the files are laid, between them, after); each time the folder is empty, the error has the reason, and the next start brings the same files as a start that was never cut off.
  - `a_folder_that_could_not_be_emptied_is_emptied_by_the_next_start`: the emptying fails too; the error has both reasons; a start that still can't empty it says so; the next one opens, with the bucket's lists and private files. A fill that was whole but never took its note away is filled again, with what the bucket has since.
  - `a_fill_cut_off_keeps_what_was_there`: a person's note and rows in `private/data/` stay word for word at every step.
  - `a_folder_of_another_space_is_still_refused`.
- `tests/bucket_starts.rs`, `a_start_cut_off_halfway_through_filling_is_put_right`: the real program, made to run out of open files halfway by `LOREFILE_TEST_BUCKET_FAULT=fill:5` (and `,empty:99`), read only by debug builds, as `LOREFILE_TEST_BUCKET_MOST` is. It stops with the reason; the folder is empty (or marked half filled); the next start opens with no problem, and has what a start that was never cut off has.

## For the release notes (CHANGELOG, 0.4.11, Fixed)

- A server started with a bucket that fails halfway through filling an empty folder (for example when the process runs out of open files) leaves the folder empty again, and says why it failed. If it can't even empty the folder, the next start does that first, then brings the space in. Before, the folder stayed half full and every later start said "could not be emptied again". (#118)
