# Stability (Lorefile 0.4.x)

**The file format changes only when the first non-zero part of the version
changes**: 0.3 to 0.4, and later 1.0 to 2.0. That is the part semver calls
breaking, so npm `^0.3` and Cargo `0.3` never bring in a new format by
themselves. 0.3.x reads and writes format 4. 0.4.0 brings format 5, and every
0.4.x release keeps it frozen. A later 1.0 may keep format 5, and so may a
0.5 (a break in the Rust library waits for one, rule 11): the format changes
only at a first non-zero part, but need not change there. Nothing here
promises what 0.5 or 1.0 contains.

Three levels:

- **Stable**: not removed, not renamed, and its meaning does not change in
  any 0.4.x release. Things may be added beside it.
- **Experimental**: may change or go in any release. The CHANGELOG says
  when.
- **Internal**: not for building on. No notice is given.

## The rules

1. **The file format is format 5 in every 0.4.x release.** No 0.4.x release
   adds a key, a value, a kind of file or a rule function, except as a preview
   (rule 4) or under `extra:` (rule 5). One exception, decided by the
   maintainer for 0.4.11 (#114): the rule function `app("name", …)`, which
   calls a function the app running Lorefile gives, is a normal part of
   format 5 from 0.4.11, not a preview. It is the one rule function a 0.4.x
   release adds, and `stability/format-5.txt` gains its one line; the format
   guard allows exactly that line. A space that uses it still reads in 0.4.0
   to 0.4.10, which don't know `app` and warn (W104): a rule that needs its
   value is unknown there, but a rule that can be decided without it can pass
   or block there (`app("fraud_score", order.order_id) <= 80 || order.total <
   10` passes for an order under 10), where 0.4.11 answers unknown. Why: an
   app that runs Lorefile inside it has logic a guardrail should read (a
   fraud score, a credit check), and a preview may be withdrawn in any 0.4.x
   release, which an app can't build on. `stability/format-5.txt` is the full
   list, generated from the code; a test fails if the two differ, and CI
   fails if a released list is edited or removed: it is compared with its
   first frozen copy, a commit on `main` the guard names, and with the last
   release's, and a release tag on a commit `main` doesn't have fails the
   guard instead of being trusted. Format 4 is still written down in
   `stability/format-4.txt`. Two values are read as written rather than
   against a list, and no 0.4.x release changes how either is read: a
   field's `type` (with aliases such as `int`) and a source's `kind`. The
   kinds Lorefile knows by name, of a source (`stability/source-kinds.txt`)
   and of a decision's source (`stability/decision-source-kinds.txt`), are
   not part of the format and may grow in a 0.4.x release: a copy that
   doesn't know a kind keeps it with a warning (W138, W139) and never
   refuses it.
2. **Same space, same verdict.** An unchanged space, asked the same check
   with the same rows, gives the same verdict in every 0.4.x release. A fix
   that has to break this is listed in the CHANGELOG under "Checks whose
   answer changes", with its direction (stricter, looser, or neither: a key
   that reads differently), and `lorefile validate` names each place it
   changes in your space (W156) until you say you have seen it
   (`lorefile validate --seen`, the page's "Seen" button, or
   `checked_with:` in `ontology.yaml`). Every announced change is in
   `stability/verdict-changes.toml`, and the checks pinned in
   `tests/fixtures/verdicts/` give the same answers in every release unless
   a change there names them. Each pin file keeps a hash of its space's
   files and of the bases it uses, so a space under a pin can't change
   without the pin file changing too.
3. **An older copy never misreads.** It refuses in one sentence: E019 for a
   newer format, E036 for a preview it doesn't have. Lorefile 0.3.x refuses
   a format 5 space with E019 on every path. One exception, `app(…)` (rule
   1): 0.4.0 to 0.4.10 don't refuse a space that calls it, they warn (W104)
   and read the rest.
4. **A preview is opt-in and may change.** A space turns one on by name in
   `preview:` (`lorefile preview on <name>`; only a person does). A preview
   may change shape, or be withdrawn, in any 0.4.x release. A copy that can't
   read the shape a space uses refuses the space; it never guesses. Shipped
   packs never use one. 0.4.0 to 0.4.3 shipped none; 0.4.4 ships `extend@1`
   (#71), `review-by@1` (#77) and `origin-policy@1` (#76);
   `stability/previews.txt` lists them.
5. **`extra:` is never read by a check.** Lorefile keeps it, shows it and
   exports it. Nothing under it changes a verdict, a mask, a grade or what a
   check runs.
6. **Stable things leave only with the next breaking version** (0.5 or
   1.0), and the last 0.4.x release before it warns about each one a space or
   a caller still uses.
7. **Answers grow.** A stable answer field is never removed and never
   changes type. New fields may appear in any release: ignore the ones you
   don't know. Where a field takes one of a fixed set of words, the set is
   listed below and does not grow in 0.4.x.
8. **A format 4 space keeps its verdicts.** 0.4.x reads a space in an older
   format through `lorefile migrate`'s steps in memory and checks its own
   definitions exactly as 0.3.x did. It never saves to it (W157) until a
   person runs `lorefile migrate`, which moves it as one commit. The changes
   that come with format 5 apply only once a space is format 5 on disk, with
   two exceptions. A pack it uses is the release's (rule 9), so a format 4
   space that uses a pack gets that pack's 0.4.0 definitions at once, its
   approvals by input among them, each announced in the CHANGELOG, and W156
   names each of its actions whose approver now reads a field. And a
   field's `sensitivity` word 0.3.x could not read (it warned with W129 and
   showed the value) is read as `restricted` from the first read, so its
   values are masked before the move.
