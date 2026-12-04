//! lorefile: a lightweight, file-based, agent-first ontology graph.
//! YAML folder in → compiled graph → CLI, MCP server, web UI out.

mod areas;
mod branch;
mod bundle;
mod compose;
mod data;
mod decisions;
#[cfg(feature = "duckdb")]
mod duck;
mod edit;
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
mod cli;

pub(crate) use cli::{load_ontology, print_report, with_layout};
#[cfg(test)]
pub(crate) use cli::Cli;

/// The program's `main`, for `src/main.rs` only. Not part of the library's API.
#[doc(hidden)]
pub fn __cli_main() -> anyhow::Result<()> {
    cli::main()
}
