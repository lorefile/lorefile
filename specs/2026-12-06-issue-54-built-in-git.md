# Built-in git: history, proposals and accept with no git program (#54)

Status: build spec, written 2026-12-06 against main at a798749 (Lorefile 0.4.3, file format 5). Covers issue #54 and answers its two open questions. Each decision below is the recommended default; the owner confirms or changes them when the three pre-tag reviews come back, as for 0.4.1 and 0.4.2.

Every example is made up (Sam, a solo consultant with a personal space). Outputs shown are illustrations, not captured from a run.

## Why

Every history feature starts the system `git` program. `src/edit.rs` has five ways of starting it (`git_cmd`, the quiet `ask*` family with a 5 s limit, `plumb*`, `git_net` for Push and Pull, and two direct calls: the `--version` probe and `git merge-file`). About 100 call sites use them: 69 in `src/edit.rs`, 26 in `src/branch.rs`, 5 in one unit test in `src/sheets.rs`, and `tests/sheets.rs` has its own `git()` helper used 19 times. `Space::proposals`, `accept` and `dismiss` each go through `EditConfig::for_space`, which asks `git rev-parse --show-toplevel`; `load` and `validate` ask it too when the space has a `private/` folder or a `private: true` definition in a pushed file (W161). Nothing caches the answer but a 30 s back-off, so a short propose, list, accept sequence on a folder with no repository runs `rev-parse` 15 times.

On a Mac without the developer tools, `/usr/bin/git` is a stub: running it opens a system dialog asking to install the tools. An app that embeds the library shows that dialog to a person who never asked for git. The first time Sam taps Accept, macOS asks to install "command line developer tools".

The product rules this spec keeps:

- The ontology is not the data.
- Lorefile never executes an action and never holds a credential of another system (STABILITY.md rule 11: a server keeps only its own sign-in under `.lorefile/`).
- Agents propose and people accept.
- File format 5 is frozen for every 0.4.x release. This spec adds no key, value, kind of file or rule function.
- Same space, same verdict (rule 2): history has no part in a check's answer, so no pinned verdict moves.

## Before and after

Before, on a Mac without the developer tools:

```
Sam taps Accept in the assistant app
  → lorefile library: git rev-parse --show-toplevel
  → macOS: "The git command requires the command line developer tools. Install?"
```

After, with the app built with the `git-builtin` feature:

```
Sam taps Accept
  → the library opens the folder's repository itself, writes the merge commit
  → History shows "Accepted: Project's description, by Sam", nothing asked
```

The folder is still an ordinary git repository: `git log` in a terminal, GitHub Desktop and any other git tool read it as before.

## 1. The change

### 1a. One door to history

A new module `src/history/` with a trait the rest of the code calls, and two backends:

```rust
pub(crate) trait History {
    fn root(&self, dir: &Path) -> Result<Option<PathBuf>, Unanswered>;        // rev-parse --show-toplevel
    fn init(&self, dir: &Path, who: &Identity) -> Result<ShortId, String>;   // init -b main, first commit
    fn status(&self, root: &Path) -> Result<Status, Unanswered>;             // status --porcelain, branch name
    fn info(&self, root: &Path) -> Result<Info, Unanswered>;                 // counts, remote url, ahead/behind
    fn log(&self, root: &Path, ask: &LogAsk) -> Result<Vec<Entry>, Unanswered>;
    fn show(&self, root: &Path, id: &str) -> Result<Shown, Unanswered>;      // names, numstat, plain diff
    fn commit(&self, root: &Path, paths: &[PathBuf], who: &Identity, msg: &str) -> Result<Option<ShortId>, String>;
    fn blob(&self, root: &Path, rev: &str, path: &Path) -> Result<Option<Vec<u8>>, Unanswered>;
    fn merge3(&self, ours: &[u8], base: &[u8], theirs: &[u8]) -> Result<Option<Vec<u8>>, String>;
    fn ignored(&self, root: &Path, path: &Path) -> Result<bool, Unanswered>;
    fn carried(&self, root: &Path, folder: &Path) -> Result<Carried, Unanswered>;   // ls-files for W161
    // branches without switching the folder (src/branch.rs): read_tree, hash_object, write_tree,
    // commit_tree, update_ref with the expected old value, for_each_ref, merge_base, reset_paths
    fn branches(&self, root: &Path) -> Box<dyn Plumbing + '_>;
}
```