9. **A pack, and a built-in example, is part of the release that ships it.**
   A space that says `uses: [{ pack: stripe }]` reads the pack inside
   whichever Lorefile opens it, and `@ecommerce` is the example inside
   whichever Lorefile serves it. A pack's or example's definitions may change
   in a 0.4.x release; each change is in the CHANGELOG, and every shipped pack
   has a pass, a fail and an unknown pinned, so a change to what one of its
   checks answers is announced like any other (0.4.1's RT-005 changes what
   `@ecommerce` answers for `refund_order`). A pack never removes a
   definition in 0.4.x: it retires it (`retired:`, with what to use instead).
   A space copied from an example keeps its own files and changes only when
   its owner changes them.
10. **Private changes what is shown, never what a check answers.** A
   private definition (format 5: `private: true`, a file under `private/`, or
   a `uses:` line that says so) is left out of what an agent reads and of
   every export unless the caller asks with `include_private`, and a check
   still runs its guardrails: a private guardrail's line keeps its id and
   result and holds back its name and words. For a caller that may ask with
   `include_private` (stdio, the CLI, the agent token), private is what is
   shown by default, not a lock. A connection that may not (an OAuth
   connection with "May read private definitions" off, or a named token
   made without `--private`) has every change it
   sends wait for a person on a space that keeps private definitions.
