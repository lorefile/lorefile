# Releasing Lorefile

A release is an annotated tag on `main`; `.github/workflows/release.yml` builds and publishes it,
and its header says how. The GitHub release notes are the tag's message, which is the release's
CHANGELOG section.

## Before the tag

1. **The version** in `Cargo.toml`, `Cargo.lock` and `npm/package.json`, and for the Python package
   (0.4.25) in `bindings/python/pyproject.toml`, `bindings/python/Cargo.toml` and
   `bindings/python/Cargo.lock` (`cargo update -p lorefile -p lorefile-python --manifest-path
   bindings/python/Cargo.toml` writes the lock's two lines). `bindings/python/tests/test_package.py`
   and release.yml's plan job fail when they don't agree.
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
4. **A dry run** of `release.yml` (Actions › release › Run workflow) on the branch. It builds the
   five Python wheels, installs and uses each on its runner and runs `twine check`, and uploads
   nothing. Take one wheel from its artifacts (`wheel-aarch64-apple-darwin` on an Apple-silicon Mac)
   and walk it by hand: `python3 scripts/smoke-wheel.py <the .whl> --release` from the repository's
   root installs it in a fresh virtual environment and runs `lorefile --version`, `python -m lorefile
   validate`, a check and MCP; then `lorefile serve` from that environment, stopped with Ctrl+C.
5. **The owner's yes**, then a rebase merge into `main`: no merge commits.

## PyPI, once

PyPI trusts `release.yml` (trusted publishing, no token), as npm and crates.io do. Before the first
release with the Python package (0.4.25), the owner adds a publisher on pypi.org: Your account ›
Publishing › Add a new pending publisher › GitHub, with PyPI project name `lorefile`, owner
`lorefile`, repository name `lorefile`, workflow name `release.yml` and environment name `pypi`.
A pending publisher does not hold the name: the first upload does, so publish soon after. Once the
project exists, the publisher shows under the project's own Settings › Publishing.

PyPI trusts the repository, the workflow's file name and the environment, not the branch or tag a
run starts from, and GitHub makes the `pypi` environment, unprotected, the first time a job uses it.
So also, on GitHub: Settings › Environments › `pypi` (New environment, if it isn't there yet) ›
Deployment branches and tags › Selected branches and tags › add the tag rule `v*`; and, if you want
to click a yes for each upload, Required reviewers › yourself. Then a run by hand on a branch, or a
`release.yml` changed on one, can't upload to PyPI.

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