- `history::Shell` is today's code moved, not changed: `git_cmd`, `QUIET`, `PLAIN_DIFF`, `filters_off`, the 5 s wait and the 30 s back-off, `FAKE_GIT` for tests. Step 1 below is a pure move; every test passes untouched.
- `history::Builtin` (feature `git-builtin`) does the same through libgit2. It never starts a process.
- `history::current()` picks the backend once per process (decision 3).
- Two later lanes build on this module and nothing else: #66 (sync) needs `fetch`, "is A an ancestor of B", the commits in a range with their messages and trailers, a commit's file list and blobs, `update_ref` with an expected old value, a commit with an explicit author date, and a backup ref; #72 (the storage plug-in) makes `FolderStore`'s history this module. Put those in the trait now, even where today's code has no caller, so neither lane adds a second git abstraction. Every call site in `src/edit.rs`, `src/branch.rs`, `src/plane.rs` (`git_changed`), `src/spaces.rs` and `src/cli.rs` (`start_histories`) goes through it. `git_present()` and `probe_git` become `history::available()`.

The repository root is cached per space folder for the life of a `Loaded` (and of a request on the server), so `rev-parse` no longer runs once per question. A cache entry is dropped when `.git` appears or disappears under the folder (Start history, or a person deleting it).

### 1b. Push and Pull

