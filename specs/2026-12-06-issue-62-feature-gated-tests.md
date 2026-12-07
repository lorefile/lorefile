# Gate the rdf, duckdb and xlsx tests behind their features (#62)

Status: build spec, written 2026-12-06 against main at a798749 (Lorefile 0.4.3, format 5). Covers issue #62 and its open question. Its own lane (tests and CI only; no `src/` change expected). Decisions are recommended defaults for the owner to confirm at the pre-tag reviews.

## Why

The README (line ~1966) and the `cli` feature's comment in `Cargo.toml` present `cargo build --no-default-features --features cli` as the small CSV-only program, and its tests run with the same flags: `cargo test --no-default-features --features cli --no-fail-fast`. On 0.4.3 about a dozen of them fail, not because anything is wrong but because they ask for a feature they did not say they need:

- `export --rdf` and `import --from-rdf` stop with "built without RDF support" (`src/cli.rs:1576`, `:1695`).
- `query`, `/api/query`, `/api/tables` and the MCP `tables` tool stop with "built without the `duckdb` feature" (`src/data.rs:603`, `:1513`).

Some files already gate correctly: `tests/rdf.rs:12` has `#![cfg(feature = "rdf")]`, `tests/checks.rs:202` has `#[cfg(feature = "duckdb")]` on one test, and `if cfg!(feature = "duckdb")` guards parts of tests in `http.rs`, `kinds.rs`, `mcp_loop.rs`, `private.rs`, `review27_private.rs`, `sources.rs` and `library_pins.rs`. The rest do not. A contributor who builds the small program, or a packager who leaves DuckDB out to cut build time, sees a red suite and cannot tell a real failure from a missing feature.

Found by reading the code, not by running it (the builder runs the slim set first and takes its list as the truth):

| Needs `rdf` without a gate | Needs `duckdb` without a gate |
|---|---|
| `approvals.rs:610`, `areas_review.rs:192`, `extra.rs:222`, `fixes_0_3_5.rs:269`, `fixes_0_3_6.rs:370` (also `query`), `format4.rs:1312`, `format4.rs:1374` (also `query`), `format5_read.rs:131`, `format_guard.rs` n1 ×2 and n5 (through `turtle_format`/`turtle_round_trip`), `kinds.rs:511`, `kinds.rs:545`, `sources.rs:415`, `website_source.rs:198` | `fixes_0_3_4_door.rs:193`, `:221`, `format3.rs:441`, `format4.rs:317`, `:1086`, `:1152`, `format_guard.rs:525` n6 (`tables`, `query`), `branches.rs:400` (`/api/query` 200), `oauth_http.rs:850` (`query` wording), `ontology_review.rs` and `cli.rs` tests on `examples/supply-chain*` whose rows are parquet (to confirm by running) |

No test uses `.xlsx` (sheets tests use CSV folders), so `xlsx` needs no gate today; the rule below covers it when one appears.

Note: the release's slim binary is `--no-default-features --features rdf` (`.github/workflows/release.yml:243`), which has RDF but no DuckDB; the issue's `--features cli` set has neither. Both must be green.

Rules kept: no `src/` change, so nothing in the format, the verdicts or the answers moves.

## Before and after

```
$ cargo test --no-default-features --features cli --no-fail-fast        (before)
test result: FAILED. 1290 passed; 13 failed      "this lorefile was built without RDF support" ×9, "built without the `duckdb` feature" ×4

$ cargo test --no-default-features --features cli --no-fail-fast        (after)
test result: ok. 1290 passed; 0 failed
```

## 1. The change

