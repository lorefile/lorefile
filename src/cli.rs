//! The program: the command line, its commands and the servers they start. `src/main.rs` calls
//! `main` here through `lorefile::__cli_main`; nothing in this module is part of the library's API.

#[allow(unused_imports)]
use crate::*;
use anyhow::{bail, Result};
use clap::{CommandFactory, FromArgMatches, Parser, Subcommand};
use crate::data::DataLayer;
use crate::edit::EditConfig;
use indexmap::IndexMap;
use crate::ontology::Ontology;
use serde_json::{json, Value as Json};
use crate::spaces::Registry;
use std::path::{Path, PathBuf};

#[derive(Parser)]
#[command(name = "lorefile", version, about = "Lorefile: a team's business knowledge in plain YAML files, for AI agents. YAML in; MCP, CLI and a web page out.")]
pub(crate) struct Cli {
    /// An ontology folder, or a folder of spaces (one sub-folder per ontology). Defaults to ./ontology, else the current folder.
    #[arg(short, long, global = true)]
    dir: Option<PathBuf>,
    /// Which space to work on when --dir holds several (shipped examples start with @, e.g. @supply-chain).
    #[arg(short, long, global = true)]
    space: Option<String>,
    /// Leave out the examples and packs that ship inside the binary.
    #[arg(long, global = true)]
    no_examples: bool,
    /// [experimental] Offer the built-in examples to agents on `--tools core` too (`mcp`,
    /// `serve`). Without it a core agent is offered your own spaces only; the other sets always
    /// list the examples.
    #[arg(long, global = true, conflicts_with = "no_examples")]
    examples: bool,
    /// Print machine-readable JSON instead of text.
    #[arg(long, global = true)]
    json: bool,
    /// A folder outside the space whose csv, parquet and duckdb files a source may read
    /// (repeatable). Without it, a source reads only files inside its space's folder.
    #[arg(long = "data-dir", value_name = "FOLDER", global = true)]
    data_dir: Vec<PathBuf>,
    /// Show the definitions the space keeps private too (format 5): in summary, describe, search,
    /// check and the other answers, and in an export, each marked private so an import keeps it
    /// private. Without it they are left out, and a check holds back a private rule's words.
    #[arg(long = "include-private", global = true)]
    include_private: bool,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
#[allow(clippy::large_enum_variant)] // the command line, parsed once
enum Cmd {
    /// Compile the folder (every space, on a folder of spaces) and report errors and warnings.
    Validate {
        /// Print every line: a code said more than 20 times shows its first 5 and a count, and the
        /// errors that follow from a file that did not load are counted under it, unless this is set.
        #[arg(long)]
        all: bool,
        /// Also warn (W124) where the files stray from the layout for a large space: one entity per
        /// file under types/<area>/<sub-area>/, field sets under fields/, at most 50 guardrails a
        /// file, areas in each entity's `domain:` rather than lists in ontology.yaml. Never an error.
        #[arg(long)]
        layout: bool,
        /// Also run every guardrail's `sql:` over the rows read here (csv, parquet, duckdb in the
        /// space) and warn (W143) for each that finds rows breaking it.
        #[arg(long)]
        rows: bool,
        /// Only what is about this area (or a sub-area of it): `--area Billing`.
        #[arg(long)]
        area: Option<String>,
        /// Only what is in files under this path: `--path types/billing`.
        #[arg(long)]
        path: Option<String>,
        /// Say you have read every announced change to what a check answers, up to this version:
        /// writes `checked_with:` in ontology.yaml, and W156 then names only later ones (format 5).
        #[arg(long)]
        seen: bool,
    },
    /// Print the compact Markdown summary agents load into their context.
    Summary {
        /// What bears on this task only, in at most 600 words unless --max-words says: `--task "refund an order"`.
        #[arg(long)]
        task: Option<String>,
        /// At most this many words, cut by importance; the answer's header says how many it used. Under 100 the answer is compact; under 40 is answered as 40.
        #[arg(long = "max-words")]
        max_words: Option<usize>,
    },
    /// Describe a type, relationship, action, rule, or source.
    Describe { name: String },
    /// Search names, descriptions, rules, and glossary.
    Search {
        query: Vec<String>,
        #[arg(long, default_value_t = 15)]
        limit: usize,
    },
    /// Types reachable from a type within N hops.
    Neighbors {
        name: String,
        #[arg(long, default_value_t = 1)]
        depth: usize,
    },
    /// Shortest relationship path between two types.
    Path { from: String, to: String },
    /// Rules that apply to a type, relationship, or action.
    Rules { name: String },
    /// Where a type's data lives.
    Where { name: String },
    /// List rows for a type (inline or csv sources).
    Instances {
        name: String,
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    /// Check whether an action may be taken: `check switch_supplier part=BRK-220 to=V-10422`.
    Check {
        action: String,
        /// input=value pairs; value may be a key or inline JSON like to='{"tier":3}'
        inputs: Vec<String>,
        /// input=Entity: the kind of entity an input is (a kind of the one it takes), or which
        /// one it is when it takes one of several (`EmailThread | SlackThread`).
        #[arg(long = "kind")]
        kinds: Vec<String>,
        /// name=value: a metric's value, read with its recipe, for a rule that says metric("name").
        #[arg(long = "metric")]
        metrics: Vec<String>,
        /// Who is asking: the agent's name, as an action's `may_be_called_by` lists it. Taken as
        /// said (format 5).
        #[arg(long)]
        caller: Option<String>,
    },
    /// Run one read-only SQL statement (SELECT/WITH) over the ontology tables and data views, via DuckDB.
    Query {
        /// The SQL, or `-` to read it from stdin. Tables: nodes, properties, edges, constraints, actions, sources; one view per type.
        sql: String,
        /// Row cap (hard maximum 500).
        #[arg(long, default_value_t = 500)]
        limit: usize,
    },
    /// List what SQL can see: ontology tables, data views, and what could not be attached.
    Tables,
    /// Run the MCP server over stdio (for Claude, Cursor, ChatGPT, agents).
    Mcp {
        /// Let `propose_change` write YAML files (default: it only validates).
        #[arg(long)]
        allow_edit: bool,
        /// Commit each accepted change even when the space sits inside some other repository.
        /// (Spaces with a history of their own commit every change by default.)
        #[arg(long, requires = "allow_edit", conflicts_with = "no_commit_edits")]
        commit_edits: bool,
        /// Never commit: leave accepted changes uncommitted, even in a space's own history.
        #[arg(long)]
        no_commit_edits: bool,
        /// Don't start history for a space that has no repository yet (it is started by itself
        /// at start-up with --allow-edit; the History page keeps its Start history button).
        #[arg(long)]
        no_history: bool,
        /// [experimental] The caller every check from this launch carries (an action's `may_be_called_by`).
        /// Set it in the client's config file: the agent can't change it, and a `caller` it passes is
        /// ignored with a note. Without it, `caller` is taken as the agent says it.
        #[arg(long = "as", value_name = "CALLER", value_parser = caller_arg)]
        acts_as: Option<String>,
        /// [experimental] Which tools agents are offered: all (the default), stable, core (five tools
        /// with short descriptions, for a small local model: summary, where_is, constraints_for,
        /// validate, propose_patch), or tool names with commas between them. A tool left out is
        /// refused when called.
        #[arg(long, value_name = "SET", value_parser = tools_arg)]
        tools: Option<mcp::ToolSet>,
    },
    /// Serve the web UI and JSON API.
    Serve {
        #[arg(long, default_value_t = 7070)]
        port: u16,
        /// Address to bind. Use 0.0.0.0 inside a container.
        #[arg(long, default_value = "127.0.0.1")]
        host: String,
        /// Let the page create, edit and delete YAML files (default: read-only).
        #[arg(long)]
        allow_edit: bool,
        /// [experimental] No definition reaches main without the Accept of a person other than the one
        /// who wrote it: Publish is refused, and what an AI app suggests always waits. Undo and grades
        /// are the exceptions. People are told apart by their own sign-in (`lorefile team add`).
        #[arg(long, requires = "allow_edit", conflicts_with = "no_auth")]
        require_review: bool,
        /// [experimental] Keep 0.4.19's flow: what a person's own AI saves waits as its own suggestion,
        /// instead of going to that person's branch (My branch, on by default).
        #[arg(long)]
        suggestions_wait: bool,
        /// Commit each accepted change even when the space sits inside some other repository.
        /// (Spaces with a history of their own commit every change by default.)
        #[arg(long, requires = "allow_edit", conflicts_with = "no_commit_edits")]
        commit_edits: bool,
        /// Never commit: leave accepted changes uncommitted, even in a space's own history.
        #[arg(long)]
        no_commit_edits: bool,
        /// Don't start history for a space that has no repository yet (it is started by itself
        /// at start-up with --allow-edit; the History page keeps its Start history button).
        #[arg(long)]
        no_history: bool,
        /// The login token: the person's password for the page. Else LOREFILE_TOKEN, else the one
        /// saved in <dir>/.lorefile/auth.toml, else a new one is made, saved there and printed.
        #[arg(long, conflicts_with = "no_auth")]
        token: Option<String>,
        /// The agent token: what agents send to /mcp (it can't sign in to the page). Else
        /// LOREFILE_AGENT_TOKEN, else the one saved in <dir>/.lorefile/auth.toml, else a new one.
        #[arg(long, conflicts_with = "no_auth")]
        agent_token: Option<String>,
        /// No login: anyone who can reach the port can read (and with --allow-edit, write).
        /// For a laptop, or behind a proxy that already signs people in.
        #[arg(long)]
        no_auth: bool,
        /// Allow --no-auth on an address other machines can reach (e.g. --host 0.0.0.0).
        #[arg(long, requires = "no_auth")]
        i_know: bool,
        /// With --no-auth, one more name the server answers to as `Host` (repeatable): the name
        /// a proxy or Docker sends. localhost, 127.0.0.1, [::1] and the --host address always pass.
        #[arg(long = "allow-host", value_name = "NAME")]
        allow_host: Vec<String>,
        /// Turn off the OAuth sign-in that ChatGPT's and Claude's connectors use. (It is on by
        /// itself with the login token, for requests that arrive over HTTPS through a tunnel or proxy.)
        #[arg(long)]
        no_oauth: bool,
        /// Answer OAuth sign-ins on this one address only, e.g. https://acme-lorefile.fly.dev.
        /// Optional: without it the address is read from each request. Else LOREFILE_PUBLIC_URL.
        #[arg(long, value_name = "URL")]
        public_url: Option<String>,
        /// Allow one more OAuth return address, matched exactly (repeatable). ChatGPT's, Claude's
        /// and this machine's loopback addresses are always allowed.
        #[arg(long = "oauth-redirect", value_name = "URL")]
        oauth_redirect: Vec<String>,
        /// [experimental] Which tools agents are offered: all (the default), stable, core (five tools
        /// with short descriptions, for a small local model: summary, where_is, constraints_for,
        /// validate, propose_patch), or tool names with commas between them. A tool left out is
        /// refused when called. It is the default, not a limit: a named token made with its own
        /// --tools gets that set instead, wider or narrower.
        #[arg(long, value_name = "SET", value_parser = tools_arg)]
        tools: Option<mcp::ToolSet>,
        /// [experimental] /mcp hands out no session: no Mcp-Session-Id after initialize, and an id
        /// an AI app still sends is answered as if it sent none. For several servers at one address
        /// (a load balancer, serverless functions), where the next request may reach another one.
        /// It turns the notification stream off too: an app calls a tool again to see a change.
        #[arg(long)]
        no_mcp_sessions: bool,
        /// [experimental] GET /mcp opens no notification stream (405), so no thread is held for
        /// one. Sessions still note a change made outside in their next tool answer.
        #[arg(long)]
        no_mcp_streams: bool,
        /// [experimental] The largest upload, in megabytes (1 to 100): a request body on the page
        /// and the text of one bundle, 4 MB and 5 MB without it. /mcp then takes twice that and 2 MB
        /// more. A body over its limit is refused by its declared length, before it is read.
        #[arg(long, value_name = "MB")]
        max_upload_mb: Option<u32>,
        /// [experimental] Count nothing of what AIs read: no "AIs read this" lines on the page, no `.lorefile/usage.json`
        /// written. Without it, which definitions a connected AI asks for by name is counted per space (names and a
        /// count per day; never rows, never the question, never who asked), and a person turns it off in Settings.
        #[arg(long)]
        no_usage: bool,
        /// [experimental] One more link in the page's side menu, after Use, on every screen
        /// (repeatable, 20 at most): LABEL=ADDRESS, or GROUP: LABEL=ADDRESS, e.g.
        /// "Help=https://wiki.example.com/lorefile". The address is a path on this site (/account) or
        /// an https:// address; anything else is refused. A link given without a group goes in Links.
        /// A path written inside:/account opens inside the page, in its main area, with the menu kept.
        #[arg(long = "menu", value_name = "LINK", value_parser = menu_arg)]
        menu: Vec<serve::MenuLink>,
        /// [experimental] One of the page's own items is a link of your app's instead (repeatable):
        /// ITEM: LABEL=ADDRESS, e.g. "how_to_use: Connect AI=inside:/account/connect-ai". ITEM is
        /// how_to_use, agents or data (the side menu's Use group), connect_agent (the footer and the
        /// "⋯" menu) or team (where sign-ins are managed, linked from People and Settings); the
        /// address is taken as --menu takes one.
        #[arg(long = "replace-item", value_name = "ITEM: LINK", value_parser = replace_item_arg)]
        replace_item: Vec<serve::PageItem>,
        /// [experimental] One of the page's own items is not shown (repeatable): how_to_use, agents,
        /// connect_agent, data or team.
        #[arg(long = "hide-item", value_name = "ITEM", value_parser = hide_item_arg)]
        hide_item: Vec<serve::PageItem>,
        /// [experimental] Append one JSON line per event to this file (#74): proposals queued,
        /// accepted and set aside, checks, saves and changes made outside, named tokens in use.
        /// Outside the served folder, or under its .lorefile/. The activity log is kept as before.
        #[arg(long, value_name = "FILE")]
        events_log: Option<PathBuf>,
        /// [experimental] Events carry private definitions' names and words (a summary as written,
        /// each file named, a private action by name), in the log and the webhook alike. Off by
        /// default: an event reads the space as a caller who may not see private definitions.
        #[arg(long)]
        events_private: bool,
        /// [experimental] POST each event as JSON to this URL, from a thread of its own, with no
        /// retries (a build with the `webhook` Cargo feature only; Lorefile calls nothing on the
        /// network otherwise). At most 1,000 wait; past that the oldest are dropped and counted.
        /// It shows in `ps`: an address that holds a secret goes in --events-webhook-file.
        #[arg(long, value_name = "URL", conflicts_with = "events_webhook_file")]
        events_webhook: Option<String>,
        /// [experimental] A file holding the webhook's address, read once at start: for an
        /// address with a secret in it (a Slack-style hook), so it is not on the command line.
        #[arg(long, value_name = "FILE")]
        events_webhook_file: Option<PathBuf>,
        /// [experimental] A file holding the webhook's shared secret: each POST then carries
        /// `X-Lorefile-Signature: sha256=<HMAC-SHA256 of "<timestamp>.<delivery>.<body>">`, the
        /// two from its `X-Lorefile-Timestamp` and `X-Lorefile-Delivery` headers. Never the secret
        /// itself on the command line.
        #[arg(long, value_name = "FILE")]
        events_secret_file: Option<PathBuf>,
        /// [experimental] Keep the workspace in a Google Cloud Storage bucket, e.g. gs://restaurant/acme:
        /// the folder becomes a working copy, and nothing is said to be saved until the bucket has
        /// it. An empty bucket is filled from the folder, an empty folder from the bucket. A folder of
        /// spaces, an empty one too, is a workspace: each space saves by itself; a folder that is one
        /// space keeps that space alone. The key is the file GOOGLE_APPLICATION_CREDENTIALS names, or a
        /// Google Cloud server's own account.
        #[arg(long, value_name = "ADDRESS", conflicts_with_all = ["no_commit_edits", "no_history"])]
        bucket: Option<String>,
        /// [experimental] The team's other tools through this server, reading only: its owner adds another MCP
        /// once, with one key, on the page's Tools screen, and says who may use which of its tools; people's AI apps and
        /// app keys then read with them through /mcp. This server then keeps those keys, locked, and calls those
        /// addresses; without the flag it holds no such key and calls nobody. It needs a sign-in: not with --no-auth.
        #[arg(long)]
        team_tools: bool,
        /// [experimental] With --team-tools, an address inside your own network that an MCP may have (repeatable): a
        /// name and a port, like http://qa-read:3000. Without it every MCP is at a public https:// address.
        #[arg(long, value_name = "ADDRESS", requires = "team_tools")]
        team_tools_allow: Vec<String>,
    },
    /// Who stands behind each definition: list the grades, accept, or record a check.
    Trust {
        #[command(subcommand)]
        op: Option<TrustCmd>,
    },
    /// Features being tried out (previews): list them, or turn one on or off for this space. Copies
    /// of Lorefile without a preview a space turns on will not read that space.
    Preview {
        #[command(subcommand)]
        op: Option<PreviewCmd>,
    },
    /// Propose a change in another space for a person there to accept: `propose promote`.
    Propose {
        #[command(subcommand)]
        op: ProposeCmd,
    },
    /// Write a small starter ontology into a folder, or with `--template` a space from business templates.
    Init {
        path: Option<PathBuf>,
        /// [experimental] Start from business templates instead of the small starter: one or more, with
        /// commas (`saas,services`). `lorefile templates` lists them.
        #[arg(long)]
        template: Option<String>,
    },
    /// [experimental] The business templates a new space can start from, with what each brings:
    /// `lorefile init sam-co --template saas,services`.
    Templates,
    /// Move a space to the file format this Lorefile writes (format 5), as one commit. Until then
    /// a space in an older format is read as it would be in format 5 and never saved to (W157). On
    /// a folder of spaces it moves each, a base before the spaces built on it.
    Migrate {
        /// The format to move to (this Lorefile's, 5). An older number only reports what that format
        /// can't hold: Lorefile never writes an older format.
        #[arg(long)]
        to: Option<u32>,
        /// List every change, what wants a person afterwards and every check that may answer
        /// differently, and write nothing.
        #[arg(long)]
        dry_run: bool,
        /// With --dry-run: every file, not the first few of each kind of change.
        #[arg(long)]
        all: bool,
        /// Move even while proposals wait for a person; they are set aside, "written for format 4;
        /// propose it again".
        #[arg(long)]
        leave_waiting: bool,
        /// Move the space from one revision of a preview to the next.
        #[arg(long, value_name = "NAME")]
        preview: Option<String>,
        /// Write an approver given as `none`, `n/a` or `no one` as `nobody`, so its check names no
        /// approver. Without it each stays as written, with W160. --dry-run lists them either way.
        #[arg(long)]
        nobody_words: bool,
    },
    /// Make a space built on another (format 5): `lorefile new acme --from client-base --param
    /// business_model=d2c --param time_zone=America/New_York`. It is written beside the base (in
    /// the folder `--dir` names) as one ontology.yaml that uses the base and fills its params.
    New {
        /// The new space's folder name.
        name: String,
        /// The space (a folder beside it) or `pack:<name>` it is built on.
        #[arg(long)]
        from: String,
        /// A param's value, `name=value`, as often as needed.
        #[arg(long = "param")]
        params: Vec<String>,
    },
    /// [experimental] Send this space's history to the address Share names (`origin`), as the page's Push does:
    /// with your own git sign-in, or for an https address a token from `--token-stdin`.
    Push {
        /// Read a token for an https address from the first line of stdin (a personal access
        /// token that may write to the repository), piped in: a terminal is refused, since it
        /// would show the token as you type. It is used for this push only, never kept or printed
        /// by Lorefile; it needs a Lorefile built with the built-in git (the default).
        #[arg(long)]
        token_stdin: bool,
    },
    /// [experimental] Bring in what the shared copy has and this one doesn't (fast-forward only), as the page's
    /// Pull does.
    Pull {
        /// Read a token for an https address from the first line of stdin, piped in (a terminal is
        /// refused), for this pull only.
        #[arg(long)]
        token_stdin: bool,
    },
    /// [experimental] Line this space's history up with the shared copy's (#66): when both changed,
    /// your accepted proposals are made again on top of the other copy's changes, through the save
    /// gate, with their own author and reason, and pushed; a person is asked only where both copies
    /// changed the same item. Never a force push; the old state is kept 30 days.
    Sync {
        /// Only say what a sync would do: how many changes to send and to get, and each conflict.
        /// Nothing is written.
        #[arg(long)]
        status: bool,
        /// For an item both copies changed, keep `ours`, `theirs`, or (a decided fact) `both`:
        /// `--keep theirs "entity Invoice"`. As often as needed, one per item `lorefile sync` (or `--status`)
        /// listed, all in one command, which it prints. If either copy changed since, nothing is written and
        /// it lists again.
        #[arg(long, num_args = 2, value_names = ["SIDE", "ITEM"], action = clap::ArgAction::Append)]
        keep: Vec<String>,
        /// Drop the old states earlier syncs kept (refs/lorefile/sync-backup/…) now, and do nothing else.
        #[arg(long, conflicts_with_all = ["status", "keep"])]
        forget: bool,
        /// Read a token for an https address from the first line of stdin, piped in (a terminal is
        /// refused), for this sync only.
        #[arg(long)]
        token_stdin: bool,
    },
    /// The examples: built in, added here, and the large ones fetched only when you ask by name.
    Examples {
        #[command(subcommand)]
        op: Option<ExamplesCmd>,
    },
    /// [experimental] Named agent tokens for tools that don't sign in with OAuth: each has its own level.
    Token {
        #[command(subcommand)]
        op: Option<TokenCmd>,
    },
    /// [experimental] The people who share this server's page: each signs in with a link of their own.
    Team {
        #[command(subcommand)]
        op: Option<TeamCmd>,
    },
    /// [experimental] The workspace's spaces: `list` (the default: their names, and which are archived), `rename`,
    /// `archive`, `restore` and `delete`; and changing spaces on a person's branch: `new`, `move`, `merge`, `split`,
    /// `update`, `status` and `publish`.
    #[command(name = "space")]
    Spaces {
        #[command(subcommand)]
        op: Option<SpaceCmd>,
    },
    /// [experimental] A workspace: one company's folder of spaces, which share one team, one login and one
    /// set of tokens and connections.
    Workspace {
        #[command(subcommand)]
        op: WorkspaceCmd,
    },
    /// Write the space for other tools: `--ossie` (Apache Ossie), `--rdf` (OWL, SKOS and SHACL) or `--markdown` (notes for a notes app).
    /// Or the whole space as one file, to load elsewhere: `--to acme.tar`.
    Export {
        /// The whole space in one new file, for `lorefile import --from` [experimental]: its YAML files as
        /// written, the proposals still waiting, and its past changes as a list to read. Private
        /// definitions stay out unless --include-private asks for them. No rows, no sign-in, no git data.
        #[arg(long, value_name = "FILE", conflicts_with_all = ["ossie", "rdf", "markdown", "format", "out"])]
        to: Option<PathBuf>,
        /// Apache Ossie (draft 0.3.0.dev0), the format dbt, Snowflake, Cube and NVIDIA's Auto Ontology read.
        #[arg(long, conflicts_with = "rdf")]
        ossie: bool,
        /// One RDF graph: OWL classes and properties, SKOS labels, SHACL shapes, for Protégé, GraphDB, Stardog, TopBraid.
        #[arg(long)]
        rdf: bool,
        /// Markdown notes for a notes app such as Obsidian [experimental]: one note per entity, action,
        /// word and website under --out, with front matter and [[links]]. A note you edited, and any
        /// note of your own, is never written over or deleted.
        #[arg(long, conflicts_with_all = ["ossie", "rdf"])]
        markdown: bool,
        /// With --rdf: turtle (default), jsonld, ntriples or rdfxml.
        #[arg(long, requires = "rdf")]
        format: Option<String>,
        /// Ossie: a folder for the three files (YAML, or JSON with --json), or a `.json` file for all three in one.
        /// RDF: the file to write. Without it the export is printed. Markdown: the folder for the notes (required).
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Create or extend a space from sheets (a folder of CSV files or an .xlsx workbook), a
    /// database's column list, Apache Ossie documents or an RDF file (OWL, RDFS, SKOS, SHACL).
    /// Nothing is written unless the result compiles. Onto a space that already has content, a
    /// sheets or schema import is one proposal on its own imports/<id> branch, for a person to accept.
    /// Notes from `export --markdown` come back as one proposal too.
    /// `--from acme.tar` loads a whole space that `export --to` wrote into a new folder.
    Import {
        /// A file `lorefile export --to` wrote [experimental]: the whole space, into the new or empty folder
        /// --into names. Nothing in it counts as approved here: its grades and people.yaml load only with
        /// --keep-grades (for your own export), and its proposals wait for a person. Needs --into <folder>.
        #[arg(long, value_name = "FILE", requires = "into", conflicts_with_all = ["from_ossie", "from_rdf", "from_sheets", "from_schema", "from_markdown", "template", "by", "reason", "report", "no_parents"])]
        from: Option<PathBuf>,
        /// The Ossie semantic model (YAML or JSON).
        #[arg(long, value_name = "SEMANTIC_MODEL", required_unless_present_any = ["from", "from_rdf", "from_sheets", "from_schema", "from_markdown", "template"], conflicts_with_all = ["from_rdf", "from_sheets", "from_schema", "from_markdown", "template"])]
        from_ossie: Option<PathBuf>,
        /// An RDF file: Turtle, N-Triples, RDF/XML or JSON-LD (OWL classes become entities, SHACL shapes guardrails).
        #[arg(long, value_name = "FILE", conflicts_with_all = ["from_sheets", "from_schema", "from_markdown", "template"])]
        from_rdf: Option<PathBuf>,
        /// Sheets: a folder of CSV files (entities.csv, fields.csv, links.csv, guardrails.csv,
        /// actions.csv, words.csv, metrics.csv, functions.csv, sources.csv, field_sets.csv,
        /// areas.csv …), or one sub-folder of them per area, or an .xlsx workbook with one tab per sheet.
        #[arg(long, value_name = "FOLDER_OR_XLSX", conflicts_with_all = ["from_schema", "from_markdown", "template"])]
        from_sheets: Option<PathBuf>,
        /// A database's column list as a CSV (table, column, type, is_key, comment), as
        /// information_schema.columns exports it: one entity per table, bound to it. Or a `.json` table
        /// list, as `learn_schema` takes it [experimental]: entities, fields, keys and the joins, each
        /// saying how it is known, added to what the space has as one proposal. Lorefile never
        /// connects to the database.
        #[arg(long, value_name = "CSV_OR_JSON", conflicts_with_all = ["from_markdown", "template"])]
        from_schema: Option<PathBuf>,
        /// Markdown notes written by `export --markdown` and edited in a notes app [experimental]:
        /// changed descriptions, new words and new links come back as one proposal for a person to
        /// accept. Nothing is written to the space. Needs --into <space>.
        #[arg(long, value_name = "FOLDER", conflicts_with_all = ["from_rdf", "from_sheets", "from_schema", "template"])]
        from_markdown: Option<PathBuf>,
        /// Write the empty sheets, one example row each: `--template sheets` (into ./sheets, or --into).
        #[arg(long, value_name = "WHAT")]
        template: Option<String>,
        /// With --from-schema: the source's connection name (default: the file's name).
        #[arg(long, requires = "from_schema")]
        connection: Option<String>,
        /// With --from-schema: the database kind, e.g. postgres, snowflake, bigquery (default: postgres).
        #[arg(long, requires = "from_schema")]
        kind: Option<String>,
        /// With --from-schema: the area every entity goes in.
        #[arg(long, requires = "from_schema")]
        area: Option<String>,
        /// With --from-sheets, --from-schema or --from-markdown: who made it, shown on the proposal, the branch and the grades.
        #[arg(long)]
        by: Option<String>,
        /// With --from-sheets, --from-schema or --from-markdown: one sentence for the person who reviews it.
        #[arg(long)]
        reason: Option<String>,
        /// Ossie: the ontology document (concepts become entities, relationships links).
        #[arg(long, requires = "from_ossie")]
        ontology: Option<PathBuf>,
        /// Ossie: the mapping document (which fields identify each concept and hold each relationship).
        #[arg(long, requires = "from_ossie")]
        mapping: Option<PathBuf>,
        /// The space folder to create or extend. For RDF it defaults to a folder named after the file.
        #[arg(long)]
        into: Option<PathBuf>,
        /// RDF: import only these classes, comma-separated: names, `prefix:Name`, IRIs, or a namespace such as `schema:`.
        #[arg(long, value_delimiter = ',', requires = "from_rdf")]
        only: Vec<String>,
        /// RDF, with --only: also import the classes this many links away.
        #[arg(long, default_value_t = 0, requires = "only")]
        depth: usize,
        /// List everything that was guessed, dropped or kept for a person.
        #[arg(long)]
        report: bool,
        /// Restore the grades (who stands behind what) a Lorefile export carries, where each still
        /// matches its definition. Only for your own export: by default imported facts start ungraded.
        #[arg(long)]
        keep_grades: bool,
        /// With --from-rdf: keep rdfs:subClassOf as subclass-of: tags instead of `extends`, and do not bring parent classes along.
        #[arg(long)]
        no_parents: bool,
    },
}

#[derive(Subcommand)]
enum ExamplesCmd {
    /// The list: built in, added to this folder, and available to download (the default).
    List,
    /// Add an example as a read-only space `@<id>`: by name (downloaded with curl, checked against
    /// the SHA-256 built into this binary), or from a .tar.gz someone gave you (no network; still checked).
    Add {
        /// An example's name from `lorefile examples`, or the path of its .tar.gz file.
        what: String,
        /// Unpack it as a space of your own at this new folder instead, to change it.
        #[arg(long, value_name = "FOLDER")]
        copy_to: Option<PathBuf>,
    },
    /// Take an added example out of this folder (the download stays in the cache).
    Remove { id: String },
}

#[derive(Subcommand)]
enum TokenCmd {
    /// Every named token: its level, private definitions, who it acts as, when it was made and
    /// last used (the default). Never a token or a hash.
    List,
    /// Make a token and print it once. Lorefile keeps only its hash.
    Add {
        /// The token's name: 1 to 40 of a-z, 0-9, - _ . (`open-webui`).
        #[arg(value_parser = token_name_arg)]
        name: String,
        /// read: it can't suggest. propose: what it suggests waits for a person. direct: written
        /// when the server runs with --allow-edit, marked unverified. A direct token with no --space acts as the
        /// workspace's owner: it makes spaces and marks them internal.
        #[arg(long, value_enum, default_value_t = tokens::Level::Read)]
        level: tokens::Level,
        /// The caller its checks carry (an action's may_be_called_by). Without it the token acts as no caller.
        #[arg(long = "as", value_name = "CALLER", value_parser = caller_arg)]
        acts_as: Option<String>,
        /// It may pass include_private. Without it, private definitions are left out, and on a
        /// space that keeps some its changes wait for a person.
        #[arg(long)]
        private: bool,
        /// [experimental] The tools this token is offered: all, stable, core, or names. It wins over
        /// the server's --tools, wider or narrower; without it the token gets the server's set.
        #[arg(long, value_name = "SET", value_parser = tools_arg)]
        tools: Option<mcp::ToolSet>,
        /// [experimental] A space this token reaches, by id (repeatable): another space is 404 to
        /// it, as one that isn't there. Without it the token reaches every space. Give it after
        /// `token add`: the global `-s`/`--space` before it is refused here.
        #[arg(long, value_name = "SPACE")]
        space: Vec<String>,
        /// [experimental] A customer key for this one space: read only, never private definitions, the ten read tools
        /// at most (narrow them with --tools), answers that never name Lorefile. Refused for a space marked internal, or
        /// one that builds on one. An operator's own server keeps it, server to server.
        #[arg(long, value_name = "SPACE", conflicts_with_all = ["acts_as", "private", "space", "makes_keys", "production", "not_production", "about", "holder", "ends", "mcp"])]
        customer: Option<String>,
        /// [experimental] A key-making key: it makes, lists, shows and revokes customer keys on /api/keys, for the
        /// --space ids given, else for every space that isn't internal. It reads no space itself.
        #[arg(long, conflicts_with_all = ["acts_as", "private", "tools", "production", "not_production", "about", "holder", "ends", "mcp"])]
        makes_keys: bool,
        #[command(flatten)]
        app: AppKeyArgs,
        /// [experimental] What an app key may use of the team's other tools (`lorefile serve --team-tools`), for each MCP
        /// (repeatable): acme-mongodb-qa=read for every tool there that only reads, or
        /// acme-mongodb-qa=only:find,count for those alone. With --production or --not-production.
        #[arg(long = "mcp", value_name = "MCP=TOOLS")]
        mcp: Vec<String>,
    },
    /// [experimental] Say what a token made before is for, so it can use the team's other tools: for production, or not.
    /// It stays so for good.
    Mark {
        /// The token's name.
        name: String,
        #[command(flatten)]
        app: AppKeyArgs,
    },
    /// [experimental] A new secret for an app key, printed once: what it may use stays. The old one stops in 7 days.
    Replace {
        /// The app key's name.
        name: String,
        /// The old secret stops now, as for one that got out.
        #[arg(long)]
        at_once: bool,
        /// When the new one ends: 90d, 1y or never. Without it, the key ends when it did before.
        #[arg(long, value_name = "TIME")]
        ends: Option<String>,
    },
    /// [experimental] What a customer key sees: what it reads and opens, its sources, what it reads from bases it
    /// can't open, what is left out (counted, never named), whether it is paused.
    Preview {
        /// The customer key's name.
        name: String,
    },
    /// Revoke a token: a server running on this folder refuses it from its next request.
    Revoke { name: String },
}

/// What an app key is for: a program's key to the team's other tools (`lorefile serve --team-tools`). (`token mark` takes
/// these too, so an argument of `token add` alone is named where that one is, never here.)
#[derive(clap::Args)]
struct AppKeyArgs {
    /// [experimental] An app key, for a program in production: of the team's other tools it reaches only MCPs marked production.
    #[arg(long, conflicts_with = "not_production")]
    production: bool,
    /// [experimental] An app key, for a program outside production: it reaches only MCPs marked not production.
    #[arg(long)]
    not_production: bool,
    /// [experimental] What an app key is for, in words: "The orders app, in QA".
    #[arg(long = "for", value_name = "WORDS")]
    about: Option<String>,
    /// [experimental] Who looks after an app key, one of the people of `lorefile team`. Without it, the owner.
    #[arg(long, value_name = "PERSON")]
    holder: Option<String>,
    /// [experimental] When an app key ends: 90d (the default), 1y, or never.
    #[arg(long, value_name = "TIME")]
    ends: Option<String>,
}

#[derive(Subcommand)]
enum TeamCmd {
    /// Everybody on the team, which spaces they open, and when they were last here (the default). Never a
    /// token or a hash.
    List,
    /// Add a person and print their sign-in link's token once. Lorefile keeps only its hash. Without
    /// --space or --every-space they open every space as an Editor.
    Add {
        /// The person's name, as History will say it.
        name: String,
        /// [experimental] A space they open, and their role in it: `acme-dev=editor` (repeatable). The role
        /// is reader, suggester, editor or owner. They open these spaces only; their AI apps too. Give it
        /// after `team add`: the global `-s`/`--space` before it is refused here.
        #[arg(long, value_name = "SPACE=ROLE", value_parser = space_role_text, conflicts_with = "every_space")]
        space: Vec<String>,
        /// [experimental] Every space, and the ones made later, with this role.
        #[arg(long, value_name = "ROLE", value_parser = role_arg)]
        every_space: Option<crate::api::Role>,
    },
    /// [experimental] Which spaces a person opens, and as what: shown with no flag; changed with --space (add
    /// or change one), --remove-space or --every-space. A running server takes it from its next request, and
    /// the person's AI apps with it.
    Access {
        /// The person's name.
        name: String,
        /// A space they open, and their role in it: `client-globex=suggester` (repeatable). Somebody set to
        /// every space opens these spaces only from then on.
        #[arg(long, value_name = "SPACE=ROLE", value_parser = space_role_text, conflicts_with = "every_space")]
        space: Vec<String>,
        /// A space they no longer open (repeatable).
        #[arg(long, value_name = "SPACE", conflicts_with = "every_space")]
        remove_space: Vec<String>,
        /// Every space, and the ones made later, with this role.
        #[arg(long, value_name = "ROLE", value_parser = role_arg)]
        every_space: Option<crate::api::Role>,
    },
    /// Remove a person: a server running on this folder refuses their sign-in, their AI apps' tokens
    /// and their connections from its next request. Their draft stays.
    Remove { name: String },
}

#[derive(Subcommand)]
enum SpaceCmd {
    /// Every space: its id, its name, what builds on it; and the archived ones (the default).
    List,
    /// Give a space another name: queued as one suggestion a person accepts on the page, as every change to a
    /// space's files is. Its id and address (/s/<id>/) stay, so links, tokens and connected AIs keep working.
    Rename {
        /// The space's id.
        id: String,
        /// Its new name: one line of 1 to 60 characters.
        name: String,
        /// Who renames it, as its history says it.
        #[arg(long, default_value = "the owner")]
        by: String,
    },
    /// Archive a space: hidden from everybody but the workspace's owner, read-only. Nothing is deleted.
    /// A space another space builds on can't be archived.
    Archive {
        id: String,
        /// Who archives it, as the team's log says it.
        #[arg(long, default_value = "the owner")]
        by: String,
    },
    /// Restore an archived space: everybody who opens it sees it again.
    Restore {
        id: String,
        #[arg(long, default_value = "the owner")]
        by: String,
    },
    /// [experimental] Mark a space internal: no customer key is made for it, or for a space that builds on it, and one
    /// whose space comes to build on it is paused. People are not affected. --off takes the mark off.
    Internal {
        id: String,
        /// Take the mark off.
        #[arg(long)]
        off: bool,
        /// Who marks it, as the team's log says it.
        #[arg(long, default_value = "the owner")]
        by: String,
    },
    /// Make a space on a person's branch (changing spaces on a branch): seen by them, the workspace's owner and
    /// whoever could accept their branch until it is published: `lorefile space new globex-eu --as Priya`.
    New {
        /// Its name, as people read it ("Globex EU"); its id is made from it (`globex-eu`).
        name: String,
        /// Whose branch: the person, by name.
        #[arg(long = "as", value_name = "PERSON")]
        person: String,
        /// `blank`, or business templates: `template:saas,services`.
        #[arg(long, default_value = "blank")]
        from: String,
        /// Who opens it once it is live, besides its maker, the owner and everybody set to every space: `Lee=owner`.
        #[arg(long = "open", value_name = "NAME=ROLE")]
        open: Vec<String>,
        /// A space it builds on (`uses:`), such as a shared base every customer space builds on: `--builds-on acme-base`.
        #[arg(long = "builds-on", value_name = "SPACE")]
        builds_on: Vec<String>,
    },
    /// Move definitions to another space, on a person's branch: `lorefile space move client-globex entity:Order
    /// entity:Region --to globex-eu --as Priya`. A move keeps who they are; an entity's guardrails, words and links
    /// go with it, a source it reads is copied; a retired stub stays where something still names one.
    Move {
        /// The space they are in.
        from: String,
        /// `entity:Order`, `term:Globex week`, `metric:…`, `action:…`, `guardrail:…`, `function:…`, `link:…` (a link
        /// in a file of its own); a bare name is an entity.
        #[arg(required = true)]
        names: Vec<String>,
        /// The space they go to.
        #[arg(long)]
        to: String,
        /// Whose branch: the person, by name.
        #[arg(long = "as", value_name = "PERSON")]
        person: String,
    },
    /// Merge a space into another, on a person's branch: everything of its own moves and its sources are copied;
    /// it is archived at Publish, never deleted.
    Merge {
        /// The space merged away.
        from: String,
        /// The space it merges into.
        #[arg(long)]
        into: String,
        /// Whose branch: the person, by name.
        #[arg(long = "as", value_name = "PERSON")]
        person: String,
    },
    /// Split a space, on a person's branch: a new space holding the definitions named.
    Split {
        /// The space split.
        from: String,
        /// What goes to the new space, as `move` takes them.
        #[arg(required = true)]
        names: Vec<String>,
        /// The new space's name, as people read it.
        #[arg(long = "new")]
        new_space: String,
        /// Make the new space a shared base the space split builds on (`uses:`, first): what moves is read through it,
        /// and no stub stays behind.
        #[arg(long = "as-base")]
        as_base: bool,
        /// Whose branch: the person, by name.
        #[arg(long = "as", value_name = "PERSON")]
        person: String,
    },
    /// Update a person's branch with main, following their moves.
    Update {
        /// Whose branch: the person, by name.
        #[arg(long = "as", value_name = "PERSON")]
        person: String,
    },
    /// A person's branch's changes of structure, as the review card says them, and a publish under way.
    Status {
        /// Whose branch: the person, by name.
        #[arg(long = "as", value_name = "PERSON")]
        person: String,
    },
    /// Publish a person's branch of structure changes as one, in steps that never leave a definition in neither
    /// place; or finish a publish another server began.
    Publish {
        /// Whose branch: the person, by name.
        #[arg(long = "as", value_name = "PERSON")]
        person: String,
        /// Who publishes it, as History says it.
        #[arg(long, default_value = "the owner")]
        by: String,
    },
    /// Delete an archived space for good: its folder and its history leave the workspace, and its id may be used
    /// again. A space another space builds on can't be deleted.
    Delete {
        id: String,
        /// The space's id again, to say you mean it.
        #[arg(long)]
        confirm: String,
        #[arg(long, default_value = "the owner")]
        by: String,
    },
}

#[derive(Subcommand)]
enum WorkspaceCmd {
    /// Move a folder that is one space into a new workspace folder, as its first space, keeping the login,
    /// the team, every token and every connection: `lorefile workspace make ./acme-co --from ./acme`. It
    /// copies and checks, and deletes nothing: the old folder stays as it was. Stop the server on it first.
    Make {
        /// The new workspace folder: it must not exist yet, or be empty.
        to: PathBuf,
        /// The folder that is one space now.
        #[arg(long)]
        from: PathBuf,
    },
}

#[derive(Subcommand)]
enum ProposeCmd {
    /// Move one definition of this space, or one decided fact of it, up into a space it builds on
    /// (`uses:`). Queued in that space's inbox for a person there; nothing is written in either
    /// space until they accept it (#75).
    #[command(group(clap::ArgGroup::new("what").required(true).args(["entity", "term", "metric", "action", "guardrail", "function"])))]
    Promote {
        #[arg(long)]
        entity: Option<String>,
        /// A glossary word.
        #[arg(long)]
        term: Option<String>,
        #[arg(long)]
        metric: Option<String>,
        #[arg(long)]
        action: Option<String>,
        /// A guardrail, by its id.
        #[arg(long)]
        guardrail: Option<String>,
        #[arg(long)]
        function: Option<String>,
        /// One decided fact of the definition, by its `id`, instead of the whole definition.
        #[arg(long)]
        decision: Option<String>,
        /// The space it goes up into: a folder beside this one that this space uses.
        #[arg(long)]
        to: String,
        /// Why, for the people who review it there.
        #[arg(long)]
        reason: Option<String>,
        /// Your name, shown on the proposal.
        #[arg(long)]
        by: Option<String>,
    },
}

#[derive(Subcommand)]
enum PreviewCmd {
    /// Every preview this Lorefile has, and which ones this space turns on (the default).
    List,
    /// Turn a preview on for this space: written into `preview:` in ontology.yaml.
    On { name: String },
    /// Turn a preview off: taken out of `preview:`.
    Off { name: String },
}

#[derive(Subcommand)]
enum TrustCmd {
    /// Every metric, data binding, glossary word, guardrail, entity, link, action, function and
    /// source, grouped by grade (the default).
    List,
    /// Say you stand behind a definition: proposed or changed becomes accepted.
    /// `--all` vouches for every ungraded metric, data binding, word and guardrail in one change;
    /// `--area` accepts one area you read (the same four kinds).
    Accept {
        /// A metric, an entity (for its data binding; `--kind entity` for the entity itself), a
        /// glossary word, a guardrail id, a link (`From.name`), an action, a function or a source.
        #[arg(required_unless_present_any = ["all", "area"], conflicts_with_all = ["all", "area"])]
        name: Option<String>,
        #[arg(long, conflicts_with = "area")]
        all: bool,
        /// An area you read, e.g. "Baggage" or "Baggage / Screening": what is proposed or
        /// ungraded there becomes accepted by you, in one change. Needs --by.
        #[arg(long, value_name = "AREA")]
        area: Option<String>,
        /// With --area: say what it would accept and leave, and write nothing.
        #[arg(long, requires = "area")]
        dry_run: bool,
        /// metric, binding, word, guardrail, entity, link, action, function or source, when the
        /// name is used by more than one. With none, a metric, binding, word or guardrail of that
        /// name comes first.
        #[arg(long, conflicts_with = "area")]
        kind: Option<String>,
        /// Your name, shown on what you accept.
        #[arg(long)]
        by: Option<String>,
    },
    /// Record that you ran a definition against real rows and it was right.
    /// Lorefile records your word; it runs nothing.
    Check {
        name: String,
        /// The source under sources/ whose rows you used.
        #[arg(long)]
        against: String,
        /// What you compared, e.g. "412 paid orders for 16–22 Nov, the same as Shopify's own report".
        #[arg(long)]
        note: String,
        /// metric, binding, guardrail, entity, link, action, function or source, when the name is
        /// used by more than one.
        #[arg(long)]
        kind: Option<String>,
        /// Your name, shown on what you checked.
        #[arg(long)]
        by: Option<String>,
    },
}

fn resolve_dir(explicit: Option<PathBuf>) -> PathBuf {
    if let Some(d) = explicit {
        return d;
    }
    for cand in ["ontology", "."] {
        let p = Path::new(cand);
        if p.join("ontology.yaml").exists() || p.join("ontology.yml").exists() {
            return p.to_path_buf();
        }
    }
    PathBuf::from(".")
}

/// The data layer's "unknown type X" with the hint after it (#36); any other error as it is.
fn unknown_type_hint(e: anyhow::Error, hint: &str) -> anyhow::Error {
    let said = e.to_string();
    if said.starts_with("unknown type ") {
        anyhow::anyhow!(private::with_hint(&said, hint))
    } else {
        e
    }
}

fn print_json<T: serde::Serialize>(v: &T) {
    println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
}

/// A read's text as MCP's last guard writes it (`Server::scrubbed`): on the public view
/// (`Ontology::masked`, without --include-private) a private name that a shown definition's text
/// mentions reads `(private)`, but each of `keep`, the caller's own words where the answer says
/// them back (quoted, or a summary's task, as MCP's `said_slots` keeps them). Anywhere else, as
/// written.
fn seen_text(ont: &Ontology, text: &str, keep: &[String]) -> String {
    match &ont.masked {
        Some(m) => m.text_keeping(text, keep),
        None => text.to_string(),
    }
}

/// `print_json`, each text in it read as `seen_text` reads it (as MCP's `Scrub::json_with` does).
fn print_seen_json<T: serde::Serialize>(ont: &Ontology, v: &T, keep: &[String]) {
    match &ont.masked {
        Some(m) => print_json(&m.json_with(serde_json::to_value(v).unwrap_or(Json::Null), true, keep)),
        None => print_json(v),
    }
}

/// The report as `validate` shows it: with `--layout`, the layout warnings (W124) after the rest.
pub(crate) fn with_layout(ont: &Ontology, report: &validate::Report, layout: bool) -> validate::Report {
    let mut diags = report.diags.clone();
    if layout {
        diags.extend(validate::layout(ont));
    }
    validate::Report { diags }
}

pub(crate) fn print_report(ont: &Ontology, report: &validate::Report, all: bool) {
    let st = ont.stats();
    for line in report_lines(ont, report, all) {
        eprintln!("{}", line);
    }
    let status = if report.ok() { "✓ valid" } else { "✗ invalid" };
    eprintln!(
        "{} · {} types · {} relationships · {} rules · {} actions · {} sources · {} errors · {} warnings",
        status, st.types, st.relationships, st.constraints, st.actions, st.sources,
        report.errors().len(), report.warnings().len()
    );
    // each used entity this space adds to (`extend: true`, #71): what is the base's and what is here
    for t in ont.types.values() {
        if let Some(w) = ont.extension_words(t) {
            eprintln!("  {}", w);
        }
    }
}

/// A code said more often than this shows its first `SHOWN` lines and one line for the rest.
const FLOOD: usize = 20;
const SHOWN: usize = 5;
/// Codes about a name that does not exist: when the name is one a file that did not load would
/// have defined, the error follows from that file.
const FOLLOWS: [&str; 10] = ["E003", "E004", "E005", "E006", "E007", "E008", "E010", "E014", "E020", "W108"];

fn level_tag(level: validate::Level) -> &'static str {
    match level {
        validate::Level::Error => "error",
        validate::Level::Warning => "warn ",
    }
}

/// The lines `validate` prints, in the report's order. Without `all`: what follows from a file
/// that did not load (an unknown name that file would define) is counted under that file's
/// error, and a code said more than 20 times shows its first 5 and a count of the rest. A small
/// space never has either, so its report reads as it always did.
fn report_lines(ont: &Ontology, report: &validate::Report, all: bool) -> Vec<String> {
    let line = |d: &validate::Diag| {
        let file = if d.file.is_empty() { String::new() } else { format!(" [{}]", d.file) };
        format!("{} {}: {}{}", level_tag(d.level), d.code, d.message, file)
    };
    if all {
        return report.diags.iter().map(line).collect();
    }
    // which file's failure each later problem comes from, and what that file's error line is
    let mut from_file: Vec<Option<usize>> = vec![None; report.diags.len()];
    let mut under: std::collections::HashMap<usize, (Vec<usize>, Vec<String>)> = std::collections::HashMap::new();
    for (rel, names) in ont.failed_files.iter().filter(|(_, n)| !n.is_empty()) {
        let head = format!("{}: ", rel);
        let Some(at) = report.diags.iter().position(|d| d.code == "E001" && d.message.starts_with(&head)) else { continue };
        for (i, d) in report.diags.iter().enumerate() {
            if from_file[i].is_some() || !FOLLOWS.contains(&d.code) {
                continue;
            }
            if let Some(n) = names.iter().find(|n| d.message.contains(&format!("`{}`", n))) {
                from_file[i] = Some(at);
                let entry = under.entry(at).or_default();
                entry.0.push(i);
                if !entry.1.contains(n) {
                    entry.1.push(n.clone());
                }
            }
        }
    }
    let mut per_code: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    for (i, d) in report.diags.iter().enumerate() {
        if from_file[i].is_none() {
            *per_code.entry(d.code).or_insert(0) += 1;
        }
    }
    let mut shown: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    let mut out = Vec::new();
    for (i, d) in report.diags.iter().enumerate() {
        if from_file[i].is_some() {
            continue;
        }
        let total = per_code[d.code];
        let n = shown.entry(d.code).or_insert(0);
        *n += 1;
        let printed = total <= FLOOD || *n <= SHOWN;
        if printed {
            out.push(line(d));
        }
        if let Some((items, names)) = under.get(&i).filter(|_| printed) {
            let errors = items.iter().filter(|&&j| report.diags[j].level == validate::Level::Error).count();
            let what = match (errors, items.len() - errors) {
                (_, 0) => if items.len() == 1 { "error comes" } else { "errors come" },
                (0, _) => if items.len() == 1 { "warning comes" } else { "warnings come" },
                _ => "errors and warnings come",
            };
            let named: Vec<String> = names.iter().take(5).map(|n| format!("`{}`", n)).collect();
            let more = if names.len() > 5 { format!(" and {} more", names.len() - 5) } else { String::new() };
            out.push(format!("      {} more {} from this file: it would define {}{}. --all lists them", items.len(), what, named.join(", "), more));
        }
        if total > FLOOD && *n == SHOWN {
            out.push(format!("{} {} × {} · first {} shown · --all for the rest", level_tag(d.level), d.code, total, SHOWN));
        }
    }
    out
}

fn parse_inputs(pairs: &[String]) -> Result<IndexMap<String, Json>> {
    let mut out = IndexMap::new();
    for p in pairs {
        let Some((k, v)) = p.split_once('=') else {
            bail!("input `{}` must look like name=value", p);
        };
        let v = v.trim();
        let val = if v.starts_with('{') || v.starts_with('[') {
            serde_json::from_str(v).map_err(|e| anyhow::anyhow!("input `{}` is not valid JSON: {}", k, e))?
        } else {
            json!(v)
        };
        out.insert(k.trim().to_string(), val);
    }
    Ok(out)
}

/// What `lorefile --version` prints after the program's name: the release and the file format it
/// reads and writes (STABILITY.md), then how this build keeps history: `history: built-in` (no git
/// program needed, #54) or `history: git program` (a build without `git-builtin`, which is no release).
fn version_line() -> &'static str {
    let history = if history_builtin() { "built-in" } else { "git program" };
    // and the previews this copy has, when it has any (format freeze spec, 1d): `previews: approvals@1`
    let current: Vec<String> = preview::table().iter().filter(|p| p.state == preview::State::Current).map(|p| format!("{}@{}", p.name, p.revision)).collect();
    let previews = if current.is_empty() { String::new() } else { format!("; previews: {}", current.join(", ")) };
    Box::leak(format!("{} (file format {}; history: {}{})", env!("CARGO_PKG_VERSION"), schema::FORMAT, history, previews).into_boxed_str())
}

/// Whether this build has the built-in git (`git-builtin`).
fn history_builtin() -> bool {
    cfg!(feature = "git-builtin")
}

/// `lorefile preview list|on|off`: what this copy has, and a person turning one on or off for a
/// space, through the save gate like any edit (Lorefile never turns one on by itself).
/// `lorefile propose promote` (#75): the target found as `compose` finds `uses: {space}`, a folder
/// beside this space, and the promote queued in its inbox.
fn propose_cmd(ont: &Ontology, dir: &Path, op: &ProposeCmd, include_private: bool, as_json: bool) -> Result<()> {
    let ProposeCmd::Promote { entity, term, metric, action, guardrail, function, decision, to, reason, by } = op;
    let (kind, name) = [("entity", entity), ("term", term), ("metric", metric), ("action", action), ("guardrail", guardrail), ("function", function)]
        .into_iter()
        .find_map(|(k, v)| v.as_deref().map(|n| (k, n)))
        .unwrap_or_else(|| written_wrong("name what to promote: --entity, --term, --metric, --action, --guardrail or --function"));
    let to = to.trim();
    let from_id = dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let shipped = to.starts_with('@') || to.starts_with("pack:");
    let target_dir = if shipped {
        dir.to_path_buf()
    } else {
        if to.is_empty() || to.contains("..") || Path::new(to).is_absolute() {
            bail!("--to names a space beside this one by its folder name, as `uses: {{space: …}}` does");
        }
        let d = dir.parent().map(|p| p.join(to)).filter(|d| d.join("ontology.yaml").is_file() || d.join("ontology.yml").is_file());
        match d {
            Some(d) => d,
            None => bail!("there is no space `{}` beside {} (promote reaches a space this one builds on, a folder in the same folder)", to, from_id),
        }
    };
    let via = trust::by_words(by.as_deref(), "CLI");
    let ask = promote::Ask { kind, name, decision: decision.as_deref(), reason: reason.as_deref().unwrap_or(""), via: &via, include_private };
    let target = promote::Target { id: to, dir: &target_dir, shipped };
    let spaces_root = target_dir.parent().unwrap_or(&target_dir).to_path_buf();
    let p = promote::promote(ont, &from_id, &target, &spaces_root, &ask).map_err(|e| anyhow::anyhow!("{} (nothing was queued)", e))?;
    let j = promote::answer(&p, to);
    if as_json {
        print_json(&j);
    } else {
        println!("{}", j["words"].as_str().unwrap_or(""));
    }
    Ok(())
}

fn preview_cmd(ont: &Ontology, report: &validate::Report, dir: &Path, spaces_root: &Path, builtin: bool, op: &PreviewCmd, as_json: bool) -> Result<()> {
    let running = env!("CARGO_PKG_VERSION");
    let on_words = |on: &[preview::Named]| if on.is_empty() { "nothing".to_string() } else { preview::render(on).join(", ") };
    let (name, turn_on) = match op {
        PreviewCmd::List => {
            let rows: Vec<Json> = preview::table()
                .iter()
                .filter(|p| p.state == preview::State::Current)
                .map(|p| json!({ "preview": format!("{}@{}", p.name, p.revision), "about": p.about, "since": p.since, "on": ont.previews_on.iter().any(|n| n.name == p.name), "used": ont.preview_uses.iter().filter(|u| u.preview == p.name).count() }))
                .collect();
            if as_json {
                print_json(&json!({ "previews": rows, "on": preview::render(&ont.previews_on) }));
                return Ok(());
            }
            if rows.is_empty() {
                println!("Lorefile {} has no previews. A preview is a feature being tried out; when one ships, `lorefile preview on <name>` turns it on for a space.", running);
            }
            for r in &rows {
                println!("{:<22} since {:<6} {:<4} used in {} places\n    {}", r["preview"].as_str().unwrap_or(""), r["since"].as_str().unwrap_or(""), if r["on"] == true { "on" } else { "off" }, r["used"], r["about"].as_str().unwrap_or(""));
            }
            println!("This space turns on: {}", on_words(&ont.previews_on));
            return Ok(());
        }
        PreviewCmd::On { name } => (name.trim().to_string(), true),
        PreviewCmd::Off { name } => (name.trim().to_string(), false),
    };
    if builtin {
        bail!("this is a shipped example and stays read-only; copy it into a space of your own");
    }
    let mut on = ont.previews_on.clone();
    if turn_on {
        let p = preview::current(&name).ok_or_else(|| anyhow::anyhow!("Lorefile {} has no preview `{}`: `lorefile preview list` says which it has", running, name))?;
        on.retain(|n| n.name != name);
        on.push(preview::Named { name: name.clone(), revision: p.revision });
    } else {
        if !on.iter().any(|n| n.name == name) {
            bail!("preview `{}` is not on in this space (it turns on {})", name, on_words(&on));
        }
        on.retain(|n| n.name != name);
    }
    let rel = loader::manifest_rel(dir, &Default::default());
    let text = std::fs::read_to_string(dir.join(rel)).unwrap_or_default();
    let new = preview::set_in_manifest(&text, &on);
    let cfg = EditConfig { allow: true, commit: false, policy: edit::CommitPolicy::Auto, git_silent: false, own: false, reviewed: false }.for_space(dir, spaces_root);
    let summary = format!("Turned preview {} {}", name, if turn_on { "on" } else { "off" });
    let out = edit::apply_many(dir, cfg, report, &[(rel.to_string(), new)], &edit::Note { via: "person via CLI", summary: &summary, ..Default::default() }, None);
    if as_json {
        print_json(&out.to_json());
    }
    if let Some(r) = &out.refused {
        bail!("{}", r);
    }
    if !out.written {
        let why: Vec<String> = out.diagnostics.iter().filter(|d| d.level == validate::Level::Error).map(|d| format!("{} {}", d.code, d.message)).collect();
        bail!("nothing was written: {}", why.join("; "));
    }
    if !as_json {
        println!("✓ preview {} is {}; this space turns on {}", name, if turn_on { "on" } else { "off" }, on_words(&on));
    }
    Ok(())
}

/// The user's spaces in the order a folder is moved: a base (`uses: [{ space: … }]`) before the
/// spaces that use it.
fn migrate_order(reg: &Registry) -> Vec<(String, PathBuf)> {
    let spaces: Vec<(String, PathBuf)> = reg.user_spaces().iter().map(|s| (s.id.clone(), s.dir.clone())).collect();
    let uses = |dir: &Path| -> Vec<String> {
        let text = std::fs::read_to_string(dir.join("ontology.yaml")).or_else(|_| std::fs::read_to_string(dir.join("ontology.yml"))).unwrap_or_default();
        serde_yaml::from_str::<serde_yaml::Value>(&text).ok().and_then(|v| v.get("uses").and_then(|u| u.as_sequence()).cloned()).unwrap_or_default().iter().filter_map(|u| u.get("space").and_then(|s| s.as_str()).map(|s| s.trim().to_string())).collect()
    };
    let mut out: Vec<(String, PathBuf)> = Vec::new();
    let mut left = spaces;
    while !left.is_empty() {
        let names: Vec<String> = left.iter().map(|(_, d)| d.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default()).collect();
        let pos = left.iter().position(|(_, d)| uses(d).iter().all(|b| !names.contains(b))).unwrap_or(0);
        out.push(left.remove(pos));
    }
    out
}

/// `lorefile migrate`: the dry run, the down report, or the move, for each space in turn. Exits 1
/// when a move is refused.
/// What `lorefile migrate` was asked for.
struct MigrateAsk<'a> {
    to: Option<u32>,
    dry_run: bool,
    all: bool,
    leave_waiting: bool,
    preview: Option<&'a str>,
    json: bool,
    /// `--nobody-words` (#35).
    nobody_words: bool,
}

