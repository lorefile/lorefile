# Releasing Lorefile

A release is an annotated tag on `main`; `.github/workflows/release.yml` builds and publishes it,
and its header says how. The GitHub release notes are the tag's message, which is the release's
CHANGELOG section.

## Before the tag

1. **The version** in `Cargo.toml` and `Cargo.lock`; for the Python package (0.4.25) in
   `bindings/python/pyproject.toml`, `bindings/python/Cargo.toml` and `bindings/python/Cargo.lock`
   (`cargo update -p lorefile -p lorefile-python --manifest-path bindings/python/Cargo.toml` writes
   the lock's two lines); and for the Node package (0.4.26) in `bindings/node/Cargo.toml` and
   `bindings/node/Cargo.lock` (`cargo update -p lorefile -p lorefile-node --manifest-path
   bindings/node/Cargo.toml`) and in the six npm packages (`python3 scripts/npm-stamp.py X.Y.Z`
   writes `npm/package.json`, its optional dependencies and `npm/platforms/*/package.json`).
   `bindings/python/tests/test_package.py`, `npm/test/package.test.js` and release.yml's plan job
   fail when they don't agree.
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
   nothing. Each binary, wheel and Node package also counts the rows of a tiny space there, from a csv
   by its name and by a pattern (`scripts/smoke_rows.py`): the one place where Windows' own paths are
   tried. Take one wheel from its artifacts (`wheel-aarch64-apple-darwin` on an Apple-silicon Mac)
   and walk it by hand: `python3 scripts/smoke-wheel.py <the .whl> --release` from the repository's
   root installs it in a fresh virtual environment and runs `lorefile --version`, `python -m lorefile
   validate`, a check and MCP; then `lorefile serve` from that environment, stopped with Ctrl+C.
   The same dry run builds the Node package's five native files, packs each with `lorefile` and
   installs and uses it on its runner, runs `npm publish --dry-run` on the six packages, and keeps
   their tarballs as the artifact `npm-packages`. Walk the Mac's by hand too: `python3
   scripts/smoke-npm.py <lorefile-X.Y.Z-dev.….tgz> <lorefile-darwin-arm64-X.Y.Z-dev.….tgz> --release`
   from the repository's root installs both in a fresh folder and runs `npx lorefile --version`,
   `npx lorefile validate`, a check (`require` and `import`) and MCP; then `npm install` the two
   tarballs in a folder of your own and run the README's check, `npx lorefile mcp`, and `npx
   lorefile serve`, stopped with Ctrl+C.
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

## npm, once

npm trusts `release.yml` (trusted publishing, no token) for `lorefile`, and from 0.4.26 for the five
platform packages too: `@lorefile/darwin-arm64`, `@lorefile/darwin-x64`, `@lorefile/linux-x64-gnu`,
`@lorefile/linux-arm64-gnu` and `@lorefile/win32-x64-msvc`. The publishing job runs in the GitHub
environment `npm`, as PyPI's runs in `pypi`: npm's trusted publisher names no branch or tag, so the
environment is what keeps a run by hand on a branch from publishing. npm takes a trusted publisher
only for a package that exists, and creates one without a token only through staged publishing. So
before the first release with them, the owner, on a computer of their own (npm 11.15 or newer, Node
22.14 or newer, two-factor sign-in on). An older npm says `Unknown command: "stage"`; without
upgrading, run a newer npm for these steps alone, `npx -y 'npm@^11.15' …` in place of `npm …`
(not `npm@11`: npx may reuse an older 11 it has cached; npm 12 needs Node 22.22.2 or 24.15 or
newer). Done for lorefile/lorefile on 2026-12-17 (0.4.26):

1. **The organization.** npmjs.com › your picture › Add an Organization › Name `lorefile` ›
   Unlimited public packages (free) › Create. The `@lorefile/` names belong to it. Do this first:
   until then anyone could take the names.
2. **The GitHub environment.** github.com › lorefile/lorefile › Settings › Environments › New
   environment `npm` › Deployment branches and tags › Selected branches and tags › add the tag rule
   `v*`. No required reviewer: npm then publishes on the tag, as crates.io, PyPI and ghcr do. (The
   tag rule doesn't stop someone who can push a `v*` tag; Required reviewers › yourself does, at the
   cost of a click on each release. lorefile/lorefile had one for 0.4.26 and took it off on
   2026-12-19, as only its owner pushes tags.)
3. **The five packages.** For each name, stage a placeholder from an empty folder. npm then creates
   the package, with a placeholder version of its own (`0.0.0-stage`, which npm shows publicly and
   Lorefile never installs):

   ```bash
   npm login
   for p in darwin-arm64 darwin-x64 linux-x64-gnu linux-arm64-gnu win32-x64-msvc; do
     d=$(mktemp -d)
     printf '{"name":"@lorefile/%s","version":"0.0.1","description":"Placeholder: Lorefile publishes this package from its release workflow.","license":"Apache-2.0","repository":{"type":"git","url":"git+https://github.com/lorefile/lorefile.git"}}\n' "$p" > "$d/package.json"
     (cd "$d" && npm stage publish --access public)
   done
   ```

   **Leave the five staged `0.0.1`s alone: never reject them, never approve them.** Rejecting a
   package's only version deletes the whole package, its trusted publisher with it (in 0.4.26 that
   took `@lorefile/darwin-arm64` away an hour before its first publish, and the tag's npm job
   failed with `ENEEDAUTH`). Approving one publishes the placeholder as `latest`. Left alone they
   do nothing: `npm stage list` shows them, and nothing installs them.
4. **Their trusted publisher.** For each of the five, on npmjs.com › the package › Settings ›
   Trusted publishing › GitHub Actions: organization or user `lorefile`, repository `lorefile`,
   workflow filename `release.yml`, environment `npm`, `npm publish` allowed. Or from the command
   line: `npm trust github @lorefile/<p> --file release.yml --repo lorefile/lorefile --env npm
   --allow-publish --yes`. Each asks for a two-factor sign-in in the browser; its page offers to
   skip the question for `npm publish` and `npm trust` for five minutes, which saves the next four.
5. **`lorefile`'s own.** Its trusted publisher (from before 0.4.26) names no environment. npm doesn't
   let one be edited: delete it and add it again as in step 4, with environment `npm`, so `lorefile`
   too can be published only from a tag's run.
6. **Tag within two days** of steps 4 and 5: npm drops a new trusted publisher that hasn't published
   within two days of being set up. One that lapsed can't be used or edited: delete it and add it again.

npm's pages, to check on the day: <https://docs.npmjs.com/trusted-publishers>,
<https://docs.npmjs.com/staged-publishing>, <https://docs.npmjs.com/cli/v11/commands/npm-trust>.

A package npm doesn't trust fails the npm job with a sentence saying which; the platform packages
go first, so `lorefile` is never published without them. Fix the trust and re-run the tag's
workflow (`gh run rerun <run> --failed` re-runs only the npm job): what is already published is
skipped. If `npm view @lorefile/<p>` says the package doesn't exist, it was deleted (step 3): stage
its placeholder again, add its trusted publisher again (step 4), then re-run.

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
