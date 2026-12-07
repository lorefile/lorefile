# Library: Markdown export and import without the `cli` feature (#59)

Status: build spec, written 2026-12-06 against main at a798749 (Lorefile 0.4.3, format 5). Covers issue #59 and its open question. Same lane as #58. Decisions are recommended defaults for the owner to confirm at the pre-tag reviews.

Examples are made up (a small online shop whose assistant app offers "Show my lore in Obsidian").

## Why

The Markdown view (`lorefile export --markdown --out <folder>`, `lorefile import --from-markdown <folder> --into <space>`) compiles only with the `cli` feature: `#[cfg(feature = "cli")] mod markdown;` (`src/lib.rs:142-143`), and `stability/api.txt` has nothing for it. An app that embeds the library and wants to keep a notes folder in step with a space has to ship the whole program (clap, tar, flate2) and start it as a second process, twice per edit.

Nothing in `src/markdown.rs` needs the program: the parser is hand-written (no pulldown-cmark), it uses `sha2`, `serde_yaml` and `serde_json`, all non-optional, and it calls `loader`, `ontology`, `patch`, `private`, `run`, `schema`, `sheets` and `site`, none behind `cli`. Only `src/cli.rs` calls it. The module's rules are already the ones the issue wants: without `include_private` a private definition is left out and a private name in prose reads `(private)`; a note the person edited is never overwritten (a `lorefile: hash:` of the normalised body in the front matter, `Found::unedited()`); an import is one proposal of kind `import`, on `imports/<id>` when the folder has its own history, refused above 100 changes (`MAX_CHANGES`) and for anything under `private/`.