/// A command written wrong: its sentence, and exit 2, as a flag clap doesn't know exits (spec E1).
/// The first line of stdin, for a token: never echoed, never written anywhere.
fn token_from_stdin() -> Result<String> {
    use std::io::IsTerminal as _;
    let stdin = std::io::stdin();
    let terminal = stdin.is_terminal();
    read_token(stdin.lock(), terminal)
}

/// The token from the first line of `input`. A terminal is refused before anything is read: it
/// would show the token on the screen as it is typed (#54, the second review's item 6).
fn read_token(mut input: impl std::io::BufRead, terminal: bool) -> Result<String> {
    if terminal {
        bail!("--token-stdin reads the token from a pipe, never from what you type (a terminal shows it as you type it): pipe it in, e.g. `lorefile push --token-stdin < token.txt`");
    }
    let mut line = String::new();
    input.read_line(&mut line)?;
    let t = line.trim().to_string();
    if t.is_empty() {
        bail!("--token-stdin: the first line of stdin was empty; pipe the token in, e.g. `lorefile push --token-stdin < token.txt`");
    }
    Ok(t)
}

fn written_wrong(sentence: impl std::fmt::Display) -> ! {
    eprintln!("Error: {}", sentence);
    std::process::exit(2)
}

fn migrate_cmd(dirs: &[(String, PathBuf)], spaces_root: &Path, ask: MigrateAsk) -> Result<()> {
    let MigrateAsk { to, dry_run, all, leave_waiting, preview, json, nobody_words } = ask;
    if let Some(p) = preview {
        written_wrong(format!("this Lorefile has no preview `{}` to move between revisions (no preview ships in {})", p, env!("CARGO_PKG_VERSION")));
    }
    let to = to.unwrap_or(schema::FORMAT);
    if to > schema::FORMAT {
        written_wrong(format!("this Lorefile writes format {}, not {}: upgrade Lorefile first", schema::FORMAT, to));
    }
    if to < schema::FORMAT && !dry_run {
        written_wrong(format!("Lorefile never writes an older format: `--to {}` is a report only, with --dry-run. Use History to go back to before the move.", to));
    }
    let mut refused = false;
    let mut answers = Vec::new();
    for (id, dir) in dirs {
        if to < schema::FORMAT {
            let words = migrate::down_words(dir, to).map_err(|e| anyhow::anyhow!(e))?;
            if json {
                answers.push(json!({ "space": id, "to": to, "report": words }));
            } else {
                print!("{}", words);
            }
            continue;
        }
        let plan = match migrate::plan_with(dir, &migrate::Options { nobody_words }) {
            Ok(p) => p,
            Err(e) => {
                refused = true;
                if json {
                    answers.push(json!({ "space": id, "refused": e }));
                } else {
                    eprintln!("{}: {}", id, e);
                }
                continue;
            }
        };
        let mut result = if dry_run { Ok(migrate::dry_run_words(&plan, all)) } else { migrate::write(&plan, leave_waiting, "person via CLI", spaces_root) };
        // a space already moved: the flag has nothing to do (#35)
        if nobody_words && plan.from >= schema::FORMAT {
            if let Ok(w) = result.as_mut() {
                *w = format!("{} --nobody-words only applies during the move: change `by:` to `nobody` in the file.\n", w.trim_end());
            }
        }
        refused |= result.is_err() || (dry_run && !plan.new_errors.is_empty());
        if json {
            let files: Vec<Json> = plan.files.iter().map(|(f, _, m)| json!({ "file": f, "rewritten": m.rewritten, "changes": m.changes.iter().map(|c| c.words()).collect::<Vec<_>>() })).collect();
            answers.push(json!({
                "space": id, "from": plan.from, "to": schema::FORMAT, "dry_run": dry_run,
                "files": files, "wants_you": plan.wants_you(), "may_change": plan.may_change, "waiting": plan.waiting.len(), "drafts": plan.drafts, "uncommitted": plan.uncommitted,
                "errors_after": plan.errors_after, "warnings_after": plan.warnings_after, "new_errors": plan.new_errors,
                "regraded": plan.regraded, "unmatched": plan.unmatched,
                "nobody_words": { "asked": nobody_words, "approvers": plan.no_one().iter().map(|c| json!({ "action": c.at, "file": c.file, "from": c.from.trim(), "written": c.to.trim() })).collect::<Vec<_>>() },
                "done": result.as_ref().ok(), "refused": result.as_ref().err(),
            }));
        } else {
            match result {
                Ok(w) => println!("{}", w.trim_end()),
                Err(e) => eprintln!("{}", e),
            }
        }
    }
    if json {
        print_json(&if answers.len() == 1 { answers.remove(0) } else { json!(answers) });
    }
    if refused {
        std::process::exit(1);
    }
    Ok(())
}