- With the feature on, `git_push` and `git_pull` take a `Transport`:
  - `Transport::Https { token }`: libgit2's own https transport, the token passed by the caller for this one call and kept in memory only (decision 5). The 0.4.3 refusals stay: an address inside the space's folder, a partial clone (checked by reading the far repository's config, not by running git), an `ext::` address.
  - `Transport::SystemGit`: exactly 0.4.3's `git_net` path with its guard, when a real git program is present (decision 6 says how "present" is decided without the macOS dialog).
- The library gets, behind `git-builtin` and marked experimental: `Space::push(&PushOptions)`, `Space::pull(&PullOptions)`, `Space::share_address() -> Option<String>` and `Space::set_share_address(&str)`. `PushOptions::new().token("…")`. No option stores anything.
- Every Push, whichever transport, runs #60's `private_in_push` first and refuses when a private definition would leave the computer. The override needs a person's name: `PushOptions::anyway("Sam")`, `lorefile push --anyway --by Sam`, the page's "Push anyway…" field. Without a name there is no override.
- An ssh address with the feature on and no git program present is refused in one sentence: "Push over ssh needs a git program on this computer; use an https address with a token, or install git."
- The page's Share card: when the address is https and no system git is present, Push and Pull show a token field used once for that press and never written. With a system git present the card works as today.

```
Settings › History
  History: on (built in; no git program needed)
  Share:   https://github.com/sam/lore.git
           Token for this push: [ ••••••••••••• ]   (used once, never kept)   [Push] [Pull]
```

### 1c. What the built-in never does

- Runs a hook (decision 4), a filter driver program, a textconv, an ssh program, a password helper, an askpass or a proxy command. libgit2 has no code path that starts a program; the 0.4.3 `NET_KEYS` list becomes moot for the built-in and stays in force for `Transport::SystemGit`.
- Touches submodules (`--no-recurse-submodules` today), or runs `gc`.
- Writes anywhere but the space's own `.git` and the files it is asked to write.

## 2. Decisions (recommended defaults, for the owner to confirm)

1. **Which engine?** (Issue question 1.) Chosen: libgit2 through the `git2` crate with `default-features = false, features = ["https", "vendored-libgit2"]`, no `ssh`. Alternative: gitoxide (`gix`), pure Rust. Reason: Push over https with a token and a three-way file merge are both required; libgit2 has both today, and gitoxide's push and tree merge must be checked first. Build step 1 is a one-day spike: if `gix` at its current version can push over https with a token, do a three-way merge of one file, and write a commit with explicit parents, the builder may choose it and says so in the PR with the measured binary size of each.
2. **Feature and defaults.** Chosen: a Cargo feature `git-builtin`, in `default` (so `cargo install lorefile`, the release binaries and the Docker image have it), not implied by `cli` or `serve`. The slim release build (`--no-default-features --features rdf`) stays without it. A library user turns it on by hand: `lorefile = { version = "0.4", default-features = false, features = ["git-builtin"] }`. Alternative: `cli` implies it. Reason: the slim build's reason to exist is size, and an app that already ships git keeps its old behaviour by not asking.
3. **When both exist, which runs?** Chosen: with the feature on, every local history operation (init, status, log, show, commit, undo, branches, merge, W161's `ls-files`) uses the built-in, always. The system git is used for Push and Pull only, and only when the caller gave no token and a real git program is present. Alternative: prefer the system git whenever present. Reason: an app can promise "history works the same on every machine" only if the machine's git plays no part; and nothing a sent folder's config names can run through the built-in.
4. **Hooks.** (Issue question 2.) Chosen: the built-in runs no hooks: not `pre-commit`, `post-commit`, `reference-transaction` or `post-index-change` on a commit or a proposal branch, and none on a Push or Pull over its own transport. `Transport::SystemGit` runs the hooks 0.4.3 runs. Alternative: run `.git/hooks/*` ourselves. Reason: 0.4.3's whole direction is that a folder someone sent you starts no program; this finishes it for everything but the one path that must use the person's own ssh and helpers. STABILITY.md rule 11 and the CHANGELOG's "Upgrading" say that a commit hook a person relied on stops running when Lorefile is built with the feature, and how to keep it (build without the feature, or run the hook from their own tooling).
5. **The token.** Chosen: passed per call (`PushOptions::token`, the page's one-time field, `lorefile push --token-stdin` reading one line from stdin), held in memory for that call, written nowhere, never printed, never put on a command line. Alternative: keep it under `.lorefile/` beside the server's sign-in. Reason: it is another system's credential, and Lorefile holds none (rule 11). `ServeOptions` gets no token option.
6. **How "a git program is present" is decided.** Chosen: never by running `/usr/bin/git` on macOS. On macOS, a git counts as present when `xcode-select -p` exits 0, or a `git` other than `/usr/bin/git` is first on `PATH`; elsewhere, as today (`git --version` under the 5 s limit). This fix applies whether or not the feature is on. Alternative: leave the probe. Reason: the probe itself is what opens the dialog.
7. **Which release.** Chosen: the next 0.4.x (0.4.4 unless the owner says otherwise). Additive: a feature, new experimental library items, no change to any answer. Format 5 untouched. Alternative: wait for 0.5 as the issue's sketch (`version = "0.5"`) implies. Reason: nothing here breaks a caller or a space; rule 6 keeps the stable surface, and the issue's version line was about availability, not compatibility.
8. **The dependency's TLS.** Chosen: libgit2's https through the platform's TLS (SecureTransport on macOS, WinHTTP on Windows) and, on every Linux target, `vendored-openssl`, so `cargo install lorefile` builds on a machine without the OpenSSL headers and the cross-built `aarch64-unknown-linux-gnu` target builds at all. Alternative: rustls through a custom transport. Reason: it is what `git2` ships; the vendored build adds a measured build-time cost, written in the PR.

## 3. What stays the same

- The folder is a normal repository: same object format, same refs (`main`, `drafts/<name>`, `proposals/<id>`, `imports/<id>`), same commit messages and authors, same `.gitignore` handling (`/private/` for W161).
- `stability/format-5.txt` is byte-identical. `stability/verdict-changes.toml` gains nothing. Every pinned check holds.
- With the feature off, every git command, flag and environment variable is exactly 0.4.3's; the tests that fake git (`FAKE_GIT`) still run against the shell backend.
- A commit's text, History's page, Undo, Take it back and the Share card look the same.

## 4. Tests

- The existing git tests in `src/edit.rs` (58, about 37 on git), `src/branch.rs`, `tests/branches.rs`, `tests/accept_area.rs`, `tests/areas_review.rs`, `tests/private.rs` (W161), `tests/markdown.rs` (import branches), `tests/library.rs` and `tests/library_alone.rs` run under both backends: a test-only Cargo feature `test-history` exposes `history::use_for_tests(Backend)`, which the unit tests and the integration tests' helpers call; a release build reads nothing from the environment (rule 11), so there is no environment variable. CI adds a job `history-builtin` that runs them with `--features test-history` and the backend set to `builtin`, and with `git` removed from `PATH` (an empty directory first on `PATH` and `/usr/bin/git` shadowed by a stub that exits 127), proving no program is needed.
- New unit tests in `src/history/builtin.rs`: init on an empty folder, commit of named paths only, log order and `--first-parent` behaviour, a three-way merge with and without a conflict, `update_ref` refusing when the old value moved, `ignored` for `/private/`, `carried` for tracked and untracked files under `private/`.
- `sent()`-style tests (the 0.4.3 helper that plants a marker program in a sent folder) assert the marker ran 0 times across Start history, commit, a proposal branch, accept, undo, and a Push to a folder address, with the built-in.
- The tests that assert a hook ran (`tests/library_alone.rs` `an_accept_runs_the_folders_git_hooks_and_listing_runs_none`, the hook tests in `src/edit.rs`) are marked shell-only, and each gets a builtin twin asserting 0 hook runs (decision 4).
- The macOS probe: a unit test that `available()` never runs a program at `/usr/bin/git` when `xcode-select -p` fails (fake both through the existing `FAKE_GIT` thread-local mechanism, widened to the probe).
- `tests/library_alone.rs`: `Space::push` with a wrong token to a local https stub is refused in words, and nothing is written under `.lorefile/`.
- The surface tests regenerate `stability/api.txt` (new experimental lines) and `stability/cli.txt` (`push --token-stdin`).

## 5. Docs

- README §11 "Keep the history and share it": a paragraph "No git installed?" with the feature line and the token field; "Use it from Rust": the feature in the features table and a `push` example.
- STABILITY.md rule 11: the list of processes the library starts becomes "none, with `git-builtin`; otherwise as before", the hooks paragraph says which transport runs them, and the token sentence.
- ARCHITECTURE.md §23.5 and §23.7: the two backends and the per-folder root cache.
- CHANGELOG: "Upgrading" (hooks, the probe, the slim build), the measured binary size, the feature line.
- Dockerfile keeps `git` (Push over ssh still needs it); PRODUCTION.md says so.

## 6. Build steps

In order; each leaves `cargo test` green.

1. **Spike (one day, no code kept).** `git2` and `gix` each: open a repository, commit with explicit parents, three-way merge one file, push over https to a local stub server with a token. Measure the release binary size with each. Write the result in the PR description and pick the engine (decision 1).
2. **Move, don't change.** `src/history/mod.rs` with the trait, `src/history/shell.rs` holding today's code from `src/edit.rs` and the plumbing from `src/branch.rs`. Every call site goes through `history::current()`. No feature yet. Byte-identical `stability/*.txt`; every test untouched and green. Commit alone, so git follows the move.
3. **The probe** (decision 6), both platforms, with its test.
4. **The root cache** per `Loaded`, with a test that a propose, list, accept sequence asks `root()` once.
5. **`history::Builtin`**: repository detection, init, status, info, log, show, commit, blob, ignored, carried; then the plumbing for branches; then merge3 and undo. Unit tests per item, then the whole suite under `LOREFILE_HISTORY=builtin`.
6. **Push and Pull**: `Transport`, the https path with the per-call token, the system-git path unchanged, the page's field, `Space::push`/`pull`, `lorefile push --token-stdin`.
7. **The feature** in `Cargo.toml` and `default`, the CI job without git on `PATH`, the release workflow's `vendored-openssl` for the cross target, measured sizes.
8. **Docs** (section 5), `stability/api.txt`, `stability/cli.txt`.
9. A dry run of `release.yml` before any tag, as RELEASING.md asks.

Steps 2 to 4 are useful alone and ship even if 5 slips a release.

## 7. Watch out (for the builder)

1. **`git merge-file` has no exact libgit2 twin in every binding version.** libgit2 has `git_merge_file`; if the `git2` crate's version lacks a safe wrapper, keep `edit::merge_yaml` (pure Rust, today's fallback) as the built-in's merge and say so in the PR. Undo must still produce the same files as today on the fixture set.
2. **Branch plumbing writes with an expected old value** (`update-ref <ref> <new> <old>`). Use `Repository::reference_matching` so a concurrent writer is refused, as today, and keep the three retries in `merge_into_head`.
3. **`index.lock`.** libgit2 takes the same lock the git program takes. A lock left by a crashed process makes every write fail with "exists"; map it to today's "another process is saving" sentence and the `SpaceLock` wait, and never delete the lock file.
4. **Filters.** libgit2 applies the built-in crlf and ident filters on add; it never runs a `filter.<name>.clean` program. Lorefile writes the bytes it wants, so set `core.autocrlf` handling off for the built-in's adds (`Index::add_path` with a blob written as-is) so Windows files round-trip unchanged.
5. **`log --since=7.days` in `src/plane.rs`** becomes a revwalk with a time cut-off; keep the same inclusive edge as git.
6. **Timeouts were for a hung program.** The built-in cannot hang on a process, but a huge repository can be slow; keep `Unanswered::TimedOut` for the shell backend only and make the built-in's errors `Failed` with libgit2's message in words.
7. **The W161 commands** (`rev-parse`, `remote get-url origin`, `ls-files … -- private`) are the one git the library runs today; under the built-in they are three in-process reads. STABILITY.md's sentence listing them must change in the same PR.
8. **One unit test in `src/sheets.rs` and the whole of `tests/sheets.rs` start `git` themselves** (`rev-parse`, `status`, `ls-tree`, a `git()` helper); keep them on the shell backend, or read the same facts through the trait so they run under both.
9. **The Docker image and the npm launcher** run the release binary; neither needs a change, but the image's `git` stays for ssh pushes.
10. **Binary size.** Expect +2 to 4 MB. If the measured size passes 6 MB, stop and report before step 7.
11. **Later lanes call this trait, not git.** The specs for #66 and #72 (`specs/2026-12-07-issue-66-…`, `…-72-…`) name what they need (1a); a shape change here after they start costs both lanes a rebase.

## 8. Out of scope

- SSH keys and credential helpers in the library (the system git keeps doing that).
- A credential store of any kind.
- Shallow or partial clones made by Lorefile.
- Changing what any check answers, or anything in format 5.
