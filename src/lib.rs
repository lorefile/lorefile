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
//! // the card's row, as your app fetched it from the payments warehouse: Lorefile never reads it
//! let card = serde_json::json!({ "payment_method_id": "PM-88213", "customer_id": "CUS-0107", "status": "active" });
//! let inputs = Inputs::new().set("order", "ORD-1007").set("rma", "RET-501").set("payment_method", card).set("customer", "CUS-0107");
//! let check = space.check("refund_order", &inputs)?;
//! assert_eq!(check.verdict, Verdict::Pass);
//! match check.verdict {
//!     Verdict::Pass | Verdict::Warn if check.requires_approval_from.is_empty() => {
//!         // nobody has to approve: your own code refunds the order (Lorefile never does)
//!     }
//!     Verdict::Pass | Verdict::Warn => {
//!         // the rules hold: ask whoever `check.requires_approval_from` names first
//!     }
//!     Verdict::Fail => {
//!         // don't: `check.summary` names the guardrail that stops it
//!     }
//!     Verdict::Unknown => {
//!         // fetch what `check.summary` says is missing, and ask again; never read it as a pass
//!     }
//! }
//! # Ok::<(), lorefile::Error>(())
//! ```
//!
//! # Reading a check
//!
//! A [`Check`] answers two questions. Its [`Verdict`]: `Pass` and `Warn` may go ahead (a `Warn`
//! carries a note, as `lorefile check` says "may proceed"), `Fail` may not, and `Unknown` means
//! something the rules read is missing, so fetch it and ask again. And who must say yes first:
//! [`Check::requires_approval_from`], empty when nobody does. A `Pass` with a name there is not a
//! go-ahead until that person or team agrees.
//!
//! A guardrail can read a function of your app's own: [`Space::function`] gives it by name, and a
//! rule calls it as `app("fraud_score", order.order_id)`. Without it, or when it fails, the
//! guardrail is unknown, never a pass.
//!
//! # What the library never does
//!
//! It never runs an action. By default it reads no credential but the sign-in of a server it starts and, with
//! the `git-builtin` feature, a token an app passes to one `Space::push`, `Space::pull` or
//! `Space::sync`, used for that call and kept nowhere; a server started with `ServeOptions::bucket`
//! (the `bucket` feature) reads that bucket's key where Google's own tools look for it, and one with
//! `ServeOptions::bucket_pass` reads no key and holds the short-lived pass your app lends in memory
//! only; one with `ServeOptions::team_tools` (the `team-tools` feature) keeps the keys its owner gives
//! it for other MCPs, locked, and calls only the addresses the owner added; a function your app gives
//! ([`Space::function`]) runs in your process and is handed no file, no credential and no way to write. It
//! writes a space's YAML files in these ways only, each through the page's save gate (compiled
//! again on today's files, refused if the space would have an error, written, committed when the
//! space has its own history, recorded): [`Space::accept`] accepts a proposal for a named person,
//! and that accept is the page's Accept and its Accept all, the same code (refused also if the space
//! changed since the proposal was listed, and recorded with who accepted; an import or a bundle is
//! taken whole); and a `lorefile::Server` you start with
//! edits on (the `serve` feature, below; `ServeOptions::allow_edit(true)`) writes as `lorefile
//! serve --allow-edit` does: its page accepts and edits under its own sign-in, and an agent's clean
//! change is written straight in; \[experimental\] [`Space::copy_to`] copies a space into an
//! empty store as one change, in a person's name; and \[experimental\]
//! [`Space::create_from_templates`] writes a new space's files into a folder that holds no space. A space kept in a store ([`Space::open`], #72) is
//! written only as one [`Store::commit`] the gate made, never as a file. No other call writes a YAML file, and `Space::accept` takes none
//! without a person's name; [`Space::propose`], [`Space::learn_run`] and
//! [`Space::import_markdown`] write one proposal under `.lorefile/` (an import from notes, on its
//! own branch in a folder with its own history), [`Space::export_markdown`] writes Markdown notes
//! outside the space and never a YAML file, and an [`McpSession`] only queues; with the
//! `git-builtin` feature, `Space::pull` writes what the shared copy brings in, as the page's Pull
//! does, and \[experimental\] `Space::sync` does the same and, when both copies changed, makes this
//! copy's changes again on top, each through the save gate (STABILITY.md, rule 11). It reads rows inside the space's folder only. With `git-builtin` it starts no process for
//! history: a save's commit, a proposal's or an import's branch and the W161 reads below run in
//! libgit2, compiled in, and run no git hook; `Space::push` and `Space::pull` use the git program
//! only when given no token and one is on the computer. Without it, an import's branch runs the
//! folder's `reference-transaction` and `post-index-change` hooks, and besides a save's own `git` commands (the ones the page's save runs, and so the folder's git
//! hooks: accept only in folders you trust) starts no process but three read-only `git` commands,
//! as `lorefile validate` does to say W161: when a private definition sits in a file Share pushes
//! or the space has a `private/` folder, loading, planning and proposing ask git for the space's
//! repository and its remote (`git rev-parse --show-toplevel`, `git remote get-url origin`); and
//! for a space with a `private/` folder and a remote, which files in that folder git tracks or
//! would add (`git -c core.fsmonitor=false -c core.untrackedCache=false -c log.showSignature=false
//! -c protocol.allow=never ls-files --cached --others --exclude-standard -t -z -- private`, with no
//! transport allowed, so the folder's git config starts no program and fetches nothing). A
//! `lorefile::Server` runs the git commands `lorefile serve` runs (its page's History and Share
//! card; with edits on, Start history, Push and Pull), and an agent's proposal that waits on its
//! own branch there runs the folder's `reference-transaction` and `post-index-change` hooks. For
//! the same space and input, built with the same features, [`Space::check`] gives the verdict
//! `lorefile check` gives and [`Space::summary`] the text MCP `summary` gives. Without the `duckdb`
//! feature, rows in parquet and duckdb files are not read, and a check that needs them answers
//! `Unknown` where the program answers.
//!
//! # Other AI apps, and the review page, in your app
//!
//! \[experimental\] Two ways, neither a second program: with the `serve` feature, [`Server`] starts
//! the server `lorefile serve` runs, in your process (its page, `/mcp`, its sign-in; it prints
//! nothing), and stops it; with no feature, [`McpSession`] answers one MCP client over any reader
//! and writer, so your program can be a helper command an MCP client starts. A session queues what
//! its client suggests and never writes. The login token is the page's password: show
//! [`Server::login_url`] to the person, never to an agent, and give agents [`Server::agent_token`].
//! `ServeOptions::identify` signs people in to the page and agents in to `/mcp` with your app's
//! own sign-in.
//!
//! # Private definitions
//!
//! A space can keep definitions private (format 5). Every answer leaves them out, as MCP does for
//! a caller who doesn't pass `include_private`, unless you ask with [`Space::include_private`]. A
//! check still runs every guardrail, private ones too. [`Space::plan`] holds back the text of a
//! file that holds or names one. This is what is shown by default, so an answer can be handed to
//! an agent as it is; it is not a lock, since your app can always ask with `include_private()` or
//! read the folder. A value `validate` flags as a possible secret (W130) is never in an answer,
//! asked either way: `plan` shows it as `(not shown)` (an address keeps its host, with `***` for
//! its password), and holds back a file whose flagged setting is a list or a map.
//!
//! # Features
//!
//! | Feature | Default | What it adds |
//! |---|---|---|
//! | `cli` | yes | the program: command line, MCP server, web page, sign-in. It turns `serve` on. Leave it off for the library alone |
//! | `serve` | through `cli` | \[experimental\] [`Server`]: the web server, its page, OAuth and named tokens, started and stopped inside your app. Adds `tiny_http` and `getrandom` |
//! | `duckdb` | yes | a check reads parquet and duckdb rows in the space (DuckDB compiles from source, minutes) |
//! | `rdf`, `xlsx` | yes | commands of the program (export, import); they turn `cli` on and add nothing to the library |
//! | `git-builtin` | yes | history with no git program: libgit2 compiled in does a save's commit, branches, Accept and Undo, starting no process and running no hook; \[experimental\] `Space::push`, `Space::pull`, `Space::share_address`, `Space::set_share_address`, with a token for one call. Push and Pull over https go through a transport of Lorefile's own (`ureq`, with the system's TLS through native-tls), which stops each network call at 90 seconds, a server's list of refs at 64 MB and its answer to a push at 1 MB. About 4.9 MB, most of it OpenSSL compiled in (macOS and Linux) |
//! | `bucket` | yes | \[experimental\] `ServeOptions::bucket` and the program's `serve --bucket`: a space whose home is a Google Cloud Storage bucket. It turns `serve` and `git-builtin` on and adds `ring`, for one signature. It calls the bucket only on a server started with one |
//! | `webhook` | no | \[experimental\] the program's `serve --events-webhook`: each [`Event`] POSTed to a URL. It turns `cli` on and adds rustls to `ureq`; without it nothing in Lorefile calls the network by itself (the built-in git's Push and Pull call only the address Share shows, when a person presses them) |
//! | `choose-packs` | no | compile in only the packs named by a `pack-<name>` feature; for an application's own `Cargo.toml` |
//! | `pack-<name>` | no | with `choose-packs`, keeps that pack in (`pack-personal`, `pack-stripe`, …) |
//!
//! The built-in examples are in the program only. A space that uses a pack a `choose-packs` build
//! left out is refused by [`Space::load`] in one sentence, never read without it.
//!
//! What may change, and what may not, is in
//! [STABILITY.md](https://github.com/lorefile/lorefile/blob/main/STABILITY.md) (rule 11);
//! `stability/api.txt` lists every public item.