/// The program, run with `args` as its command line, the program's name first: `std::env::args_os()`
/// for `src/main.rs`, and the arguments Python was given for the `lorefile` the Python package puts on
/// the PATH (0.4.25), where the process's own are Python's.
pub fn main(args: Vec<std::ffi::OsString>) -> Result<()> {
    // `lorefile` with nothing after it: on a terminal, in a folder with no space, one question and
    // then the page. Anywhere else (an agent, a script, a pipe) clap prints today's help.
    if args.len() == 1 && interactive() && !space_here() {
        return first_run();
    }
    let words: Vec<String> = args.iter().map(|a| a.to_string_lossy().into_owned()).collect();
    // `lorefile --version` says the file format it reads and writes: "lorefile 0.3.5 (file format 4)"
    let cli = Cli::from_arg_matches(&Cli::command().version(version_line()).get_matches_from(args)).unwrap_or_else(|e| e.exit());
    // the folders outside a space that its file sources may read: the person who runs Lorefile
    // says so here, never a file in the space (which an agent could propose)
    sources::set_data_dirs(&cli.data_dir).map_err(|e| anyhow::anyhow!(e))?;

    // the working copy of a space kept in a bucket is its server's alone to write (#110)
    for dir in writes_to(&cli) {
        bucket::refuse_elsewhere(&dir).map_err(|e| anyhow::anyhow!(e))?;
    }
    if let Cmd::Init { path, template } = &cli.cmd {
        let target = path.clone().unwrap_or_else(|| PathBuf::from("ontology"));
        return match template {
            Some(t) => init_from_templates(&target, t),
            None => init(&target),
        };
    }
    if let Cmd::Templates = &cli.cmd {
        return templates_cmd(cli.json);
    }
    if let Cmd::New { name, from, params } = &cli.cmd {
        let folder = resolve_dir(cli.dir.clone());
        let r = compose::new_space(&folder, name, from, params).map_err(|e| anyhow::anyhow!(e))?;
        if cli.json {
            print_json(&r);
        } else {
            println!("{}", r["words"].as_str().unwrap_or(""));
        }
        return Ok(());
    }
    if let Cmd::Examples { op } = &cli.cmd {
        return examples_cmd(op.as_ref().unwrap_or(&ExamplesCmd::List), &resolve_dir(cli.dir.clone()), cli.json);
    }
    // named agent tokens (#43): the folder's own file, before any space is loaded or example written
    if let Cmd::Token { op } = &cli.cmd {
        // the global `-s` names the space other commands work on; it never limits a token (0.4.5
        // review, engineer 4): clap hands it to `token add --space`, so it is refused here
        if matches!(op, Some(TokenCmd::Add { .. })) && global_space_before_add(&words) {
            bail!("{}", GLOBAL_SPACE_ON_TOKEN_ADD);
        }
        let dir = resolve_dir(cli.dir.clone());
        if !dir.exists() {
            bail!("folder not found: {}", dir.display());
        }
        return token_cmd(op.as_ref().unwrap_or(&TokenCmd::List), &dir, cli.json);
    }
    if let Cmd::Team { op } = &cli.cmd {
        // the global -s/--space before `team add` or `team access` would be taken as theirs (as for `token add`)
        if matches!(op, Some(TeamCmd::Add { .. } | TeamCmd::Access { .. })) && global_space_before_add(&words) {
            bail!("-s/--space before `team {}` names the space other commands work on. Use --space after it for the spaces a person opens: lorefile team add <name> --space <id>=<role>", if matches!(op, Some(TeamCmd::Add { .. })) { "add" } else { "access" });
        }
        let dir = resolve_dir(cli.dir.clone());
        if !dir.exists() {
            bail!("folder not found: {}", dir.display());
        }
        return team_cmd(op.as_ref().unwrap_or(&TeamCmd::List), &dir, cli.json);
    }
    if let Cmd::Workspace { op: WorkspaceCmd::Make { to, from } } = &cli.cmd {
        return workspace_make(to, from, cli.json);
    }
    if let Cmd::Spaces { op } = &cli.cmd {
        let dir = resolve_dir(cli.dir.clone());
        if !dir.exists() {
            bail!("folder not found: {}", dir.display());
        }
        return space_cmd(op.as_ref().unwrap_or(&SpaceCmd::List), &dir, cli.json);
    }
    if let Cmd::Import { from: Some(file), into: Some(into), keep_grades, .. } = &cli.cmd {
        return import_one_file(file, into, *keep_grades, cli.json);
    }
    if let Cmd::Import { from_ossie, from_rdf, from_sheets, from_schema, from_markdown, template, connection, kind, area, by, reason, ontology, mapping, into, only, depth, report, keep_grades, no_parents, from: _ } = &cli.cmd {
        if let Some(what) = template {
            return import_template(what, into.as_deref(), cli.json);
        }
        if let Some(folder) = from_markdown {
            let Some(into) = into else { bail!("--into <folder> says which space the notes belong to") };
            return import_markdown(folder, into, by.as_deref(), reason.as_deref(), cli.dir.as_deref(), cli.include_private, *report, cli.json);
        }
        if from_sheets.is_some() || from_schema.is_some() {
            let Some(into) = into else { bail!("--into <folder> says which space to create or extend") };
            // a table list as `learn_schema` takes it (0.4.22): the same engine
            if let Some(p) = from_schema.as_ref().filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("json"))) {
                let o = SchemaJson { connection: connection.as_deref(), kind: kind.as_deref(), area: area.as_deref(), by: by.as_deref(), reason: reason.as_deref() };
                return import_schema_json(p, into, &o, cli.dir.as_deref(), *report, cli.json);
            }
            let source = match (from_sheets, from_schema) {
                (Some(p), _) => SheetsSource::Sheets(p.clone()),
                (None, Some(p)) => SheetsSource::Schema(p.clone(), sheets::SchemaOptions { connection: connection.clone(), kind: kind.clone(), area: area.clone() }),
                _ => unreachable!(),
            };
            return import_sheets(source, into, by.as_deref(), reason.as_deref(), cli.dir.as_deref(), *report, cli.json);
        }
        if let Some(file) = from_rdf {
            return import_rdf(file, into.as_deref(), only, *depth, *report, *keep_grades, *no_parents, cli.json);
        }
        let Some(sm) = from_ossie else { bail!("say what to import: --from-ossie <semantic model> or --from-rdf <file>") };
        let Some(into) = into else { bail!("--into <folder> says which space to create or extend") };
        return import_ossie(sm, ontology.as_deref(), mapping.as_deref(), into, *report, *keep_grades, cli.json);
    }

    let dir = resolve_dir(cli.dir.clone());
    // refused before anything is written: no login on an address the network can reach
    if let Cmd::Serve { host, no_auth: true, i_know: false, .. } = &cli.cmd {
        if !serve::is_loopback(host) {
            bail!(
                "--no-auth on {} lets anyone who can reach this machine read these spaces (and change them with --allow-edit). \
                 Leave it off and use the token (set LOREFILE_TOKEN, or let the server make one), or add --i-know when a proxy in front already signs people in.",
                host
            );
        }
    }
    // the same for the team's other tools: whoever reaches a server without a login is its owner
    if let Cmd::Serve { team_tools: true, no_auth, .. } = &cli.cmd {
        team_tools_ready(*no_auth)?;
    }
    let is_server = matches!(cli.cmd, Cmd::Serve { .. } | Cmd::Mcp { .. });
    if !is_server && !dir.exists() {
        bail!("folder not found: {}", dir.display());
    }
    // the folder and its bucket made one, before anything looks at the folder (#110)
    let home = match &cli.cmd {
        Cmd::Serve { bucket: Some(address), .. } => Some(bucket::Home::open(&dir, address).map_err(|e| anyhow::anyhow!(e))?),
        _ => None,
    };
    // only the servers write out the shipped examples; a read command touches nothing
    let mut reg = Registry::discover(&dir, is_server && !cli.no_examples, is_server)?;
    if !is_server && !cli.no_examples {
        // the large examples added here are folders already: listing them writes nothing
        reg.list_downloaded();
    }

    // the long-running servers take the whole registry
    match cli.cmd {
        Cmd::Mcp { allow_edit, commit_edits, no_commit_edits, no_history, acts_as, tools } => {
            let edit = edit_config(allow_edit, commit_edits, no_commit_edits);
            start_histories(&reg, edit, no_history);
            return mcp::run_stdio(reg, edit, cli.space, acts_as, tools.unwrap_or_default(), cli.examples);
        }
        Cmd::Serve {
            port,
            host,
            allow_edit,
            require_review,
            suggestions_wait,
            commit_edits,
            no_commit_edits,
            no_history,
            token,
            agent_token,
            no_auth,
            no_oauth,
            public_url,
            oauth_redirect,
            allow_host,
            tools,
            events_log,
            events_private,
            events_webhook,
            events_webhook_file,
            events_secret_file,
            // lane A: page
            menu,
            replace_item,
            hide_item,
            // lane B: rule functions
            // lane C: bucket
            // lane E: mcp
            no_mcp_sessions,
            no_mcp_streams,
            max_upload_mb,
            // lane D: host
            no_usage,
            #[cfg(feature = "team-tools")]
            team_tools,
            #[cfg(feature = "team-tools")]
            team_tools_allow,
            ..
        } => {
            let events = host_events(&reg.root, events_log, events_private, events_webhook, events_webhook_file, events_secret_file)?;
            let public_url = public_url.or_else(|| std::env::var("LOREFILE_PUBLIC_URL").ok().filter(|v| !v.trim().is_empty()));
            let flags = serve::OAuthFlags {
                off: no_oauth,
                public_url: public_url.as_deref().map(oauth::pin).transpose().map_err(|e| anyhow::anyhow!(e))?,
                redirects: oauth_redirect.iter().map(|u| oauth::extra_redirect(u)).collect::<Result<Vec<_>, _>>().map_err(|e| anyhow::anyhow!(e))?,
                require_review,
                suggestions_wait,
            };
            let mut login = serve::resolve_login(&reg.root, token, agent_token, no_auth)?;
            login.hosts = allow_host.iter().map(|h| serve::allowed_host(h)).collect::<Result<Vec<_>, _>>().map_err(|e| anyhow::anyhow!(e))?;
            let edit = edit_config(allow_edit, commit_edits, no_commit_edits);
            start_histories(&reg, edit, no_history);
            let (events, events_said) = match events {
                Some((hook, said)) => (Some(hook), Some(said)),
                None => (None, None),
            };
            let setup = serve::Setup {
                flags,
                tools: tools.unwrap_or_default(),
                examples: cli.examples,
                events,
                home,
                // lane A: page
                menu,
                items: replace_item.into_iter().chain(hide_item).collect(),
                // lane B: rule functions
                // lane C: bucket
                // lane E: mcp
                mcp: serve::McpHttp { sessions: !no_mcp_sessions, streams: !no_mcp_streams },
                uploads: serve::Uploads::of_mb(max_upload_mb).map_err(|e| anyhow::anyhow!("--max-upload-mb: {}", e))?,
                // lane D: host
                usage: !no_usage,
                #[cfg(feature = "team-tools")]
                team_tools: team_tools.then(|| team_tools_allow.iter().fold(crate::TeamTools::new(), |t, a| t.allow(a))),
                ..serve::Setup::new(reg, edit, login)
            };
            return serve::run(setup, &host, port, None, events_said);
        }
        _ => {}
    }

    // `push` and `pull`: Share's Push and Pull, a token read from stdin for this one call (#54)
    if let Cmd::Push { token_stdin } | Cmd::Pull { token_stdin } = &cli.cmd {
        let id = reg.resolve(cli.space.as_deref()).unwrap_or_else(|e| written_wrong(format!("{}. Pass --space <id>.", e)));
        let info = reg.info(&id).ok_or_else(|| anyhow::anyhow!("no space {}", id))?;
        if info.builtin {
            bail!("{} ships inside Lorefile and has no history of its own to share", id);
        }
        let token = if *token_stdin { Some(token_from_stdin()?) } else { None };
        let ask = edit::NetAsk { token: token.as_deref(), anyway: None };
        // Push looks first at what it would send (#60): a private definition refuses it, in words
        // that name each item and its fix; Push anyway is the page's, where a person names themself.
        // Like Pull, it acts on the space's own history (or the folder of spaces'), never on a
        // repository the space merely sits in (#54, the second review's item 5).
        let done = if matches!(cli.cmd, Cmd::Push { .. }) {
            edit::own_repo(&info.dir, &reg.root).and_then(|_| edit::git_push_with(&info.dir, ask).map_err(|e| e.words))
        } else {
            edit::git_pull_with(&info.dir, &reg.root, ask)
        };
        let said = done.map_err(|e| anyhow::anyhow!(e))?;
        // the space's activity line, as the page's Push and Pull write one
        // event: a Pull that brought changes emits its `space_changed` below; a Push changes no file
        proposals::log(&info.dir, "person via CLI", &said, "");
        if matches!(cli.cmd, Cmd::Pull { .. }) && !said.starts_with("Already") {
            events::emit(&info.dir, events::saved("person via CLI", &[], &said, None, &[]));
        }
        if cli.json {
            print_json(&serde_json::json!({ "ok": true, "summary": said }));
        } else {
            println!("{}", said);
        }
        return Ok(());
    }

    // `export --to` (#99): the whole space in one file; it reads the space itself
    if let Cmd::Export { to: Some(to), .. } = &cli.cmd {
        let id = reg.resolve(cli.space.as_deref()).unwrap_or_else(|e| written_wrong(format!("{}. Pass --space <id>.", e)));
        let info = reg.info(&id).ok_or_else(|| anyhow::anyhow!("no space {}", id))?;
        return export_one_file(&info.dir, to, cli.include_private, cli.json);
    }

    // `sync` (#66): Push and Pull in one, replaying accepted proposals when both copies changed
    if let Cmd::Sync { status, keep, forget, token_stdin } = &cli.cmd {
        let id = reg.resolve(cli.space.as_deref()).unwrap_or_else(|e| written_wrong(format!("{}. Pass --space <id>.", e)));
        let info = reg.info(&id).ok_or_else(|| anyhow::anyhow!("no space {}", id))?;
        if info.builtin {
            bail!("{} ships inside Lorefile and has no history of its own to sync", id);
        }
        if *forget {
            let said = crate::sync::forget(&info.dir, &reg.root).map_err(|e| anyhow::anyhow!(e))?;
            if cli.json {
                print_json(&serde_json::json!({ "ok": true, "summary": said }));
            } else {
                println!("{}", said);
            }
            return Ok(());
        }
        let mut answers: Vec<(String, crate::sync::Keep)> = Vec::new();
        for pair in keep.chunks(2) {
            let [side, item] = pair else { written_wrong("--keep takes a side and an item: --keep theirs \"entity Invoice\"") };
            let side = crate::sync::Keep::parse(side).unwrap_or_else(|e| written_wrong(e));
            answers.push((item.trim().to_string(), side));
        }
        let token = if *token_stdin { Some(token_from_stdin()?) } else { None };
        // `--keep` answers what `lorefile sync` listed here; if a copy changed since, it lists again
        let seen = if answers.is_empty() { None } else { crate::sync::last_shown(&info.dir, &mut answers) };
        let done = crate::sync::run(&info.dir, &reg.root, &crate::sync::Ask { token: token.as_deref(), status: *status, keep: &answers, seen: seen.as_deref(), include_private: cli.include_private }).map_err(|e| anyhow::anyhow!(crate::sync::for_terminal(&e)))?;
        crate::sync::now_shown(&info.dir, &done);
        if !done.line.is_empty() {
            // event: a sync that wrote files emits its `space_changed` below; one that only pushed changes no file
            proposals::log(&info.dir, "person via CLI", &done.line, "");
            if done.written {
                events::emit(&info.dir, events::saved("person via CLI", &[], &done.line, None, &[]));
            }
        }
        if cli.json {
            print_json(&done);
        } else {
            println!("{}", crate::sync::for_terminal(&done.said));
            let shell = crate::sync::Shell::here();
            for c in &done.conflicts {
                println!("\n{}", crate::sync::conflict_text(c, shell));
            }
            if !done.conflicts.is_empty() {
                let dir = cli.dir.as_ref().map(|d| d.display().to_string());
                let mut options = Vec::new();
                options.extend(dir.as_deref().map(|d| ("--dir", Some(d))));
                options.extend(cli.space.as_deref().map(|s| ("--space", Some(s))));
                options.extend(cli.include_private.then_some(("--include-private", None)));
                options.extend(token_stdin.then_some(("--token-stdin", None)));
                // the answers that counted: given for what was shown, and neither copy moved
                let counted = if seen.is_some() && seen == done.seen { answers.as_slice() } else { &[] };
                println!("\n{}", crate::sync::answer_command(&options, counted, &done.conflicts, shell));
            }
        }
        if !done.conflicts.is_empty() && !status {
            std::process::exit(1);
        }
        return Ok(());
    }

    // `migrate`: each space by its own number, a base before the spaces built on it
    if let Cmd::Migrate { to, dry_run, all, leave_waiting, preview, nobody_words } = &cli.cmd {
        let dirs: Vec<(String, PathBuf)> = match (&cli.space, reg.single) {
            (None, false) => migrate_order(&reg),
            _ => {
                // a space that isn't there is a command written wrong (exit 2, spec E1)
                let id = reg.resolve(cli.space.as_deref()).unwrap_or_else(|e| written_wrong(format!("{}. Pass --space <id>.", e)));
                let info = reg.info(&id).ok_or_else(|| anyhow::anyhow!("no space {}", id))?;
                if info.builtin {
                    bail!("{} ships inside Lorefile and is already format {}", id, schema::FORMAT);
                }
                vec![(id, info.dir.clone())]
            }
        };
        let spaces_root = reg.root.clone();
        return migrate_cmd(&dirs, &spaces_root, MigrateAsk { to: *to, dry_run: *dry_run, all: *all, leave_waiting: *leave_waiting, preview: preview.as_deref(), json: cli.json, nobody_words: *nobody_words });
    }

    // `validate` on a folder of spaces checks each of them
    if let (Cmd::Validate { all, layout, seen, .. }, None, false) = (&cli.cmd, &cli.space, reg.single) {
        if *seen {
            bail!("--seen says it for one space: pass --space <id>");
        }
        let (all, layout) = (*all, *layout);
        let ok = if cli.json {
            let ids: Vec<String> = reg.user_spaces().iter().map(|s| s.id.clone()).collect();
            let mut all = Vec::new();
            let mut ok = true;
            for id in ids {
                let l = reg.get(&id)?;
                ok &= l.report.ok();
                let diags = with_layout(&l.ont, &l.report, layout).diags;
                all.push(json!({ "space": id, "ok": l.report.ok(), "stats": l.ont.stats(), "diagnostics": diags }));
            }
            print_json(&all);
            ok
        } else {
            spaces::validate_all(&mut reg, all, layout)?
        };
        if !ok {
            std::process::exit(1);
        }
        return Ok(());
    }

    let space_id = reg.resolve(cli.space.as_deref()).map_err(|e| anyhow::anyhow!("{}. Pass --space <id>.", e))?;
    // a space (or a base it uses) in a newer format: `validate` says E019; every other command
    // answers with that one sentence instead of reading on
    if !matches!(cli.cmd, Cmd::Validate { .. }) {
        if let Some(sentence) = reg.get(&space_id)?.ont.newer_refusal() {
            bail!("{}", sentence);
        }
    }
    if let Cmd::Preview { op } = &cli.cmd {
        let builtin = reg.info(&space_id).map(|s| s.builtin).unwrap_or(false);
        let root = reg.root.clone();
        let loaded = reg.get(&space_id)?;
        return preview_cmd(&loaded.ont, &loaded.report, &loaded.dir, &root, builtin, op.as_ref().unwrap_or(&PreviewCmd::List), cli.json);
    }
    if let Cmd::Propose { op } = &cli.cmd {
        let loaded = reg.get(&space_id)?;
        return propose_cmd(&loaded.ont, &loaded.dir, op, cli.include_private, cli.json);
    }
    if let Cmd::Trust { op } = &cli.cmd {
        let builtin = reg.info(&space_id).map(|s| s.builtin).unwrap_or(false);
        let root = reg.root.clone();
        let loaded = reg.get(&space_id)?;
        let op = op.as_ref().unwrap_or(&TrustCmd::List);
        // the list leaves private definitions out without --include-private, as every other
        // answer does (S6); a grade is still written for a private one a person names
        let ont = match op {
            TrustCmd::List if !cli.include_private => loaded.public().map(|p| &p.ont).unwrap_or(&loaded.ont),
            _ => &loaded.ont,
        };
        return trust_cmd(ont, &loaded.report, &loaded.dir, &root, builtin, op, cli.json);
    }
    // `validate --seen`: written first, then the space read again and validated (F4)
    if let Cmd::Validate { seen: true, .. } = &cli.cmd {
        let builtin = reg.info(&space_id).map(|s| s.builtin).unwrap_or(false);
        let root = reg.root.clone();
        let l = reg.get(&space_id)?;
        let said = seen_cmd(&l.report, &l.dir, &root, builtin)?;
        eprintln!("{}", said);
    }
    let loaded = reg.get(&space_id)?;
    // private definitions (format 5 spec, B5): the answers read the space without them unless
    // --include-private; `validate` (the space's own errors) names them, since its reader is the owner
    let reads = matches!(cli.cmd, Cmd::Summary { .. } | Cmd::Describe { .. } | Cmd::Search { .. } | Cmd::Neighbors { .. } | Cmd::Path { .. } | Cmd::Rules { .. } | Cmd::Where { .. } | Cmd::Instances { .. } | Cmd::Query { .. } | Cmd::Tables);
    let public = if reads && !cli.include_private { loaded.public() } else { None };
    // a private name is asked of the public view, where it isn't, so it is answered as a name
    // that isn't there; each such answer ends with one hint, the same for both (#36)
    let hint = if public.is_some() { private::MAYBE_PRIVATE_CLI } else { "" };
    let (ont, report) = (public.map(|p| &p.ont).unwrap_or(&loaded.ont), &loaded.report);
    let not_shown = public.map(|_| private::not_shown_footer(loaded.private_set())).unwrap_or_default();

    match cli.cmd {
        Cmd::Validate { all, layout, rows, area, path, .. } => {
            let mut shown = with_layout(ont, report, layout);
            if rows {
                shown.diags.extend(validate::rows_report(ont, &DataLayer::new(ont)));
            }
            // narrowed to an area or a path: what drafters landing at once each look at
            let narrowed = area.is_some() || path.is_some();
            if narrowed {
                shown.diags.retain(|d| validate::diag_in(ont, d, area.as_deref(), path.as_deref()));
            }
            let ok = if narrowed { shown.ok() } else { report.ok() };
            if cli.json {
                print_json(&json!({ "ok": ok, "space": space_id, "stats": ont.stats(), "diagnostics": shown.diags }));
            } else {
                print_report(ont, &shown, all);
            }
            if !ok {
                std::process::exit(1);
            }
        }
        // with neither flag, exactly as before; with one, the words MCP `summary` answers (0.3.6, #12)
        Cmd::Summary { task, max_words } => match crate::task::summary(ont, &DataLayer::new(ont), &crate::task::Ask { area: None, task: task.as_deref(), max_words, left_out: &private::left_out(public.map(|_| loaded.private_set())) }, crate::mcp::CEILING) {
            None => print!("{}", seen_text(ont, &format!("{}{}", ont.summary_markdown(), not_shown), &[])),
            Some(Ok(text)) => print!("{}", seen_text(ont, &text, &task.as_deref().map(|t| private::task_slots(t, &text)).unwrap_or_default())),
            Some(Err(why)) => bail!(why),
        },
        Cmd::Describe { name } => match (ont.describe(&name), ont.describe_markdown(&name)) {
            (Some(mut j), Some(mut md)) => {
                // a source's recipe and an entity's waiting proposals, as MCP `describe` adds them; whether a
                // source's files loaded is `lorefile tables` here, so describe says what the files define
                let waiting: Vec<_> = proposals::waiting(&ont.root).into_iter().filter(|p| cli.include_private || !private::waits_private(p, Some(loaded.scrub()))).collect();
                sources::describe_more(ont, &DataLayer::new(ont), &waiting, &mut j);
                if let Some(o) = j.as_object_mut() {
                    o.remove("loaded");
                }
                // with --include-private, a private definition says so (format 5 spec, B5)
                if cli.include_private {
                    private::tag_described(&mut j, ont, loaded.private_set());
                }
                if j["kind"] == "source" {
                    md = format!("```json\n{}\n```\n", serde_json::to_string_pretty(&j).unwrap_or_default());
                } else if let Some(w) = j["waiting"].as_array().filter(|w| !w.is_empty()) {
                    md.push_str(&format!("\n## Waiting for review\n\n{}\n", w.iter().map(|x| format!("- {} ({})", x["words"].as_str().unwrap_or(""), x["id"].as_str().unwrap_or(""))).collect::<Vec<_>>().join("\n")));
                }
                if cli.json { print_seen_json(ont, &j, &private::quoted(&name)) } else { print!("{}", seen_text(ont, &md, &private::quoted(&name))) }
            }
            // an area by its name, when nothing else has it, as MCP describe answers (screen-gaps batch 4)
            _ => match areas::card(ont, &name, &proposals::activity(&ont.root, 2000)).filter(|j| j["name"].as_str().map(|n| n.eq_ignore_ascii_case(name.trim())).unwrap_or(false)) {
                Some(j) if cli.json => print_seen_json(ont, &j, &private::quoted(&name)),
                Some(j) => print!("```json\n{}\n```\n", seen_text(ont, &serde_json::to_string_pretty(&j).unwrap_or_default(), &private::quoted(&name))),
                None => {
                    let hits = ont.search(&name, 5);
                    let said = if hits.is_empty() { format!("nothing named `{}`", name) } else { format!("nothing named `{}`. Did you mean: {}", name, hits.iter().map(|h| h.name.clone()).collect::<Vec<_>>().join(", ")) };
                    bail!(private::with_hint(&said, hint));
                }
            },
        },
        Cmd::Search { query, limit } => {
            let query = query.join(" ");
            let hits = ont.search(&query, limit);
            let keep = private::quoted(&query);
            if cli.json {
                print_seen_json(ont, &hits, &keep)
            } else {
                for h in hits {
                    println!("{:<12} {:<28} {}", serde_json::to_value(h.kind).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default(), seen_text(ont, &h.name, &keep), seen_text(ont, &h.snippet, &keep));
                }
            }
        }
        Cmd::Neighbors { name, depth } => {
            let Some(sg) = ont.neighbors(&name, depth) else { bail!(private::with_hint(&format!("unknown type `{}`", name), hint)) };
            if cli.json {
                print_seen_json(ont, &sg, &private::quoted(&name))
            } else {
                for e in &sg.edges {
                    println!("{} ─{}→ {}  ({})", e.from, e.relationship, e.to, e.cardinality);
                }
            }
        }
        Cmd::Path { from, to } => match ont.path(&from, &to) {
            Some(p) if cli.json => print_json(&p),
            Some(p) if p.is_empty() => println!("{} is {}", from, to),
            Some(p) => {
                for e in p {
                    println!("{} ─{}→ {}", e.from, e.relationship, e.to);
                }
            }
            // the hint only when an end is not there (#36)
            None if ont.type_(&from).is_none() || ont.type_(&to).is_none() => bail!(private::with_hint(&format!("no path between `{}` and `{}`", from, to), hint)),
            None => bail!("no path between `{}` and `{}`", from, to),
        },
        Cmd::Rules { name } => {
            let cs = ont.constraints_for(&name);
            let keep = private::quoted(&name);
            if cli.json {
                print_seen_json(ont, &cs, &keep)
            } else {
                let none = cs.is_empty();
                for c in cs {
                    println!("{}", seen_text(ont, &format!("{:<8} {:<6} {} — {}  [{}]", c.id, c.severity, c.name, c.rule, c.applies_to), &keep));
                }
                // an entity: the rules on the actions that take it (0.3.0 review, O5)
                match ont.type_(&name).and_then(|t| ont.rules_on_actions_words(&t.name)) {
                    Some(w) => println!("{}", seen_text(ont, &w, &keep)),
                    // nothing at all: said, with the hint, the same for a private name, a name
                    // that isn't there and one with no rules (#36); still a success
                    None if none => println!("{}", private::with_hint(&format!("no rules for `{}`", name.trim()), hint)),
                    None => {}
                }
            }
        }
        Cmd::Where { name } => {
            let data = DataLayer::new(ont);
            print_seen_json(ont, &data.where_is(&name).map_err(|e| unknown_type_hint(e, hint))?, &private::quoted(&name));
        }
        Cmd::Instances { name, limit } => {
            let data = DataLayer::new(ont);
            // rows that are never here (a person's file, a website) say where they are, as MCP `instances` does
            if let Some(h) = data.user_file_hint(&name).or_else(|| data.website_hint(&name)) {
                if cli.json {
                    print_json(&json!({ "name": name, "readable_here": false, "hint": h }));
                } else {
                    println!("{}", h);
                }
                return Ok(());
            }
            let rows = if ont.type_(&name).is_none() && !ont.relationship(&name).is_empty() { data.edges(&name)? } else { data.instances(&name).map_err(|e| unknown_type_hint(e, hint))? };
            let total = rows.len();
            let mut shown: Vec<_> = rows.into_iter().take(limit).collect();
            // without --include-private, a row read from a file loses the columns that hold a
            // private field or a private link's other end, as MCP `instances` leaves them out (E1)
            if public.is_some() {
                private::strip_hidden(&mut shown, &loaded.ont, loaded.private_set(), &name);
            }
            // personal and restricted values masked, as everywhere rows are listed (format 4)
            data::mask_rows(ont, &name, &mut shown);
            let sample = data.sample_note(&name);
            // notes a markdown source passed over (#70)
            let skipped = data.skipped_note(&name);
            // an entity this space extends says where each row comes from, beside the rows (#71)
            let from = data::row_from(ont, &data, &name, 0, shown.len());
            if cli.json {
                let mut j = json!({ "type": name, "total": total, "rows": shown });
                if let Some(n) = &sample {
                    j["from_sample"] = json!(n);
                }
                if let Some(s) = &skipped {
                    j["skipped"] = json!(s);
                }
                if let Some(f) = &from {
                    j["row_from"] = json!(f);
                }
                print_json(&j)
            } else {
                if let Some(n) = &sample {
                    eprintln!("{}", n);
                }
                if let Some(s) = &skipped {
                    eprintln!("{}", s);
                }
                if let Some(f) = &from {
                    eprintln!("{}", data::row_from_words(f));
                }
                for r in &shown {
                    println!("{}", serde_json::to_string(r).unwrap_or_default());
                }
                if total > shown.len() {
                    println!("… {} more", total - shown.len());
                }
            }
        }
        Cmd::Check { action, inputs, kinds, metrics, caller } => {
            let data = DataLayer::new(ont);
            let raw = parse_inputs(&inputs)?;
            let mut said: IndexMap<String, String> = IndexMap::new();
            for k in &kinds {
                let (input, entity) = k.split_once('=').ok_or_else(|| anyhow::anyhow!("--kind takes input=Entity, not `{}`", k))?;
                said.insert(input.trim().to_string(), entity.trim().to_string());
            }
            // `--metric managed_starts=7`: a number when it reads as one
            let metric_values = parse_inputs(&metrics)?;
            let who = approvals::Asker { said: caller, ..Default::default() };
            // a check runs everything, private guardrails too; without --include-private a private
            // rule's line holds back its name and words, never its result (format 5 spec, B4)
            let hold = !cli.include_private && !loaded.private_set().is_empty();
            // an action the public view hasn't (a private one, or one that isn't there) is answered
            // from the public view's actions, the same either way (#36)
            if let Some(p) = loaded.public().filter(|_| hold) {
                if p.ont.action(action.trim()).is_none() {
                    // a propose_patch op's name says where to send it, with no hint about private actions (0.4.31)
                    if let Some(said) = rules::patch_op_named(&action) {
                        bail!(said);
                    }
                    bail!(private::with_hint(&rules::unknown_action(&p.ont, &action), private::MAYBE_PRIVATE_CLI));
                }
                // `--kind` read against the public view: a private entity is no entity here (#36)
                if let Some(e) = rules::kinds_not_shown(&p.ont, &action, &said) {
                    bail!(private::with_hint(&e, private::MAYBE_PRIVATE_CLI));
                }
            }
            // the words the person sent are said back where the answer repeats them, and only
            // there (#36): `missing input payer (a Patron)` names no private entity (sec S2)
            let inputs: Vec<(String, String)> = raw.iter().filter_map(|(k, v)| v.as_str().map(|v| (k.clone(), v.to_string()))).collect();
            let kinds: Vec<(String, String)> = said.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
            let slots = private::check_slots(&action, &inputs, &kinds, who.said.as_deref());
            let mut rep = match rules::check_action_full(ont, &data, &action, &raw, &said, &metric_values, &who) {
                Ok(rep) => rep,
                Err(e) if hold => bail!(loaded.scrub().generated_keeping(&e.to_string(), &slots)),
                Err(e) => return Err(e),
            };
            if cli.json && hold {
                let mut j = json!(rep);
                private::hold_back_check(&mut j, ont, loaded.private_set(), loaded.scrub(), &slots);
                print_json(&j);
            } else if cli.json {
                print_json(&rep);
            } else {
                if hold {
                    private::hold_back_report(&mut rep, ont, loaded.private_set(), loaded.scrub(), &slots);
                }
                let mark = match rep.verdict.as_str() { "pass" => "✓", "warn" => "⚠", "unknown" => "?", _ => "✗" };
                println!("{} {}", mark, rep.summary);
                for r in &rep.results {
                    let m = if r.passed { "  ok  " } else { match r.severity { schema::Severity::Block => " FAIL ", schema::Severity::Warn => " warn ", schema::Severity::Info => " info " } };
                    let g = match r.grade.as_deref() { Some(g @ ("proposed" | "checked")) => format!("     [{}]", g), _ => String::new() };
                    println!("{} {:<8} {} — {}{}", m, r.id, r.name, r.message, g);
                    if let Some(e) = &r.error {
                        println!("         error: {}", e);
                    }
                    if !r.passed && !r.rationale.is_empty() {
                        println!("         why: {}", r.rationale);
                    }
                    if let Some(u) = &r.upgrade {
                        println!("         note: {}", u);
                    }
                    if let Some(n) = &r.note {
                        println!("         note: {}", n);
                    }
                }
                if !rep.suggestions.is_empty() {
                    println!("suggestions:");
                    for s in &rep.suggestions {
                        println!("  {} → {}", s.input, s.label);
                    }
                }
                // who approves: the name alone for one entry with no `when`, else with its entry
                if let Some(l) = approvals::approval_line(&rep.requires_approval_from, rep.approval.as_ref()) {
                    println!("{}", l);
                }
                if let Some(c) = &rep.caller {
                    println!("caller: {}", c.words());
                }
                for n in &rep.notes {
                    println!("note: {}", n);
                }
                for u in &rep.unverified {
                    println!("note: {}", u);
                }
                if !rep.previews.is_empty() {
                    println!("read with preview {}", rep.previews.join(", "));
                }
            }
            if rep.verdict == "fail" {
                std::process::exit(2);
            }
            if rep.verdict == "unknown" {
                std::process::exit(3);
            }
        }
        Cmd::Query { sql, limit } => {
            let sql = if sql == "-" {
                let mut s = String::new();
                std::io::Read::read_to_string(&mut std::io::stdin(), &mut s)?;
                s
            } else {
                sql
            };
            let data = DataLayer::new(ont);
            let res = data.query(&sql, limit)?;
            if cli.json {
                print_json(&res);
            } else {
                print_table(&res);
            }
        }
        Cmd::Tables => {
            let data = DataLayer::new(ont);
            print_json(&data.sql_catalog()?);
        }
        Cmd::Export { markdown: true, out, .. } => export_markdown(ont, report, out, cli.json, cli.include_private)?,
        Cmd::Export { ossie: false, rdf: true, format, out, .. } => export_rdf(ont, report, format.as_deref(), out, cli.include_private)?,
        Cmd::Export { ossie, out, .. } => export_ossie(ont, report, ossie, out, cli.json, cli.include_private)?,
        Cmd::Mcp { .. } | Cmd::Serve { .. } | Cmd::Init { .. } | Cmd::Templates | Cmd::New { .. } | Cmd::Import { .. } | Cmd::Trust { .. } | Cmd::Preview { .. } | Cmd::Propose { .. } | Cmd::Examples { .. } | Cmd::Token { .. } | Cmd::Team { .. } | Cmd::Workspace { .. } | Cmd::Spaces { .. } | Cmd::Migrate { .. } | Cmd::Push { .. } | Cmd::Pull { .. } | Cmd::Sync { .. } => unreachable!(),
    }
    Ok(())
}

