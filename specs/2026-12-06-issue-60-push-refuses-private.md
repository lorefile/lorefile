# Share: Push refuses to send private definitions (#60)

Status: build spec, written 2026-12-06 against main at a798749 (Lorefile 0.4.3, format 5). Covers issue #60 and its open question. Its own lane (it edits `git_push` in `src/edit.rs` and the Share card); #54 rebases on it. Decisions are recommended defaults for the owner to confirm at the pre-tag reviews.

Examples are made up (Sam, a solo consultant, sharing a space with a collaborator through a GitHub repository).

## Why

W161 warns in `validate` in two cases (`pushed_private` at `src/private.rs:2561` and `carried_private` at `:2585`, wired at `src/validate.rs:201-224`): a `private: true` definition sits in a file Share pushes (`pushed(file)`: not under `private/`, not under `uses/`), or git tracks files under `private/` (`private_carried`: `git ls-files --cached --others --exclude-standard -t -z -- private`). The Share card shows the same list (`private::share_json` → `GET /api/git`, rendered by `privateShare`). But Push does no check: `git_push(root)` (`src/edit.rs:3838`) runs `push -q --no-recurse-submodules -u origin HEAD` after the 0.4.3 guard and nothing else. A warning in `validate` is easy to miss; Push is the moment the definition leaves the computer and stays in the remote's history.

Sam sets `private: true` on the `Therapist` entity in `types/people.yaml`, presses Push on the Share card, and the entity's description is on GitHub.

Callers of Push today: the page's `POST /api/git/push` (`src/serve.rs:2692`, behind `write_allowed`, a JSON body, `--allow-edit`), and the same handler on a server the library starts. There is no `lorefile push` command. The body may carry `by` (read by `usable_name(body, req)`, `serve.rs:732`, which refuses an agent's or stand-in's name through `agent_name_refusal`), and a success writes one activity line through `proposals::log`. The page has a precedent for an override with a name: "move anyway" (`serve.rs:794`).

Rules kept: rule 10 (private changes what is shown; this is one more place it is shown, never a lock on the person who owns the space); rule 11 for a library-started server (same handler, same refusal); format 5 and verdicts unchanged.

## Before and after

```
Before:  Share › Push  →  "Pushed to github.com/sam/lore"      (Therapist is now on GitHub)

After:   Share › Push  →
  Push refused: 1 private definition would leave this computer
    Therapist  in types/people.yaml       [Move to private/]  [Make it shared]
    private/notes.yaml is tracked by git  [Stop tracking it]
                                           [ Push anyway… ]  asks "Who decided?"
```

`lorefile validate` still gives W161 exactly as today.

## 1. The change

### 1a. The check, in `git_push`

Before the push command, with the repository already locked:

1. **Definitions marked `private: true` in a pushed file, at HEAD's tree.** Compile HEAD's files (the loaded space when the working tree is clean and committed; otherwise `git show HEAD:<path>` through the loader's overrides, as `needs_from_private` does) and take `PrivateSet` entries with `Why::Key` whose file `pushed()` says Share pushes. This is W161's first list, computed on what the push sends rather than on the working tree.
2. **Files under `private/` in any commit the push sends.** `git log --name-only --format= <range> -- private` with `<range>` = `@{u}..HEAD` when an upstream exists, else `refs/remotes/origin/<branch>..HEAD` when that ref exists (a remote the person fetched but never set as upstream), else `HEAD` (a first push sends everything). Any path listed is a refusal item, even if a later commit deleted it: the remote would still get the commit that added it.
3. If either list is non-empty and the request carries no `anyway`, refuse: `Err` with one sentence per item and the fix (W161's words: move it to `private/`, or set `private` off; for a tracked file: `/private/` in `.gitignore`, then `git rm -r --cached private`, then commit), and the count in the first line.

The check runs on `git_root(root)`, the repository Push actually sends (the same root `git_push` uses today), so a folder of spaces is checked as a whole: every space under that root. A space nested in a bigger repository is checked against that repository's HEAD, as its push would send it.

### 1b. Push anyway

`POST /api/git/push` with `{ "anyway": true, "by": "Sam" }`: the name goes through `usable_name` and `agent_name_refusal` (an agent's or a stand-in's name is refused with `SAY_WHO`); the push runs; one activity line records it with the count only: "Sam pushed with 1 private definition and 0 tracked files under private/". The names appear only in the refusal shown to the owner, since activity lines are read by more than the owner. Without a name the refusal stands. The page's "Push anyway…" button asks for the name in the same way "move anyway" does.

### 1c. The card

The refusal answer carries the items as data (`{ "error": "...", "private": { "travel": [...], "carried": {...} } }`, the shapes `share_json` already gives), so the page draws the list with its three buttons: "Move to private/" (the existing move), "Make it shared" (a `set` op turning `private` off, written through the page's save gate like any owner edit) and "Stop tracking it" (the `.gitignore` fix shown as a command, since Lorefile never runs `git rm` on a person's repository without asking; decision 4).

## 2. Decisions

1. **Only the commits Push sends, or the tree at HEAD?** (Issue question 1.) Chosen: both, each where it is exact: `private: true` definitions at HEAD's tree (that is what the pushed branch tip shows to anyone who clones), and paths under `private/` across every commit the push sends (a file added and deleted inside the range still travels). Alternative: the range only, compiling every commit's YAML for `private: true`. Reason: compiling N old versions of a space is slow and the result would be the same for every realistic case; a definition that was private in an unpushed older commit and public now is the one gap, listed as a known limit in the docs.
2. **Refuse, or warn and push?** Chosen: refuse, with "Push anyway" behind a name. Alternative: a confirmation checkbox. Reason: the issue; and a name on the activity line is how every other override in Lorefile is recorded.
3. **Where the check lives.** Chosen: inside `git_push`, so every caller gets it (the page, a library-started server, #54's `Space::push` and `lorefile push` later). Alternative: in the HTTP handler. Reason: one door.
4. **Does Lorefile run `git rm --cached` for the person?** Chosen: no; it shows the two commands. Alternative: a button that runs them. Reason: it rewrites the person's index in a repository Lorefile does not own; the move to `private/` is a space change and stays a button.
5. **Pull.** Unchanged.

## 3. Tests

- Unit tests in `src/edit.rs` beside the Push tests (a bare repository as `origin`): refused with a `private: true` definition in a pushed file at HEAD; refused with a tracked file under `private/`; refused when an unpushed older commit added `private/x.yaml` that a later commit deleted; allowed after the definition moves to `private/`; allowed when the only private definition is in `private/` and `/private/` is ignored; `anyway` with a person's name pushes and writes the activity line; `anyway` with an agent's name is refused; a folder of spaces with one private space refuses and names the space.
- `tests/http.rs` (the bare-repo push/pull test at :294): the refusal's JSON carries `travel` and `carried`; `anyway` works end to end.
- `tests/private.rs`: W161 unchanged.
- The refusal and the activity line contain the definition's name only for the owner's page (the only caller that may push); a library-started server with edits on is the same owner path.

## 4. Docs

README §11 "Keep the history and share it" and "Private definitions" (the Share/Push row: "Push refuses; Push anyway records who"), the W161 row, STABILITY.md rule 11 (Push's one more refusal), CHANGELOG ("Changed": Push), docs/index.html private table.

## 5. Build steps

1. `private_in_push(root) -> Result<Travel, Unanswered>` in `src/edit.rs` (HEAD tree + range), unit tests.
2. `git_push` takes `anyway: Option<&str>` (the person's name), refuses, records.
3. The handler's body (`anyway`, `by`), the JSON items on the refusal, `tests/http.rs`.
4. The card: list, three buttons, the name prompt.
5. Docs.

## 6. Watch out

1. `git_push` uses `git_root` (any enclosing repository) while `git_pull` uses `own_repo`; the check must use the same root as the push, or a space nested in a bigger repository is checked against the wrong tree.
2. `has_remote` says false for a space nested deeper than the parent folder; the check does not depend on it (Push knows its remote).
3. `git log <range> -- private` with no upstream: `HEAD` lists every commit; on a long history cap the walk at the 0.4.3 90 s limit and refuse with "could not check" rather than pushing.
4. `proposals::log` lines reach `GET /api/activity` (`src/serve.rs:3287`), which more than the owner can read; that is why the line carries the count only (decision 2).
5. #54 lands after this; its built-in Push must call the same `private_in_push`. So must #66's sync (lane X), whose push step is Push's code.

## 7. Out of scope

History already on the remote (rewriting or scrubbing it). Pull. A `lorefile push` command (#54 adds one and inherits the refusal).