11. **The library does less than the program, on purpose.** The `lorefile`
   crate's Rust API (since 0.4.1) never runs an action, in any release. By
   default it reads no credential but the sign-in of a server it starts (below), and a
   token an app passes to one `Space::push` or `Space::pull` (0.4.8, the
   `git-builtin` feature) or `Space::sync` (0.4.8), used for that call, held in memory, written
   nowhere and never printed; `Tokens` and `Team` (0.4.10) read and write that same sign-in's
   files, `.lorefile/tokens.json` and `.lorefile/team.json` (or their successors in the git folder, below), for a server an app will start, and nothing
   else. One exception (0.4.10, the `bucket` feature): a server started with
   `ServeOptions::bucket` reads that bucket's key, the server's and never the
   space's, where Google's own tools look for it, uses it for that bucket only
   and keeps it nowhere. A server started with `ServeOptions::bucket_pass`
   (0.4.11, #115, experimental) reads no key at all: the app lends it a
   short-lived Google access token when it needs one, and Lorefile keeps that
   token in memory only, sends it to Cloud Storage only (or to a stand-in on
   this computer, never elsewhere), and never writes, logs or shows it. A
   second exception (0.4.39, the `team-tools` feature, experimental): a server
   started with `ServeOptions::team_tools`, and only such a one, keeps the
   keys its owner gives it for other MCPs, locked, under `.lorefile/` or where
   the app says, reads `LOREFILE_LOCK_KEY` and `LOREFILE_MCP_…` from the
   environment, sends each key to the address it was given for and nowhere
   else (a client ID's secret: to the sign-in address the owner said yes to),
   and calls that address only when somebody the owner gave the tool to
   uses it, or when the owner looks at its tools. It never writes, logs or
   shows a key. `Space::function` and `ServeOptions::function` (0.4.11,
   #114) give a guardrail a function of the app's own, called by
   `app("name", …)`: Lorefile passes it the values the rule gives and reads
   back one value. It runs in the app's process, on a thread of its own;
   Lorefile hands it no file, no credential and no way to write, and runs no
   action for it. Since
   0.4.2 it writes a space's YAML files in these ways only. The first three,
   and `Space::copy_to` at the end of the list, go through the page's save gate (the change compiled again on today's
   files, refused if the space would have an error, written, committed as one
   commit when the space's folder has its own history, and recorded); the
   fourth, `Space::pull` (0.4.8), brings in changes accepted elsewhere:
   - `Space::accept` accepts a proposal for a named person, and is the page's
     Accept and its Accept all, the same code: refused also if the space has
     changed since the proposal was listed, and recorded with who accepted.
     Since 0.4.4 it takes an import (from notes or sheets) and a bundle
     whole, as Accept all does: one record, and on a folder with its own
     history one merge of the proposal's `imports/<id>` branch into `main`,
     which runs the folder's hooks as any commit does; the page alone
     accepts one area at a time. None accepts without a person's name.
     `Space::dismiss` sets a proposal aside the same way.
   - The page of a server the library starts (`lorefile::Server`, the
     `serve` feature: the program's server in the app's process), with
     `ServeOptions::allow_edit(true)`: it accepts and edits under the
     server's own sign-in, as `lorefile serve --allow-edit`'s page does.
   - That server's agents, with `allow_edit(true)`: an agent's clean change
     is written straight in, marked unverified, as `lorefile serve
     --allow-edit` writes it.
   - `lorefile::Host` (0.4.11, #117, experimental) answers requests for many
     spaces in one process. Each space runs exactly as a `Server` started on
     it with the same options would: the same sign-in, the same writes, the
     same bucket key. A host holds no credential such a `Server` would not, runs no action,
     and writes nothing a `Server` would not. Its spaces, and a space kept
     in a bucket, see no space beside them: a rule's `defined()`,
     `accepted()` and `uses:` read nothing beside their folder. The spaces
     of a workspace (a folder of spaces given to a host or kept in a
     bucket, 0.4.27) see each other, and nothing beside the workspace.
   - `Space::create_from_templates` (0.4.27, experimental) writes a new
     space's files from business templates into a folder that holds no
     space: definitions only, compiled once, with no history started. It
     never writes into a space that exists.
   - `Space::copy_to` (0.4.8, #72, experimental) copies a space into an empty
     store (an app's own, a `MemoryStore`, or an empty folder): every YAML file
     it is read from, compiled together, refused if that space would have an
     error, written as one change by a named person, its grades as they are.
     A space with private definitions, or a waiting proposal that would add
     one, is copied only through `include_private`, since the copy carries
     every file and every waiting proposal. The list of past changes the space
     came with, if it was loaded from a file or copied itself, is handed to
     the new store's `StateStore::put_earlier` (#99): text to read, no YAML
     file, and no part of the history or of who accepted what.

   **A space kept in a store (0.4.8, #72, experimental).** `Space::open` reads
   a space through an app's `Store`. For such a space, "written" above means
   handed to the store as one `Commit`, which only the save gate makes, made
   against the store's version the change was compiled on: `Store::commit`
   refuses when the store moved, and nothing is written. A proposal, an
   activity line and a lock are the store's `StateStore`'s, never a file.
   The library writes nothing else into a store, starts no process for it,
   and writes no file on disk for it: such a space's `dir` is a path no
   folder can have. What an app writes into its own store itself is the
   app's, as a file a person edits in a folder is theirs. A `FolderStore` is
   read and written as its folder is, the same code, with everything this
   rule says of a folder.

   With edits off (the default) a server the library starts writes no YAML
   file: its page reads, and every change an agent sends waits for a person.

   With `git-builtin`, `Space::pull` also writes the files the shared copy
   brings in, as the page's Pull does: fast-forward only, never over a file
   changed here or one the history ignores, and no gate, since each of those
   changes was accepted where it was made. Like `Space::push` and
   `Space::set_share_address`, it acts only on a space whose history is its
   own repository, as `Space::accept` commits there: a space kept among an
   app's files is refused, so the app's own repository is never pulled,
   pushed or re-pointed from here.

   `Space::sync` (0.4.8, experimental, `git-builtin`, #66) is Pull and Push in
   one and takes a token the same way, for that call only. When both copies
   changed it writes in two steps, and says so here plainly. First, the
   shared copy's committed files, written into the folder as the bytes git
   already holds, with no compile, because that copy's own save gate passed
   them (never through `git checkout`, so no filter or hook of the folder
   runs, and a file that needs a filter is refused first; never over a file
   the history doesn't hold, or one changed and not committed); the branch then moves there only if it still points where sync
   found it. Second, each change of this copy's on top: an accepted
   proposal's ops planned again, and any other change merged three ways,
   each through the save gate as usual, committed with its original author,
   date and reason (a file that is not the space's YAML, a README, has no
   gate and is written as merged). The git it runs is the history module's (`fetch`,
   `merge-base`, `update-ref` with the expected old value, a commit per
   change, then Push's own push with Push's look at what it would send): it
   never force-pushes, adds nothing from `.lorefile/` to what it sends,
   keeps the state before at `refs/lorefile/sync-backup/`, and on any refusal part way puts the
   folder and the branch back (a sync the computer stopped is put back by
   the next one, unless something was saved since). It also moves a
   person's open draft that began on one of the replaced commits: the
   draft's branch, with only its own edits, never `main`'s files; a draft
   that clashes stops the sync with nothing changed. Private definitions stay
   out of its answer unless the space was opened with
   `Space::include_private`. Where both copies changed the same item it
   writes nothing until a person names the side to keep. An answer
   counts only for what the person was shown (`SyncOptions::keep` takes the
   conflict itself). No grade is given anew: those a change wrote come over
   as they were given.

   Neither `Space::pull` nor `Space::sync` writes anything the shared copy
   has into `.lorefile/` or `.git/`, as a link or as a submodule (0.4.8):
   each looks at what it would bring and refuses before any file changes.
   No call writes one of Lorefile's own files (`.lorefile/`) through a link
   (0.4.8): a save, a proposal or a token is refused in words instead. No
   commit a call makes takes a file from there.

   No other call writes a YAML file: `propose`, `learn_run` and (since
   0.4.4) `import_markdown` write one proposal under `.lorefile/`; on a
   folder with its own history `import_markdown` also opens `imports/<id>`,
   as `lorefile import` does (the git program runs the folder's
   `reference-transaction` and `post-index-change` hooks for it; with
   `git-builtin` no hook runs). `export_markdown` writes Markdown
   files outside the space and never a YAML file. An `McpSession` only
   queues. Until 0.4.2
   this rule said the library never accepts a proposal and never writes a
   space's YAML files; that changed on the owner's decision, so that an app
   with its own review screen need not send its user to Lorefile's page. A
   write in a folder with no history of its own makes no commit, so it can't
   be reverted with git (the page's Take it back works while nothing has
   changed the files since); the library never starts a history.

   **With `git-builtin` (0.4.8) the library starts no process for history.**
   A save's commit, a proposal's branch, Accept, Undo, Take it back and
   W161's three reads (the repository's top, its remote, what it carries of
   `private/`) run in libgit2, compiled in, and run no hook (`pre-commit`,
   `commit-msg`, `post-commit`, `reference-transaction`, `post-index-change`), filter
   program, textconv or other program a folder's settings name. Push and Pull
   use the git program, with everything said below for it, only when the
   caller gave no token and a git program is on the computer; on macOS that
   is decided by `xcode-select -p` or a git other than `/usr/bin/git` first
   on `PATH`, never by running `/usr/bin/git`, which opens a dialog on a Mac
   without the developer tools. Otherwise they use libgit2's git protocol
   over Lorefile's own https transport (0.4.8: ureq, through
   the system's TLS on macOS and Windows and the OpenSSL compiled in on
   Linux, with the system's certificates and no proxy), or libgit2's folder
   transport (on Linux, OpenSSL's `SSL_CERT_FILE` and `SSL_CERT_DIR`
   choose that certificate store, as they did for libgit2; no setting of
   Lorefile's adds a certificate or turns the check off). Neither starts a
   program or runs a hook (on this computer
   or, for a folder address, in that repository); they refuse an ssh
   address, a `git://` address, an `ext::` address, a folder inside the
   space and a far repository that says it is a partial clone, and send a
   token as a sign-in for that call only: to the address Share shows and
   nowhere else (no `pushurl`, `insteadOf` or `pushInsteadOf` setting is
   read), never to a host a redirect names. Each network call (Push's
   question to the address, Pull's fetch, Push's push) stops whole at 90
   seconds, as one call of the git program does, however slowly the server
   sends or takes the data, on every platform; a server's list of refs
   stops at 64 MB, and its answer to a push at 1 MB.
   **Without the feature**, as before: besides a
   save's own `git` commands (the ones the page's save runs, and so the
   folder's git hooks and config: accept only in folders you trust), the one
   process it starts is `git`, read-only, as `lorefile validate` does
   to say W161: `git rev-parse --show-toplevel` and
   `git remote get-url origin` in the space's folder, when a private
   definition sits in a file Share pushes or the space has a `private/`
   folder; and then, for a space with a `private/` folder and a remote,
   `git -c core.fsmonitor=false -c core.untrackedCache=false -c
   log.showSignature=false -c protocol.allow=never ls-files --cached
   --others --exclude-standard -t -z -- private`, with no transport allowed,
   so the folder's git config starts no program and fetches nothing. A
   server the library starts runs the git commands `lorefile serve` runs:
   its page's History and Share card ask git read-only questions (`log`,
   `show`, `diff`, `status`, with the same settings turned off), and with
   edits on its page has Start history (`git init`) and Share's Push and
   Pull. Three things run the folder's own git settings on purpose, in the
   program as in such a server: a commit runs the folder's hooks; a
   proposal that waits on its own branch (an agent's, or an import's)
   runs its `reference-transaction` and `post-index-change` hooks (a
   promote, from 0.4.4, waits on a branch of the base it goes into, so it
   runs that base's two hooks, though the command named the space it came
   from); and
   Push and Pull run the folder's `pre-push`, `post-merge` and
   `reference-transaction` hooks, and on a Push to an address that is a
   folder, that repository's `pre-receive`, `update` and `post-receive`
   hooks, on this computer. Since 0.4.3, Push and Pull take every setting
   that names a program they would start on this computer (an ssh
   program, a password helper, an askpass, a proxy, a signature checker,
   a filter, an fsmonitor, an alternate-refs command or the pack programs
   for an address that is a folder) from the person's own git config only
   (the system's, the global one, the environment), never from the
   space's own `.git/config`, and they refuse an `ext::` address and a
   space whose own config says it is a partial clone. For an address that
   is a folder they refuse one inside the space's own folder and a
   repository there that says it is a partial clone, and run that
   repository's `git-receive-pack` or `git-upload-pack` with its own
   program settings off (`core.alternateRefsCommand`, `core.fsmonitor`,
   the automatic gc, and `receive.denyCurrentBranch` at git's default).
   Since 0.4.4 Push also refuses to send a private definition (#60): a
   `private: true` definition in a file it sends, a file under a space's
   `private/` folder in the commits it sends, or a file it sends that may
   hold one and could not be read, when the remote doesn't have it yet,
   unless a person pushes anyway and gives their name, which the space's
   activity log records with the counts only. To know, it asks each push
   address what it has (`git ls-remote`, through the same guarded
   transport and settings as the push), then asks git read-only questions
   with the same settings turned off and no transport (`rev-list`,
   `ls-tree`, `log`, `cat-file`) and compiles the files it would send; a
   look that can't finish in 90 seconds sends nothing. Pull is unchanged.
   Read the hooks of a
   folder someone sent you before you serve it with edits on or press
   Push or Pull.
   For the same space and the same
   input, `check` gives the verdict a `lorefile` built with the same features
   gives (without the `duckdb` feature, rows in parquet and duckdb files are
   not read, and a check that needs them answers unknown), and `summary` the
   text MCP `summary` gives (without its History line). A caller who doesn't
   ask with `include_private()` reads the space as an MCP caller who doesn't
   pass `include_private` does, and no answer, asked either way, carries a
   value W130 flags. No 0.4.x release breaks a program that uses the
   library: a change that would stop one from compiling, or change what a
   public function means or what an answer serializes to, waits for 0.5, as
   Cargo's `lorefile = "0.4"` expects. `stability/api.txt` lists every public
   item with the names its answer serializes to, generated from the code, and
   making it fails on a public item it can't say; `stability/api-0.4.txt` is
   the list 0.4.1 shipped, and a test fails if a later 0.4.x list loses or
   changes one of its lines. A server the library starts keeps its sign-in
   (the login token, the agent token, OAuth grants, named tokens, the people of a team) under
   `.lorefile/`, and by default reads no credential of any other system and
   nothing from the environment; with `ServeOptions::team_tools` (0.4.39) it
   does what rule 11 says of it above; with `ServeOptions::bucket` (0.4.10) it reads the bucket's
   key, `GOOGLE_APPLICATION_CREDENTIALS` and `STORAGE_EMULATOR_HOST`, and that
   sign-in's files, without the login and agent tokens, are kept in the bucket
   too. One of those files that git holds, could
   commit, or can't be asked about, is not used: its successor is kept in the repository's git folder, under `lorefile/` (0.4.8).
   The Python package `lorefile` (0.4.25, #65) is this library called from
   Python through a thin adapter (`bindings/python`): the same calls, with
   the same answers, refusals and writes and nothing more (its `Space.accept`
   is `Space::accept`, its `Space.check` is `Space::check`), and
   `Space::tool` (0.4.25, experimental) answers only MCP's tools that read.
   The same install carries the program, whose `lorefile` command does what
   the program does. The Node package `lorefile` (0.4.26, #64) is the same:
   this library called from Node through a thin adapter (`bindings/node`),
   with the same calls, answers, refusals and writes and nothing more, and the
   program in the same install (`npx lorefile`).

## Stable

File format
  Every key, value word and rule function in `stability/format-5.txt`.
  Guardrail ids.

MCP tools
  spaces, summary, search, list, describe, constraints_for, validate,
  where_is, match_file, learn_file, propose_patch

  Each tool's arguments, and each `propose_patch` op with its fields, are
  listed with their level in `stability/mcp.txt`; at 0.4.0 that list is
  kept as mcp-0.4.txt beside it, and a test fails if a later 0.4.x list
  loses a stable line, retypes it, drops a word from a word list, makes an
  optional argument required, or adds a required one. Every tool says its level in
  `tools/list` as `_meta: {"lorefile/level": …}`.

  `--tools` (experimental) offers an agent fewer of them, or the five
  `core` ones with shorter descriptions; it never changes what a tool does
  or answers. `serve --tools` is the default, not a limit: a named token
  made with its own `--tools` gets that set instead, wider or narrower.
  Since 0.4.4 a `core` caller is offered the person's own spaces only;
  `--examples` (experimental) offers it the built-in examples too.

  validate arguments   space, action, inputs, kinds, metrics, caller,
                       include_private (below)
  validate answer      verdict       one of: pass, warn, fail, unknown
                       summary
                       results[]     id, name, severity, passed, message,
                                     because, error
                                     private (true on a private guardrail's
                                     line, whose name and words are held back)
                       requires_approval_from
                       approval      by[], entry, of, when
                       caller        name, known_by, allowed
                                     known_by one of: said, connection
                                     said: the agent's own word.
                                     connection: a name a person bound
                                     to the connection (an OAuth
                                     connection's "Acts as", a named
                                     token's `--as`, `lorefile mcp
                                     --as`), or one the host app
                                     verified (the library's
                                     `Inputs::verified`, a server's
                                     `identify` hook), which the agent
                                     can't change. A verified one also
                                     says verified_by and verified_at
                                     (0.4.5); the word `host` waits
                                     for 0.5.
                       suggestions[] input, replace_with, label
                       unverified[]
                       notes[]
                       skipped[]     id, name, severity, reason
  Answer fields        every field `stability/answers.txt` lists for a
                       stable tool

  include_private      on summary, search, list, describe, constraints_for,
                       where_is, validate, match_file, learn_file and
                       propose_patch (and on the experimental neighbors,
                       path, instances, propose_change and learn_run):
                       true shows private definitions, each tagged. stdio,
                       the CLI (`--include-private`), the agent token and a
                       named token made with `--private` may pass it; an
                       OAuth connection only once a person
                       allows it in Settings › Connections, and is otherwise
                       answered without them, with a note.

Private definitions
  The `private/` folder's place on disk (any file in the usual folders, and
  `private/trust.yaml` for the grades of private definitions), and what
  follows a private definition (format 5 spec, part B, B3).

CLI
  validate, check, summary, describe, search, where, rules, new, init,
  export, import, migrate, mcp, serve
  Exit codes: `validate` 0 clean, 1 an error was found; `check` 0 pass or
  warn, 2 fail, 3 unknown; a command written wrong exits 2 before it runs.
  `--json` on validate and check answers with the fields above.
  `stability/cli.txt` lists every command and flag.

Rust library
  Every item in `stability/api.txt` its docs don't call experimental:
  Space (load, include_private, includes_private, dir, is_stale, refresh,
  validate, summary, check, where_is, plan, propose), Inputs, SummaryAsk, Change, Note, the
  answer types and their fields, Verdict, Level, Severity, Error, VERSION,
  FORMAT. An answer struct may gain fields and Error may gain cases in any
  0.4.x release (they are `#[non_exhaustive]`); Verdict, Level and Severity
  don't grow.

Codes
  An E or W code keeps its meaning and is never used for something else.
  New codes may be added. A release never gives an unchanged space a new
  error, except under rule 2. `stability/codes.txt` lists them.

## Experimental

MCP tools    query, tables, instances (the data door), neighbors, path,
             propose_change, propose_bundle, learn_run, the
             `ontology://` resources. Each says "[experimental]" first in
             its description.
Within stable tools
             nothing at 0.4.0. An argument or op added to a stable tool in a
             later 0.4.x says "[experimental]" first, and is marked so in
             `stability/mcp.txt`, until a release lists it as stable.
CLI          query, tables, instances, neighbors, path, trust, examples,
             preview, token, the flag `mcp --as`, and the flag `--tools`
             on `mcp`, `serve` and `token add`, and what the sets `core`
             and `stable` hold; the global flag `--examples` (0.4.4);
             `token add --space` (0.4.5);
             `serve --events-log`, `--events-private`, `--events-webhook`,
             `--events-webhook-file` and `--events-secret-file` (0.4.5);
             `serve --bucket`, and how a space is laid out in the bucket
             (0.4.10);
             `serve --menu`, `--no-mcp-sessions`, `--no-mcp-streams` and
             `--max-upload-mb` (0.4.11);
             `serve --menu`'s `inside:` addresses, `--replace-item` and
             `--hide-item` (0.4.12);
             `team add --space` and `--every-space`, `team access`,
             `workspace make`, and `space list`, `rename`, `archive`,
             `restore` and `delete` (0.4.27);
             `serve --team-tools` and `--team-tools-allow`, `token add`'s
             `--for`, `--production`, `--not-production`, `--holder`,
             `--ends` and `--mcp`, `token mark` and `token replace`
             (0.4.39);
             `serve --bucket` on a folder of spaces, and how a workspace
             is laid out in the bucket (`spaces/<number>/`, `spaces.json`)
             (0.4.27);
             `sync` and its flags, and `push` and `pull` with
             `--token-stdin` (0.4.8)
Events       the events for a host (0.4.5): their `kind` words
             (`proposal_created`, `proposal_accepted`,
             `proposal_approved`, `proposal_dismissed`,
             `proposal_reopened`, `proposal_taken_back`, `check_blocked`,
             `check_passed`, `space_changed`, `token_used`,
             `events_dropped`, `branch_saved` since 0.4.20, and
             `access_changed`, `space_archived`, `space_restored`,
             `space_deleted` and `structure_published` since 0.4.27, and
             `team_tool_called` and `team_tools_changed` since 0.4.39), their
             fields and the actor's `via` words,
             when each is sent, what stays out without private detail, the
             `events.jsonl` line, the webhook's POST and its
             `X-Lorefile-Delivery`, `X-Lorefile-Timestamp` and
             `X-Lorefile-Signature` headers. New kinds and fields may come;
             `.lorefile/activity.jsonl` and its sentences are unchanged by
             them. The `webhook` Cargo feature, off by default.
CLI flags    export --markdown, import --from-markdown, and the notes they
             write and read (front matter, file names, what import
             understands); export --to, import --from, and the file they
             write and read (0.4.8; it says its own version, 1). The library
             neither writes nor reads that file
Previews     every preview, and every key it adds
Display      the names the web page reads from `extra:` (first: `icon`)
Exports      the `lorefile:` vocabulary in Turtle; the Lorefile part of an
             Ossie export. The portable parts follow their own standards.
Rust library the fields inside `WhereIs::detail`; an op `Change::ops`
             takes that `stability/mcp.txt` marks experimental;
             `Space::learn_run`, `Run`, `Learned`, `LearnedClaim`,
             `RefusedClaim`; `Space::proposals`, `Space::accept`,
             `Space::dismiss`, `Decider`, `Waiting`, `WaitingArea`,
             `Accepted`; `Space::tool` (0.4.25); `Space::export_markdown`,
             `Space::markdown_notes`, `Space::import_markdown`,
             `MarkdownOptions`, `Exported`, `MarkdownNote`, `Import`
             (0.4.4); `Server`,
             `ServeOptions`, `McpSession` and `McpOptions` (0.4.2; each
             line of them in `stability/api.txt` ends `[experimental]`);
             `ToolSet`, `ServeOptions::tools`, `McpOptions::tools` and
             `McpOptions::acts_as`; `Tokens`, `TokenSpec`, `TokenLevel` and
             `TokenRow`; `Waiting::caller` (0.4.4); `Verified`,
             `Inputs::verified`, `Decider::verified`,
             `ServeOptions::identify`, `HostRequest`, `HostCaller`,
             `TokenSpec::spaces`, `TokenRow::spaces`, `Event`, `Actor`,
             `Space::on_event`, `ServeOptions::on_event`,
             `McpOptions::on_event` and the three `events_private` (0.4.5);
             `Team`, `TeamRow`, `TokenRow::person` and
             `ServeOptions::require_review` (0.4.10);
             `ServeOptions::menu`, `ServeOptions::identify` on the page
             (`HostRequest::path` and `method` show page requests too),
             `ServeOptions::mcp_sessions`, `ServeOptions::mcp_streams`,
             `ServeOptions::max_upload_mb`, `ServeOptions::bucket_pass`,
             `ServeOptions::function`, and `Host`, `Ask` and `Reply`
             (0.4.11);
             `ServeOptions::menu`'s `inside:` addresses and the page's
             `#app/<name>` addresses, `ServeOptions::replace_item` and
             `ServeOptions::hide_item`, and the item names `how_to_use`,
             `agents` and `connect_agent` (0.4.12); `Access`, `Role`,
             `Team::add_with`, `Team::set_access`, `TeamRow::access`,
             `TeamRow::gone`, `HostCaller::access`, `Workspace` (with
             `open`, `rename`, `archive`, `restore`, `delete`,
             `archived`), `Event::AccessChanged`, `Event::SpaceArchived`,
             `Event::SpaceRestored`, `Event::SpaceDeleted` and
             `Event::StructurePublished` (0.4.27)

My branch   (0.4.20) since 0.4.20 a suggestion from a person's own AI (a team
             person's token or connection, the owner's connection with its
             person's name, a caller an app marks with `Verified::person_of`)
             goes to that person's branch, which they and their AIs read at
             once. "Saved to your branch" replaces "queued for review" in
             the answer's `note`; `queued` is the save's id (`s-…`), still
             what `replaces` takes; `saved_to`, `branch`, `unpublished` and
             `review_required` are added; nothing is on `main` until a
             person publishes or accepts it. A read answer marks what comes
             from the branch (`unpublished`), and a check answers from
             main's guardrails with what the branch would change beside it.
             `serve --suggestions-wait`, `ServeOptions::person_branches`,
             `Verified::person_of`, the `branch_saved` event, the
             `/api/draft/saves`, `take_out` and `bring_back` routes and the
             save trailers (`Corrects:`, `Takes out:`, `Brings back:`,
             `Published:`) are experimental. A person's AI that may not
             read private definitions keeps the old flow in a space that
             keeps any.
Chat cards   (0.4.20) the MCP Apps cards over HTTP: `_meta.ui` on six
             tools, the `ui://lorefile/card-*.html` resource, every answer's
             `structuredContent` and its shape (`card`, `v: 1`), the
             `needs_you` tool, and the new answer keys `warnings_after`,
             `new_rows`, `new_rows_more`, `open_questions`, `open_at` and
             the "At a glance" line of `summary`. The text answers keep
             every stable line; over stdio nothing of this is declared.
Decisions   (0.4.21) the `propose_patch` op `set_decision_status`
             (`decided_by` and `statement` included), and the
             `not_questions` group of `needs_you` and the chat card, with
             its `items` and `fix`; `/api/settle`'s `part=` is the page's.
             W184 and W185 are warnings: a warning's words may change.
Page items  (0.4.21) the item names `data` and `team` for
             `ServeOptions::replace_item`, `ServeOptions::hide_item`,
             `--replace-item` and `--hide-item`. A build without the
             `duckdb` feature offers no `query` or `tables` tool: which
             tools a build offers follows its features.
Known       (0.4.22) the preview `known-questions@1` (the `questions:`
questions    file, `questions:` in trust.yaml), the `can_answer` tool and
             its answer (`verdict`, `say`, `known`, `covers`, `missing`,
             `test`), the ops `add_question` and `set_question`, `kind:
             question` on the ops that take a kind, `list(kind="question")`
             and its `test`, the `needs_you` groups `question_recheck` and
             `question_past`, and its card. E045 to E047 are
             errors only where the preview is on; W187 to W193 are
             warnings.
Warehouse   (0.4.22) the `learn_schema` tool, its arguments and answer
draft        (`would_make`, `left_out`, `questions`, `count_first`,
             `notes`), `unverified` in `describe` and `where_is`, the
             decision source kind `schema`, `add_property`'s `values` and
             `sensitivity`, `lorefile import --from-schema` with a `.json`
             table list, and W186, which is said to an agent and on the
             review, never by `validate`.
Flags       (0.4.22) "This answer is wrong": the `.lorefile/flags/`
             folder and its files (`flag-<id>.json` in a bucket), the
             page's `/api/flags` and `/api/flags/close`, `?flag=` links,
             `flag_at` and `flagged` in the MCP answers, the `flags` group
             of `needs_you`, `answers_flag` on `propose_patch` and
             `propose_change`, the entity card's second button, and the
             events `answer_flagged` and `flag_closed`
             (`Event::AnswerFlagged`, `Event::FlagClosed`).
What AIs   (0.4.23) usage counts: the file `.lorefile/usage.json`
read         (`usage.json` in a bucket) and its layout, the page's
             `/api/usage` and `/api/usage/keep`, `lorefile serve
             --no-usage`, `ServeOptions::usage`, and the `needs_you` group
             `unread` with its `items` and `reads`. What is counted, and
             when Needs you asks, may change in a 0.4.x release. Counting
             never changes what `validate` says or how `search` ranks.
Releases    (0.4.23) named releases: the branches `releases/<id>` and
             their marker commit's last lines, the `releases` tool and
             its answer, `release` on describe, search, list, summary,
             neighbors and path and the `read_from` they answer with,
             summary's release line, the page's `/api/releases*` and
             `X-Lorefile-Release`, and the events `release_marked` and
             `release_removed` (`Event::ReleaseMarked`,
             `Event::ReleaseRemoved`). Push, Pull and Sync don't carry a
             release in 0.4.23.
Python      (0.4.25, #65) every name of the Python package `lorefile`:
             `Space` and its methods, `Proposal`, `Decider`, the exception
             classes and their attributes, `FEATURES`, the answer
             dataclasses' names and their `from_dict` and `to_dict`, the
             `str` enums, and which wheels are built. An answer's fields
             follow the Rust library's levels, since `to_dict()` is the
             Rust answer's JSON: a field stable in Rust (`Check.verdict`)
             keeps its name and meaning in Python. Reviewed for 0.5.
Node        (0.4.26, #64) every name of the Node package `lorefile`:
             `Space` and its methods and their options, `Proposal`,
             `Decider`, `LorefileError` and its `kind`s, `VERSION`,
             `FORMAT`, `FEATURES`, the TypeScript types of `index.d.ts`
             and `answers.d.ts`, the five `@lorefile/<platform>` packages
             and which computers they cover. An answer is the Rust answer's
             JSON, so its fields follow the Rust library's levels: a field
             stable in Rust (`verdict`, `requires_approval_from`) keeps its
             name and meaning in Node. Reviewed for 0.5.
Access      (0.4.27) who opens which space, and as what
per space    (specs/2026-12-18-access-per-space-in-workspace.md): the
             four roles and what each may do, `lorefile team add --space`
             and `--every-space`, `lorefile team access`, `team list`'s
             Opens, `lorefile workspace make`, `access` in `team.json` and
             its layout (each space's entry an object; version 2 once
             anybody carries it), `.lorefile/team-log.jsonl` and its lines,
             the `access_changed` event, `role` in the `spaces` answer and
             the instructions' sentence, the page's `/api/access` and the
             `role`, `no_space` and `any_limited` keys of its answers,
             `open` and `listed` on `POST /api/spaces` and its `opened`
             and `ask: "listed"` / `"archived"` answers, `new_space` in
             `/api/team`, rename and archive (Part 14): `.lorefile/
             spaces.json` and its layout, `/api/space/rename`,
             `/api/workspace/spaces`, the `archived` keys of the page's
             answers, delete for good, the events `space_archived`,
             `space_restored` and `space_deleted`, and
             the refusal sentences. What stays: a space a caller can't open
             answers exactly as one that isn't there (404, `no space named
             '<id>'`), and nothing in a space's own files ever lets anybody
             in. Access is the server's: stdio and the folder are not
             limited.
Customer    (0.4.29) customer keys
keys         (specs/2026-12-19-client-data-with-context.md): `lorefile
             token add --customer` and `--makes-keys`, `lorefile token
             preview`, `lorefile space internal`, the page's `/api/keys`
             routes and their answers (`key`, `sees`, `warnings`, the
             preview's keys and `lines`), and since 0.4.30
             `/api/keys/makers` and its `/revoke`, their answers
             (`key`, `spaces`, `says`) and `makers` on `GET /api/keys`,
             with the events `key_maker_made` and `key_maker_revoked`
             (`Event::KeyMakerMade`, `Event::KeyMakerRevoked`); `internal`,
             `customer_keys` and `reads_internal` on
             `/api/workspace/spaces` and its `/internal` route, `notes` on
             `/api/team`, `pauses` on `/api/draft/saves`, `kind` and
             `made_by` in the tokens' list,
             `internal` in `.lorefile/spaces.json`, `tokens.json` version
             4, the events `key_made` and `key_revoked`
             (`Event::KeyMade`, `Event::KeyRevoked`), `TokenSpec::customer`,
             `TokenSpec::makes_keys`, `Tokens::preview`,
             `Workspace::set_internal`, `Workspace::internal`, the customer
             key's instructions and the plain words its answers carry, and
             the refusal and pause sentences. What stays: a customer key
             only reads, one space, never a private definition, with the
             ten read tools at most; it is never made for an internal space
             or one that builds on one; a key-making key is made and
             revoked by the owner alone, never by a bearer, and reads who
             made only the keys it made (0.4.31); and a customer
             key never reaches a warehouse row or a warehouse login, team
             tools on or off.
Team tools  (0.4.39) other MCPs through this server
             (specs/2027-01-01-team-tools-open-source.md, its step 1): the
             tools `find_tool` and `read_with_tool` and their answers, the
             page's Tools, its `/api/team-tools` routes and their answers,
             `team_tools` on a token and a connection
             (`/api/tokens/<name>/team_tools`,
             `/api/oauth/connections/<id>/team_tools`), the settings
             `LOREFILE_LOCK_KEY`, `LOREFILE_LOCK_KEY_FILE` and
             `LOREFILE_MCP_…`, `.lorefile/team-tools.json`,
             `team-tools-log/` and `lock.key` and their layout (in a
             bucket too), `tokens.json` version 5, the lines on the log, the
             limits' numbers (60 calls a minute for an app key, 20 refused
             calls; at once 4 calls to one MCP, over everybody, and 16 in
             all, 8 in an app that runs Lorefile inside it; 20 MCPs, 2 MB,
             45 seconds; a look at each MCP's tools once a minute; the log's
             90 days), the sentence a merge's
             card adds for the owner, `ServeOptions::team_tools` with
             `TeamTools`, `TeamToolsLists`, `TeamToolsLock`, `TeamToolsLog`,
             `TeamToolsLimits`, `TeamToolsRecord`, `TeamToolsCaller`,
             `TeamToolsWho` and `TeamToolsGives`,
             `HostCaller::team_tools`, `Event::TeamToolCalled`,
             `Event::TeamToolsChanged`, and the refusal sentences.
             What stays: it is off unless the server is started with it;
             nothing set means nothing allowed, for the owner too; the agent
             token, a customer key and a key-making key never reach it; a
             key is never in a space's files, git, an export, a log or an
             answer; and an MCP without a mark counts as production.
Changing    (0.4.27) changing a workspace's spaces on your branch
spaces      (specs/2026-12-18-changing-spaces-on-your-branch.md): a new
             space, a move, a merge and a split on a person's branch, the
             page's `/api/structure…` routes and their answers (the card,
             `publishing`, `suggested`), the records in
             the workspace's files (`workspace-branch-<id>.json`,
             `workspace-publishing.json`, `workspace-suggested-<id>.json`)
             and their layout, the `Lorefile-Move:`
             line on a move's commits, the order of Publish's steps, a
             retired stub's `use: <space>:<kind>:<name>`,
             `propose_patch`'s `move`, `merge_space` and `split_space`,
             `/api/structure/preview`, the card's `other_saves` and
             `after`, `workspace-moving-<id>.json`, the
             `structure_published` event (`Event::StructurePublished`),
             and `lorefile space new | move | merge | split | update |
             status | publish`.
             What stays: a move or a merge never leaves a definition in
             neither place, and an AI's change of structure always waits
             for a person.
Who waits   (0.4.23) who each thing waits for: the events `review_asked`
             and `review_answered` (`Event::ReviewAsked`,
             `Event::ReviewAnswered`), `for` (`waits_for`) and `page` on
             `proposal_created`, `GET /api/needs?for=me` and its answer,
             `needs_you`'s `for_you`, and the page's For you tab. None of
             it adds a file to a space or to `.lorefile/`, and Lorefile
             sends no mail.
Templates   (0.4.27) business templates: the `templates/` folder and what
             each template holds (its entities, words, guardrails,
             questions and suggested packs may change in any release; a
             space already made from one never changes), `lorefile
             templates`, `lorefile init --template`, `from:
             "template:…"` on `POST /api/spaces` and `Source::Templates`,
             the `list_templates` tool and its answer (each template's
             `with`), the line an empty space's `summary` adds naming it,
             the `propose_patch` op `add_template` and its answer's `kept`
             and `left_out`, a save's `open_questions_more`, the
             manifest's `extra.started_from` (written by Lorefile; a change
             to it always waits for a person), and in Rust `Template` (its
             `with` too), `Template::list` and
             `Space::create_from_templates`.

## Internal

Everything under `.lorefile/`, `.lorefile/migrate-backup/` included. The
web page and its `/api/*`. The SQL names behind the data
door's views. The wording of every message and every tool description.
`lorefile::__cli_main` and `lorefile::__cli_main_from` (0.4.25), hidden from
the library's docs (the program's doors, the second for the Python
package's `lorefile` command). The Python package's native module
`lorefile._lorefile` and its `lorefile._cli`. The Node package's native
files (each `@lorefile/<platform>` package's `.node` and what it exports,
such as `NativeSpace` and `cliMain`; they check no caller, as code in the
same process is trusted: use `require("lorefile")`), its `native.js`, and
how its `lorefile` command finds the program.

## Not covered

Rows outside a space's folder read through the library (`--data-dir` is the
program's), and every other function the program has that the library
doesn't (`specs/2026-12-03-library-crate.md`, decision 1). Cargo feature
names (`cli`, `serve`, `duckdb`, `rdf`, `xlsx`).

Cargo feature names, and which packs a build made with `choose-packs`
carries: a space that uses a pack such a build left out is refused in one
sentence.

The plan, and why, is in `specs/2026-12-02-format-freeze.md` and
`specs/2026-12-02-format-5.md`; the library's in
`specs/2026-12-03-library-crate.md`.
