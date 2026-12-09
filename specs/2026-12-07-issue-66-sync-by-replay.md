# Sync two copies by replaying accepted proposals, asking a person only on a conflict (#66)

Status: build spec, written 2026-12-07 against main at a798749 (Lorefile 0.4.3, format 5). Covers issue #66 and its two open questions. Its own lane (lane X), built after lane G (#54) has landed its `src/history/` module, which sync uses for every git operation. Decisions are recommended defaults for the owner to confirm at the pre-tag reviews.

Examples are made up (Sam, a laptop and a small home server).

## Why

Pull is fast-forward only (`git_pull`, `src/edit.rs:3861-3893`: `fetch`, then `merge -q --ff-only`); when both copies have new commits it stops with "both changed … Merge them in a terminal (git pull)" (`:3727`). Sam accepts "add the word retainer" on the train while an agent's note on Invoice is accepted on the server; back home, Pull refuses and Sam has to merge YAML with plain git.

What exists: every proposal queued through `propose_patch`, `learn_run` or `learn_file` keeps its ops (`Replay::Ops` / `Replay::Learn`, `src/proposals.rs:165-174`), and the accepted record keeps them forever under `.lorefile/proposals/<id>.json` with the commit it made (`mark_accepted` stores `commit`, `:514-527`). `review::replay(ont, &Replay)` (`src/review.rs:1190-1203`) plans those ops again on today's files, `review::prepare` decides Fresh / Replayed / Stale (`:1382-1441`), and `edit::apply_many` is the save gate that writes and commits (`src/edit.rs:669`). A planned batch names what each op touches (`BatchPlan.kinds`: one `(kind, name)` per op, `src/patch.rs:43-49`; `patch::op_fields` lists the naming keys per op, `:293-353`), and `review::compare(before, after)` (`:382`) names what changed between two texts, op or not. Two kinds of change carry no ops: a raw-file proposal (`propose_change`) and an agent's direct save on a server with edits on (`Server::propose` writes straight in and only logs, `src/mcp.rs:818-850`), plus edits made in a text editor.

Nothing under `.lorefile/` is ever in git (`spaces::lorefile_dir` writes `.lorefile/.gitignore` with `*`, `src/spaces.rs:413-422`; the RunRecord doc says the folder is "never committed, exported or pushed"). The other copy's history shows only `main`: an accept on a branch is a merge commit whose message ends "Merged proposals/<id>", a non-branch accept a plain commit; neither carries ops.

