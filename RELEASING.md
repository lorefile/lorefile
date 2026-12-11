# Releasing Lorefile

A release is an annotated tag on `main`; `.github/workflows/release.yml` builds and publishes it,
and its header says how. The GitHub release notes are the tag's message, which is the release's
CHANGELOG section.

## Before the tag

1. **The version** in `Cargo.toml`, `Cargo.lock` and `npm/package.json`.
2. **The CHANGELOG section**, dated, in this shape:

   ```markdown
   ## X.Y.Z (YYYY-MM-DD)

   One paragraph: what a person using Lorefile notices.

   ### Upgrading from <the last release>

   - What to do, and what behaves differently.

   ### Checks whose answer changes

   - **The sentence its line in stability/verdict-changes.toml carries.** What was read before,
     what is read now, stricter or looser, and how to find the checks it changes in a space: the
     warning `validate` gives, or "found at check time only" when the check's answer says so.

   (Or: none. Every pinned verdict holds.)

   ### Known issues
   ```

   A section keeps the heading "Checks whose answer changes" even when the answer is none:
   `tests/format_guard.rs` looks for each announced change's sentence under it.
3. **Three independent reviews** of the release branch: engineering, security and ontology. Each
   answers its own questions and these two:
   - **Does any pinned verdict change, and does it have its five things?** A CHANGELOG entry under
     "Checks whose answer changes"; a warning from `validate` that names each check it changes in a
     space (or a note on the check's answer where no search is possible); a pinned check in
     `tests/fixtures/verdicts/` with its line in `stability/verdict-changes.toml`; and, for a looser
     change (a fail or unknown may become a pass), the owner's yes. See
     `specs/2026-12-02-format-freeze.md`, step 2a.
   - Does `stability/format-4.txt` or `stability/format-5.txt` change? Neither may: a shipped format's list is frozen (STABILITY.md).
     The one exception is format 5's `rule fn app` line, added once in 0.4.11 (#114) by the maintainer's
     decision: `scripts/format-guard.sh` allows exactly that line (`ALLOWED_5`) and nothing else.
   - Does the diff touch `scripts/format-guard.sh`, `ci.yml` or `release.yml`? A guard kept in the
     repository it guards can be edited with what it guards: read those lines with a second pair of eyes.
   - Which pin files' `space_sha256` changed? Each one means its space (or a base it uses)
     changed: read that space's diff as part of the pins'.
   - Does `stability/api.txt` change? A new line is fine (say it in the CHANGELOG). A line gone or
     changed breaks a program that uses the library: it waits for the next 0.x minor (0.5), with
     a line under "Library API changes", and `stability/api-0.4.txt` never changes in 0.4.x.
   - Does anything in the library write a space's YAML in a way rule 11 doesn't list? The three
     are `Space::accept` (through `decide::accept`, with its edit settings built in one place,
     `accept_edit`), and the page and the agents of a `Server` the library starts with
     `allow_edit(true)`, which are `lorefile serve`'s own code.
4. **A dry run** of `release.yml` (Actions › release › Run workflow) on the branch.
5. **The owner's yes**, then a rebase merge into `main`: no merge commits.

## The tag

Tag `main`'s commit, after the merge and a `git pull`, never a branch's: the format guard refuses a
release tag on a commit `main` doesn't have, and would refuse it as the next release's baseline.
A tag made again after a failed run goes on `main`'s commit too.

Tag with the CHANGELOG section as the message, keeping its `###` headings (git's default cleanup
drops lines that start with `#`):

```bash
git tag -a vX.Y.Z -F notes.md --cleanup=verbatim
```

then push it, which starts `release.yml`:

```bash
git push origin vX.Y.Z
```

Its first job runs `scripts/format-guard.sh`: a frozen `stability/format-N.txt` that differs from
its first frozen copy or from the last release's (apart from format 5's one `rule fn app` line, #114), a list removed, or a release tag on a commit
`main` doesn't have stops the release before anything publishes. When a new format ships, add its first frozen copy to `FROZEN` in that script once, right after the
release: `N:<the commit main released it from>`, in the same change as `tests/format_guard.rs`'s line
that pins it. Format 4's is `d52dbf4` (0.3.5) and format 5's is `f02fedc` (0.4.0).
