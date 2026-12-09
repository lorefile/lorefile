# Export a space to one file, and load it back (#99)

Status: agreed on 2026-12-09, for 0.4.8. Written against PR #96 (`ed9636c`) before anything was built. Vinay said "Yes, your picks" to the three choices marked **[Vinay 1]** to **[Vinay 3]** the same evening: past changes are a list to read (A), a private definition in a shared file stops the export, and grades and people.yaml load only with `--keep-grades`. The rest are recommended defaults. Sizes are my estimates, tests included. Examples are made up.

## The two commands

```
$ lorefile export --dir acme-shop --to acme.tar
Wrote acme.tar: 14 YAML files, 3 proposals, 220 past changes.
Left out, private: 2 files under private/ and 1 proposal. Add --include-private to write them.

$ lorefile import --from acme.tar --into spaces/acme
Loaded acme-shop into spaces/acme: 14 YAML files, 3 proposals waiting, 220 past changes to read.
Nobody here has approved these definitions yet: grades in the file were not loaded (--keep-grades, only for your own export).
```

`--to` is the flag the issue shows; `--from` pairs with it. Refusals, each with nothing written:

```
acme.tar exists already; pick another name
types/patron.yaml holds a private definition (Patron): move the file to private/, or add --include-private   [Vinay 2]
this space is format 4: run `lorefile migrate` first
spaces/acme holds a space already; load into a new or empty folder
acme.tar is refused: space/../../.ssh/config is a path with .. in it
acme.tar is refused: space/types/a.yaml is a symlink; only plain files are read
acme.tar was written by a newer Lorefile (file version 2); this copy reads 1
the space in acme.tar has 2 errors, so it was not loaded: E001 there is no space `base` beside this one …
```

## 1. What is in it, and what is trusted

| Entry | What it holds | On loading |
|---|---|---|
| `lorefile.json` (first) | file version 1, format 5, the space's name, counts | checked; counts are never believed |
| `space/…` | the YAML files the loader reads, as written | through the save gate, as one change |
| `space/trust.yaml`, `space/people.yaml` | grades; teams and spellings | only with `--keep-grades` **[Vinay 3]** |
| `proposals.jsonl` | what each waiting proposal would do, why, and who sent it | made again as new proposals |
| `changes.jsonl` | past changes **[Vinay 1]** | read-only; proves nothing |