Rules kept: rule 11 (the library writes a space's YAML only through the save gate; an import writes one proposal under `.lorefile/`, like `propose`); private: the Space's own view decides what the notes show; format 5 unchanged (notes are not the format); same verdicts.

## Before and after

```
Lore in your notes
  Folder: vault/Lore   19 notes   last written 2 min ago   [Write again]
  You edited 2 notes  ->  1 proposal waiting            [Review]
```

Before: the app bundles `lorefile`, runs `lorefile export --markdown --out vault/Lore` after each accepted change and `lorefile import --from-markdown vault/Lore --into shop --by Sam` after each edit, and parses the text.

After:

```rust
let report = space.export_markdown("vault/Lore", &MarkdownOptions::new())?;   // written, unchanged, kept, left_out
let queued = space.import_markdown("vault/Lore", &Import::by("Sam").app("assistant"))?;   // one proposal
```

With #58, `space.accept(&queued_waiting, &Decider::person("Sam").app("assistant"))` finishes it in the app.

## 1. The API (all `[experimental]`, no feature, in `src/api.rs`)

```rust
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct MarkdownOptions {}                 // nothing yet; here so options can be added without a breaking change
impl MarkdownOptions { pub fn new() -> Self; }

#[derive(Debug, Clone, Serialize)]
#[non_exhaustive]
pub struct Exported {
    pub written: Vec<PathBuf>,      // notes written or rewritten
    pub unchanged: usize,
    pub kept: Vec<PathBuf>,         // notes the person edited, left as they are
    pub left_out: usize,            // private definitions not written (this view hides them)
}

#[derive(Debug, Clone, Serialize)]
#[non_exhaustive]
pub struct MarkdownNote { pub path: PathBuf, pub text: String }   // relative path inside the notes folder

#[derive(Debug, Clone)]
pub struct Import { by: String, app: Option<String>, reason: Option<String> }   // private fields
impl Import { pub fn by(name: &str) -> Self; pub fn app(self, app: &str) -> Self; pub fn reason(self, why: &str) -> Self; }

impl Space {
    pub fn export_markdown(&self, dir: impl AsRef<Path>, opts: &MarkdownOptions) -> Result<Exported, Error>;
    pub fn markdown_notes(&self, opts: &MarkdownOptions) -> Result<Vec<MarkdownNote>, Error>;   // the notes as data, nothing written
    pub fn import_markdown(&self, dir: impl AsRef<Path>, who: &Import) -> Result<Queued, Error>;
}
```

- `export_markdown` is `cli::export_markdown` without clap: refuse a path that is a file or a folder inside the space (`Error::Invalid`), the view is the Space's (`include_private()` writes private definitions, plain `space` leaves them out and counts them in `left_out`), then `markdown::scan` and `markdown::export`. Never deletes, never writes through a symlink, writes through a temporary file and rename, as today.
- `markdown_notes` renders the same notes to strings (`markdown::ids` + `render`) for an app or a plugin that writes them itself; it reads the folder for nothing and writes nothing.
- `import_markdown` is `cli::import_markdown` without clap: `scan`, `read_notes`, `plan_changes` with the Space's view, the same refusals in the same words (`Error::Refused`: more than 100 changes; a change under `private/`; a note that still shows `(private)` where a name stood, not read; the same import already waiting → the existing `Queued`), then `bundle::queue(.., IMPORT, branch)` with `branch` true when the folder has its own history and `accept_edit(dir).commit`, as the CLI does. The proposal's `via` is "Sam via library (assistant)"; it is graded as a person's edits, as `--by` grades them on the CLI ("Sam via CLI").

## 2. Decisions

1. **Return the notes as data too?** (Issue question 1.) Chosen: yes, `markdown_notes`, one function that renders and writes nothing. Alternative: files only. Reason: the render already exists as strings before the write, and an Obsidian plugin or a web app cannot always write to a folder.
2. **Who an import is by.** Chosen: a new `Import::by(name)` for a person, with `app` and `reason`; not `Note`, which is for an agent's reasons (`Note::from_agent`) and gives "agent via library". Alternative: `Note::new(..).by(..)` as the issue sketches. Reason: trust grades a person's edits and an agent's proposals differently (`trust::Who::of` reads "agent" in `via`), and a notes import is a person's edits; the name check is `Decider`'s (`run::person_ok`: no agent's or stand-in's name).
3. **Feature.** Chosen: none; `mod markdown` leaves `cli`'s gate. Alternative: a `markdown` feature. Reason: it adds no dependency, and the library-alone build and docs.rs get it for free.
4. **Private.** Chosen: the Space's view decides, as for every other library function (library spec decision 19). `MarkdownOptions` has no `include_private`. Alternative: an option per call. Reason: one switch in one place.
5. **Level.** Experimental, as the two CLI flags are ("CLI flags: export --markdown, import --from-markdown, and the notes they write and read", STABILITY.md Experimental).

## 3. Tests

- `tests/library_alone.rs` (no default features, so it proves the module needs nothing of the program): export to a temp folder → 19 notes written, 0 kept; edit one note's body → import gives one `Queued` of kind import with one change; export again → that note is in `kept`, the rest `unchanged`; `markdown_notes` returns the same texts the export wrote; on a plain `space` a private definition is counted in `left_out` and its name reads `(private)` in another note; with `include_private()` it is written; an export to a folder inside the space is refused; 101 changes are refused in the CLI's words; the same import twice gives the same `Queued` id.
- `tests/library.rs`: the library's export of a space equals `lorefile export --markdown` byte for byte, and both imports queue the same proposal files (ignoring the `via`).
- `tests/markdown.rs` keeps running the binary untouched.
- `stability/api.txt` regenerated; `cargo build --lib --no-default-features` still compiles with the module in.

## 4. Docs

README "Your space as notes (Markdown)" (a "from Rust" paragraph), "Use it from Rust" table (three rows), STABILITY.md rule 11 (`import_markdown` beside `propose` and `learn_run` as the calls that write one proposal, plus: "on a folder with its own history it also opens `imports/<id>` and runs the folder's `reference-transaction` and `post-index-change` hooks, as `lorefile import` does" (none under #54's built-in); and "`export_markdown` writes Markdown files outside the space and never a YAML file") and the Experimental list, ARCHITECTURE.md §24, CHANGELOG.

## 5. Build steps (after #58 on the same branch)

1. Move `mod markdown` out of the `cli` gate; `cargo build --lib --no-default-features` and clippy green; expect `#[cfg_attr(not(feature = "cli"), allow(dead_code))]` for the CLI-only wording helpers, or move those into `cli.rs`.
2. `MarkdownOptions`, `Exported`, `MarkdownNote`, `Import`; `export_markdown`, `markdown_notes`, `import_markdown`; doc tests; `api.txt`.
3. Tests above. 4. Docs; then the lane's single PR for #58 and #59.

## 6. Watch out

1. `cli::import_markdown` has a `--report` path and prints; the library returns the counts on `Queued` (or a small `ImportReport` if `Queued` cannot carry them without changing its shape; `Queued` is stable, so add fields only).
2. `bundle::queue(.., branch = true)` opens `imports/<id>` and runs the folder's `reference-transaction` and `post-index-change` hooks; rule 11 already says a proposal on its own branch does. Say it again in `import_markdown`'s docs.
3. The export's `written`/`kept` paths are relative to the notes folder; never return absolute paths that could leak the vault's location into an app's logs.
4. `MarkdownOptions` is empty on purpose; the API guard needs it to be its own type with a `new()` so a field can be added in 0.4.x.
5. #70 (lane R) makes a folder of notes a read-only *data source* (`kind: markdown`); the export here must refuse a folder that a source of this space names ("that folder is a source of this space"), or an export would overwrite rows. Build the refusal here if #70 is on main first, else #70 adds it.

## 7. Out of scope

Watching the folder for changes (the app does that). Changing the note format. Accepting the import (that is #58).
