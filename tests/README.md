# Tests

Every feature set's suite is green on its own (#62), so a test says which optional feature it needs:

- It runs the `lorefile` program: `#![cfg(feature = "cli")]` at the top of the file.
- It calls `export --rdf` or `import --from-rdf`: `rdf`. It calls `query`, `/api/query`, `/api/tables` or the MCP `tables` tool, runs a rule's `sql:`, or reads parquet or duckdb rows: `duckdb`. It reads an `.xlsx` workbook: `xlsx`.
- The whole test needs it: `#[cfg(feature = "…")]` above its `#[test]`; every test in the file: `#![cfg(feature = "…")]` at the top; one part: `if cfg!(feature = "…") { … }` around that part, so the rest still runs (`#[cfg(feature = "…")]` on the block when it calls a gated helper).

The five sets, each `0 failed` (CI runs four and compiles `--features rdf`): `cargo test --locked` (every feature), and `cargo test --locked --no-default-features --no-fail-fast` with `--features cli` (the small CSV-only program), `--features rdf` (the program with no built-in git), nothing more (the library alone) and `--features serve` (the library with its server).

What a set leaves out: `cargo test --locked <flags> -- --list 2>/dev/null | grep -c ': test$'` on each, and compare.

**A space in a bucket** (#110): `tests/bucket.rs` runs several servers on a stand-in for Google Cloud Storage (`tests/support/bucket.rs`). `tests/bucket_starts.rs` starts folders of every kind on it, with kills, lost answers and locks in the way, and reads from the files whether anything was lost or mixed up: a dozen fixed rounds, or as many as fit into `LOREFILE_TEST_STARTS=<seconds>`, from `LOREFILE_TEST_SEED=<n>` on. The same on a real bucket, in new folders of its own there, with the key where Google's tools look for it: `LOREFILE_TEST_BUCKET=gs://<bucket>/<folder> cargo test --locked --test bucket -- --ignored --nocapture`.

**A build without DuckDB** (0.4.21): `tests/build_pages.rs` checks what the page and MCP offer where there is no SQL (`can.sql` false, no `query` or `tables` in `tools/list`, a call answering the plain sentence). That part runs only in a build without the `duckdb` feature: `cargo test --locked --no-default-features --features cli --test build_pages` (or `--features serve,bucket`, the build www.lorefile.dev runs). `tests/scale.rs`'s `ap1100::build_pages_open_within_a_second` checks every Build page's list and one item on the airport shape: `cargo test --release --test scale -- --ignored --test-threads=1 ap1100::build_pages_open_within_a_second`.

**What AIs read, named releases, who waits** (0.4.23): `tests/usage.rs` counts what an AI reads over HTTP and checks what the file never holds, Still needed?, Keep, the switch and two bucket servers adding up (it needs the `bucket` feature, as `tests/flags.rs` does); `tests/releases.rs` marks, reads, compares, goes back to and removes a release through the real binary, with a private word in a release's name never told; `tests/releases_bucket.rs` has two servers on one bucket mark and read releases (`bucket`); `tests/for_you.rs` follows Sam's and Priya's For you, `GET /api/needs?for=me`'s refusals and the `review_asked` / `review_answered` events through the real binary.