Never written or read: `.lorefile/` (it holds the sign-in), `.git/` (hooks, settings, a remote's password), `data/`, hidden files, anything that is not YAML.

**The file may come from a stranger.** The reader:

- **unpacks nothing to disk.** It reads entries into memory, and only the save gate writes;
- **takes plain files at the names above only.** A link, device, pipe, sparse file or other name refuses the whole file, where the example download skips hidden names;
- **fences each path** with `safe_rel_path`. It also refuses a name that comes twice, twice but for upper and lower case (one file on a Mac), or that Windows can't hold (`con.yaml`, a `:`);
- **has limits:** 256 MB for the file (checked before reading, so no header can ask for more), 20,000 entries, 16 MB a YAML file (a large space's `trust.yaml` runs to several MB), 500 proposals of up to 5 MB each (a bundle's limit), 10,000 past changes of up to 4 KB each. The export keeps to the same limits and says what it left out, so it never writes a file that can't be loaded;
- **makes each proposal again** by the tool an agent calls, edits off, from its ops or files and its reason, under a new id, always waiting. So the file has an agent's powers and no more. Its sender always reads as an agent's, from a file: `agent via file (crm-agent)`. Approvals (a forged "1 of 2"), decisions, branches, snapshots and old check results are never read. One the tool refuses is left out and counted. An agent's report of a check is one of these without `--keep-grades`: it is about a definition somebody here accepted;
- **calls no address.** Loading reads no rows, and remote sources are refused today already.

Grades matter most here: without `--keep-grades`, agents see a stranger's definitions as not approved by anyone, as after every other import.

## 2. Past changes [Vinay 1]

| | A. A list to read | B. History made again | C. The git data itself |
|---|---|---|---|
| In the file | date, who, one sentence, file names | also each change's file texts | the repository's objects |
| Into a folder | read on the History page | read; Undo; Push to a **new** address | read; Undo; Push to the **same** address |
| Into an app's store | the same list | the list only | the list only |
| Older private text | no file text travels; names are masked (below) | must be found and cut: carry only changes newer than the last one that holds any | all of it travels, so refused unless `--include-private` |
| From a stranger | text only | text we commit ourselves | git objects we did not make |
| Works when the space shares a repository | yes | yes, this space's files only | no: other spaces' files would travel |
| Extra work | about 500 lines | about 1,200 lines | about 1,200 lines, two new `History` calls |

**Pick: A.** It is what the issue shows ("220 history entries"), it acts the same in a folder and a store, and it can't leak old file text. A loaded folder starts a new history with "Loaded acme-shop from acme.tar", and Undo works from there on. Someone who needs the real history can share the git address, as today. B can be added later under file version 2.

The list is kept apart from the activity log, in `.lorefile/earlier.jsonl`. The log feeds the area review dates, "who changed this last" and the People list, so a stranger's line there would count as a real accept. History shows the list under its own heading, "Before this copy", with no Undo.

## 3. Private definitions

Without `--include-private`:

- **Files under `private/` are left out and counted.** The rest still compiles: E041 already makes sure shared files need nothing from `private/`.
- **A private definition inside a shared file stops the export**, with the fix Push names **[Vinay 2]**. Cutting it out means rewriting the file, which loses its comments and layout.
- **A private name in a shared file's prose or comments** reads `(private)`, as in the other exports. The result is compiled before it is written. A grade on a text changed this way no longer matches, and the export says how many.
- **A private name anywhere else** stays as written when it is an ordinary value there (a rule's text, an enum's value), as in the other exports. Where it stands alone as a reference, or shares a line with text that must stay, the export stops and names the file.
- **A proposal** that touches, names or would make a private definition is left out and counted. A run's step texts never travel, asked or not: they stay where the run was saved, as today.
- **A past change** has private names masked: today's, and those found in older versions of the files by Push's own look. **Limit:** a name whose definition was deleted from `private/` left no trace, so it can't be recognised if an old sentence says it. The export says this whenever the space keeps a `private/` folder. When the older versions can't be checked, the list is left out and the export says why. In a folder of spaces with one history, a change that touched another space too reads "Changed 1 file here, and other spaces".

With `--include-private` everything travels, and the command says that the file is now private.

## 4. The program reads the file, the library does not

The reader and writer are one module, `src/onefile.rs`, built only with the `cli` feature, which has `tar` already. The library's dependencies don't change, and CI keeps checking that.

An app with its own store loads a file in two steps: `lorefile import` into a folder, then `Space::load(folder)?.copy_to(store, &who)`. For this, `copy_to` carries the list of past changes too: `StateStore` gets two provided methods that keep nothing by default, so no store must change. A tar parser of our own in the library is not worth the risk for one saved step.

## 5. How it stacks on PR #96

- **Uses from #96:** `copy_to`'s way through the save gate, `Space::history`, `StateStore`.
- **New:** `src/onefile.rs` with its tests in `src/onefile_tests.rs` (the module is private to the crate), and `tests/onefile.rs` for the two commands.
- **Changed:** `src/cli.rs` and `stability/cli.txt` (#98 changes both), `src/api.rs` and `src/store.rs` (#96), `src/serve.rs` and `src/ui/index.html` (History's list; #97 and #98 change both), `src/lib.rs`, `src/edit.rs` (`once_private`, beside Push's look), STABILITY.md rule 11, README, CHANGELOG. Not `src/history/`, not the file format.
- **Start:** it can begin before #96 merges, on a local branch from #96, with the reader, the writer and their tests, which touch no shared file. The command line and the History page wait for #97 and #98. Main takes squash merges and nobody force-pushes, so the PR is opened from a fresh branch off main once #96 is in.
- **Size:** about 1,500 lines for files and proposals both ways, plus section 2's choice.

## 6. Tests that must exist

- **Round trip** on every shipped example: the same YAML bytes, the same answers, the same waiting proposals.
- **A hostile file per refusal above**, each leaving the target untouched, plus a forged approval, a forged grade and a forged "accepted 412 definitions in Baggage" that count for nothing.
- **Private:** no private name or text anywhere in the bytes of a default export of `tests/fixtures/private`, its proposals and past changes included.
- **Loading** starts no process but history's own, opens no connection, and stops cleanly at each limit.

## Out of scope

Rows; loading into a space that has content; encryption or signing (the file proves nothing about who wrote it); compression; a button on the page.

## As built (2026-12-10)

As designed, with these points settled while building:

- **The file goes outside the space's folder.** `--to` refuses a path inside it, as `export --markdown` does: what lies in the folder is committed with it, and Share pushes that. The file is made new, never over another or through a link.
- **A load beside other spaces in one repository** joins that history, as a new space does, and asks it first: a file it can't commit (a git filter, #97) refuses the load with nothing written.
- **The list of past changes** is read and written by the library (`store::past`), since the page and `copy_to` need it without `cli`. The two `StateStore` methods are `earlier` and `put_earlier`. `copy_to` carries the list a space came with; its own history stays where it is, as #96 says.
- **The list a space came with** is masked like its own changes when it travels on: today's private names, those that were private once, and no path under `private/`.
- **Text from the file** is printed through `sync::for_terminal`, and no command to paste is printed at all.

After the engineer review of `3658d40`:

- **A file cut short is refused.** A tar cut between two entries reads as a whole one, so the reader holds the file to the counts in `lorefile.json` and to its last entry. The counts are still never believed for anything else.
- **The file appears whole** (`edit::write_new`): written beside its name, then given the name only if nothing has it.
- **The export says what it leaves out:** a draft by its owner's name, past changes beyond 10,000, empty YAML files. The README lists what a file never holds.
- **The look for names that were private once** can't be skipped when nothing ever was: knowing that takes the same reading. Measured on 3,000 to 5,000 changes it took 5 to 15 seconds in a debug build, far from its 90, but up to 1.4 GB of memory. It now reads older versions 50 at a time, for Push too.

After the security review of `3658d40`:

- **A decision's claim of acceptance** (`accepted_on`, `approved_by`, `confirmed_by`, `confirmed_in`, `reported_by` under its `extra:`) is taken out on loading without `--keep-grades`, as it is from a proposal. Only those lines change, and the result has to read back as the same file without them; where the lines can't be found, the file is written again without its comments, and the import says so. The compiled space is asked once more, and a claim still there refuses the file.
- **Each message is printed on one line** (`sync::one_line`): a name with a line break in it can't pass for a line of Lorefile's own.
- **Past changes are those that touched the space's YAML**, with those files only: a repository may hold other work.
- **`copy_to` masks the list as the export does**, `--to` refuses any space's folder, and a file with private definitions is readable by its owner only.