Rules kept: the save gate is the only way a file changes (every replayed change goes through `apply_many`, compiled on today's files, refused if the space would have an error, committed with its original author and reason); agents propose and people accept (sync replays what a person already accepted, and asks a person on a conflict); `.lorefile/` stays out of git; no force push, ever; format 5 and verdicts untouched.

## Before and after

```
Before:  Share › Pull  →  "both changed; merge them in a terminal (git pull)"

After:   $ lorefile sync --dir acme-shop --status
         2 to send, 1 to get, 0 conflicts
         $ lorefile sync --dir acme-shop
         Got 1 change from the server (Invoice: a note, accepted by Sam 12:15).
         Replayed 2 of yours on top (retainer; Project.rate), pushed. History is one line again.
```

With a conflict:

```
Conflict: a decided fact on Invoice               from sync, 14:03
-----------------------------------------------------------------
Laptop  (decided 11:40 by Sam):
  "A bill is sent once per project per month."
Server  (decided 12:15 by Sam):
  "A bill is sent after each milestone."
-----------------------------------------------------------------
[ Keep laptop ]   [ Keep server ]   [ Keep both as two decisions ]

(On anything that is not a decided fact, a description say, only the first two buttons appear.)
```

## 1. The change

### 1a. The model: replay ours on top of theirs, then push fast-forward

Two copies A (here) and B share `origin/main`. Sync on A:

1. **Fetch** `origin/<branch>` (the 0.4.3 guard, through `history::current()`).
2. **Fast path:** if `HEAD` is an ancestor of `origin/<branch>`, fast-forward as Pull does; if `origin/<branch>` is an ancestor of `HEAD`, push as Push does (with #60's private check). Done.
3. **Diverged:** `ours` = commits in `origin/<branch>..HEAD`, oldest first; `theirs` = `HEAD..origin/<branch>`. For each of ours, find its proposal record by commit (`Proposal.commit`, or the "Merged proposals/<id>" line of a merge commit); a commit with no record, or a record with no `replay` (a raw file, a direct save, a text-editor edit), is **unreplayable**.
4. **Conflicts:** the items each side touched: ours from `BatchPlan.kinds` of a dry `review::replay` (or `review::compare` for the unreplayable ones), theirs from `review::compare` of each remote commit's before and after; `compare` takes two compiled `Ontology`s (`src/review.rs:382`), so each side is loaded through `loader::Overrides` from the commit's blobs (`history::blob`) and compiled, never diffed as text. The same `(kind, name)` on both sides is a conflict; a field is `(entity, field)`, a link `(entity, link)`, a decided fact `(kind, name, decision id)`. An unreplayable commit of ours that touches an item theirs also touched is a conflict too; one that touches nothing of theirs is carried as-is (its file text re-applied, since nothing else moved it).
5. **With `--status`, stop here and print the counts.** With conflicts and no answer given, stop, write the conflicts to `.lorefile/sync/<time>.json`, print them, and serve them on the page's Share card (1c). Nothing is written.
6. **No conflicts (or answered ones):** take a backup ref `refs/lorefile/sync-backup/<time>` at `HEAD`; write the remote tree's files into the folder (each file's bytes from `origin/<branch>`, through `apply_files` with the gate off for this one step because the other copy's gate already passed them, and no commit); move `main` to `origin/<branch>` with the expected old value (`update-ref` CAS; refused if `HEAD` moved meanwhile); then replay each of ours in order through `review::replay` → `edit::apply_many` with the original `Note` (`via`, reason, `accepted_by`, the original time as author date) and a trailer `Lorefile-Replayed: <old sha>`; mark each record's `commit` with the new sha; then push fast-forward. The old commits stay reachable from the backup ref for 30 days (`lorefile sync --forget` drops them).
7. **Result words:** "Got N change(s) from <remote label> (…). Replayed M of yours on top (…), pushed." or "Nothing to sync."

B then pulls fast-forward and sees A's replayed commits with their original authors. Neither side ever force-pushes; `.lorefile/` never travels; the remote's history is only ever appended to.

### 1b. Answering a conflict

`lorefile sync --keep ours|theirs|both <item>` (repeatable), or the page's buttons. *Keep theirs* drops our op for that item (the record is marked `replaced_by: sync`). *Keep ours* replays ours over theirs (our value wins; theirs stays in history). *Keep both* applies only to a decided fact: both decisions stay in the list, each with `status: conflict` and its own source, so the page's "To settle" card shows them (decision 2).

### 1c. Surfaces

- `lorefile sync [--status] [--keep …] [--forget]`, in the Share card as a **Sync** button beside Push and Pull (Push and Pull stay for people who want exactly those), and `Space::sync(&SyncOptions)` in the library behind `git-builtin` (#54) returning `Synced { got, replayed, conflicts }`, experimental.

## 2. Decisions

1. **Must sync replay a proposal the other copy set aside?** (Issue question 1.) Chosen: no. A set-aside proposal made no commit, so it is not in `main` and sync never sees it; sync moves accepted changes only. Alternative: ship proposal records. Reason: `.lorefile/` is never pushed, by design.
2. **Does "Keep both" make two decisions, or one with `status: conflict`?** (Issue question 2.) Chosen: two entries, each `status: conflict`, each keeping its own `by`, `at` and source (W139 asks a conflict to carry two sources; two entries satisfy it by being two). Alternative: one merged entry with two sources. Reason: the page's "To settle" card already shows conflicting decisions and lets a person pick; and nobody's words are merged by a program.
3. **Which side is rebased.** Chosen: ours onto theirs (the issue's "apply the other copy's proposals again" is what the *other* copy does when it syncs). Alternative: replay theirs onto ours and push. Reason: the push must be fast-forward, so the local copy is the one that moves.
4. **Unreplayable changes.** Chosen: carried as-is when they touch nothing the other side touched, otherwise a conflict for a person; always listed in the result. Alternative: refuse to sync while any exists. Reason: a text-editor fix to a description should not block a sync of twenty accepted proposals.
5. **Where sync's git runs.** Chosen: `history::current()` from #54, so it works with the built-in and the shell alike and never runs a sent folder's programs. Reason: one door to git.

## 3. Tests

- Two folders sharing a bare `origin` (the `tests/http.rs:294` setup): A accepts one op-proposal, B accepts another on a different item; sync on A → fast path refused, replay, push; sync on B → fast-forward; both trees equal, both `git log --first-parent` linear, authors preserved, `Lorefile-Replayed` trailer present, backup ref present.
- A conflict on the same field: `--status` reports it, nothing written; `--keep ours`, `--keep theirs`, `--keep both` on a decided fact (two `status: conflict` entries).
- An unreplayable text-editor commit on A touching an untouched item is carried; touching a shared item is a conflict.
- A replay whose space would have an error (B removed the entity A's op describes) is refused by the gate: sync stops with the sentence, nothing moved, backup ref intact.
- `update-ref` refused when `HEAD` moved during sync (simulated).
- `.lorefile/` never appears in the remote; no `--force` in any command (grep the history backend's calls).
- Library `Space::sync` on the same fixture; the Share card's Sync button end to end.

## 4. Docs

README §11 (a "Sync" subsection: what it moves, what it asks, what it never does), the CLI synopsis, `stability/cli.txt`, STABILITY.md rule 11 (sync's git commands, that it never force-pushes, and one new write path stated plainly: `Space::sync` writes the other copy's committed tree as the bytes git already holds, with no compile, because that copy's own gate passed them; every replayed change of ours then goes through the gate as usual), CHANGELOG ("Added").

## 5. Build steps (after #54's `src/history/` is on main)

1. `sync --status`: fetch, classify, items on both sides, conflicts; tests for the classification only.
2. The fast paths through Pull's and Push's code.
3. The rebase: backup ref, remote tree written, `update-ref` CAS, replay loop, trailer, record update, push; the refusal paths.
4. Conflict answers and the `.lorefile/sync/` file; the page button; `Space::sync`.
5. Docs, `cli.txt`, `api.txt`.

## 6. Watch out

1. **Writing the remote tree** must go through `apply_files` with the trust and decide locks held, the `writing` marker set, and the gate's compile skipped on purpose (say so in a comment and the docs); never through `git checkout`, which would run filters and hooks on a sent folder.
2. **A merge commit's second parent** holds the agent's file texts, not ops; the record is the only place ops live. A copy whose `.lorefile/proposals/` was deleted replays nothing and carries everything as-is (4).
3. **Decision ids** (`decided[].id`) are the key for "the same decided fact"; a decision without an id is matched by `(kind, name, statement)`.
4. `review::prepare`'s Replayed case drops claims already known (`:1409-1426`); the sync replay must do the same so a fact B already has is not written twice.
5. Author dates: `GIT_AUTHOR_DATE` from the record's `resolved_at`, committer date now, so History reads in the order things were decided.
6. A folder of spaces shares one repository: sync runs per repository and names each space in its result.

## 7. Out of scope

A hosted service, accounts or tokens; sync on a timer; merging changes that carry no ops (listed for a person); drafts and proposal branches (local until merged, as today).