- **The rule, written in `tests/README.md` (new, ten lines) and in the `[features]` comment:** a test that calls `export --rdf`, `import --from-rdf`, `query`, `/api/query`, `/api/tables`, the `tables` tool, or reads parquet or duckdb rows, or uses an `.xlsx`, carries `#[cfg(feature = "rdf")]` / `"duckdb"` / `"xlsx"` above its `#[test]`; a file whose every test needs one carries `#![cfg(feature = "…")]` at the top; a test that needs the feature for one part guards that part with `if cfg!(feature = "…") { … }` (the existing idiom) so the rest still runs.
- Each test in the table gets its gate; the two `format_guard.rs` helpers get gated callers, not gated helpers (so an ungated use fails to compile rather than at run time).
- `ontology_review.rs` and the `cli.rs` supply-chain tests: the builder runs the slim set and gates what fails; where a test only needs CSV rows it is pointed at `examples/supply-chain` (CSV) instead of `supply-chain-parquet`.
- **CI (`.github/workflows/ci.yml`):**
  - The `launcher` job already builds `--no-default-features --features cli` without compiling DuckDB; it gains `cargo test --locked --no-default-features --features cli --no-fail-fast` right after that build.
  - The `test` job's "library alone" and "serve" steps, which today run named test targets only, each gain the full set once: `cargo test --locked --no-default-features --no-fail-fast` and `cargo test --locked --no-default-features --features serve --no-fail-fast` (every `tests/*.rs` that is not behind `cli` must then be green there too; those that need the program carry `#![cfg(feature = "cli")]` already).
  - A new step in `launcher`: `cargo test --locked --no-default-features --features rdf --no-fail-fast`, the release's slim set, if its compile time is under 3 minutes beyond the `cli` set; otherwise `--no-run` only and a note in the PR.

## 2. Decisions

1. **Gated out, or ignored with a reason?** (Issue question 1.) Chosen: gated out with `cfg`, so the test is not compiled and the count simply drops; this is the idiom the tree already uses (`rdf.rs`, `checks.rs`). Alternative: `#[ignore = "needs the rdf feature"]` so `cargo test` shows "N ignored" with reasons. Reason: an ignored test still has to compile, which for the program tests is fine but for a library test that names a feature-gated type is not; one idiom for all is simpler, and the slim run's "0 failed" is the signal the issue asks for. The CHANGELOG says how to list what a build leaves out: `cargo test --features … -- --list | wc -l` on each set.
2. **Where the slim test runs in CI.** Chosen: in the `launcher` job (already slim, no DuckDB compile). Alternative: a new job. Reason: time; the launcher job is short today.
3. **Both slim sets.** Chosen: `cli` (the issue's) must be green; `rdf` (the release's) is run too when cheap.
4. **Git timeouts in `edit::tests` on a busy machine** stay out of scope, as the issue says.

## 3. Tests

The slim runs are the test. In addition: `format_guard.rs` n6 (`the_answer_fields_equal_the_checked_in_list`) is split so the fields of `tables` and `query` are checked only with `duckdb` and every other tool's fields always; the README's test count line is refreshed from `cargo test -- --list | wc -l` on default features.

## 4. Docs

`tests/README.md` (the rule, the three commands), README ~1966 (the slim test command) and ~2260 (today: "`.github/workflows/ci.yml` runs the same on every push, builds, lints and tests the library alone (`--no-default-features`), then `cargo clippy`" → add the slim set and the `serve` set), `Cargo.toml` `[features]` comment (one line pointing at the rule), CHANGELOG ("Fixed": the slim suite is green; how to count).

## 5. Build steps

1. Run the slim set locally (`--features cli`, then `--features rdf`, then `--no-default-features`, then `--features serve`); write the failing list in the PR as found.
2. Gate each test; re-run until green on all four sets; default features still green.
3. CI steps; watch the job time before and after and write it in the PR.
4. Docs.

## 6. Watch out

1. `cfg!(feature = …)` inside a test is a run-time branch; `#[cfg(feature = …)]` on a function removes it. A test that is half-and-half keeps the attribute off and uses the branch.
2. `format5_read.rs:131` expects "will not save to it" from an `export --rdf` on an older space; without `rdf` the RDF refusal comes first. Gate the whole test, or make its RDF arm conditional and keep the CLI/MCP/page arms.
3. `oauth_http.rs:850` asserts the wording "not available to a connection" for `query`; without DuckDB the feature refusal may come first; check which refusal the code gives first and gate accordingly rather than loosening the assertion.
4. `tests/library_pins.rs` already branches on `duckdb` (parquet pins answer unknown without it); leave it.
5. Do not touch `src/`; if a gate seems to need a code change, write it in the PR as a finding instead.

## 7. Out of scope

Flaky git timeouts; changing what any slim build does; adding features.