/// `lorefile validate --seen`: `checked_with:` set to this version in ontology.yaml, through the save
/// gate like any edit (an older space is refused with W157's words; a shipped example stays
/// read-only). Answers what it did, in words.
fn seen_cmd(report: &validate::Report, dir: &std::path::Path, spaces_root: &std::path::Path, builtin: bool) -> Result<String> {
    if builtin {
        bail!("this is a shipped example and stays read-only; copy it into a space of your own");
    }
    let running = env!("CARGO_PKG_VERSION");
    let rel = loader::manifest_rel(dir, &Default::default());
    let text = std::fs::read_to_string(dir.join(rel)).unwrap_or_default();
    if text.trim().is_empty() {
        bail!("this space has no {} to write `checked_with:` in", rel);
    }
    let new = changes::seen_text(&text, running);
    if new == text {
        return Ok(format!("checked_with: {} was already set", running));
    }
    let cfg = EditConfig { allow: true, commit: false, policy: edit::CommitPolicy::Auto, git_silent: false, own: false, reviewed: false }.for_space(dir, spaces_root);
    let summary = format!("Seen every announced check change up to Lorefile {}", running);
    let out = edit::apply_many(dir, cfg, report, &[(rel.to_string(), new)], &edit::Note { via: "person via CLI", summary: &summary, ..Default::default() }, None);
    if let Some(r) = &out.refused {
        bail!("{}", r);
    }
    if !out.written {
        let why: Vec<String> = out.diagnostics.iter().filter(|d| d.level == validate::Level::Error).map(|d| format!("{} {}", d.code, d.message)).collect();
        bail!("nothing was written: {}", why.join("; "));
    }
    Ok(format!("checked_with: {} written to {}; W156 now names only changes after it", running, rel))
}

