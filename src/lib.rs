//! Lorefile: a team's business knowledge in plain YAML files, for AI agents. The files say what
//! the business's words mean, where its rows live and which guardrails an action must pass;
//! Lorefile checks them and answers agents through MCP, a command line and a web page.
//!
//! This crate is the library: the same answers, as a function call. The program is
//! `cargo install lorefile` (or `npx lorefile`).
//!
//! ```toml
//! [dependencies]
//! lorefile = { version = "0.4", default-features = false }
//! ```
//!
//! ```
//! use lorefile::{Inputs, Space, Verdict};
//!
//! let space = Space::load(concat!(env!("CARGO_MANIFEST_DIR"), "/examples/ecommerce"))?;
//! let check = space.check("refund_order", &Inputs::new().set("order", "ORD-1007").set("rma", "RMA-2001").set("payment_method", "PM-07").set("customer", "CUS-0107"))?;
//! println!("{:?}: {}", check.verdict, check.summary);
//! if check.verdict == Verdict::Pass {
//!     // your own code refunds the order: Lorefile never does
//! }
//! # Ok::<(), lorefile::Error>(())
//! ```
//!
//! # What the library never does
//!
//! It never accepts a proposal (a person does, on the page), never writes a space's YAML files
//! ([`Space::propose`] writes one proposal under `.lorefile/`), never runs an action and never
//! reads a credential. For the same space and input, [`Space::check`] gives the verdict
//! `lorefile check` gives and [`Space::summary`] the text MCP `summary` gives.
//!
//! # Private definitions
//!
//! A space can keep definitions private (format 5). Every answer leaves them out, as MCP does for
//! a caller who doesn't pass `include_private`, unless you ask with [`Space::include_private`]. A
//! check still runs every guardrail, private ones too.
//!
//! # Features
//!
//! | Feature | Default | What it adds |
//! |---|---|---|
//! | `cli` | yes | the program: command line, MCP server, web page, sign-in. Leave it off for the library alone |
//! | `duckdb` | yes | a check reads parquet and duckdb rows in the space (DuckDB compiles from source, minutes) |
//! | `rdf`, `xlsx` | yes | commands of the program (export, import); they turn `cli` on and add nothing to the library |
//!
//! What may change, and what may not, is in
//! [STABILITY.md](https://github.com/lorefile/lorefile/blob/main/STABILITY.md) (rule 11);
//! `stability/api.txt` lists every public item.

#![warn(missing_docs)]
// built without the program (`cli` off), much of the inside serves only the program
#![cfg_attr(not(feature = "cli"), allow(dead_code, unused_imports))]

mod api;
pub use api::*;

mod areas;
mod branch;
mod bundle;
mod compose;
mod data;
mod decisions;
#[cfg(feature = "duckdb")]
mod duck;
mod edit;
#[cfg(feature = "cli")]
mod examples;
mod format4;
mod iri;
mod learn;
mod review;
mod approvals;
mod changes;
mod extra;
mod loader;
mod migrate;
mod plainyaml;
mod preview;
mod private;
mod retired;
mod mcp;
#[cfg(feature = "cli")]
mod oauth;
mod ontology;
mod ossie;
mod page;
mod patch;
mod people;
mod plane;
mod proposals;
#[cfg(feature = "rdf")]
mod rdf;
mod reach;
mod rules;
mod run;
mod schema;
#[cfg(feature = "cli")]
mod serve;
mod sheets;
mod site;
mod sources;
mod spaces;
#[cfg(test)]
mod surface;
mod task;
mod trust;
mod validate;
#[cfg(feature = "cli")]
mod cli;

#[cfg(feature = "cli")]
pub(crate) use cli::{print_report, with_layout};
#[cfg(all(test, feature = "cli"))]
pub(crate) use cli::Cli;

/// Read, compile and validate one space folder: what every reader of a space starts from.
pub(crate) fn load_ontology(dir: &std::path::Path) -> anyhow::Result<(ontology::Ontology, validate::Report)> {
    let raw = loader::load(dir)?;
    let ont = ontology::Ontology::from_raw(raw);
    let report = validate::validate(&ont);
    Ok((ont, report))
}

/// The program's `main`, for `src/main.rs` only. Not part of the library's API.
#[cfg(feature = "cli")]
#[doc(hidden)]
pub fn __cli_main() -> anyhow::Result<()> {
    cli::main()
}
