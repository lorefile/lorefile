# Tests

Every feature set's suite is green on its own (#62), so a test says which optional feature it needs:

- It runs the `lorefile` program: `#![cfg(feature = "cli")]` at the top of the file.
- It calls `export --rdf` or `import --from-rdf`: `rdf`. It calls `query`, `/api/query`, `/api/tables` or the MCP `tables` tool, runs a rule's `sql:`, or reads parquet or duckdb rows: `duckdb`. It reads an `.xlsx` workbook: `xlsx`.
- The whole test needs it: `#[cfg(feature = "…")]` above its `#[test]`; every test in the file: `#![cfg(feature = "…")]` at the top; one part: `if cfg!(feature = "…") { … }` around that part, so the rest still runs (`#[cfg(feature = "…")]` on the block when it calls a gated helper).

The five sets, each `0 failed` (CI runs four and compiles `--features rdf`): `cargo test --locked` (every feature), and `cargo test --locked --no-default-features --no-fail-fast` with `--features cli` (the small CSV-only program), `--features rdf` (the program with no built-in git), nothing more (the library alone) and `--features serve` (the library with its server).

What a set leaves out: `cargo test --locked <flags> -- --list 2>/dev/null | grep -c ': test$'` on each, and compare.

**A space in a bucket** (#110): `tests/bucket.rs` runs several servers on a stand-in for Google Cloud Storage (`tests/support/bucket.rs`). `tests/bucket_starts.rs` starts folders of every kind on it, with kills, lost answers and locks in the way, and reads from the files whether anything was lost or mixed up: a dozen fixed rounds, or as many as fit into `LOREFILE_TEST_STARTS=<seconds>`, from `LOREFILE_TEST_SEED=<n>` on. The same on a real bucket, in new folders of its own there, with the key where Google's tools look for it: `LOREFILE_TEST_BUCKET=gs://<bucket>/<folder> cargo test --locked --test bucket -- --ignored --nocapture`.