/// `lorefile trust`: list the grades, or set one as a person at the command line.
fn trust_cmd(ont: &Ontology, report: &validate::Report, dir: &Path, spaces_root: &Path, builtin: bool, op: &TrustCmd, as_json: bool) -> Result<()> {
    use trust::Kind;
    let kind_of = |k: &Option<String>| -> Result<Option<Kind>> {
        match k {
            None => Ok(None),
            Some(s) => Kind::parse(s).map(Some).ok_or_else(|| anyhow::anyhow!("--kind is metric, binding, word, guardrail, entity, link, action, function or source, not `{}`", s)),
        }
    };
    let (gop, by) = match op {
        TrustCmd::List => {
            if as_json {
                // `counts` are the four first kinds', as the summary says them; `by_kind` has every kind's
                print_json(&json!({ "file": ont.graded.has_file, "counts": ont.graded.counts(), "by_kind": ont.graded.counts_by_kind(), "items": ont.graded.list_every() }));
                return Ok(());
            }
            if !ont.graded.has_file {
                println!("No trust.yaml yet: every definition is ungraded. Accept one with `lorefile trust accept <name>`, or vouch for all with `lorefile trust accept --all`.");
            }
            fn group(s: &trust::Status) -> usize {
                match (s.grade, s.changed) {
                    (Some(schema::Grade::Checked), _) => 0,
                    (Some(schema::Grade::Accepted), _) => 1,
                    (Some(schema::Grade::Proposed), _) if s.record.as_ref().map(trust::imported_by_person).unwrap_or(false) => 3,
                    (Some(schema::Grade::Proposed), _) => 2,
                    (None, true) => 4,
                    (None, false) => 5,
                }
            }
            let titles = ["checked", "accepted", "proposed by an agent, not reviewed", "imported, not reviewed", "changed since a person graded it", "ungraded"];
            for (i, title) in titles.iter().enumerate() {
                let test = |s: &trust::Status| group(s) == i;
                let rows: Vec<String> = ont
                    .graded
                    .every()
                    .filter(|(k, n)| test(&ont.grade_of(*k, n)))
                    .map(|(k, n)| {
                        let st = ont.grade_of(*k, n);
                        format!("  {:<12} {:<28} {}", k.word(), n, st.say(*k).unwrap_or_default())
                    })
                    .collect();
                if !rows.is_empty() {
                    println!("{} ({})", title, rows.len());
                    for r in rows {
                        println!("{}", r);
                    }
                }
            }
            for (k, n, r) in &ont.graded.orphans {
                println!("no longer exists: {} ({} in trust.yaml)", k.name_words(n), r.grade.word());
            }
            return Ok(());
        }
        TrustCmd::Accept { area: Some(area), dry_run, by, .. } => {
            if builtin {
                bail!("this is a shipped example and stays read-only; copy it into a space of your own to grade it");
            }
            // the preview reads the space as loaded; the write works it out again under the lock
            let plan = trust::area_plan(ont, area).map_err(|e| anyhow::anyhow!(e))?;
            if *dry_run {
                if as_json {
                    // with every name it would accept, so a script can compare
                    let mut j = plan.to_json();
                    j["names"] = json!(plan.take.iter().map(|(k, n)| json!({ "kind": k, "name": n })).collect::<Vec<_>>());
                    print_json(&j);
                } else {
                    print_area_plan(&plan, by.as_deref());
                }
                return Ok(());
            }
            let by_words = trust::by_words(by.as_deref(), "CLI");
            if trust::who_said(&by_words) == "a person" {
                bail!("say who you are first: accepting an area records who read it, so pass --by <your name>");
            }
            (edit::GradeOp::AcceptArea { area: plan.area.clone() }, by_words)
        }
        TrustCmd::Accept { all: true, by, .. } => (edit::GradeOp::VouchAll, trust::by_words(by.as_deref(), "CLI")),
        TrustCmd::Accept { name, kind, by, .. } => {
            let (k, n) = edit::find_graded(ont, kind_of(kind)?, name.as_deref().unwrap_or("")).map_err(|e| anyhow::anyhow!(e))?;
            (edit::GradeOp::Accept { kind: k, name: n }, trust::by_words(by.as_deref(), "CLI"))
        }
        TrustCmd::Check { name, against, note, kind, by } => {
            let (k, n) = edit::find_graded(ont, kind_of(kind)?, name).map_err(|e| anyhow::anyhow!(e))?;
            (edit::GradeOp::Check { kind: k, name: n, against: against.clone(), note: note.clone() }, trust::by_words(by.as_deref(), "CLI"))
        }
    };
    if builtin {
        bail!("this is a shipped example and stays read-only; copy it into a space of your own to grade it");
    }
    let cfg = EditConfig { allow: true, commit: false, policy: edit::CommitPolicy::Auto, git_silent: false, own: false, reviewed: false }.for_space(dir, spaces_root);
    let out = edit::grade(dir, cfg, report, &gop, &by);
    if as_json {
        print_json(&out.to_json());
    }
    if let Some(r) = &out.refused {
        bail!("{}", r);
    }
    for d in &out.diagnostics {
        eprintln!("{} {}: {} [{}]", if d.level == validate::Level::Error { "error" } else { "warn " }, d.code, d.message, d.file);
    }
    if !out.written {
        bail!("nothing was written");
    }
    if !as_json {
        let what = match &gop {
            edit::GradeOp::Accept { kind, name } => format!("{} is accepted, by {}", kind.name_words(name), by),
            edit::GradeOp::Check { kind, name, against, .. } => format!("{} is checked against {}, by {}", kind.name_words(name), against, by),
            edit::GradeOp::VouchAll => format!("vouched for {} definitions, by {}", out.name, by),
            edit::GradeOp::AcceptArea { .. } => {
                let a = out.area.clone().unwrap_or_default();
                let mut s = format!("accepted {} in {}, by {}: {}", a["take_words"].as_str().unwrap_or("definitions"), out.name, by, a["line"].as_str().unwrap_or(""));
                for w in [&a["left_words"], &a["kept_words"]] {
                    if let Some(w) = w.as_str() {
                        s.push_str(&format!("\n  {}", w));
                    }
                }
                s
            }
            edit::GradeOp::Sign { .. } => format!("{} signed, by {}", out.stamped.join(", "), by),
            edit::GradeOp::Distinct { a, b, .. } => format!("{} and {} are different on purpose, by {}", a, b, by),
        };
        eprintln!("✓ {}{}", what, out.commit.as_ref().map(|h| format!(" (saved to history as {})", h)).unwrap_or_else(|| " (trust.yaml written, not committed)".into()));
    }
    Ok(())
}

/// `lorefile trust accept --area … --dry-run`: what it would accept, keep and leave, in words.
fn print_area_plan(plan: &trust::AreaPlan, by: Option<&str>) {
    let who = trust::who_said(&trust::by_words(by, "CLI"));
    let who = if who == "a person" { "you (pass --by <your name>)".to_string() } else { who };
    match plan.refusal() {
        Some(why) => println!("Nothing to accept: {}.", why),
        None => println!("Accept {} in {} as read by {}: {}.", plan.take_words(), plan.area, who, plan.line()),
    }
    if !plan.subs.is_empty() {
        println!("  It covers {}.", plan.subs.join(", "));
    }
    if let Some(w) = plan.kept_words() {
        println!("  {}", w);
    }
    if let Some(w) = plan.left_words() {
        println!("  {}", w);
        for (k, n, r) in &plan.changed {
            println!("    {} (changed since {} {} it on {})", k.name_words(n), trust::who_said(&r.by), r.grade.word(), trust::short_date(&r.at));
        }
    }
    if let Some(w) = plan.also_words() {
        println!("  {}", w);
    }
    if let Some(w) = plan.outside_words() {
        println!("  {}", w);
    }
    println!("Nothing was written (--dry-run).");
}

/// `lorefile export --ossie`: three documents, printed or written.
fn export_ossie(ont: &Ontology, report: &validate::Report, ossie: bool, out: Option<PathBuf>, as_json: bool, include_private: bool) -> Result<()> {
    if !ossie {
        bail!("say which format: --ossie (Apache Ossie), --rdf (OWL, SKOS and SHACL) or --markdown (notes for a notes app)");
    }
    // private definitions are left out and counted, or written marked (format 5 spec, B5)
    let shown = private::for_export(ont, include_private);
    let mut ex = ossie::export(shown.as_ref().map(|(o, _)| o).unwrap_or(ont))?;
    if let Some((_, notes)) = shown {
        ex.notes.splice(0..0, notes);
    }
    if !report.ok() {
        eprintln!("note: this space has {} compile errors; the export shows it as it is", report.errors().len());
    }
    let header = |name: &str| format!("# {}: Apache Ossie {}, written by `lorefile export --ossie` from {}.\n", name, ossie::VERSION, ont.manifest.name);
    match out {
        None if as_json => print_json(&ex.bundle()),
        None => {
            for (name, doc) in ex.documents("yaml") {
                print!("--- # {}\n{}", name, ossie::to_yaml(&doc));
            }
        }
        Some(p) if p.extension().map(|e| e.eq_ignore_ascii_case("json")).unwrap_or(false) => {
            if let Some(parent) = p.parent().filter(|x| !x.as_os_str().is_empty()) {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(&p, serde_json::to_string_pretty(&ex.bundle())? + "\n")?;
            eprintln!("wrote {}", p.display());
        }
        Some(dir) => {
            std::fs::create_dir_all(&dir)?;
            for (name, doc) in ex.documents(if as_json { "json" } else { "yaml" }) {
                let text = if as_json { serde_json::to_string_pretty(&doc)? + "\n" } else { header(&name) + &ossie::to_yaml(&doc) };
                std::fs::write(dir.join(&name), text)?;
                eprintln!("wrote {}", dir.join(&name).display());
            }
        }
    }
    for n in &ex.notes {
        eprintln!("note: {}", n);
    }
    Ok(())
}

/// `lorefile export --rdf`: one graph, printed or written.
#[cfg(feature = "rdf")]
fn export_rdf(ont: &Ontology, report: &validate::Report, format: Option<&str>, out: Option<PathBuf>, include_private: bool) -> Result<()> {
    let fmt = match (format, out.as_deref().and_then(rdf::Format::from_path)) {
        (Some(f), _) => rdf::Format::parse(f)?,
        (None, Some(f)) => f,
        (None, None) => rdf::Format::Turtle,
    };
    if !report.ok() {
        eprintln!("note: this space has {} compile errors; the export shows it as it is", report.errors().len());
    }
    // private definitions are left out and counted, or written marked (format 5 spec, B5)
    let shown = private::for_export(ont, include_private);
    let mut graph = rdf::export(shown.as_ref().map(|(o, _)| o).unwrap_or(ont));
    if let Some((_, notes)) = shown {
        graph.notes.splice(0..0, notes);
    }
    let text = graph.write(fmt)?;
    match out {
        None => print!("{}", text),
        Some(p) => {
            if let Some(parent) = p.parent().filter(|x| !x.as_os_str().is_empty()) {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(&p, &text)?;
            eprintln!("wrote {}", p.display());
        }
    }
    for n in &graph.notes {
        eprintln!("note: {}", n);
    }
    Ok(())
}

#[cfg(not(feature = "rdf"))]
fn export_rdf(_: &Ontology, _: &validate::Report, _: Option<&str>, _: Option<PathBuf>, _: bool) -> Result<()> {
    bail!("this lorefile was built without RDF support (the `rdf` feature); use a release build, or `cargo build --features rdf`")
}

/// `lorefile export --to acme.tar` (#99): the whole space in one new file.
fn export_one_file(dir: &Path, to: &Path, include_private: bool, as_json: bool) -> Result<()> {
    use crate::{onefile::count, sync::one_line};
    let done = crate::onefile::export(dir, to, include_private).map_err(|e| anyhow::anyhow!(one_line(&e)))?;
    if as_json {
        print_json(&json!({ "ok": true, "file": to, "files": done.files, "proposals": done.proposals, "changes": done.changes, "notes": done.notes }));
        return Ok(());
    }
    println!("Wrote {}: {}, {}, {}.", to.display(), count(done.files, "YAML file"), count(done.proposals, "proposal"), count(done.changes, "past change"));
    for n in &done.notes {
        println!("{}", one_line(n));
    }
    Ok(())
}

/// `lorefile import --from`: a file `export --to` wrote, maybe a stranger's. Its text is printed only
/// with what a terminal would act on taken out, each message on one line, so a name with a line break in
/// it can't pass for a line of Lorefile's own; and never in a command to paste.
fn import_one_file(file: &Path, into: &Path, keep_grades: bool, as_json: bool) -> Result<()> {
    use crate::{onefile::count, sync::one_line};
    let done = crate::onefile::load(file, into, keep_grades, "person via CLI").map_err(|e| anyhow::anyhow!(one_line(&e)))?;
    if as_json {
        print_json(&json!({ "ok": true, "into": into, "space": done.space, "files": done.files, "proposals": done.proposals, "changes": done.changes, "history": done.history, "committed_in": done.committed_in, "notes": done.notes }));
        return Ok(());
    }
    println!("Loaded {} into {}: {}, {} waiting, {} to read.", one_line(&done.space), into.display(), count(done.files, "YAML file"), count(done.proposals, "proposal"), count(done.changes, "past change"));
    if let Some(repo) = &done.committed_in {
        println!("Committed in the repository around it, {}.", repo.display());
    } else if done.history != "on" {
        println!("History is {}.", one_line(&done.history));
    }
    for n in &done.notes {
        println!("{}", one_line(n));
    }
    Ok(())
}

/// `lorefile export --markdown --out <folder>`: one note per entity, action, word and website
/// (#41, experimental). A note a person edited, or wrote, is never written over; nothing is deleted.
fn export_markdown(ont: &Ontology, report: &validate::Report, out: Option<PathBuf>, as_json: bool, include_private: bool) -> Result<()> {
    let Some(out) = out else { bail!("--markdown writes many files: say where with --out <folder>") };
    if out.is_file() {
        bail!("{} is a file; --out takes a folder for the notes", out.display());
    }
    let root = ont.root.canonicalize().unwrap_or_else(|_| ont.root.clone());
    let at = markdown::resolved(&out);
    if at.starts_with(&root) {
        bail!("write the notes outside the space's folder ({}): a notes folder is yours, and Share pushes the space's", root.display());
    }
    // a folder of notes the space reads as rows (#70) is never written to: the export would write over them
    if let Some(why) = markdown::source_folder(ont, &at) {
        bail!("{}", why);
    }
    if !report.ok() {
        eprintln!("note: this space has {} compile errors; the export shows it as it is", report.errors().len());
    }
    // private definitions are left out and counted, or written marked (as the other exports do)
    let shown = private::for_export(ont, include_private);
    let view = shown.as_ref().map(|(o, _)| o).unwrap_or(ont);
    let scan = if at.exists() {
        markdown::scan(&at).ok_or_else(|| anyhow::anyhow!("more than {} notes under {}; export into a folder of its own", ontology::grouped(markdown::MAX_NOTES), at.display()))?
    } else {
        markdown::Scan::default()
    };
    std::fs::create_dir_all(&at).map_err(|e| anyhow::anyhow!("making {}: {}", at.display(), e))?;
    let done = markdown::export(view, &at, &scan);
    let mut notes: Vec<String> = shown.as_ref().map(|(_, n)| n.clone()).unwrap_or_default();
    if include_private && shown.is_some() {
        notes.push("these notes hold private definitions. Keep this folder out of anything you share or sync.".into());
    }
    if as_json {
        print_json(&json!({
            "into": at, "notes_format": markdown::NOTES_VERSION,
            "written": done.written, "unchanged": done.unchanged, "kept": done.kept, "not_in_export": done.not_in_export,
            "skipped": done.skipped.iter().map(|(f, why)| json!({ "file": f, "why": why })).collect::<Vec<_>>(),
            "notes": notes,
        }));
        return Ok(());
    }
    let plural = |n: usize, one: &str, many: &str| if n == 1 { one.to_string() } else { many.to_string() };
    let n = done.written.len();
    let unchanged = if done.unchanged > 0 { format!(" ({} unchanged)", done.unchanged) } else { String::new() };
    eprintln!("wrote {} {} into {}{}", n, plural(n, "note", "notes"), at.display(), unchanged);
    if !done.kept.is_empty() {
        let k = done.kept.len();
        eprintln!("kept {} {} you edited: {}", k, plural(k, "note", "notes"), done.kept.join(", "));
        eprintln!("  Run `lorefile import --from-markdown {} --into <space>` to send {} edits, or delete {} for a fresh copy.", at.display(), plural(k, "its", "their"), plural(k, "it", "them"));
    }
    if !done.not_in_export.is_empty() {
        let k = done.not_in_export.len();
        eprintln!("{} {} here {} no longer in the export (removed, renamed or private now): {}", k, plural(k, "note", "notes"), plural(k, "is", "are"), done.not_in_export.join(", "));
        eprintln!("  Lorefile never deletes a note. Delete {} yourself if you no longer want {}.", plural(k, "it", "them"), plural(k, "it", "them"));
    }
    for (f, why) in &done.skipped {
        eprintln!("skipped {}: {}", f, why);
    }
    for n in &notes {
        eprintln!("note: {}", n);
    }
    Ok(())
}

/// `lorefile import --from-rdf`: read the graph, build the files, compile, write only if clean.
#[cfg(feature = "rdf")]
#[allow(clippy::too_many_arguments)]
fn import_rdf(file: &Path, into: Option<&Path>, only: &[String], depth: usize, report: bool, keep_grades: bool, no_parents: bool, as_json: bool) -> Result<()> {
    let into = match into {
        Some(p) => p.to_path_buf(),
        None => {
            let stem = file.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "imported".into());
            PathBuf::from(stem)
        }
    };
    let w = rdf::import_into(file, &into, &rdf::ImportOptions { only: only.to_vec(), depth, keep_grades, no_parents })?;
    let im = &w.imported;
    if as_json {
        print_json(&json!({ "into": w.dir, "files": w.files, "counts": im.counts, "warnings": w.warnings, "notes": im.notes }));
        return Ok(());
    }
    for f in &w.files {
        eprintln!("wrote {}", w.dir.join(f).display());
    }
    let counts: Vec<String> = im.counts.iter().map(|(k, n)| format!("{} {}", n, k.replace('_', " "))).collect();
    eprintln!("✓ imported into {}: {} · {} warnings", w.dir.display(), counts.join(" · "), w.warnings);
    if report {
        for n in &im.notes {
            eprintln!("  · {}", n);
        }
    } else if !im.notes.is_empty() {
        eprintln!("{} notes on what was guessed, dropped or kept for a person; add --report to list them", im.notes.len());
    }
    eprintln!("Next: lorefile validate --dir {}", w.dir.display());
    Ok(())
}

#[cfg(not(feature = "rdf"))]
#[allow(clippy::too_many_arguments)]
fn import_rdf(_: &Path, _: Option<&Path>, _: &[String], _: usize, _: bool, _: bool, _: bool, _: bool) -> Result<()> {
    bail!("this lorefile was built without RDF support (the `rdf` feature); use a release build, or `cargo build --features rdf`")
}

/// What a sheets import reads.
enum SheetsSource {
    Sheets(PathBuf),
    Schema(PathBuf, sheets::SchemaOptions),
}

/// `lorefile import --template sheets`: the empty sheets, one example row each.
fn import_template(what: &str, into: Option<&Path>, as_json: bool) -> Result<()> {
    if !what.eq_ignore_ascii_case("sheets") {
        bail!("the only template is `sheets`: lorefile import --template sheets [--into <folder>]");
    }
    let dir = into.map(|p| p.to_path_buf()).unwrap_or_else(|| PathBuf::from("sheets"));
    let written = sheets::write_template(&dir)?;
    if as_json {
        print_json(&json!({ "into": dir, "files": written }));
        return Ok(());
    }
    for p in &written {
        eprintln!("wrote {}", p.display());
    }
    eprintln!("✓ {} sheets, one example row each. Fill them in (or one folder of them per area), then:", written.len());
    eprintln!("Next: lorefile import --from-sheets {} --into <space> --report", dir.display());
    Ok(())
}

/// `lorefile import --from-sheets` and `--from-schema`: read, build the Part 6 layout, compile;
/// write a new space directly, or queue one proposal on imports/<id> onto a space with content.
fn import_sheets(source: SheetsSource, into: &Path, by: Option<&str>, reason: Option<&str>, spaces_root: Option<&Path>, report: bool, as_json: bool) -> Result<()> {
    let (book, from, label) = match &source {
        SheetsSource::Sheets(p) => (sheets::read(p)?, "sheets".to_string(), p.display().to_string()),
        SheetsSource::Schema(p, o) => (sheets::schema_book(p, o)?, "a schema export".to_string(), p.display().to_string()),
    };
    let (by_name, kept) = trust::import_by_words(by);
    if !kept {
        eprintln!("note  --by {:?} is not a short plain name (letters, digits, spaces and . - ' _, at most 60, without \"via\"), so the import is graded as a person's", by.unwrap_or(""));
    }
    let by = by_name;
    let reason = reason.map(|r| r.trim().to_string()).filter(|r| !r.is_empty()).unwrap_or_else(|| format!("Imported from {} ({}).", from, label));
    let opts = sheets::Options { by, reason, spaces_root: spaces_root.map(|p| p.to_path_buf()), from };
    let done = sheets::import(&book, into, &opts)?;
    let st = &done.stats;
    if as_json {
        let landed = match &done.landed {
            sheets::Landed::Written { files, graded } => json!({ "written": true, "files": files, "graded_proposed": graded }),
            sheets::Landed::Queued { id, branch, files } => json!({ "written": false, "queued": if id.is_empty() { Json::Null } else { json!(id) }, "branch": branch, "files": files }),
        };
        print_json(&json!({ "into": done.dir, "landed": landed, "counts": done.counts, "unchanged": done.unchanged, "stats": st, "warnings": done.warnings, "notes": done.notes.to_json() }));
        return Ok(());
    }
    let what = format!("{} types · {} relationships · {} rules · {} actions · {} sources", st.types, st.relationships, st.constraints, st.actions, st.sources);
    match &done.landed {
        sheets::Landed::Written { files, graded } => {
            eprintln!("wrote {} files into {}", files.len(), done.dir.display());
            eprintln!("✓ imported into {}: {} · 0 errors · {} warnings", done.dir.display(), what, done.warnings);
            eprintln!("{} definitions are graded \"proposed\": a person accepts them in the page (or `lorefile trust accept`).", graded);
        }
        sheets::Landed::Queued { id, .. } if id.is_empty() => {
            eprintln!("Nothing to propose: the space already has everything the sheets say ({} unchanged).", done.unchanged);
        }
        sheets::Landed::Queued { id, branch, files } => {
            eprintln!("✓ checked as one with {}: {} · 0 new errors · {} new warnings", done.dir.display(), what, done.warnings);
            match branch {
                Some(b) => eprintln!("Queued as one proposal, {} ({} files), on its own branch {}. main and the folder are untouched until a person accepts it in the page (Agents › To review, or History › Branches); Accept merges it.", id, files, b),
                None => eprintln!("Queued as one proposal, {} ({} files). Nothing was written; a person accepts it in the page (Agents › To review). (No branch: the space's history is not its own repository.)", id, files),
            }
            if done.unchanged > 0 {
                eprintln!("{} things the space already has exactly as the sheets say were left alone.", done.unchanged);
            }
        }
    }
    if report {
        for l in done.notes.lines() {
            eprintln!("{}", l);
        }
    } else if !done.notes.is_empty() {
        eprintln!("{} notes on what was guessed, dropped or left for a person; add --report to list them", done.notes.len());
    }
    if matches!(done.landed, sheets::Landed::Written { .. }) {
        eprintln!("Next: lorefile validate --dir {} --layout", done.dir.display());
    }
    Ok(())
}

/// What `import --from-schema file.json` takes from the command line besides the file.
struct SchemaJson<'a> {
    connection: Option<&'a str>,
    kind: Option<&'a str>,
    area: Option<&'a str>,
    by: Option<&'a str>,
    reason: Option<&'a str>,
}