#![warn(missing_docs)]
// built without the program (`cli` off), much of the inside serves only the program
#![cfg_attr(not(feature = "cli"), allow(dead_code, unused_imports))]

#[cfg(feature = "serve")]
mod access;
mod advice;
mod answer;
mod api;
pub use api::*;

mod areas;
mod asks;
mod branch;
mod bucket;
mod bundle;
mod card;
mod changelist;
mod clash;
mod compose;
mod data;
mod decide;
mod decisions;
#[cfg(feature = "duckdb")]
mod duck;
mod edit;
mod events;
mod flags;
#[cfg(feature = "cli")]
mod examples;
mod format4;
mod history;
#[cfg(feature = "serve")]
mod host;
mod iri;
mod learn;
mod review;
mod review_dates;
mod store;
mod approvals;
mod changes;
mod extra;
mod lineup;
mod loader;
mod markdown;
mod migrate;
mod mine;
mod needs;
#[cfg(feature = "cli")]
mod onefile;
mod onename;
mod plainyaml;
mod preview;
mod private;
mod retired;
mod mcp;
mod mcp_source;
mod mcp_tools;
#[cfg(feature = "serve")]
mod oauth;
mod ontology;
mod ossie;
mod page;
mod patch;
mod people;
mod plane;
mod policy;
mod promote;
mod proposals;
mod questions;
#[cfg(feature = "rdf")]
mod rdf;
mod reach;
mod references;
mod releases;
mod rules;
mod run;
mod schema;
mod self_check;
#[cfg(feature = "serve")]
mod serve;
#[cfg(feature = "serve")]
mod signin;
mod sheets;
mod site;
mod source_notes;
mod sources;
mod spaces;
#[cfg(test)]
mod surface;
mod sync;
mod task;
#[cfg(feature = "serve")]
mod structure;
#[cfg(feature = "serve")]
mod team;
#[cfg(feature = "team-tools")]
mod team_tools;
mod templates;
#[cfg(feature = "serve")]
mod house_rules;
#[cfg(feature = "serve")]
mod keys;
#[cfg(feature = "serve")]
mod tokens;
mod trust;
mod usage;
mod validate;
mod warehouse;
#[cfg(feature = "webhook")]
mod webhook;
#[cfg(feature = "serve")]
mod workspace;
mod space_list;
#[cfg(feature = "cli")]
mod cli;

#[cfg(feature = "cli")]
pub(crate) use cli::{print_report, with_layout};
#[cfg(all(test, feature = "cli"))]
pub(crate) use cli::Cli;

/// Set by the program first thing: then a line `notice` is given goes to stderr. Inside an app (the
/// library, its `Server`) Lorefile prints nothing (#38, decision 9).
static NOTICES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// A line for whoever runs the program (a reload that failed, a branch git kept): written to stderr
/// by the program, and never by the library, whose app owns its stderr.
pub(crate) fn notice(msg: &str) {
    if NOTICES.load(std::sync::atomic::Ordering::Relaxed) {
        eprintln!("{}", msg);
    }
}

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
    __cli_main_from(std::env::args_os().collect())
}

/// The program's `main` with its command line given, the program's name first: for the `lorefile`
/// command the Python package carries in its native file (bindings/python), where the process's
/// own arguments are Python's. Not part of the library's API.
#[cfg(feature = "cli")]
#[doc(hidden)]
pub fn __cli_main_from(args: Vec<std::ffi::OsString>) -> anyhow::Result<()> {
    // the program speaks to the person who started it
    NOTICES.store(true, std::sync::atomic::Ordering::Relaxed);
    cli::main(args)
}