/// `lorefile import --from-schema acme_ads.json --into <space>` (0.4.22, experimental): a table list as `learn_schema`
/// takes it, drafted by the same engine (`crate::warehouse`) and queued as one proposal on its own imports/<id>
/// branch. The person running it is who is asked about the joins nobody counted.
fn import_schema_json(file: &Path, into: &Path, o: &SchemaJson, spaces_root: Option<&Path>, report: bool, as_json: bool) -> Result<()> {
    if !into.join("ontology.yaml").is_file() && !into.join("ontology.yml").is_file() {
        bail!("{} is not a space (no ontology.yaml): make it first (`lorefile init {}`), then import the table list into it", into.display(), into.display());
    }
    let meta = std::fs::metadata(file).map_err(|e| anyhow::anyhow!("{}: {}", file.display(), e))?;
    if meta.len() as usize > crate::bundle::MAX_BYTES {
        bail!("{} is {:.1} MB; one import takes at most {:.0} MB. Send one dataset, or one name prefix, at a time", file.display(), meta.len() as f64 / 1_048_576.0, crate::bundle::MAX_BYTES as f64 / 1_048_576.0);
    }
    let text = std::fs::read_to_string(file).map_err(|e| anyhow::anyhow!("{}: {}", file.display(), e))?;
    let mut args: Json = serde_json::from_str(&text).map_err(|e| anyhow::anyhow!("{} is not JSON: {}", file.display(), e))?;
    // a table list is one object; a column list from `bq show --schema` (an array) is not one (0.4.22 review: it panicked)
    if !args.is_object() {
        bail!("{} is not a table list: it holds {{\"source\": {{…}}, \"tables\": [{{\"name\", \"columns\": […]}}, …]}}, as `learn_schema` takes it. Nothing was queued", file.display());
    }
    for k in ["source", "answers"] {
        if args.get(k).is_some_and(|v| !v.is_object() && !v.is_null()) {
            bail!("{}: `{}` is not an object. Nothing was queued", file.display(), k);
        }
    }
    // the command line's words win over the file's
    if let Some(c) = o.connection {
        args["source"]["connection"] = json!(c);
    }
    if let Some(k) = o.kind {
        args["source"]["kind"] = json!(k);
    }
    if args.get("answers").is_none_or(|a| a.is_null()) {
        args["answers"] = json!({});
    }
    if let Some(a) = o.area {
        args["answers"]["area"] = json!(a);
    }
    if let Some(b) = o.by {
        args["answers"]["by"] = json!(b);
    }
    let input = crate::warehouse::parse(&args).map_err(|e| anyhow::anyhow!("{}: {}. Nothing was queued", file.display(), e))?;
    let ont = Ontology::from_raw(crate::loader::load(into)?);
    let before = validate::validate(&ont);
    let (by_name, kept) = trust::import_by_words(o.by);
    if !kept {
        eprintln!("note  --by {:?} is not a short plain name (letters, digits, spaces and . - ' _, at most 60, without \"via\"), so the import is graded as a person's", o.by.unwrap_or(""));
    }
    let ctx = crate::warehouse::Ctx { person: o.by.map(str::trim).filter(|b| !b.is_empty()).map(str::to_string), agent: None, today: trust::today() };
    let d = crate::warehouse::plan(&ont, &input, &ctx).map_err(|e| anyhow::anyhow!("{}. Nothing was queued", e))?;
    let answer = crate::warehouse::answer(&d);
    let say_notes = |d: &crate::warehouse::Drafted| {
        for j in &d.joins {
            eprintln!("  {} {} → {}: {}", if j.there { "=" } else { "+" }, j.link, j.to, j.words);
        }
        for l in &d.look_first {
            eprintln!("look at this first: {}", l);
        }
        for l in &d.left_out {
            eprintln!("left out: {}", l);
        }
        if report {
            for n in &d.notes {
                eprintln!("note  {}", n);
            }
        } else if !d.notes.is_empty() {
            eprintln!("{} notes on what was guessed or left for a person; add --report to list them", d.notes.len());
        }
    };
    if d.ops.is_empty() {
        if as_json {
            print_json(&json!({ "from": file, "into": into, "draft": answer, "landed": { "written": false, "queued": Json::Null, "files": 0 } }));
            return Ok(());
        }
        say_notes(&d);
        eprintln!("Nothing to propose: {} the space already has {} left alone.", crate::warehouse::things(d.left_alone), if d.left_alone == 1 { "was" } else { "were" });
        return Ok(());
    }
    let plan = patch::plan_many_unbounded(&ont, &[], &d.ops).map_err(|e| anyhow::anyhow!("{}. Nothing was queued", e))?;
    let files = plan.files;
    let mut mine: Vec<(String, String)> = files.clone();
    mine.sort();
    let waiting = proposals::waiting(&ont.root).into_iter().find(|p| p.status == "pending" && {
        let mut theirs: Vec<(String, String)> = p.files.iter().map(|f| (f.file.clone(), f.content.clone())).collect();
        theirs.sort();
        theirs == mine
    });
    if let Some(w) = waiting {
        if as_json {
            print_json(&json!({ "from": file, "into": into, "draft": answer, "already_waiting": w.id, "landed": { "written": false, "queued": Json::Null, "files": 0 } }));
            return Ok(());
        }
        say_notes(&d);
        eprintln!("Already waiting as {}, exactly as this table list drafts it: nothing new was queued.", w.id);
        return Ok(());
    }
    let reason = o.reason.map(str::trim).filter(|r| !r.is_empty()).map(str::to_string).unwrap_or_else(|| format!("Drafted from the table list of {} {} ({}).", crate::warehouse::kind_words(&input.source.kind), crate::warehouse::where_words(&input.source), file.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()));
    let summary = edit::sentence(&d.line);
    let q = crate::bundle::queue(&ont, &before, spaces_root.unwrap_or(into), &files, &reason, &by_name, &summary, crate::bundle::IMPORT, true).map_err(|e| anyhow::anyhow!(e))?;
    if as_json {
        print_json(&json!({ "from": file, "into": into, "draft": answer, "landed": { "written": false, "queued": q.proposal.id, "branch": q.proposal.branch, "files": q.files }, "warnings": q.warnings }));
        return Ok(());
    }
    eprintln!("{}", summary);
    say_notes(&d);
    eprintln!("✓ checked as one with {}: 0 new errors · {} new warnings", into.display(), q.warnings);
    match &q.proposal.branch {
        Some(b) => eprintln!("Queued as one proposal, {} ({} files), on its own branch {}. main and the folder are untouched until a person accepts it in the page (Agents › To review, or History › Branches); Accept merges it.", q.proposal.id, q.files, b),
        None => eprintln!("Queued as one proposal, {} ({} files). Nothing was written; a person accepts it in the page (Agents › To review).", q.proposal.id, q.files),
    }
    if d.open > 0 {
        eprintln!("{} open: {} nobody has counted. Count each with your own login, or answer the question on the page.", if d.open == 1 { "1 question is" } else { "Questions are" }, if d.open == 1 { "a join" } else { "joins" });
    }
    if d.left_alone > 0 {
        eprintln!("{} the space already has {} left alone.", crate::warehouse::things(d.left_alone), if d.left_alone == 1 { "was" } else { "were" });
    }
    Ok(())
}

/// `lorefile import --from-markdown <folder> --into <space>` (#41, experimental): the edits in notes
/// `export --markdown` wrote come back as one proposal; nothing is written to the space.
#[allow(clippy::too_many_arguments)]
fn import_markdown(folder: &Path, into: &Path, by: Option<&str>, reason: Option<&str>, spaces_root: Option<&Path>, include_private: bool, report: bool, as_json: bool) -> Result<()> {
    if !folder.is_dir() {
        bail!("{} is not a folder of notes", folder.display());
    }
    if !into.join("ontology.yaml").is_file() && !into.join("ontology.yml").is_file() {
        bail!("{} is not a space (no ontology.yaml). Notes change a space that exists; they never make one", into.display());
    }
    let ont = Ontology::from_raw(crate::loader::load(into)?);
    let before = validate::validate(&ont);
    let set = private::PrivateSet::of(&ont);
    let scrub = |s: &str| if include_private { s.to_string() } else { private::Scrub::new(&ont, &set).generated(s) };
    // the view export would write: without --include-private, no private definition is in it
    let shown = private::for_export(&ont, include_private);
    let view = shown.as_ref().map(|(o, _)| o).unwrap_or(&ont);
    let at = markdown::resolved(folder);
    let scan = markdown::scan(&at).ok_or_else(|| anyhow::anyhow!("more than {} notes under {}; import one sub-folder at a time. Nothing was queued", ontology::grouped(markdown::MAX_NOTES), at.display()))?;
    let reading = markdown::read_notes(&ont, view, &scan);
    if reading.changes.len() > markdown::MAX_CHANGES {
        bail!("these notes carry {} changes; one import takes at most {}. Import one sub-folder at a time. Nothing was queued", reading.changes.len(), markdown::MAX_CHANGES);
    }
    let planned = markdown::plan_changes(&ont, &reading.changes, include_private);
    let mut not_read = reading.not_read.clone();
    not_read.extend(planned.not_read.iter().cloned());
    not_read.sort_by(|a, b| a.0.cmp(&b.0));
    let files = planned.files;
    if files.iter().any(|(f, _)| private::under_private(f)) {
        bail!("a change here would write under private/, which never enters a proposal. Nothing was queued");
    }
    let changes: Vec<String> = planned.done.iter().map(|(_, s)| s.clone()).collect();
    let edited = reading.read - reading.unchanged;
    let read_line = if edited == 0 {
        format!("read {} {} in {} ({} unchanged)", reading.read, if reading.read == 1 { "note" } else { "notes" }, at.display(), reading.unchanged)
    } else {
        format!("read {} {} in {} ({} unchanged, {} edited)", reading.read, if reading.read == 1 { "note" } else { "notes" }, at.display(), reading.unchanged, edited)
    };
    let not_read_json: Vec<Json> = not_read.iter().map(|(f, why)| json!({ "file": f, "why": why })).collect();
    let print_head = |changes: &[(String, String)]| {
        eprintln!("{}", read_line);
        for (op, said) in changes {
            eprintln!("  {} {}", if op.starts_with("add_") { "+" } else { "~" }, said);
        }
        if report {
            for (f, why) in &not_read {
                eprintln!("  not read: {}: {}", f, why);
            }
        } else if !not_read.is_empty() {
            let n = not_read.iter().map(|(f, _)| f).collect::<std::collections::HashSet<_>>().len();
            // the reason a person can't guess, said without --report (the 0.4.3 review, ont S4)
            let kept = not_read.iter().filter(|(_, why)| why.contains(markdown::KEEPS_PRIVATE)).map(|(f, _)| f).collect::<std::collections::HashSet<_>>().len();
            let because = match (kept, n) {
                (0, _) => String::new(),
                (k, n) if k == n => format!(" ({} a (private) the note shows where the space's text names a private definition)", if k == 1 { "it keeps" } else { "each keeps" }),
                (k, _) => format!(" ({} of them {} a (private) the note shows where the space's text names a private definition)", k, if k == 1 { "keeps" } else { "keep" }),
            };
            eprintln!("{} {} edits that were not read{}; add --report to list them", n, if n == 1 { "note has" } else { "notes have" }, because);
        }
    };
    let landed = |queued: Option<&str>, branch: Option<&str>, n: usize| json!({ "written": false, "queued": queued, "branch": branch, "files": n });
    if files.is_empty() {
        if as_json {
            print_json(&json!({ "from": at, "into": into, "read": reading.read, "unchanged": reading.unchanged, "hand_written": reading.hand_written, "changes": changes, "not_read": not_read_json, "landed": landed(None, None, 0), "warnings": 0 }));
            return Ok(());
        }
        print_head(&planned.done);
        if not_read.is_empty() {
            eprintln!("Nothing to propose: the space already has everything these notes say.");
        } else {
            eprintln!("Nothing to propose: none of the edits in these notes could be read.");
        }
        return Ok(());
    }
    // the same changes already waiting: nothing new
    let mut mine: Vec<(String, String)> = files.clone();
    mine.sort();
    let waiting = proposals::waiting(&ont.root).into_iter().find(|p| p.status == "pending" && p.kind == crate::bundle::IMPORT && {
        let mut theirs: Vec<(String, String)> = p.files.iter().map(|f| (f.file.clone(), f.content.clone())).collect();
        theirs.sort();
        theirs == mine
    });
    if let Some(w) = waiting {
        if as_json {
            print_json(&json!({ "from": at, "into": into, "read": reading.read, "unchanged": reading.unchanged, "hand_written": reading.hand_written, "changes": changes, "not_read": not_read_json, "landed": landed(None, None, 0), "already_waiting": w.id, "warnings": 0 }));
            return Ok(());
        }
        print_head(&planned.done);
        eprintln!("Already waiting as {}, exactly as these notes say: nothing new was queued.", w.id);
        return Ok(());
    }
    let (by_name, kept) = trust::import_by_words(by);
    if !kept {
        eprintln!("note  --by {:?} is not a short plain name (letters, digits, spaces and . - ' _, at most 60, without \"via\"), so the import is graded as a person's", by.unwrap_or(""));
    }
    let count = |op: &str| planned.done.iter().filter(|(o, _)| o == op || (op == "set_description" && o.starts_with("set_"))).count();
    let parts: Vec<String> = [("set_description", "description", "descriptions"), ("add_term", "word", "words"), ("add_relationship", "link", "links")]
        .iter()
        .filter_map(|(op, one, many)| {
            let n = count(op);
            (n > 0).then(|| format!("{} {}", n, if n == 1 { one } else { many }))
        })
        .collect();
    let summary = format!("Import from notes: {}", parts.join(" · "));
    let reason = match reason.map(str::trim).filter(|r| !r.is_empty()) {
        Some(r) => r.to_string(),
        None => {
            let first: Vec<&str> = changes.iter().take(5).map(|s| s.as_str()).collect();
            let more = if changes.len() > 5 { format!(" and {} more", changes.len() - 5) } else { String::new() };
            // the notes folder by its own name: its full path (a home folder) never goes into a proposal or the history
            let name = at.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "notes".into());
            format!("Imported from notes ({}): {}{}", name, first.join("; "), more)
        }
    };
    let q = crate::bundle::queue(&ont, &before, spaces_root.unwrap_or(into), &files, &reason, &by_name, &summary, crate::bundle::IMPORT, true).map_err(|e| anyhow::anyhow!(scrub(&e)))?;
    if as_json {
        print_json(&json!({ "from": at, "into": into, "read": reading.read, "unchanged": reading.unchanged, "hand_written": reading.hand_written, "changes": changes, "not_read": not_read_json, "landed": landed(Some(&q.proposal.id), q.proposal.branch.as_deref(), q.files), "warnings": q.warnings }));
        return Ok(());
    }
    print_head(&planned.done);
    eprintln!("✓ checked as one with {}: 0 new errors · {} new warnings", into.display(), q.warnings);
    match &q.proposal.branch {
        Some(b) => eprintln!("Queued as one proposal, {} ({} files), on its own branch {}. main and the folder are untouched until a person accepts it in the page (Agents › To review, or History › Branches); Accept merges it.", q.proposal.id, q.files, b),
        None => eprintln!("Queued as one proposal, {} ({} files). Nothing was written; a person accepts it in the page (Agents › To review). (No branch: the space's history is not its own repository.)", q.proposal.id, q.files),
    }
    eprintln!("Next: after you accept it, run `lorefile export --markdown --out {} --dir {}` so the notes match the space.", at.display(), into.display());
    Ok(())
}

/// `lorefile import --from-ossie`: build the files, compile, write only if clean.
#[allow(clippy::too_many_arguments)]
fn import_ossie(sm: &Path, ontology: Option<&Path>, mapping: Option<&Path>, into: &Path, report: bool, keep_grades: bool, as_json: bool) -> Result<()> {
    let w = ossie::import_into(sm, ontology, mapping, into, keep_grades)?;
    let im = &w.imported;
    if as_json {
        print_json(&json!({
            "into": w.dir, "files": w.files, "entities": im.entities, "links": im.links, "metrics": im.metrics,
            "glossary_terms": im.terms, "warnings": w.warnings, "notes": im.notes,
        }));
        return Ok(());
    }
    for f in &w.files {
        eprintln!("wrote {}", w.dir.join(f).display());
    }
    eprintln!(
        "✓ imported into {}: {} entities · {} links · {} metrics · {} glossary terms · {} warnings",
        w.dir.display(), im.entities, im.links, im.metrics, im.terms, w.warnings
    );
    if report {
        for n in &im.notes {
            eprintln!("  · {}", n);
        }
    } else if !im.notes.is_empty() {
        eprintln!("{} notes on what was guessed or dropped; add --report to list them", im.notes.len());
    }
    eprintln!("Next: lorefile validate --dir {}", w.dir.display());
    Ok(())
}

/// Fixed-width text table for `query` results; long cells are cut, nested values are shown as JSON.
fn print_table(res: &data::QueryResult) {
    let cell = |v: &Json| -> String {
        let s = match v {
            Json::String(s) => s.clone(),
            Json::Null => String::new(),
            other => other.to_string(),
        };
        let one: String = s.replace('\n', " ");
        if one.chars().count() > 48 { format!("{}…", one.chars().take(47).collect::<String>()) } else { one }
    };
    let names: Vec<String> = res.columns.iter().map(|c| c.name.clone()).collect();
    let grid: Vec<Vec<String>> = res.rows.iter().map(|r| names.iter().map(|n| r.get(n).map(cell).unwrap_or_default()).collect()).collect();
    let widths: Vec<usize> = names
        .iter()
        .enumerate()
        .map(|(i, n)| grid.iter().map(|r| r[i].chars().count()).chain(std::iter::once(n.chars().count())).max().unwrap_or(0))
        .collect();
    let line = |cells: &[String]| cells.iter().enumerate().map(|(i, c)| format!("{:<w$}", c, w = widths[i])).collect::<Vec<_>>().join("  ");
    if !names.is_empty() {
        println!("{}", line(&names));
        println!("{}", widths.iter().map(|w| "─".repeat(*w)).collect::<Vec<_>>().join("  "));
    }
    for r in &grid {
        println!("{}", line(r));
    }
    let more = if res.truncated { format!(" (truncated at {})", res.limit) } else { String::new() };
    eprintln!("{} row{}{} · {} ms", res.row_count, if res.row_count == 1 { "" } else { "s" }, more, res.elapsed_ms);
    for w in &res.warnings {
        eprintln!("note: {}", w);
    }
}

/// The folders a command would write a space's files, history or suggestions in by itself: the space's, or
/// every space's of the folder. `lorefile mcp` is one: an agent on it suggests.
fn writes_to(cli: &Cli) -> Vec<PathBuf> {
    let into = |d: &Option<PathBuf>, report: bool| d.iter().filter(|_| !report).cloned().collect();
    let here = match &cli.cmd {
        Cmd::Import { into: to, report, .. } => return into(to, *report),
        Cmd::Serve { bucket: None, .. } | Cmd::Mcp { .. } | Cmd::Push { .. } | Cmd::Pull { .. } | Cmd::Propose { .. } => true,
        Cmd::Sync { status, .. } => !status,
        Cmd::Migrate { dry_run, .. } => !dry_run,
        Cmd::Validate { seen, .. } => *seen,
        Cmd::Trust { op } => !matches!(op, None | Some(TrustCmd::List)),
        Cmd::Preview { op } => !matches!(op, None | Some(PreviewCmd::List)),
        _ => false,
    };
    if !here {
        return Vec::new();
    }
    let dir = resolve_dir(cli.dir.clone());
    let inside = std::fs::read_dir(&dir).into_iter().flatten().flatten().filter(|e| cli.space.as_ref().is_none_or(|s| e.file_name().to_str() == Some(s.as_str()))).map(|e| e.path()).collect::<Vec<_>>();
    std::iter::once(dir).chain(inside).collect()
}

/// History on by default (specs/2026-11-28-history-branches-identity.md, decision 1): before a
/// server that may write answers anything, each space of yours with no repository yet gets one
/// (`git init -b main` and a first commit, by Lorefile), with one line each. A space inside another
/// project's repository is left as it is, and so is everything with `--no-history`, on a read-only
/// server, or with `--no-commit-edits`.
fn start_histories(reg: &Registry, edit: EditConfig, no_history: bool) {
    if no_history || !edit.allow || edit.policy == edit::CommitPolicy::Never {
        return;
    }
    let here = std::env::current_dir().ok();
    for s in reg.user_spaces() {
        // a repository of its own already: nothing to ask git
        if s.downloaded || s.dir.join(".git").exists() {
            continue;
        }
        match edit::home(&s.dir, &reg.root) {
            edit::Home::Nowhere => {}
            // git is silent: the server must not wait on it once per space before it answers
            edit::Home::Unknown => {
                eprintln!("History: git did not answer about {}, so no history was started this time; it is tried again at the next start (or press Start history)", s.id);
                return;
            }
            _ => continue,
        }
        let shown = here.as_ref().and_then(|h| s.dir.strip_prefix(h).ok()).map(|p| p.display().to_string()).unwrap_or_else(|| s.dir.display().to_string());
        match edit::init_space_with(&s.dir, &reg.root, "Lorefile", "Start history").as_str() {
            "on" => eprintln!("History started for {} (its own repository in {})", s.id, if shown.is_empty() { ".".into() } else { shown }),
            other => eprintln!("History for {}: {}", s.id, other),
        }
    }
}

/// The flags as one config. A space commits by default when its history is its own;
/// `--commit-edits` commits everywhere, `--no-commit-edits` nowhere.
/// `--tools`: a set of tools, as `mcp::ToolSet::parse` takes it (#40). Written wrong, the command
/// exits 2 before anything runs.
fn tools_arg(text: &str) -> Result<mcp::ToolSet, String> {
    mcp::ToolSet::parse(text)
}

/// `lorefile serve --menu`: one link for the page's menu (#112), checked as the library checks one.
fn menu_arg(text: &str) -> Result<serve::MenuLink, String> {
    serve::menu_flag(text)
}

/// `lorefile serve --replace-item`: one of the page's own items as a link (#137).
fn replace_item_arg(text: &str) -> Result<serve::PageItem, String> {
    serve::replace_item_flag(text)
}

/// `lorefile serve --hide-item`: one of the page's own items not shown (#137).
fn hide_item_arg(text: &str) -> Result<serve::PageItem, String> {
    serve::hide_item_flag(text)
}

/// `lorefile token add <name>`: a token's name (#43).
fn token_name_arg(text: &str) -> Result<String, String> {
    tokens::name_ok(text).map(|()| text.to_string())
}

/// When a token was made or last used, as `lorefile token list` shows it: "5 Dec", "today 10:02".
fn token_day(at: Option<&str>, today_too: bool) -> String {
    let Some(t) = at.and_then(|a| chrono::DateTime::parse_from_rfc3339(a).ok()) else { return if today_too { "never".into() } else { "-".into() } };
    let local = t.with_timezone(&chrono::Local);
    if today_too && local.date_naive() == chrono::Local::now().date_naive() {
        return local.format("today %H:%M").to_string();
    }
    local.format("%-d %b").to_string()
}

/// What `lorefile -s <space> token add …` is told: the global flag says which space other commands
/// work on, and a token's spaces are its own flag, after `token add`.
const GLOBAL_SPACE_ON_TOKEN_ADD: &str = "-s/--space before `token add` names the space other commands work on, and does not limit a token. Use --space after it for the spaces a token reaches: lorefile token add <name> --space <id>";

/// Whether a `-s`/`--space` comes before `add` in `lorefile … token … add …`: the global flag,
/// which clap would hand to `token add --space`. The flags before `add` that take a value are the
/// global `-d`/`--dir`, `-s`/`--space` and `--data-dir`.
fn global_space_before_add(args: &[String]) -> bool {
    let mut words = 0;
    let mut i = 1;
    while i < args.len() {
        let a = args[i].as_str();
        if a == "--" {
            return false;
        }
        if a == "-s" || a == "--space" || a.starts_with("--space=") || (a.starts_with("-s") && !a.starts_with("--")) {
            return true;
        }
        if matches!(a, "-d" | "--dir" | "--data-dir") {
            i += 2;
            continue;
        }
        if !a.starts_with('-') {
            // `token`, then `add`
            words += 1;
            if words == 2 {
                return false;
            }
        }
        i += 1;
    }
    false
}

/// `lorefile team add | list | remove` (#108, experimental).
fn team_cmd(op: &TeamCmd, dir: &Path, json_out: bool) -> Result<()> {
    match op {
        TeamCmd::Add { name, space, every_space } => {
            let space: Vec<(String, crate::api::Role)> = space.iter().map(|t| space_role(t)).collect::<Result<_, _>>().map_err(|e| anyhow::anyhow!(e))?;
            let access = match (every_space, space.is_empty()) {
                (Some(r), _) => Some(crate::api::Access::every(*r)),
                (None, false) => Some(crate::api::Access::only(space.iter().map(|(k, r)| (k.as_str(), *r)))),
                (None, true) => None,
            };
            let (p, token) = crate::team::add_with(dir, name, access.as_ref(), crate::team::BY_CLI).map_err(|e| anyhow::anyhow!(e.to_string()))?;
            let opens = access.unwrap_or_else(|| crate::api::Access::every(crate::api::Role::Editor));
            // a draft is kept by its author's name: one that is there becomes this person's
            let spaces: Vec<(String, PathBuf)> = Registry::discover(dir, false, false).map(|r| r.user_spaces().iter().map(|s| (s.id.clone(), s.dir.clone())).collect()).unwrap_or_default();
            let drafts = crate::branch::drafts_of(dir, &spaces, &p.name);
            if json_out {
                print_json(&json!({ "name": p.name, "token": token, "path": format!("/?token={}", token), "drafts": drafts, "access": opens }));
                return Ok(());
            }
            if !drafts.is_empty() {
                println!("There is a draft under this name already, in {}: it is {}'s now. If it was somebody else's, remove {} and add them under another name.", drafts.join(", "), p.name, p.name);
                println!();
            }
            println!("Added {}. Their sign-in link is your server's address and then", p.name);
            println!();
            println!("  /?token={}", token);
            println!();
            println!("Shown once: give it to {} and nobody else. Lorefile keeps only its hash, in {}.", p.name, crate::team::file_of(dir).display());
            println!("It opens the page, never the AI connection: {} makes tokens for their own AI apps there.", p.name);
            println!("{} opens {}{}. Their AI apps follow them.", p.name, crate::team::opens_words(&opens), if opens.spaces().is_none() && opens.every_role() == Some(crate::api::Role::Editor) { ", as everybody did before (--space or --every-space chooses)" } else { "" });
        }
        TeamCmd::Access { name, space, remove_space, every_space } => {
            let space: Vec<(String, crate::api::Role)> = space.iter().map(|t| space_role(t)).collect::<Result<_, _>>().map_err(|e| anyhow::anyhow!(e))?;
            let changed = if let Some(r) = every_space {
                Some(crate::team::set_access(dir, name, Some(&crate::api::Access::every(*r)), crate::team::BY_CLI).map_err(|e| anyhow::anyhow!(e.to_string()))?)
            } else if space.is_empty() && remove_space.is_empty() {
                None
            } else if space.len() + remove_space.len() == 1 {
                let (id, role) = space.first().map(|(k, r)| (k.as_str(), Some(*r))).unwrap_or_else(|| (remove_space[0].as_str(), None));
                Some(crate::team::set_role(dir, name, id, role, crate::team::BY_CLI, false).map_err(|e| anyhow::anyhow!(e.to_string()))?)
            } else {
                // every flag checked first and written once: one refused leaves the person as they were
                Some(crate::team::set_roles(dir, name, &space, remove_space, crate::team::BY_CLI).map_err(|e| anyhow::anyhow!(e.to_string()))?)
            };
            let list = crate::team::list(dir).map_err(|e| anyhow::anyhow!(e))?;
            let row = list.iter().find(|r| crate::team::same_person(&r.name, name)).ok_or_else(|| anyhow::anyhow!("nobody named {} is on the team. lorefile team list shows who is.", name.trim()))?;
            if json_out {
                print_json(&json!({ "name": row.name, "access": row.access, "gone": row.gone, "changed": changed.map(|c| c.said) }));
            } else {
                if let Some(c) = &changed {
                    println!("{}.", cap_first(&c.said));
                }
                println!("{} opens {}{}. A running server takes it from its next request; their AI apps follow them.", row.name, crate::team::opens_words(&row.access), gone_words(&row.gone));
            }
        }
        TeamCmd::List => {
            let list = crate::team::list(dir).map_err(|e| anyhow::anyhow!(e))?;
            if json_out {
                print_json(&json!({ "people": list }));
            } else if list.is_empty() {
                println!("Nobody was added yet: the owner, who has the login token, is here alone. Add a person: lorefile team add <name>");
            } else {
                let w = list.iter().map(|p| p.name.chars().count()).max().unwrap_or(0).max(4);
                let opens: Vec<String> = list.iter().map(|p| format!("{}{}", p.access.words(), gone_words(&p.gone))).collect();
                let o = opens.iter().map(|x| x.chars().count()).max().unwrap_or(0).max(5);
                println!("{:<w$}  {:<o$}  {:<10}  Last here", "Name", "Opens", "Added", w = w, o = o);
                for (p, opens) in list.iter().zip(&opens) {
                    println!("{:<w$}  {:<o$}  {:<10}  {}", p.name, opens, token_day(Some(&p.created), false), token_day(p.last_seen.as_deref(), true), w = w, o = o);
                }
            }
        }
        TeamCmd::Remove { name } => {
            let p = crate::team::remove_by(dir, name, crate::team::BY_CLI).map_err(|e| anyhow::anyhow!(e.to_string()))?;
            // what they could use of the team's other tools is nobody's now
            #[cfg(feature = "team-tools")]
            crate::team_tools::keys::forget(dir, crate::team::BY_CLI, &p.name, |to| matches!(to, crate::team_tools::access::To::Person(id) if *id == p.id));
            if json_out {
                print_json(&json!({ "removed": p.name }));
            } else {
                println!("Removed {}. A running server refuses their sign-in and their AI apps from its next request; their draft stays.", p.name);
            }
        }
    }
    Ok(())
}

/// ` (gone: client-globex)` for spaces of a person's list the folder no longer holds, else nothing.
fn gone_words(gone: &[String]) -> String {
    if gone.is_empty() { String::new() } else { format!(" (gone: {})", gone.join(", ")) }
}

/// A word with a capital first: `Gave Priya …`.
fn cap_first(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

/// `--every-space <role>`: reader, suggester, editor or owner.
fn role_arg(text: &str) -> Result<crate::api::Role, String> {
    crate::api::Role::parse(text).ok_or_else(|| format!("`{}` is no role: reader, suggester, editor or owner", text))
}

/// `--space <id>=<role>`: a space a person opens, and their role in it. Kept as its text (the global
/// `-s/--space` shares the name, and clap hands both one type), and read by `space_role`.
fn space_role_text(text: &str) -> Result<String, String> {
    space_role(text).map(|_| text.to_string())
}

fn space_role(text: &str) -> Result<(String, crate::api::Role), String> {
    let (id, role) = text.split_once('=').ok_or_else(|| format!("`{}`: say the space and the role, like acme-dev=editor", text))?;
    if id.trim().is_empty() {
        return Err("a space is named by its id, like acme-dev=editor".into());
    }
    Ok((id.trim().to_string(), role_arg(role)?))
}

/// `lorefile space list | rename | archive | restore` (access per space, Part 14, experimental).
fn space_cmd(op: &SpaceCmd, dir: &Path, json_out: bool) -> Result<()> {
    let done = |said: String| {
        if json_out {
            print_json(&json!({ "ok": true, "said": said }));
        } else {
            println!("{}. A running server takes it from its next request.", cap_first(&said));
        }
    };
    if matches!(op, SpaceCmd::New { .. } | SpaceCmd::Move { .. } | SpaceCmd::Merge { .. } | SpaceCmd::Split { .. } | SpaceCmd::Update { .. } | SpaceCmd::Status { .. } | SpaceCmd::Publish { .. }) {
        return space_structure(op, dir, json_out);
    }
    match op {
        SpaceCmd::Rename { id, name, by } => match crate::workspace::rename(dir, id, name, &format!("{} via CLI", by)).map_err(|e| anyhow::anyhow!(e))? {
            Some(q) if json_out => print_json(&json!({ "ok": true, "queued": q })),
            Some(q) => println!("Queued the rename of {} as {}: a person accepts it on the page (Needs you), and until then everybody reads the old name. Its id and address stay.", id, q),
            None => done(format!("{} is called that already", id)),
        },
        SpaceCmd::Delete { id, confirm, by } => done(crate::workspace::delete(dir, id, confirm, by).map_err(|e| anyhow::anyhow!(e))?),
        SpaceCmd::Archive { id, by } => done(crate::workspace::archive(dir, id, by).map_err(|e| anyhow::anyhow!(e))?),
        SpaceCmd::Restore { id, by } => done(crate::workspace::restore(dir, id, by).map_err(|e| anyhow::anyhow!(e))?),
        SpaceCmd::Internal { id, off, by } => done(crate::workspace::set_internal(dir, id, !off, by).map_err(|e| anyhow::anyhow!(e))?),
        SpaceCmd::New { .. } | SpaceCmd::Move { .. } | SpaceCmd::Merge { .. } | SpaceCmd::Split { .. } | SpaceCmd::Update { .. } | SpaceCmd::Status { .. } | SpaceCmd::Publish { .. } => unreachable!("space_structure"),
        SpaceCmd::List => {
            let reg = Registry::discover(dir, false, false)?;
            let gone = crate::workspace::archived(dir).map_err(|e| anyhow::anyhow!(e))?;
            let internal = crate::workspace::internal(dir).map_err(|e| anyhow::anyhow!(e))?;
            let on = if reg.single { Default::default() } else { crate::workspace::built_on_all(dir) };
            let rows: Vec<(String, String, Vec<String>, Option<&crate::workspace::Archived>)> = reg
                .user_spaces()
                .iter()
                .map(|s| (s.id.clone(), crate::workspace::space_name(&s.dir), on.get(&s.id).cloned().unwrap_or_default(), gone.iter().find(|a| a.id == s.id)))
                .collect();
            if json_out {
                print_json(&json!({ "spaces": rows.iter().map(|(id, name, on, a)| json!({ "id": id, "name": name, "built_on_by": on, "archived": a, "internal": internal.contains(id) })).collect::<Vec<_>>() }));
                return Ok(());
            }
            let w = rows.iter().map(|r| r.0.chars().count()).max().unwrap_or(0).max(2);
            for (id, name, on, a) in &rows {
                let mut line = format!("{:<w$}  {}", id, name, w = w);
                if !on.is_empty() {
                    line.push_str(&format!("   built on by {}", on.join(", ")));
                }
                if let Some(a) = a {
                    line.push_str(&format!("   archived {} by {}", token_day(Some(&a.at), false), a.by));
                }
                if internal.contains(id) {
                    line.push_str("   internal: never given to a customer key");
                }
                println!("{}", line);
            }
        }
    }
    Ok(())
}

/// `lorefile space new | move | merge | split | update | status | publish` (changing spaces on a branch,
/// experimental): the page's and `/mcp`'s changes of structure, on the folder. Access is the server's: on the folder
/// the person is everybody's Owner, as `lorefile mcp` over stdio is.
fn space_structure(op: &SpaceCmd, dir: &Path, json_out: bool) -> Result<()> {
    use crate::structure::{self, moves::Who, records::Folder, Ws};
    let reg = Registry::discover(dir, false, false)?;
    if reg.single {
        bail!("{} is one space: changing spaces needs a workspace of several (lorefile workspace make)", dir.display());
    }
    let reg = std::sync::Mutex::new(reg);
    let recs = Folder::new(dir);
    let ws = Ws { root: dir, reg: &reg, records: &recs, saves: &structure::Plain };
    let role = |_: &str| Some(crate::api::Role::Owner);
    let name = match op {
        SpaceCmd::New { person, .. } | SpaceCmd::Move { person, .. } | SpaceCmd::Merge { person, .. } | SpaceCmd::Split { person, .. } | SpaceCmd::Update { person, .. } | SpaceCmd::Status { person, .. } | SpaceCmd::Publish { person, .. } => person.trim().to_string(),
        _ => unreachable!(),
    };
    if name.is_empty() || crate::trust::who_said(&name) == "a person" {
        bail!("--as names the person whose branch it is");
    }
    let person = crate::trust::who_said(&name);
    let draft = crate::branch::draft_id(&person);
    let by = format!("{} via CLI", person);
    let who = Who { draft: &draft, person: &person, by: &by, role: &role, private: true };
    // `entity:Order`, `term:Globex week`; a bare name is an entity
    let names = |list: &[String]| -> Vec<(String, String)> { list.iter().map(|n| match n.split_once(':') { Some((k, v)) => (k.trim().to_string(), v.trim().to_string()), None => ("entity".to_string(), n.trim().to_string()) }).collect() };
    let cfg_for = |d: &Path| EditConfig { allow: true, commit: true, policy: edit::CommitPolicy::Auto, git_silent: false, own: false, reviewed: false }.for_space(d, dir);
    let said: std::result::Result<String, String> = match op {
        SpaceCmd::New { name, from, open, builds_on, .. } => {
            let mut opens = Vec::new();
            for o in open {
                let (n, r) = o.split_once('=').ok_or_else(|| anyhow::anyhow!("--open takes NAME=ROLE, such as Lee=owner"))?;
                let role = crate::api::Role::parse(r.trim()).ok_or_else(|| anyhow::anyhow!("`{}` is not a role: reader, suggester, editor or owner", r.trim()))?;
                opens.push(structure::Open { name: n.trim().to_string(), role });
            }
            structure::shape::make_space(&ws, &who, name, opens, true, from, builds_on).map(|s| format!("Made {} on {}'s branch: it goes live at Publish", s.id, person))
        }
        SpaceCmd::Move { from, names: list, to, .. } => structure::moves::move_defs(&ws, &who, &names(list), from, to, &Default::default()).map(|d| d.said),
        SpaceCmd::Merge { from, into, .. } => structure::shape::merge(&ws, &who, from, into),
        SpaceCmd::Split { from, names: list, new_space, as_base, .. } => structure::shape::split(&ws, &who, from, new_space, Vec::new(), &names(list), true, None, *as_base).map(|(s, d)| format!("Split {}: {} is new on {}'s branch. {}", from, s.id, person, d.said)),
        SpaceCmd::Update { .. } => structure::update::update(&ws, &who).map(|u| u.words()),
        SpaceCmd::Status { .. } => {
            let card = structure::load(&recs, &draft).map_err(|e| anyhow::anyhow!(e))?.map(|(r, _)| structure::card::card(&ws, &r, true, true, false, &|_: &str| true));
            let publishing = structure::publish::current(&ws).map_err(|e| anyhow::anyhow!(e))?.map(|(p, _)| structure::card::publishing_json(&p));
            if json_out {
                print_json(&json!({ "mine": card, "publishing": publishing }));
                return Ok(());
            }
            match &card {
                None => println!("{}'s branch changes no space's structure.", person),
                Some(c) => {
                    println!("{}", c["headline"].as_str().unwrap_or(""));
                    for m in c["moves"].as_array().into_iter().flatten() {
                        println!("  move    {}", m["words"].as_str().unwrap_or(""));
                    }
                    for s in c["stubs"].as_array().into_iter().flatten() {
                        println!("  stub    {}", s.as_str().unwrap_or(""));
                    }
                    for p in c["pointed"].as_array().into_iter().flatten() {
                        println!("  pointed {}", p.as_str().unwrap_or(""));
                    }
                    for p in c["cautions"].as_array().into_iter().flatten() {
                        println!("  note    {}", p.as_str().unwrap_or(""));
                    }
                    for p in c["problems"].as_array().into_iter().flatten() {
                        println!("  before Publish: {}", p.as_str().unwrap_or(""));
                    }
                    println!("  other saves: {}", c["other_saves_words"].as_str().unwrap_or(""));
                    println!("  after Publish: {}", c["after_words"].as_str().unwrap_or(""));
                }
            }
            if let Some(p) = &publishing {
                println!("{}{}", p["words"].as_str().unwrap_or(""), p["stopped"].as_str().map(|s| format!(" · {}", s)).unwrap_or_default());
            }
            return Ok(());
        }
        SpaceCmd::Publish { by: who_by, .. } => {
            let by = format!("{} via CLI", crate::trust::who_said(who_by));
            // the command line is the folder's owner: every space is theirs to publish in
            let look = structure::card::said_at_publish(&ws, &draft);
            structure::publish::start(&ws, &draft, &by, &cfg_for, &|_: &str| true).map(|p| format!("Published {}'s branch in {}: every agent reads it now{}", p.person, structure::count(p.steps.len(), "step"), look))
        }
        _ => unreachable!(),
    };
    let said = said.map_err(|e| anyhow::anyhow!(e))?;
    if json_out {
        print_json(&json!({ "ok": true, "said": said }));
    } else {
        println!("{}", said);
    }
    Ok(())
}

/// `lorefile workspace make <to> --from <one space>` (access per space, Part 11, experimental).
fn workspace_make(to: &Path, from: &Path, json_out: bool) -> Result<()> {
    let made = crate::workspace::make(to, from).map_err(|e| anyhow::anyhow!(e))?;
    if json_out {
        print_json(&json!({ "workspace": to.display().to_string(), "space": made.id, "copied": made.copied }));
        return Ok(());
    }
    println!("Made the workspace {}, with {} as its first space ({} files copied and checked).", to.display(), made.id, made.copied);
    println!("The login token, the team, every named token and every connection came with it: everybody signs in and connects as before, and /s/{}/ is the same address.", made.id);
    println!();
    println!("Serve it from now on:  lorefile serve --dir {}", to.display());
    println!("{} is left as it was: delete it when you are happy.", from.display());
    Ok(())
}

/// What a direct token with no list of spaces may do, said where one is made.
const DIRECT_IS_OWNER: &str = "It acts as the workspace's owner: on a server with --allow-edit it makes spaces, marks them internal, and is told who opens each. Give it --space to keep it to some.";

/// `lorefile token add | list | mark | replace | revoke` (#43, experimental).
fn token_cmd(op: &TokenCmd, dir: &Path, json_out: bool) -> Result<()> {
    if let Some(s) = tokens::why_new(dir) {
        eprintln!("note  {}", s);
    }
    match op {
        TokenCmd::Add { customer: Some(space), name, tools, .. } => {
            // a customer key (customer keys, Part 3.1): its limits are fixed; --tools only narrows the ten read tools
            let asked: Vec<String> = tools.as_ref().map(|t| t.names()).unwrap_or_default();
            let token = tokens::add_customer(dir, name, space, &asked, Some("the owner")).map_err(|e| anyhow::anyhow!(e.to_string()))?;
            let row = tokens::list(dir).ok().and_then(|l| l.into_iter().find(|t| &t.name == name));
            let id = row.as_ref().and_then(|r| r.spaces.as_ref()).and_then(|s| s.first().cloned()).unwrap_or_default();
            crate::keys::told(dir, "the owner via CLI", name, &id, true);
            let sees = crate::keys::preview(dir, &id, &asked, Some(name), Some("the owner"), crate::keys::Asker::Owner).unwrap_or_else(|e| json!({ "error": e }));
            if json_out {
                print_json(&json!({ "name": name, "token": token, "kind": "customer", "space": id, "tools": sees["reads"]["tools"], "sees": sees, "warnings": sees["warnings"] }));
                return Ok(());
            }
            println!("Made the customer key {}: it reads {} only · read only · no private definitions · answers that never name Lorefile", name, id);
            println!();
            println!("  {}", token);
            println!();
            println!("Shown once: Lorefile keeps only its hash, in {}.", tokens::file_of(dir).display());
            println!("Your own server keeps it, and sends it to this server's /mcp as  Authorization: Bearer {}…", tokens::PREFIX);
            println!();
            for l in sees["lines"].as_array().into_iter().flatten().filter_map(|l| l.as_str()) {
                println!("{}", l);
            }
        }
        TokenCmd::Add { makes_keys: true, name, space, .. } => {
            let token = tokens::add_key_maker(dir, name, space).map_err(|e| anyhow::anyhow!(e.to_string()))?;
            let spaces = tokens::list(dir).ok().and_then(|l| l.into_iter().find(|t| &t.name == name)).and_then(|t| t.spaces);
            crate::keys::told_maker(dir, "the owner via CLI", name, spaces.as_deref(), true);
            if json_out {
                print_json(&json!({ "name": name, "token": token, "kind": "makes_keys", "spaces": spaces }));
                return Ok(());
            }
            println!("Made the key-making key {}", name);
            println!();
            println!("  {}", token);
            println!();
            println!("Shown once: Lorefile keeps only its hash, in {}.", tokens::file_of(dir).display());
            println!("Note: this key can make, list, show and revoke customer keys, for {}.", spaces.map(|s| s.join(", ")).unwrap_or_else(|| "every space that isn't internal".into()));
            println!("      It can't read any space itself. Send it to /api/keys as  Authorization: Bearer {}…", tokens::PREFIX);
        }
        TokenCmd::Preview { name } => {
            let row = tokens::list(dir).map_err(|e| anyhow::anyhow!(e))?.into_iter().find(|t| &t.name == name && t.kind == Some("customer")).ok_or_else(|| anyhow::anyhow!("no customer key named {}. lorefile token list shows them.", name))?;
            let space = row.spaces.as_ref().and_then(|s| s.first().cloned()).unwrap_or_default();
            let tools: Vec<String> = row.tools.as_deref().map(|t| t.split(',').map(str::to_string).collect()).unwrap_or_default();
            let sees = crate::keys::preview(dir, &space, &tools, Some(name), row.made_by.as_deref(), crate::keys::Asker::Owner).map_err(|e| anyhow::anyhow!(e))?;
            if json_out {
                print_json(&sees);
                return Ok(());
            }
            for l in sees["lines"].as_array().into_iter().flatten().filter_map(|l| l.as_str()) {
                println!("{}", l);
            }
        }
        TokenCmd::Add { name, level, acts_as, private, tools, space, app, mcp, .. } if app.given() || !mcp.is_empty() => {
            return app_key_cmd(dir, name, *level, *private, acts_as.as_deref(), tools.as_ref(), space, app, mcp, json_out);
        }
        TokenCmd::Mark { name, app } => return mark_cmd(dir, name, app, json_out),
        TokenCmd::Replace { name, at_once, ends } => return replace_cmd(dir, name, *at_once, ends.as_deref(), json_out),
        TokenCmd::Add { name, level, acts_as, private, tools, space, .. } => {
            let token = tokens::add_in(dir, name, *level, *private, acts_as.as_deref(), tools.as_ref(), space).map_err(|e| anyhow::anyhow!(e.to_string()))?;
            // the spaces as the file keeps them: each resolved to the folder's id
            let spaces = tokens::list(dir).ok().and_then(|l| l.into_iter().find(|t| &t.name == name)).and_then(|t| t.spaces);
            if json_out {
                print_json(&json!({ "name": name, "token": token, "level": level.word(), "private": private, "acts_as": acts_as, "tools": tools.as_ref().map(|t| t.flag()), "spaces": spaces }));
                return Ok(());
            }
            let who = acts_as.as_ref().map(|a| format!("acts as {}", a)).unwrap_or_else(|| "acts as no caller".into());
            let set = tools.as_ref().map(|t| format!(" · tools: {}", t.words())).unwrap_or_default();
            let every = spaces.is_none();
            let reach = spaces.map(|s| format!(" · spaces: {}", s.join(", "))).unwrap_or_default();
            println!("Made the token {}: {} · {} · private definitions {}{}{}", name, level.words(), who, if *private { "on" } else { "off" }, set, reach);
            println!();
            println!("  {}", token);
            println!();
            println!("Shown once: Lorefile keeps only its hash, in {}.", tokens::file_of(dir).display());
            println!("Send it to the server's /mcp as  Authorization: Bearer {}…", tokens::PREFIX);
            // said where it is made (0.4.38 reviews): the AI behind it is told what only the owner is
            if *level == tokens::Level::Direct && every {
                println!("{}", DIRECT_IS_OWNER);
            }
            println!("A server already running on this folder takes it from its next request.");
        }
        TokenCmd::List => {
            let list = tokens::list(dir).map_err(|e| anyhow::anyhow!(e))?;
            if json_out {
                print_json(&json!({ "tokens": list }));
                return Ok(());
            }
            if list.is_empty() {
                println!("No named tokens. Make one: lorefile token add <name> --level read");
                return Ok(());
            }
            let mut rows = vec![["Name".to_string(), "Level".into(), "Private".into(), "Acts as".into(), "Tools".into(), "Spaces".into(), "Made".into(), "Last used".into()]];
            for t in &list {
                // a space of its list the folder no longer holds is marked; the token keeps the others (#78)
                let spaces = t.spaces.as_ref().map(|s| s.iter().map(|x| if t.gone.contains(x) { format!("{} (gone)", x) } else { x.clone() }).collect::<Vec<_>>().join(", ")).unwrap_or_else(|| "all".into());
                rows.push([
                    match t.kind {
                        Some("customer") => format!("{} (customer key)", t.name),
                        Some("makes_keys") => format!("{} (makes keys)", t.name),
                        _ => match (&t.person, t.production) {
                            (Some(p), _) => format!("{} (for {})", t.name, p),
                            (None, Some(p)) => format!("{} (app key, {}, {})", t.name, if p { "production" } else { "not production" }, if t.ended { "ended".into() } else { t.ends.as_deref().map(|e| format!("ends {}", token_day(Some(e), false))).unwrap_or_else(|| "no end".into()) }),
                            (None, None) => t.name.clone(),
                        },
                    },
                    t.level.words().to_string(),
                    if t.private { "on" } else { "off" }.to_string(),
                    t.acts_as.clone().unwrap_or_else(|| "-".into()),
                    t.tools.clone().unwrap_or_else(|| "-".into()),
                    spaces,
                    token_day(Some(&t.created), false),
                    token_day(t.last_used.as_deref(), true),
                ]);
            }
            let widths: Vec<usize> = (0..8).map(|i| rows.iter().map(|r| r[i].chars().count()).max().unwrap_or(0)).collect();
            for r in &rows {
                let line: Vec<String> = r.iter().enumerate().map(|(i, c)| format!("{:<w$}", c, w = widths[i])).collect();
                println!("{}", line.join("  ").trim_end());
            }
            // said here too, as where one is made: a token of an older version carries it as well
            let owners: Vec<&str> = list.iter().filter(|t| t.level == tokens::Level::Direct && t.spaces.is_none() && t.person.is_none() && t.kind.is_none()).map(|t| t.name.as_str()).collect();
            if !owners.is_empty() {
                println!("\n{}: {}", owners.join(", "), DIRECT_IS_OWNER);
            }
        }
        TokenCmd::Revoke { name } => {
            #[cfg(feature = "team-tools")]
            let id = crate::team_tools::keys::all(dir).into_iter().find(|r| &r.name == name).map(|r| r.id);
            // a customer key or a key-making key revoked here is a line in the team's log and an event, as one made here is
            let gone = tokens::revoke_said(dir, name).map_err(|e| anyhow::anyhow!(e.to_string()))?;
            crate::keys::told_gone(dir, "the owner via CLI", name, &gone);
            // what it could use of the team's other tools is nobody's now
            #[cfg(feature = "team-tools")]
            if let Some(id) = id {
                crate::team_tools::keys::forget(dir, "the owner via CLI", name, |to| matches!(to, crate::team_tools::access::To::Key(k) if *k == id));
            }
            if json_out {
                print_json(&json!({ "revoked": name }));
            } else {
                println!("Revoked {}. A running server refuses it from its next request.", name);
            }
        }
    }
    Ok(())
}

impl AppKeyArgs {
    fn given(&self) -> bool {
        self.production || self.not_production || self.about.is_some() || self.holder.is_some() || self.ends.is_some()
    }

    /// What the key is for, the owner's word on it read whole before anything is made.
    #[cfg(feature = "team-tools")]
    fn read(&self, dir: &Path) -> Result<tokens::AppKey> {
        if !self.production && !self.not_production {
            bail!("say whether this key is for production: --production, or --not-production. It stays so for good");
        }
        let holder = match self.holder.as_deref().map(str::trim) {
            None => None,
            Some(n) => Some(crate::team::Live::open(dir).named(n).ok_or_else(|| anyhow::anyhow!("nobody named {} is on the team. Add them first (lorefile team add), or leave --holder out: then it is the owner", n))?),
        };
        let ends = tokens::ends_in(self.ends.as_deref().unwrap_or("90d")).map_err(|e| anyhow::anyhow!("--ends: {}", e))?;
        Ok(tokens::AppKey { about: self.about.clone(), production: self.production, holder, ends })
    }
}

/// `lorefile serve --team-tools`, refused before anything is written when it can't be.
#[cfg(feature = "team-tools")]
fn team_tools_ready(no_auth: bool) -> Result<()> {
    if no_auth {
        bail!("{}", crate::team_tools::NEEDS_SIGN_IN);
    }
    Ok(())
}

#[cfg(not(feature = "team-tools"))]
fn team_tools_ready(_no_auth: bool) -> Result<()> {
    bail!("{}", NO_TEAM_TOOLS);
}

#[cfg(not(feature = "team-tools"))]
const NO_TEAM_TOOLS: &str = "this build has no team tools. A build with the `team-tools` Cargo feature has them, as every release does";

/// Whose change it is, in the team tools' log.
#[cfg(feature = "team-tools")]
const OWNER_BY_CLI: &str = "the owner via CLI";

/// `lorefile token add <name> --not-production … --mcp acme-mongodb-qa=only:find`: an app key, and what it may use.
#[cfg(feature = "team-tools")]
#[allow(clippy::too_many_arguments)] // `token add`'s own flags, one each
fn app_key_cmd(dir: &Path, name: &str, level: tokens::Level, private: bool, acts_as: Option<&str>, tools: Option<&mcp::ToolSet>, spaces: &[String], app: &AppKeyArgs, mcp: &[String], json_out: bool) -> Result<()> {
    use crate::team_tools::{access::Gives, keys};
    let is = app.read(dir)?;
    let uses = mcp
        .iter()
        .map(|m| {
            let (mcp, gives) = m.split_once('=').ok_or_else(|| anyhow::anyhow!("--mcp takes an MCP and what of it, like acme-mongodb-qa=only:find, not `{}`", m))?;
            Ok((mcp.trim().to_string(), Gives::typed(gives).map_err(|e| anyhow::anyhow!("--mcp {}: {}", m, e))?))
        })
        .collect::<Result<Vec<_>>>()?;
    let new = keys::NewKey { name, level, private, acts_as, tools, spaces, is: &is, uses: &uses };
    let token = keys::at_rest(dir, |t| keys::make(t, dir, &keys::here, OWNER_BY_CLI, &new)).map_err(|(_, e)| anyhow::anyhow!(e))?;
    let row = tokens::list(dir).ok().and_then(|l| l.into_iter().find(|t| t.name == name));
    let spaces = row.as_ref().and_then(|t| t.spaces.clone());
    if json_out {
        let mut j = json!(row);
        j["token"] = json!(token);
        j["mcp"] = uses.iter().map(|(m, g)| (m.clone(), g.json())).collect::<serde_json::Map<_, _>>().into();
        print_json(&j);
        return Ok(());
    }
    println!("Made the app key {}: {} · {} · reads {}", name, keys::words(&is), level.words(), spaces.map(|s| s.join(", ")).unwrap_or_else(|| "every space".into()));
    for (m, g) in &uses {
        println!("  On {}: {}", m, match g { Gives::Only(names) => names.join(", "), _ => "every tool that only reads, but for those that take an address".into() });
    }
    println!();
    println!("  {}", token);
    println!();
    println!("Shown once: Lorefile keeps only its hash, in {}.", tokens::file_of(dir).display());
    println!("The program sends it to the server's /mcp as  Authorization: Bearer {}…", tokens::PREFIX);
    println!("A server already running on this folder takes it from its next request.");
    Ok(())
}

#[cfg(feature = "team-tools")]
fn mark_cmd(dir: &Path, name: &str, app: &AppKeyArgs, json_out: bool) -> Result<()> {
    use crate::team_tools::keys;
    let is = app.read(dir)?;
    keys::at_rest(dir, |t| keys::say(t, dir, &keys::here, OWNER_BY_CLI, name, &is)).map_err(|(_, e)| anyhow::anyhow!(e))?;
    if json_out {
        print_json(&json!(tokens::list(dir).ok().and_then(|l| l.into_iter().find(|t| t.name == name))));
    } else {
        println!("{} is an app key now: {}. It uses none of the team's other tools until the owner gives it some.", name, keys::words(&is));
    }
    Ok(())
}

#[cfg(feature = "team-tools")]
fn replace_cmd(dir: &Path, name: &str, at_once: bool, ends: Option<&str>, json_out: bool) -> Result<()> {
    use crate::team_tools::keys;
    let ends = ends.map(tokens::ends_in).transpose().map_err(|e| anyhow::anyhow!("--ends: {}", e))?;
    let older = keys::before(dir, name);
    let token = keys::at_rest(dir, |t| keys::replace(t, dir, &keys::here, OWNER_BY_CLI, name, at_once, ends)).map_err(|(_, e)| anyhow::anyhow!(e))?;
    if json_out {
        let mut j = json!(tokens::list(dir).ok().and_then(|l| l.into_iter().find(|t| t.name == name)));
        j["token"] = json!(token);
        print_json(&j);
        return Ok(());
    }
    println!("A new secret for {}. The old one {}.", name, if at_once { "stopped now" } else { "stops in 7 days" });
    if let Some(until) = older {
        println!("The one from before that, which still worked until {}, stopped now too.", token_day(Some(&until), false));
    }
    println!();
    println!("  {}", token);
    println!();
    println!("Shown once: Lorefile keeps only its hash, in {}.", tokens::file_of(dir).display());
    Ok(())
}

#[cfg(not(feature = "team-tools"))]
#[allow(clippy::too_many_arguments)] // as the one that makes it
fn app_key_cmd(_: &Path, _: &str, _: tokens::Level, _: bool, _: Option<&str>, _: Option<&mcp::ToolSet>, _: &[String], _: &AppKeyArgs, _: &[String], _: bool) -> Result<()> {
    bail!("{}", NO_TEAM_TOOLS);
}

#[cfg(not(feature = "team-tools"))]
fn mark_cmd(_: &Path, _: &str, _: &AppKeyArgs, _: bool) -> Result<()> {
    bail!("{}", NO_TEAM_TOOLS);
}

#[cfg(not(feature = "team-tools"))]
fn replace_cmd(_: &Path, _: &str, _: bool, _: Option<&str>, _: bool) -> Result<()> {
    bail!("{}", NO_TEAM_TOOLS);
}

/// `lorefile mcp --as`: a caller's name, as "Acts as" takes it (#42). Empty is refused here: a
/// launch that binds no caller leaves the flag out.
fn caller_arg(text: &str) -> Result<String, String> {
    approvals::acts_as_flag(text)?.ok_or_else(|| "--as needs a name, like support-agent".to_string())
}

/// `--events-log` and `--events-webhook` (#74): the host's events as one callback, with the
/// start-up line's words. The webhook needs the `webhook` Cargo feature: without it the flag is
/// refused, so this program calls nothing on the network by itself.
fn host_events(root: &Path, log: Option<PathBuf>, private: bool, webhook: Option<String>, webhook_file: Option<PathBuf>, secret: Option<PathBuf>) -> Result<Option<(crate::events::Hook, String)>> {
    let mut sinks = Vec::new();
    let mut said = Vec::new();
    if let Some(path) = log {
        if let Some(why) = crate::events::log_path_refusal(root, &path) {
            anyhow::bail!(why);
        }
        sinks.push(crate::events::jsonl(path.clone()).map_err(|e| anyhow::anyhow!(e))?);
        said.push(format!("appended to {} (--events-log)", path.display()));
    }
    let webhook = match (webhook, webhook_file) {
        (Some(url), _) => Some(url),
        (None, Some(file)) => Some(read_webhook_file(&file)?),
        (None, None) => None,
    };
    match (webhook, secret) {
        (Some(url), secret) => {
            let (sink, words) = webhook_sink(&url, secret.as_deref())?;
            said.push(words);
            sinks.push(sink);
        }
        (None, Some(_)) => anyhow::bail!("--events-secret-file signs the webhook's posts: give --events-webhook or --events-webhook-file too"),
        (None, None) => {}
    }
    if private && !sinks.is_empty() {
        said.push("with private definitions' names and words (--events-private)".into());
    }
    Ok(crate::events::fan_out(sinks).map(|sink| (crate::events::Hook { sink, private }, said.join("; "))))
}

/// The webhook's address from its file (`--events-webhook-file`): its first line, read once.
/// Refused when anyone but this user may write it (someone could point the events elsewhere).
fn read_webhook_file(path: &Path) -> Result<String> {
    crate::events::file_others_may_write(path).map_err(|e| anyhow::anyhow!("--events-webhook-file {}: {}", path.display(), e))?;
    let text = std::fs::read_to_string(path).map_err(|e| anyhow::anyhow!("--events-webhook-file {}: {}", path.display(), e))?;
    let url = text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("").to_string();
    if url.is_empty() {
        bail!("--events-webhook-file {} is empty: put the webhook's address in it", path.display());
    }
    Ok(url)
}

#[cfg(feature = "webhook")]
fn webhook_sink(url: &str, secret: Option<&Path>) -> Result<(crate::events::Sink, String)> {
    crate::webhook::start(url, secret).map_err(|e| anyhow::anyhow!(e))
}

#[cfg(not(feature = "webhook"))]
fn webhook_sink(_url: &str, _secret: Option<&Path>) -> Result<(crate::events::Sink, String)> {
    anyhow::bail!("--events-webhook needs a Lorefile built with the `webhook` Cargo feature (cargo install lorefile --features webhook): this build calls nothing on the network by itself. --events-log writes the same events to a file")
}

fn edit_config(allow: bool, commit: bool, no_commit: bool) -> EditConfig {
    let policy = if no_commit {
        edit::CommitPolicy::Never
    } else if commit {
        edit::CommitPolicy::Always
    } else {
        edit::CommitPolicy::Auto
    };
    EditConfig { allow, commit: false, policy, git_silent: false, own: false, reviewed: false }
}

fn init(target: &Path) -> Result<()> {
    if target.join("ontology.yaml").exists() {
        bail!("{} already has an ontology.yaml", target.display());
    }
    spaces::write_starter(target)?;
    for (rel, _) in spaces::STARTER {
        eprintln!("wrote {}", target.join(rel).display());
    }
    let history = edit::init_space(target, target, "person via CLI");
    match history.as_str() {
        "on" => eprintln!("history on: a git repository with one commit, \"Start the space\""),
        "off (inside another repository)" => eprintln!("history: the folder is inside another git repository, so commit it with the rest of that project"),
        other => eprintln!("history {}", other),
    }
    eprintln!("\nNext: lorefile validate --dir {}\n      lorefile serve --dir {} --allow-edit", target.display(), target.display());
    Ok(())
}

/// `lorefile init <folder> --template saas,services` (experimental): a space from business templates,
/// its name the folder's. An unknown template is refused with the list, and nothing is written.
fn init_from_templates(target: &Path, spec: &str) -> Result<()> {
    if target.join("ontology.yaml").exists() || target.join("ontology.yml").exists() {
        bail!("{} already has an ontology.yaml", target.display());
    }
    let names = templates::parse_text(spec).map_err(|e| anyhow::anyhow!(e))?;
    let b = templates::assemble(&names).map_err(|e| anyhow::anyhow!(e))?;
    let title = target.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "space".into());
    let id = match spaces::slug(&title) {
        s if s.chars().next().is_some_and(|c| c.is_ascii_alphabetic()) => s,
        _ => "space".to_string(),
    };
    for rel in b.write(target, &id, &title)? {
        eprintln!("wrote {}", target.join(rel).display());
    }
    let c = b.counts();
    eprintln!("\nstarted from {}: {} entities, {} guardrails, {} words, {} questions waiting in Needs you. No rows: rename and delete freely.", b.started_from().join(", "), c.entities, c.guardrails, c.words, c.questions);
    if !b.suggested_packs().is_empty() {
        eprintln!("suggested packs (not added): {}", b.suggested_packs().join(", "));
    }
    for n in b.notes() {
        eprintln!("{}", n);
    }
    let history = edit::init_space(target, target, "person via CLI");
    match history.as_str() {
        "on" => eprintln!("history on: a git repository with one commit, \"Start the space\""),
        "off (inside another repository)" => eprintln!("history: the folder is inside another git repository, so commit it with the rest of that project"),
        other => eprintln!("history {}", other),
    }
    eprintln!("\nNext: lorefile validate --dir {}\n      lorefile serve --dir {} --allow-edit", target.display(), target.display());
    Ok(())
}

/// `lorefile templates` (experimental): each template with what it starts a space with.
fn templates_cmd(as_json: bool) -> Result<()> {
    let list = templates::list_json();
    if as_json {
        print_json(&list);
        return Ok(());
    }
    for t in list["templates"].as_array().into_iter().flatten() {
        let c = &t["counts"];
        println!("{:<10} {}: {}", t["name"].as_str().unwrap_or(""), t["title"].as_str().unwrap_or(""), t["summary"].as_str().unwrap_or(""));
        println!("           {} entities · {} guardrails · {} words · {} questions · suggested packs: {}", c["entities"], c["guardrails"], c["words"], c["questions"], t["suggested_packs"].as_array().into_iter().flatten().filter_map(|p| p.as_str()).collect::<Vec<_>>().join(", "));
        for (other, said) in t["with"].as_object().into_iter().flatten() {
            println!("           with {}: {}", other, said.as_str().unwrap_or(""));
        }
    }
    println!("\nPick one or more: lorefile init <folder> --template saas,services. Core (Customer, Person, Offer) and shared parts are written once.");
    Ok(())
}

/// Both ends a person types and reads on are a terminal: agents and scripts never are.
fn interactive() -> bool {
    use std::io::IsTerminal;
    std::io::stdin().is_terminal() && std::io::stdout().is_terminal()
}

/// A space is here: this folder or `./ontology` is one, or a sub-folder of it or of `./spaces` is.
fn space_here() -> bool {
    let has = |p: &Path| p.join("ontology.yaml").is_file() || p.join("ontology.yml").is_file();
    let below = |p: &Path| {
        std::fs::read_dir(p)
            .map(|rd| rd.filter_map(|e| e.ok()).any(|e| !e.file_name().to_string_lossy().starts_with('.') && e.path().is_dir() && has(&e.path())))
            .unwrap_or(false)
    };
    has(Path::new(".")) || has(Path::new("ontology")) || below(Path::new(".")) || below(Path::new("spaces"))
}

/// The port the first run serves on: 7070. A debug build takes `LOREFILE_TEST_PORT`, so a test
/// can drive the first run without touching 7070.
fn first_run_port() -> u16 {
    #[cfg(debug_assertions)]
    if let Some(p) = std::env::var("LOREFILE_TEST_PORT").ok().and_then(|v| v.parse().ok()) {
        return p;
    }
    7070
}

/// The first run: ask what to start with, make it under `./spaces`, then serve that folder with
/// edit mode on and print the link that opens what was picked.
fn first_run() -> Result<()> {
    let lock = examples::catalogue();
    let mut list: Vec<(String, String)> = spaces::builtin_examples()
        .into_iter()
        .map(|(name, n)| {
            let count = n.map(|n| format!("{:>6} entities", examples::thousands(n as u64))).unwrap_or_else(|| " ".repeat(15));
            (name, format!("{}   built in", count))
        })
        .collect();
    for e in lock.offered() {
        list.push((e.id.clone(), format!("{:>6} entities   download · {}", examples::thousands(e.entities), e.size_words())));
    }
    let stdin = std::io::stdin();
    let Some(choice) = examples::ask(&mut stdin.lock(), &mut std::io::stdout(), &list) else {
        eprintln!("Nothing was made. `lorefile --help` lists the commands.");
        return Ok(());
    };
    let root = PathBuf::from("spaces");
    std::fs::create_dir_all(&root)?;
    let open = match choice {
        examples::Choice::Blank | examples::Choice::Starter => {
            let from = if choice == examples::Choice::Blank { "blank" } else { "starter" };
            // named after the folder it runs in, as a project usually is
            let here = std::env::current_dir().ok().and_then(|d| d.file_name().map(|n| n.to_string_lossy().to_string())).unwrap_or_default();
            let name = if spaces::slug(&here).starts_with(|c: char| c.is_ascii_alphabetic()) && spaces::slug(&here) != "spaces" { here } else { "my-space".to_string() };
            let mut reg = Registry::discover(&root, false, false)?;
            let made = reg.plan_space(&name, from).and_then(|plan| plan.make()).map_err(|e| anyhow::anyhow!(e))?;
            eprintln!("Made the space spaces/{} ({}).", made.id, made.history.as_deref().map(|h| format!("history {}", h)).unwrap_or_default());
            format!("/s/{}/", made.id)
        }
        examples::Choice::Example(id) => {
            if let Some(entry) = lock.find(&id) {
                add_example(entry, None, &root, false)?;
            }
            format!("/s/%40{}/", id)
        }
    };
    eprintln!("Next time: lorefile serve --dir spaces --allow-edit");
    let reg = Registry::discover(&root, true, true)?;
    let login = serve::resolve_login(&reg.root, None, None, false)?;
    serve::run(serve::Setup::new(reg, edit_config(true, false, false), login), "127.0.0.1", first_run_port(), Some(open), None)
}

/// `lorefile examples`: list, add, remove.
fn examples_cmd(op: &ExamplesCmd, root: &Path, as_json: bool) -> Result<()> {
    let lock = examples::catalogue();
    let here = examples::examples_dir(root);
    match op {
        ExamplesCmd::List => {
            let built = spaces::builtin_examples();
            let added = examples::downloaded(lock, &here);
            let available: Vec<&examples::Entry> = lock.offered().filter(|e| !added.iter().any(|(a, _, _)| a.id == e.id)).collect();
            if as_json {
                print_json(&json!({
                    "built_in": built.iter().map(|(n, c)| json!({ "id": format!("@{}", n), "entities": c })).collect::<Vec<_>>(),
                    "downloaded": added.iter().map(|(e, d, _)| json!({ "id": format!("@{}", e.id), "title": e.title, "entities": e.entities, "dir": d })).collect::<Vec<_>>(),
                    "available": available.iter().map(|e| json!({ "id": e.id, "title": e.title, "description": e.description, "entities": e.entities, "bytes": e.bytes, "file": e.file() })).collect::<Vec<_>>(),
                    "cache": examples::cache_dir(),
                }));
                return Ok(());
            }
            println!("Built in (inside this binary, no network needed):");
            for (n, c) in &built {
                let count = c.map(|c| format!("{:>6} entities", examples::thousands(c as u64))).unwrap_or_default();
                println!("  @{:<20}{}", n, count);
            }
            if !added.is_empty() {
                println!("Added to {}:", here.display());
                for (e, _, _) in &added {
                    println!("  @{:<20}{:>6} entities   {}", e.id, examples::thousands(e.entities), e.title);
                }
            }
            if lock.offered().next().is_none() {
                println!("No large examples to download for Lorefile {} yet.", env!("CARGO_PKG_VERSION"));
            } else if available.is_empty() {
                println!("Every large example on the list is added here.");
            } else {
                println!("To download (nothing is fetched until you ask for one by name):");
                for e in &available {
                    println!("  {:<21}{:>6} entities   {:<9} lorefile examples add {}", e.id, examples::thousands(e.entities), e.size_words(), e.id);
                    println!("  {:<21}{}", "", e.title);
                }
            }
            Ok(())
        }
        ExamplesCmd::Add { what, copy_to } => {
            let looks_like_file = what.contains('/') || what.contains('\\') || what.ends_with(".gz") || what.ends_with(".tgz") || Path::new(what).is_file();
            if looks_like_file {
                let file = Path::new(what);
                let (entry, sha) = examples::entry_for_file(lock, file).map_err(|e| anyhow::anyhow!(e))?;
                eprintln!("{} is {} … checked", file.display(), entry.id);
                return place_example(entry, &sha, file, copy_to.as_deref(), root, true);
            }
            let id = what.trim().trim_start_matches('@');
            if let Some(entry) = lock.find(id) {
                return add_example(entry, copy_to.as_deref(), root, true);
            }
            if spaces::builtin_names().iter().any(|(n, _)| n == id) {
                let Some(target) = copy_to else {
                    bail!("@{} is inside the binary already: every server lists it (lorefile serve, then pick it). To change it, add --copy-to <folder>", id);
                };
                spaces::write_builtin(id, target)?;
                return own_copy(target, id);
            }
            bail!("no example called {}. `lorefile examples` lists them", id)
        }
        ExamplesCmd::Remove { id } => {
            spaces::own_path(root, "examples")?;
            let gone = examples::remove(&here, id).map_err(|e| anyhow::anyhow!(e))?;
            eprintln!("Removed {} (the download stays in {} for other folders).", gone.display(), examples::cache_dir().display());
            Ok(())
        }
    }
}

/// Fetch an entry (or take the cached copy), checked, then add it here or copy it. `hints`: say
/// how to open and copy it (not when the first run is about to serve it).
fn add_example(entry: &examples::Entry, copy_to: Option<&Path>, root: &Path, hints: bool) -> Result<()> {
    if let Some(why) = entry.not_offered() {
        bail!("{}", why);
    }
    let mut first = true;
    let archive = examples::fetch(entry, &examples::cache_dir(), &mut |step| {
        use std::io::Write;
        if first { eprint!("{}", step) } else { eprint!(" {}", step) }
        first = false;
        let _ = std::io::stderr().flush();
    });
    let archive = match archive {
        Ok(a) => a,
        Err(e) => {
            if !first {
                eprintln!();
            }
            bail!("{}", e.message)
        }
    };
    let sha = entry.sha256.clone().unwrap_or_default();
    place_example(entry, &sha, &archive, copy_to, root, hints)
}

/// Unpack a checked archive: as the read-only `@<id>` in this folder, or as a space of one's own.
fn place_example(entry: &examples::Entry, sha: &str, archive: &Path, copy_to: Option<&Path>, root: &Path, hints: bool) -> Result<()> {
    if let Some(target) = copy_to {
        examples::copy_to(entry, archive, target).map_err(|e| anyhow::anyhow!(e))?;
        eprintln!(" … unpacked.");
        return own_copy(target, &entry.id);
    }
    // `<root>/.lorefile`, made with the line that hides it from git, then `examples/` inside it
    let dir = spaces::own_path(root, "examples")?;
    let added = examples::install(entry, sha, archive, &dir).map_err(|e| anyhow::anyhow!(e))?;
    let (what, folder) = match &added {
        examples::Added::New(p) => ("unpacked", p),
        examples::Added::Already(p) => ("already added here", p),
    };
    eprintln!(" … {}.", what);
    let areas = entry.areas.map(|a| format!(" in {} areas", a)).unwrap_or_default();
    eprintln!("@{} · {} · {} entities{} · read-only", entry.id, entry.title, examples::thousands(entry.entities), areas);
    eprintln!("Folder  {}", folder.display());
    if hints {
        eprintln!("See it  lorefile serve --dir {}   then open http://127.0.0.1:7070/s/@{}/", root.display(), entry.id);
        eprintln!("Change it in a space of your own: lorefile examples add {} --copy-to {}", entry.id, root.join(format!("my-{}", entry.id)).display());
    }
    Ok(())
}

/// A copy of an example is a new place: its manifest takes the folder's name, nobody has stood
/// behind its definitions there (trust.yaml stays behind, as the page's copy does), and its
/// history starts with it.
fn own_copy(target: &Path, from: &str) -> Result<()> {
    let id = target.file_name().map(|n| spaces::slug(&n.to_string_lossy())).filter(|s| !s.is_empty()).unwrap_or_else(|| from.to_string());
    spaces::rename_manifest(target, &id, &id)?;
    let _ = std::fs::remove_file(target.join(trust::FILE));
    let _ = std::fs::remove_file(target.join("trust.yml"));
    let history = edit::init_space(target, target.parent().unwrap_or(Path::new(".")), "person via CLI");
    eprintln!("Copied {} into {} (a space of your own; history {})", from, target.display(), history);
    eprintln!("Next: lorefile serve --dir {} --allow-edit", target.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new(".")).display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every argument names only others that its own command has: one that doesn't stops a debug build where the command is
    /// used (`token mark`, before 0.4.39 was out).
    #[test]
    fn every_command_fits_together() {
        Cli::command().debug_assert();
    }

    /// #54, the second review's item 6: `--token-stdin` reads a token from a pipe only. A terminal
    /// is refused before anything is read (it would show the token as it is typed), and the refusal
    /// never holds what was typed.
    #[test]
    fn a_token_is_read_from_a_pipe_never_from_a_terminal() {
        let e = read_token(&b"tok-typed-1234\n"[..], true).unwrap_err().to_string();
        assert!(e.contains("pipe it in") && !e.contains("tok-typed-1234"), "{}", e);
        assert_eq!(read_token(&b"  tok-piped-5678 \n"[..], false).unwrap(), "tok-piped-5678");
        assert!(read_token(&b"\n"[..], false).unwrap_err().to_string().contains("was empty"));
    }
}
