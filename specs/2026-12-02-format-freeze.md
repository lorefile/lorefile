# The format freeze: the promise, the rules and the mechanisms

Status: a design, not built. Nothing here is decided until the "Decisions to confirm" at the end are answered. It covers issues #17 (the stability promise), #18 (previews and a describe-only slot), #19 (format 4 isn't marked everywhere) and the parts of #13 (`lorefile migrate`) that the rules depend on.

This is phase 1 of three:

- **Phase 1 (this spec):** the rules, and the mechanisms that make them hold.
- **Phase 2 (another spec):** features that fit format 4, for 0.3.5 and 0.4.0.
- **Phase 3 (another spec):** everything format 5 contains, including `approvals:` and `may_be_called_by` on actions (#14), `private:` (#15) and the migrate steps.

Every example below is made up: a shop, its contractor, an agency.

## Why

Four format numbers shipped in five days: format 1 in 0.1.0 (27 Nov 2026), 2 in 0.2.0, 3 in 0.3.0, 4 in 0.3.4 (1 Dec).

Lorefile refuses any key it doesn't know. That is on purpose: a copy that quietly skipped a rule could let an agent act when it shouldn't. The cost is that every new key has meant a new number, and every copy that reads a space has had to upgrade.

The plan the owner approved:

- Lorefile 0.3.x and 0.4.x stay on **format 4**. (0.4.0 is the hosted release.)
- Lorefile 1.0 brings **format 5**, once. It batches every key that changes meaning (#14, #15) with previews and the describe-only slot (#18) and `lorefile migrate` (#13).
- Every 1.x release stays on format 5.

Why not freeze format 4 today: #14 and #15 need new keys, and a describe-only slot only helps if it is in the frozen format from the first frozen release. A slot added in 1.3 would be an unknown key to 1.0.

The product rules this spec keeps:

- The ontology is not the data.
- Lorefile never executes an action and never holds a credential.
- Agents propose and people accept.
- An unknown key is an error. Nothing here loosens that; previews and the slot are known keys.

## What changes, in one table

| | Today (0.3.4) | 0.3.5 and 0.4.x | 1.x |
|---|---|---|---|
| Format number | 4, the fourth in five days | 4, fixed | 5, fixed |
| A new key | new format number | not possible | a preview, or `extra:` |
| What marks a space format 4 | the new YAML keys only | keys, rule functions, `sql:` templates, rules on a field set | (every space is format 5) |
| List of allowed keys | the Rust structs, nowhere else | generated, checked in, CI fails on any change | same, for format 5 |
| MCP tools and arguments | may change, nothing written | may change; every change shows in a checked-in list | stable ones can't be removed or change meaning |
| A fix that changes a check's answer | changelog, sometimes a warning | changelog, a warning, a pinned test | same, plus a way to say "seen" |
| Written promise | none | `STABILITY.md` for 0.x | `STABILITY.md` for 1.x |

---

## Step 1: the written promise (`STABILITY.md`)

One file at the root of the repository, linked from the README's "The format number" section. It has two versions. The 0.x text ships with 0.3.5. The 1.x text replaces it in 1.0.

### 1a. The text for 0.x

```markdown
# Stability

Lorefile is at 0.x. This page says the little that is promised before 1.0,
and what will be promised from 1.0.

## Promised until 1.0

- **The file format stays at format 4.** Lorefile 0.3.4 and every later 0.x
  release read and write format 4. No 0.x release adds a key, a value a key
  may take, a kind of file, or a function to the rule language. The full
  list is in `stability/format-4.txt`, generated from the code.
- **An older copy never misreads a newer space.** A copy that can't read a
  space's format refuses it in one sentence (E019).
- **A fix that changes what a check answers is announced.** It is in the
  CHANGELOG under "Checks whose answer changes", and `lorefile validate`
  names each check it changes in your space.
- **Guardrail ids never change.** Names can.

## May still change before 1.0

- MCP tools, their arguments and their answer fields. Every change is in the
  CHANGELOG. `stability/mcp.txt` is the list as it stands.
- CLI commands and flags.
- The meaning of an E or W code. New codes are added often.
- The wording of every message and tool description.
- The web page, its `/api/*`, everything under `.lorefile/`, and the layout
  of `trust.yaml` and `people.yaml` (Lorefile writes those two itself).
- The `lorefile:` vocabulary in Turtle and the Lorefile part of an Ossie
  export.

## What 1.0 will bring

Format 5, once, with `lorefile migrate` to move a space to it. Every 1.x
release stays on format 5. This page then lists what is stable,
experimental and internal.
```

### 1b. The text for 1.x

The lists below are a first draft of who goes where. Phase 3 fills in the format 5 keys; decision 2 asks for the tool list.

```markdown
# Stability (Lorefile 1.x)

Three levels:

- **Stable**: not removed, not renamed, and its meaning does not change,
  until Lorefile 2.0. Things may be added beside it.
- **Experimental**: may change or go in any 1.x release. The CHANGELOG says
  when.
- **Internal**: not for building on. No notice is given.

## The rules

1. **The file format is format 5 in every 1.x release.** No 1.x release adds
   a key, a value, a kind of file or a rule function, except as a preview
   (rule 4) or under `extra:` (rule 5). `stability/format-5.txt` is the full
   list.
2. **Same space, same verdict.** An unchanged space, asked the same check
   with the same rows, gives the same verdict in every 1.x release. A fix
   that has to break this is listed in the CHANGELOG under "Checks whose
   answer changes", and `lorefile validate` names each check it changes in
   your space (W156) until you say you have seen it.
3. **An older copy never misreads.** It refuses in one sentence: E019 for a
   newer format, E036 for a preview it doesn't have.
4. **A preview is opt-in and may change.** A space turns one on by name in
   `preview:`. A preview may change shape, or be withdrawn, in any 1.x
   release. A copy that can't read the shape a space uses refuses the space;
   it never guesses. Shipped packs never use one.
5. **`extra:` is never read by a check.** Lorefile keeps it, shows it and
   exports it. Nothing under it changes a verdict, a mask, a grade or what a
   check runs.
6. **Stable things leave only at 2.0**, and the last 1.x release before 2.0
   warns about each one a space or a caller still uses.
7. **Answers grow.** A stable answer field is never removed and never
   changes type. New fields may appear in any release: ignore the ones you
   don't know. Where a field takes one of a fixed set of words, the set is
   listed below and does not grow in 1.x.

## Stable

File format
  Every key, value word and rule function in `stability/format-5.txt`.
  Guardrail ids.

MCP tools
  spaces, summary, search, list, describe, constraints_for, validate,
  where_is, match_file, learn_file, propose_patch
  Their arguments are listed per tool in `stability/mcp-1.0.txt`.

  validate arguments   space, action, inputs, kinds, metrics
  validate answer      verdict       one of: pass, warn, fail, unknown
                       summary
                       results[]     id, name, severity, passed, message,
                                     because, error
                       requires_approval_from
                       suggestions[] input, replace_with, label
                       unverified[]
                       notes[]
                       skipped[]     id, name, severity, reason
  propose_patch ops    the ops in `stability/mcp-1.0.txt`, each with its
                       fields

CLI
  validate, check, summary, describe, search, where, rules, new, init,
  export, import, migrate, mcp, serve
  Exit codes: 0 clean, 1 an error was found, 2 the command was wrong.
  `--json` on validate and check answers with the fields above.

Codes
  An E or W code keeps its meaning and is never used for something else.
  New codes may be added. A release never gives an unchanged space a new
  error, except under rule 2.

## Experimental

MCP tools    query, tables, instances (the data door), neighbors, path,
             propose_change, propose_bundle, the `ontology://` resources
CLI          query, tables, instances, neighbors, path, trust, examples,
             preview
Previews     every preview, and every key it adds
Display      the names the web page reads from `extra:` (first: `icon`)
Exports      the `lorefile:` vocabulary in Turtle; the Lorefile part of an
             Ossie export. The portable parts follow their own standards.

## Internal

Everything under `.lorefile/`. The layout of `trust.yaml` and
`people.yaml`. The web page and its `/api/*`. The SQL names behind the data
door's views. The wording of every message and every tool description.

## Not covered

A Rust library. Lorefile ships as a program; if a library crate is ever
published it will have its own page and start as experimental.
```

### 1c. Answers to #17's open questions

1. **Is 1.0 the right moment, or should the promise start in 0.x for a smaller list?** Both. The full promise starts at 1.0. 0.x gets a small one that is cheap to keep: format 4 until 1.0, refuse instead of misread, announce changed answers. (Answered by the owner's comment on #17.)
2. **Are answer fields promised as "will not be removed" only?** Yes, with one addition. Fields may always be added. A field that takes one of a fixed set of words (`verdict`) lists the set, and the set is closed for the major. An agent that switches on `verdict` must not meet a fifth word in 1.4.
3. **Should the library crate share the promise?** No. There is no library today: the crate builds one program, and the tests drive that program. If a library is published it gets its own page and starts experimental. A Rust API freezes far more surface than files and tools do.

### 1d. How a tool says its level

Before:

```
validate
  Check whether an action may be taken with these inputs...
query
  Run ONE read-only SQL statement...
```

After (1.0):

```
validate                              _meta: { "lorefile/level": "stable" }
  Check whether an action may be taken with these inputs...
query                                 _meta: { "lorefile/level": "experimental" }
  [experimental] Run ONE read-only SQL statement...
```

- Every tool carries its level in `_meta`, which a program can read.
- Only experimental tools also say it in the first word of the description. Agents read descriptions, and stable tools shouldn't spend words on it.
- The level comes from one table in `src/mcp.rs`. A tool nobody has put in the table is experimental, the same way a tool nobody marked read-only is a write today (`READ_TOOLS`).

And `lorefile --version`:

```
Before:  lorefile 0.3.4
0.3.5:   lorefile 0.3.5 (file format 4)
1.x:     lorefile 1.2.0 (file format 5; previews: approvals@1)
```

---

## Step 2: the format rule

**The rule.** The format number changes only when the major version changes. Format 4 belongs to 0.x from 0.3.4 on. Format 5 belongs to 1.x.

**What counts as "the format".** Anything a file can say that a copy has to understand:

1. Every key in every kind of file.
2. Every word a key may take from a fixed list: a guardrail's `severity`, a metric's `basis`, a decision's source kind, a field's `sensitivity`, a binding's `convert:`, a function's `auth:`.
3. Every kind of file (what the loader recognises by its top key).
4. Every function and shorthand of the rule language.
5. The small spellings inside a value: `Client?`, `A | B`, `enum[a, b]`, `{{param}}`, `Airside / Stands`.

Items 1 to 4 are generated into a checked-in list (step 4). Item 5 can't be generated, so one fixture space uses every spelling and must keep loading (step 4d).

**What this stops in 0.x.** No new key, no new basis word, no new rule function, in any 0.3.x or 0.4.x release. A phase 2 feature that needs one of these waits for format 5. Phase 2 can still add MCP arguments, CLI flags, warnings, page screens and packs.

**A space's own number.**

| | 0.x | 1.x |
|---|---|---|
| A new space says | the lowest format it needs (1 to 4), as today | `format: 5`, always |
| Lorefile writes a higher number | in the save that brings the first thing that needs it | never: there is one number |
| A space with a lower number | read as it is | read, not written, until migrated (below) |
| A space with a higher number | refused, E019 | refused, E019 |

**1.x and an older space.** Formats 1 to 4 only added things, so every older space is a valid format 4 space. Format 5 will rename things (phase 3). Three ways for 1.x to treat a format 4 space:

- **A. Read, don't write (recommended).** The loader runs the migrate steps (#13: small functions, format N to N+1) on the YAML in memory, then parses the result as format 5. `serve`, MCP reads, `validate` and `check` all work. `validate` warns (W157). A save is refused until a person runs `lorefile migrate`, which writes the same steps to disk as one commit. Lorefile keeps one set of structs, and no file ever holds two formats mixed.
- B. Read and write both formats for all of 1.x. Every edit path would write two spellings. Twice the surface to keep right.
- C. Refuse until migrated. Simple, but upgrading the program stops every agent until someone runs a command.

Before / after, the contractor's laptop upgraded to 1.0 while the shop's space is still format 4:

```
Before (rule C):
  ✗ E019  This space is format 4; Lorefile 1.0 reads format 5. Run `lorefile migrate`.
  (agents get nothing)

After (rule A):
  ! W157  This space is format 4. Lorefile 1.0 reads it as it would be in format 5
          and will not save to it. Run `lorefile migrate --dry-run` to see the
          changes, then `lorefile migrate` to write them as one commit.
  (agents read and check as usual; a save answers with the same sentence)
```

A major reads its own format and every older one this way. Lorefile 2.x would run the 4→5 and 5→6 steps in memory.

**What migrate must do for this spec's rules** (the rest is phase 3):

- `--dry-run` lists every line it would change, and every check whose verdict changes after the move.
- It refuses to write a result that doesn't compile.
- It writes one commit, so History's Undo works.
- It sets `checked_with:` (step 2b) to the version that ran it.
- `serve` and `mcp` never migrate by themselves on start-up. A person runs the command or presses the button on the page.
- Going down a format is a report only (`--to 4 --dry-run`), never a write.

### 2a. Same space, same verdict

**What "verdict" covers.** For an unchanged space, the same rows, the same clock (`LOREFILE_NOW`) and the same values passed:

- whether the space loads without an error;
- each check's verdict (`pass`, `warn`, `fail`, `unknown`);
- which rules a check runs, skips and waives;
- which values are masked. More masking is allowed as a fix. Less is not.

Not covered: the wording of messages and notes, the number of warnings, the order of results.

**When may a fix change one?** Only when the old answer was wrong by what the docs already said, or let through something a rule forbids. Changing what a key means is not a fix. It waits for the next major, or ships as a preview.

**What a fix that changes a verdict must ship with.** All five, checked in the release review:

1. **A changelog entry** under a fixed heading, "### Checks whose answer changes", in the release's Upgrading section. It says what was read before, what is read now, and the direction: *stricter* (a pass may become a fail or unknown) or *looser* (a fail or unknown may become a pass).
2. **A warning from `validate` that names each check it changes in this space.** The fix ships with a small function that finds them, the way W135 found guarded links keyed by one name in 0.3.4.
3. **Where no such function is possible, a note on the check's own answer**, each time it runs, the way 0.3.4's "read as null" notes work. The changelog entry then says "found at check time only".
4. **A pinned test**: a small space where the old verdict and the new one differ, with the new one pinned, and a line in `stability/verdict-changes.toml` (step 4e).
5. **For a looser fix, the owner's yes** in the release review. A fix that lets more through is the dangerous direction.

Before / after, taking 0.3.4's link fix as the model:

```
Before 0.3.4 (how it shipped then; nothing told you which checks moved until you read the changelog):
  $ lorefile check assign_connector --input workspace=W1 --input connector=C9
  pass

After, under this rule:
  $ lorefile validate
  ! W156  Since Lorefile 0.3.4, CN-002 on assign_connector runs when two rows are
          both keyed `id` (it was skipped as "not linked"). A check that passed
          may now stop. Say which field holds the link with `via:`.
          (change 0.3.4-links; CHANGELOG 0.3.4, "Checks whose answer changes")
```

**One standing code.** W156 is the code for "a check answers differently since version X". Each change has a short id (`0.3.4-links`). Existing codes that already do this job (W135) keep their numbers.

### 2b. Saying "seen"

A warning that never goes away gets ignored. Two ways to stop it:

- **A. `checked_with:` in `ontology.yaml` (recommended, format 5).** It holds one version: "a person has read every announced change up to here". `validate` gives W156 only for changes newer than it. It is set by `lorefile migrate`, by a "Seen" button beside the warnings on the page, and by `lorefile validate --seen`. A space without it is read as "nothing seen".
- B. No key. Each warning stays until the space is edited so the fix's finder no longer matches (as W135 stops when a link says `via:`). Works when a fix has a natural file-side answer. Many don't.

```yaml
# ontology.yaml (format 5)
format: 5
checked_with: 1.2.1
```

```
┌ Needs you ──────────────────────────────────────────────────────────────┐
│ 2 checks answer differently since you last looked (Lorefile 1.2.1)      │
│                                                                          │
│  OR-007 on refund_order    stricter   a missing amount now reads as 0    │
│  SH-003 on cancel_order    stricter   a cancelled order no longer passes │
│                                                                          │
│  [ Read what changed ]                              [ Seen, stop asking ]│
└──────────────────────────────────────────────────────────────────────────┘
```

`checked_with:` is a new key, so it can't exist in format 4. In 0.x, option B applies: a W156 stays until the space changes or until `migrate` to format 5 sets the key.

`checked_with:` changes which warnings show. It never changes a verdict.

---

## Step 3: previews and the describe-only slot (#18)

Two ways to say something new inside a frozen format. Both are part of format 5 from 1.0, so every 1.x copy knows them.

| | A preview | `extra:` |
|---|---|---|
| For | a key that changes a verdict, being tried out | a key that only describes |
| Example | `approvals:` on an action | an icon on an entity |
| Turned on by | the space, by name, in `preview:` | nothing: always allowed |
| A copy that doesn't know it | refuses the space in one sentence | keeps it and carries on |
| Read by checks | yes | never |
| May change in a minor release | yes | Lorefile never reads it, so there is nothing to change |
| In shipped packs | never | allowed |

### 3a. Previews

**Syntax.**

```yaml
# ontology.yaml
format: 5
preview: [approvals]          # the same as approvals@1
```

```yaml
# actions/refund_order.yaml
action: refund_order
approvals:                    # allowed only because the space names the preview
  - { when: amount <= 500, by: Store manager }
```

- `preview:` is a list of names. A name may carry a revision: `approvals@2`. No revision means `@1`. Lorefile always writes the revision when it writes the list.
- A preview's keys are real, strict keys in the code. They are errors unless the space names the preview.
- The program holds one table of previews: name, revision, the keys it adds, the version it arrived in, and its state (`current`, `replaced by approvals@2`, `withdrawn`, `stable since 2.0`).
- The check that a preview key is allowed runs on the YAML before it is parsed, from that table. So no preview can forget its own gate.

**Why a revision** (#18's open question 4). A preview may change shape. Without a revision, Lorefile 1.2 could load a space written for 1.3's shape of `approvals:` and read the same keys with a different meaning. That is the silent misread the strict format exists to prevent. With `approvals@2` in the list, 1.2 refuses in one sentence.

**Who turns one on.** A person. Lorefile never writes a name into `preview:` by itself, unlike the format number in 0.x. Turning a preview on means older copies stop reading the space, so it is a decision.

- On the page: Settings › Previews.
- On the CLI: `lorefile preview list`, `lorefile preview on approvals`, `lorefile preview off approvals`.
- By hand: edit `ontology.yaml`.
- An agent can propose it (`propose_patch` op `set_preview {name, on}`). It always waits for a person, even when the server allows edits, the way a skip does.

**The new error and warnings.**

| Code | When | Words |
|---|---|---|
| E036 | The space names a preview this copy doesn't have: an unknown name, a newer revision, or one this copy has replaced or withdrawn | "This space turns on preview `approvals`, which Lorefile 1.0 doesn't have. Upgrade to 1.2 or later, or take `approvals` out of `preview:` in ontology.yaml." |
| E037 | A file uses a preview's key and the space doesn't name the preview | "`approvals:` on action refund_order is a preview. Turn it on with `lorefile preview on approvals`, or take the key out." |
| W153 | A preview is on | "preview `approvals@1` is on: it may change or be withdrawn before Lorefile 2.0, and copies older than 1.2 will not read this space" |
| W154 | A preview is on and nothing in the space uses it | "preview `approvals` is on and nothing uses it: take it out of `preview:` so older copies read this space again" |

E036 replaces the unknown-key errors that would follow it, the same way E019 does today (`loader.rs` drops the "unknown field" problems once it knows the format is newer). The other forms of E036:

```
A newer revision:
✗ E036  This space uses preview `approvals@2`; Lorefile 1.2 has `approvals@1`.
        Upgrade to 1.3 or later.

Replaced (opening an @1 space with 1.3):
✗ E036  Preview `approvals@1` was replaced by `approvals@2` in Lorefile 1.3.
        Run `lorefile migrate --preview approvals` to move this space to it.

Withdrawn:
✗ E036  Preview `approvals` was withdrawn in Lorefile 1.4. Take it out of
        `preview:` and remove the 3 places that use it (listed below).
```

Lorefile 1.0 opening the shop's space, before and after:

```
Before (no previews; the key is just unknown):
✗ E001  actions/refund_order.yaml: parsing action: unknown field `approvals`, expected one of `action`, `description`, …

After:
✗ E036  This space turns on preview `approvals`, which Lorefile 1.0 doesn't have.
        Upgrade to 1.2 or later, or take `approvals` out of `preview:` in ontology.yaml.
```

Lorefile 1.2 opening it:

```
! W153  preview `approvals@1` is on: it may change or be withdrawn before
        Lorefile 2.0, and copies older than 1.2 will not read this space
```

**What happens to a preview at the next major** (#18's open question 2). Its own decision, never by default. Each preview gets one of three outcomes, written in the major's changelog:

- **Becomes stable.** It is a normal key in the next format. `lorefile migrate` rewrites it if the shape changed and takes the name out of `preview:`.
- **Stays a preview** in the next major.
- **Withdrawn.** `migrate --dry-run` lists every use and refuses to write until they are gone.

"By default" would turn a try-out into a promise without anyone saying yes.

**Within a major**, a preview may be replaced by a new revision or withdrawn. The copy that does so refuses the old shape with E036; it never keeps reading it differently. So upgrading Lorefile inside 1.x can stop a space that uses a preview. That is what W153 says, and it is why packs never use one.

**How each part of Lorefile treats a preview.**

| Part | Behaviour |
|---|---|
| Packs | Never use one. A test loads every shipped pack and example and fails on a `preview:` key. |
| A space built on another (`uses:`) | If the base uses a preview, this space must name it too. Otherwise E037, naming the base. |
| `validate`, `check` | The preview's keys count. A check answer that read a preview key lists it: `previews: ["approvals@1"]`, and the CLI prints "read with preview approvals@1". |
| `summary`, `describe` (MCP and CLI) | `summary` says which previews are on. `describe` returns preview keys with a `preview` mark beside them. |
| `propose_patch` | An op that writes a preview key is refused, in words, while the preview is off. With it on, the op works as any other. |
| `propose_change`, `propose_bundle` | Text that uses a preview key while the preview is off fails the usual compile (E037). A change to the `preview:` line itself always waits for a person. |
| Sheets import | A workbook can't turn a preview on. A column for a preview key is read only when the space already names the preview; otherwise it is listed as "not read", as an unknown column is today. |
| Ossie export | `preview: [approvals@1]` and the preview's keys travel inside the Lorefile part (`nonportable_extensions`, `vendor_name: lorefile`), where Lorefile's own definitions already go. Nothing preview goes into a portable part. |
| Turtle export | The space's node says `lorefile:preview "approvals@1"`. A preview's terms use their own namespace, one per revision (`…/preview/approvals/1#when`), never the main `lorefile:` vocabulary. A stable term is then never redefined, and another tool can see what is provisional. |
| SHACL export | A preview that changes a verdict isn't written as a shape. The export's notes say which rules were left out and why. |
| Import (Ossie or Turtle) | An import that names a preview this copy doesn't have is refused with E036's sentence. One it has is imported with the preview on, and the import's notes say so. |
| The web page | Settings › Previews lists them. A definition that uses a preview key shows a small "preview" tag. Wireframe below. |

(#18's open question 3, how a preview travels in an export, is the Ossie and Turtle rows.)

```
Settings › Previews
┌──────────────────────────────────────────────────────────────────────────┐
│ Previews are features being tried out. They may change or be withdrawn   │
│ before Lorefile 2.0. Copies of Lorefile that don't have a preview will   │
│ not read this space while it is on.                                      │
│                                                                          │
│  approvals@1    since 1.2    [ On  ]   used by 3 actions                 │
│    Who approves an action, by its inputs.                                │
│                                                                          │
│  private@1      since 1.3    [ Off ]                                     │
│    Definitions only some people and agents can read.                     │
│                                                                          │
│  Turning one on is saved as a change to ontology.yaml.                   │
└──────────────────────────────────────────────────────────────────────────┘

actions › refund_order
┌──────────────────────────────────────────────────────────────────────────┐
│ refund_order                                                             │
│ Approval   Store manager when amount <= 500            [preview]         │
└──────────────────────────────────────────────────────────────────────────┘
```

### 3b. The describe-only slot

**Two ways to spell it** (#18's open question 1):

- **A. One `extra:` map on each definition (recommended).**
- B. Any key that starts with `x-`, as OpenAPI does.

```yaml
# A: extra                          # B: x- keys
type: Order                         type: Order
description: One order.             description: One order.
extra:                              x-icon: cart
  icon: cart                        x-erp-table: VBAK
  erp_table: VBAK
```

Why A:

- Lorefile's files stay strict the way they are today. Each struct says "no unknown keys" and gets one more known key. With B, each struct has to accept unknown keys and then check their prefix by hand. The "unknown key" error would move out of the parser, and a mistake there is exactly the hole the strict format closes.
- The generated key list (step 4) shows one line per definition, `type.extra = any plain values`. With B it needs a pattern.
- A typo is still caught. `severty: block` is an error under both. `x-severity: block` under B looks like it might work; under A it has to be written inside `extra:`, which reads as what it is.
- Everything extra sits in one place when a person reads the file.

The cost of A: one more level of indent, and it isn't the spelling OpenAPI users know.

**Where it is allowed.** On the space (`ontology.yaml`), an area and a sub-area, an entity, a field (in its long form), a link, a field set, a guardrail, an action, a metric and a variant, a function, a source, a word, a decision.

**What it may hold.** Plain values only: text, a number, true or false, or a list of those. Up to 20 keys and 2,000 characters per definition. It is not a place for rows, long documents or anything secret. The ontology is not the data.

**What Lorefile does with it.**

| Part | Behaviour |
|---|---|
| Checks, verdicts, masks, grades | Never read it. The rule language can't reach it. |
| Rewrites (page edits, `propose_patch`) | Keep it exactly, as comments are kept today. |
| `describe` (MCP and CLI) | Returns it as `extra`. |
| `summary`, `search`, `list` | Don't show it and don't search it. (It would spend an agent's answer budget on things no check reads.) |
| `propose_patch` | A new op, `set_extra {kind, name, key, value}`. An empty value removes the key. |
| Sheets | A column named `extra.icon` reads into `extra: {icon: …}`, and a sheets export writes one column per key in use. |
| Ossie export | Travels in the Lorefile part with the rest of the definition. |
| Turtle export | One triple per definition: `lorefile:extra` with the map as a JSON literal. It comes back exactly, and no other tool is invited to read meaning into it. |
| The web page | Shows it on the definition's About tab under "Extra · not read by any check". The page may read a few names from it for display (first: `icon`). Those names are listed as experimental in `STABILITY.md`. |
| Packs | May use it. |
| `uses:` with a prefix | Keys and values are left as written. |

Before / after, the icon on the shop's areas:

```
Before (0.3.4, and any format without the slot):
  types/order.yaml:  icon: cart
  ✗ E001  types/order.yaml: parsing type: unknown field `icon`, expected one of …

After (format 5, every 1.x copy):
  types/order.yaml:  extra: { icon: cart }
  Lorefile 1.0: loads, keeps it, shows it under Extra.
  Lorefile 1.3: the same, and the page draws the icon.
```

```
Order › About
┌──────────────────────────────────────────────────────────────────────────┐
│ Order                                          One order from the shop.  │
│ …                                                                        │
│ Extra · not read by any check                                            │
│   icon        cart                                                       │
│   erp_table   VBAK                                                       │
└──────────────────────────────────────────────────────────────────────────┘
```

**The new error and warning.**

| Code | When | Words |
|---|---|---|
| E038 | `extra:` holds something it can't: a nested map, more than 20 keys, more than 2,000 characters | "`extra:` on entity Order holds a map under `layout`. It takes text, numbers, true or false, or a list of them." |
| W155 | A key under `extra:` is spelled like a real key of that definition | "`extra.severity` on guardrail OR-004 is not read by any check. If you meant the guardrail's severity, write `severity:` beside `rule:`." |

W155 matters. The danger of a describe-only slot is a person writing a rule into it and believing it holds.

**Giving an `extra` name real meaning later** is a new real key, at a major version or as a preview. `migrate` can then offer to move `extra.icon` to `icon:`. Until then the page reading `extra.icon` to draw a picture is display, not meaning: a copy that ignores it gives every check the same answer.

**A source's settings stay open.** A source already keeps every key it doesn't know as a setting (`account`, `database`, `host`), on purpose. That doesn't change. `extra:` on a source becomes a known key in format 5; `migrate --dry-run` names any format 4 source that already has a setting called `extra`.

---

## Step 4: the guard

The promise is only as good as the test that catches a break. Today the list of allowed keys exists only as Rust structs. Nobody reviewing a pull request can see "this adds a key".

### 4a. The list of every allowed key, generated

**Where it comes from.** Every file is parsed by serde into the structs in `src/schema.rs`: 53 of them marked "no unknown keys", plus `SourceDef`, which keeps unknown keys as settings. Two ways to turn them into a list:

- **A. A schema derived beside the parser (recommended).** Each struct that derives `Deserialize` also derives a JSON Schema, in test builds only (`schemars`, as a dev-dependency, so the shipped program is unchanged). The derive reads the same serde attributes the parser does: renames, defaults, skipped fields, `flatten`, strictness. It follows nested structs by itself, so the list starts from the 20 or so file shapes the loader recognises and reaches everything under them. A field whose type is "any YAML" (`does:`, `params:`, inline rows) has no schema of its own, so the code won't compile until someone writes what it takes. A gap can't be silent.
- B. Ask serde directly. A strict struct, given a key it doesn't know, answers "unknown field, expected one of `a`, `b`, `c`". A test can collect that for each struct. No dependency. But it doesn't follow nesting, so someone keeps a list of structs by hand, and a second test has to check that list against the source.

Under A, a second test still asks serde (B's trick) for each strict struct and compares the two lists. If the schema and the parser ever disagree, CI fails. The list is then generated from the structs and checked against the parser itself.

**What goes in the list besides keys.** All from the code's own constants, never typed again:

- the words a key may take (`Severity`, `Basis`, `DECISION_SOURCES`, `FUNCTION_AUTH`, `SOURCE_AUTHORITY`, the `convert:` names, the value types an input takes);
- the rule language's functions (`KNOWN_FUNCTIONS` in `src/rules.rs`) and its three shorthands;
- the kinds of file, from the loader's own list of top keys;
- which structs are strict.

**What it looks like.** Plain text, one line per thing, sorted, so a diff reads well:

```
# stability/format-4.txt
# Generated by `LOREFILE_BLESS=1 cargo test surface`. Don't edit by hand.
file    action | actions | connection | constraints | field_set | …
action                                    strict
action.action                             text, required
action.checks[]                           text
action.does                               text | list of {when, function, with}
action.inputs.*                           text | {type, optional, values, description}
action.requires_approval_from             text
…
constraint.severity                       one of: block, warn, info
metric.basis                              one of: transactional, attributed, modelled, experimental, self_reported, contracted, scheduled, allocated, quoted
ontology.format                           whole number
source.*                                  any (a source's settings are open)
…
rule    fn accepted
rule    fn count          (shorthand)
rule    fn today
…
```

**Where it is checked in.** A new folder, `stability/`:

| File | Holds | Rule |
|---|---|---|
| `stability/format-4.txt` | every key, word, file kind and rule function of format 4 | frozen from 0.3.5 |
| `stability/format-5.txt` | the same for format 5 | frozen from 1.0.0 |
| `stability/previews.txt` | each preview's keys, in a block per `name@revision` | a released block never changes; new blocks may be added |
| `stability/mcp.txt` | every MCP tool, argument, word list and level, as it stands | always equals the code |
| `stability/mcp-1.0.txt` | the same, as it stood at 1.0.0 | frozen; every stable line must still be in `mcp.txt` |
| `stability/answers.txt` | the fields each stable tool returned on the fixture space | as `mcp.txt`, with its own `-1.0` copy |
| `stability/cli.txt` | every command and flag, from clap | as `mcp.txt` |
| `stability/codes.txt` | every E and W code | a code is never removed or reused |
| `stability/verdict-changes.toml` | every announced verdict change (step 4e) | lines are only added |

### 4b. The CI test that fails on any addition or removal

Three parts. All three are needed.

1. **The list equals the code.** `cargo test` generates the list for the format the code says (`schema::FORMAT`) and compares it with `stability/format-<FORMAT>.txt`. Any difference fails, in either direction, and prints the lines:

   ```
   FAILED surface::the_format_is_frozen

   The file format changed. Format 4 is frozen until Lorefile 1.0.

     + action.approvals[]                      list of {when, by}
     + action.approvals[].when                 text

   A new key needs format 5 (Lorefile 1.0), a preview, or `extra:`.
   See STABILITY.md and specs/2026-12-02-format-freeze.md, step 2.
   ```

2. **A released list can't be edited.** The first test alone is beaten by regenerating the file. So a CI step compares each `stability/format-N.txt` with the same file at the newest release tag (one without a pre-release suffix). If the file exists there and differs, the job fails. Lists for a format that hasn't shipped yet (`format-5.txt` while 1.0 is being built) may change freely.

   ```
   FAILED: stability/format-4.txt differs from the one released in v0.3.5.
   A released format's list is never edited.
   ```

3. **The number follows the major.** One table in the code says major 0 is format 4 and major 1 is format 5. A test fails when `FORMAT` and the major version in `Cargo.toml` don't agree. So the only way to change the list is to change the major version, which nobody does by accident.

`src/rdf.rs` keeps its own copy of the number (`FORMAT_VERSION`). The same test checks it equals `schema::FORMAT`, or the copy is removed.

**For previews** (1.x): the generator splits the keys by the preview table. Keys in the table go to `previews.txt`; the rest must equal `format-5.txt`. A key added to a struct and not to the table lands in the frozen list and fails part 1. So a new key has to be declared a preview. CI treats each `name@revision` block in `previews.txt` as part 2 treats a format: once released, never edited.

### 4c. The MCP check (#17)

#17 proposed `stable_tools_still_exist`. It only catches a removal. The rule needs more, because additions are allowed here and removals are not:

- `stability/mcp.txt` is generated from `mcp::tool_definitions()`: each tool, its level, each argument with its type, whether it is required, and each word list.

  ```
  validate   stable        action     text, required
  validate   stable        inputs     map
  validate   stable        kinds      map
  validate   stable        metrics    map
  list       stable        kind       one of: entity, link, guardrail, action, metric, function, source, word, area, decision, required
  query      experimental  sql        text, required
  ```

- **Test 1: it equals the code.** Any change to a tool shows up in the pull request as a changed line in this file. Nothing changes unseen. (0.x and 1.x.)
- **Test 2: nothing stable is lost.** (1.x.) For every stable line in `mcp-1.0.txt`: the tool still exists and is still stable; the argument still exists with the same type; a word list still has every word it had; nothing optional became required; and no new required argument was added to a stable tool.
- **Answer fields.** Answers are built by hand in many places, so there is no struct to read them from. Instead the test calls each stable tool on the fixture space (4d) and writes down every field path it got back (`validate: verdict`, `validate: results[].id`). Test 2 then checks every path in `answers-1.0.txt` is still returned, and that `verdict` only ever takes its four words.
- **`propose_patch`'s ops.** Today each op's fields are named only in the tool's long description, where no test can see them. For 1.0, one table in the code lists each op and its fields; the description and the list are both built from it.
- **CLI.** `cli.txt` is generated from clap, the same two tests.
- **Codes.** `codes.txt` is generated from the code literals in `src/`. The test fails if a code leaves the list, if `review.rs`'s hand-kept `CODES` array or the README's table lacks one, or if two messages share a code that the table says means one thing.

### 4d. The fixture that says everything

Some of the format is spelling inside a value (`Client?`, `A | B`, `enum[a, b]`, `2026-11-01|NYC`, `{{input.field}}`). No generator sees that. So:

- `tests/fixtures/format4-everything/` is one made-up space that uses every key in `format-4.txt` at least once and every spelling at least once.
- A test fails if a key in the list is not used by the fixture. A new key can't arrive without its example.
- It must load with no errors in every release that reads format 4, which includes 1.x through the in-memory steps.
- Format 5 gets its own (`format5-everything/`) in 1.0.

### 4e. Pinned verdicts

"Same space, same verdict" needs a test of its own.

- `tests/fixtures/verdicts/` holds a list of checks: a space (the everything fixture, every shipped example and pack), an action, the inputs, a fixed clock, and the verdict with the ids of the rules that ran.
- The test runs them all and compares.
- A difference fails unless `stability/verdict-changes.toml` has a line for it:

  ```toml
  [[change]]
  id        = "0.3.6-null-amount"
  since     = "0.3.6"
  direction = "stricter"
  warning   = "W156"
  changelog = "A missing amount now reads as 0 in OR-007"
  pins      = ["shop/refund_order/no-amount"]
  ```

- The test also checks the CHANGELOG has a "Checks whose answer changes" heading under that version with that sentence. The five things step 2a asks for then can't be skipped by forgetting.

---

## Step 5: the #19 fix

Format 4 has to be exactly defined before it is promised. Today three things format 4 can say don't mark a space as format 4.

### 5a. What marks a space format 4

Everything in the README's format table today, plus the list below. A rule's text means a guardrail's `rule:`.

**Rule functions.** A call to any of these eight, outside quotes:

| Function | What it is |
|---|---|
| `today()` | the date in the space's time zone |
| `now()` | the instant, in UTC |
| `rows(x, "Link")` | one row's linked rows |
| `days(d)` | a duration as whole days |
| `overlaps(a_start, a_end, b_start, b_end)` | whether two spans share a moment |
| `metric("name")` | a metric's value the agent passed |
| `defined("space:kind:name")` | whether another space defines it |
| `accepted("space:kind:name")` | whether a person accepted it there |

These are exactly `OWN_FUNCTIONS` in `src/rules.rs`. The marking reads that constant, so a function can't be in one and not the other.

**Shorthands.** Lorefile 0.3.3 knows none of these:

| Form | Marks format 4 | Doesn't |
|---|---|---|
| `count(xs, x, P)` | always (CEL has no `count`) | |
| `exists(xs, x, P)` | written as a function with three arguments | `xs.exists(x, P)`, which is CEL's own |
| `all(xs, x, P)` | written as a function with three arguments | `xs.all(x, P)` |
| `duration("7d")` | a duration in days | `duration("168h")`, which CEL has |

**Templates.** A guardrail's `sql:` that holds `{{…}}`. 0.3.4 fills it in and runs it inside a check. 0.3.3 never ran `sql:` at all, so it would skip the rule without a word.

**A rule on a field set.** A guardrail whose `applies_to` names a field set. This is already in `format_4_uses`; the save path misses it (5c).

**What does not mark format 4**, and why:

| Thing | Why not |
|---|---|
| A guardrail's `sql:` with no `{{…}}` | It never runs in a check, in any version. `validate --rows` runs it and only warns. |
| `{{name}}` in a function's `args` | 0.3.3 had it. Lorefile never calls a function. |
| A source's `status:`, `authority:`, `sensitivity:`, `retention:` | A source's settings are open; older copies keep them. |
| Two text dates subtracted (`ended_on - started_on`) with no function from the table | Decision 13. |

On the last row. 0.3.4 taught `+` and `-` to read dates written as text. The same rule text, in 0.3.3, answers "could not evaluate", so the check says `unknown`, never a pass. It is the same words read better, which is a behaviour change (step 2a), not something new a file can say. Marking it would need the type of every field in every rule, and would move many untouched format 3 spaces to format 4 on their next save.

### 5b. One function decides

Today four places each work out the number: `format_needed` (per file, on text, `src/edit.rs`), `format4::needs_4` (per file, on YAML), `format_4_uses` (on the compiled space, `src/ontology.rs`), and `export_format` (`src/rdf.rs`). They drifted, which is how #19 happened.

After:

- **`Ontology::format_needed() -> (u32, Vec<&str>)`** is the one answer for a compiled space: the number, and in words what needs it. W118, the save path, the exports and the tests all call it.
- `format_4_uses` gains the rule scan: for each guardrail, compile the rule and read which functions it calls (the compiler already lists them for W104); test the text for the three shorthands with the same code that rewrites them (`sugar`); test `sql:` for `{{`.
- `format4::needs_4` stays for the one case with no compiled space (an import's files before they are written), and gains the same rule and `sql:` tests through one shared helper in `src/rules.rs`.
- `export_format` in `src/rdf.rs` goes; it calls the one function.

### 5c. The field-set save path

**Why it is missed.** A save works out the format from each file's text alone (`with_format_2_over` calls `format_needed(file, text)`). Whether `applies_to: validity` names a field set or an entity can't be known from the guardrail's file. Only the whole space knows.

**The fix.** The save already compiles the space with the change laid over it, to check it (`check_many`). The format step moves after that compile and asks the compiled space:

```
Before:
  files of the save ──> format_needed(text of each file) ──> maybe add ontology.yaml ──> compile ──> write

After:
  files of the save ──> compile with them laid over ──> Ontology::format_needed()
                    ──> if the space says less: add ontology.yaml with the number,
                        compile once more ──> write
```

Every save goes through it: `apply_files` and the draft save in `src/edit.rs`, the single-file path at its line 876, `bundle.rs`, and the sheets import (`src/sheets.rs` calls `format_needed` itself today). One helper, five callers.

Before / after, the example from #19:

```
A format 3 space gets:   rule: count(rows(order, "Refund")) < 3

Before (0.3.4):
  The save leaves `format: 3`.
  A teammate's 0.3.3 loads the space, and the first check that runs the
  guardrail fails with an evaluation error.

After (0.3.5):
  The same save writes `format: 4` into ontology.yaml, in the same commit.
  The teammate's 0.3.3 says:
  ✗ E019  This space needs a newer Lorefile (format 4); this is Lorefile 0.3.3,
          which reads format 3. Upgrade with `npx lorefile@latest` or `cargo install lorefile`.
```

And a hand edit:

```
! W118  this space uses the rule function `rows()` and the shorthand `count(xs, x, P)`;
        add `format: 4` to ontology.yaml so older Lorefile says to upgrade
        (Lorefile 0.3.3 and earlier will not load it, and the next save through
        Lorefile writes it)
```

**What an upgrade to 0.3.5 does to existing spaces.** A space that already uses `today()` and says `format: 3` gets W118, and its next save writes `format: 4`. No verdict changes. The shipped packs are checked the same way: a test fails if any pack's `format:` is lower than `format_needed()` says. (The Fivetran and Airbyte packs use `rows()` and `now()`; both already say `format: 4`.)

---

## Step 6: build steps

Two groups. **Now** means 0.3.5 (or 0.4.0 if 0.3.5 doesn't happen). **1.0** means the format 5 release. Nothing in the 1.0 group can ship earlier, because each needs a new key.

One commit per step. No step changes what format 4 can say.

### Now (0.3.5)

**N1. One function decides the format (step 5b).**
Add `Ontology::format_needed()`. Point W118 (`src/validate.rs`), `export_format` (`src/rdf.rs`) and the Ossie export at it. Remove `rdf::FORMAT_VERSION` or test it equals `schema::FORMAT`.
Tests:
- every fixture under `tests/fixtures/format2` and `format3`, and every shipped example and pack, gets the same number as before;
- Turtle and Ossie exports of those say the same `formatVersion` as before.

**N2. Rule functions, shorthands and `sql:` templates mark format 4 (step 5a).**
One helper in `src/rules.rs` that says what a rule's text and a `sql:` need. Used by `format_4_uses` and by `format4::needs_4`. Update W118's words, the README's format table row for format 4, and the README's W118 row (it stops at format 3 today).
Tests, in `tests/format4.rs`, one per family. Each starts from a format 3 space, adds one guardrail through `propose_patch` `add_constraint`, and checks `format: 4` is written; then makes the same edit by hand and checks W118 names it:
- the clock: `today()`, `now()`;
- linked rows: `rows()`, with `count(xs, x, P)`, and three-argument `exists` and `all`;
- dates: `days()`, `overlaps()`, `duration("7d")`;
- other spaces and metrics: `metric()`, `defined()`, `accepted()`;
- `sql:` with `{{order.id}}`.
And four that must stay format 3: `xs.exists(x, P)`, `duration("168h")`, a `sql:` with no `{{`, and a field called `rows` read as `self.rows`.
- every shipped pack's `format:` is at least what `format_needed()` says.

**N3. Every save asks the compiled space (step 5c).**
Move the format step after the compile, in one helper, for the five callers listed in 5c.
Tests:
- a rule on a field set, saved through `add_constraint`, writes `format: 4` in the same save (the Known issue from 0.3.4), and W118 after a hand edit;
- the same through a draft branch, `propose_bundle`, and a sheets import;
- the format 2 and format 3 save tests still pass unchanged.
Then remove both items from the CHANGELOG's Known issues and close #19.

**N4. The generated key list and the frozen-format test (steps 4a, 4b).**
Add `schemars` as a dev-dependency (confirm its current version and its `indexmap` support first). Derive the schema in test builds on every struct in `src/schema.rs` that the loader parses. Write `src/surface.rs` (test-only): flatten the schema into sorted lines, add the word lists, rule functions and file kinds from their constants. Check in `stability/format-4.txt`. Add the CI step that compares it with the newest release tag (the job needs the tags fetched).
Tests:
- `the_format_is_frozen`: generated equals checked in;
- `schema_and_parser_agree`: for each strict struct, serde's own "expected one of" list equals the schema's keys;
- `every_parsed_struct_is_listed`: a scan of `src/schema.rs` finds no `Deserialize` struct the list doesn't reach;
- `format_follows_the_major`: `FORMAT` matches the major in `Cargo.toml`;
- by hand, once, and noted in the commit: add a throwaway key to `ActionDef`, see the test fail with the "+" line, take it out.

**N5. The everything fixture (step 4d).**
Write `tests/fixtures/format4-everything/`.
Tests:
- it validates with no errors;
- every key line in `format-4.txt` is used by it at least once;
- it survives an Ossie round trip and a Turtle round trip with the same definitions.

**N6. The MCP, CLI and codes lists (step 4c).**
Generate `stability/mcp.txt` from `mcp::tool_definitions()`, `stability/cli.txt` from clap, `stability/codes.txt` from the code literals, and `stability/answers.txt` by calling each tool on the everything fixture.
Tests:
- each file equals what the code generates;
- every code in `codes.txt` is in `review.rs`'s `CODES` and in the README's table.
The "nothing stable is lost" test is written now and switched on in 1.0, when there is a baseline.

**N7. Pinned verdicts (step 4e).**
`tests/fixtures/verdicts/` with at least one passing, one failing and one unknown check per shipped example and pack, and the checks the 0.3.4 fix tests already make. `stability/verdict-changes.toml`, with 0.3.4's two changes (links, null fields) written in as the first lines.
Tests:
- every pinned verdict holds;
- a changed pin without a line in the file fails, and a line without its CHANGELOG sentence fails (tested with a copy of the files in a temp folder).

**N8. The promise in writing (step 1a).**
Add `STABILITY.md` with the 0.x text. Link it from the README's "The format number". `lorefile --version` prints the format. Reserve E036 to E038 and W153 to W157 in the README's code table as "kept for format 5", so phase 2 doesn't take them. Add "Checks whose answer changes" to the release notes template, and one line to the release review: "does any pinned verdict change, and does it have its five things?".
Tests:
- `lorefile --version` matches `lorefile \d+\.\d+\.\d+ \(file format 4\)`;
- every file `STABILITY.md` names under `stability/` exists.

### 1.0 (format 5)

These build on a branch where `Cargo.toml` says `1.0.0-dev` and `FORMAT` is 5. `stability/format-5.txt` may change freely there until the tag.

**F1. Format 5 and older spaces (step 2).**
`FORMAT = 5`. Every new space says `format: 5`. The migrate steps from #13 run in memory for a space that says less; saves to such a space are refused; W157. `lorefile migrate` and `--dry-run` write the same steps.
Tests:
- every format 1 to 4 fixture loads in memory and gives the verdicts pinned in N7;
- a save to one is refused with W157's sentence, over the CLI, the page's API and MCP;
- `migrate --dry-run` writes nothing; `migrate` writes one commit; the result gives the same pinned verdicts;
- 0.4.x opening the migrated space says E019.

**F2. Previews (step 3a).**
`preview:` in the manifest, the preview table, the gate that runs before parsing, E036, E037, W153, W154, `lorefile preview list|on|off`, `set_preview`, Settings › Previews, the check answer's `previews`, both exports, `stability/previews.txt`.
Tests, with a preview that exists only in test builds (`test-flag`, adding one key to an action):
- the key without the name: E037; with it: loads, W153; the name with no use: W154;
- an unknown name, a newer revision, a replaced one and a withdrawn one: E036, each with its sentence, and no "unknown field" error beside it;
- no shipped pack or example has `preview:`;
- a space using a base that needs a preview, without naming it: E037 naming the base;
- `set_preview` over MCP is queued even with edits allowed;
- Ossie and Turtle round trips keep the name and the key; importing into a build without the preview is refused;
- a key added to a struct without a table entry fails `the_format_is_frozen`.

**F3. `extra:` (step 3b).**
The key on every definition listed in 3b, E038, W155, `describe`, `set_extra`, the About tab, the sheets column, both exports.
Tests:
- a space with `extra:` on each kind of definition loads, and every pinned verdict is the same with and without it;
- every page edit and every `propose_patch` op on a definition keeps its `extra:` byte for byte;
- a nested map, a 21st key and a long value: E038; `extra.severity` on a guardrail: W155;
- a rule that tries to read it (`order.extra.icon`) gets the usual unknown-field warning;
- Ossie, Turtle and sheets round trips bring it back unchanged;
- `summary` and `search` don't return it.

**F4. `checked_with:` and W156 (steps 2a, 2b).**
The manifest key, the table of announced changes with a finder for each, W156, `validate --seen`, the page's "Seen" button, and `migrate` setting it.
Tests:
- with a test-only change in the table: W156 names the affected guardrail and action; after `--seen` it is gone; a newer change brings it back;
- `checked_with:` set or not, every pinned verdict is the same.

**F5. Levels and the baseline (steps 1d, 4c).**
The level table, `_meta` on every tool, "[experimental]" on those descriptions, the table of `propose_patch` ops and their fields, `--version` with previews. At the tag, copy `mcp.txt` and `answers.txt` to their `-1.0` files and switch on "nothing stable is lost".
Tests:
- every tool has a level, and every tool `STABILITY.md` calls stable is stable in the table (the test reads the markdown);
- "nothing stable is lost" passes against the baseline, and fails when a stable argument is removed, made required, or loses a word (tried on a copy).

**F6. The 1.x promise (step 1b).**
Replace `STABILITY.md` with the 1.x text. Update the README's format section and code table. The 1.0 changelog says, for each thing 0.x called "may still change", what it settled as.
Tests:
- every tool, command and file the page names exists;
- the README's code table has E036 to E038 and W153 to W157 with the meanings above.

---

## Decisions to confirm

Each is the recommended option, with the alternative.

1. **0.x gets a small promise now.** Chosen: `STABILITY.md` ships in 0.3.5 promising format 4 until 1.0, refuse-don't-misread, and announced verdict changes; everything else may change. Alternative: no page until 1.0.
2. **Which MCP tools are stable in 1.x.** Chosen: `spaces`, `summary`, `search`, `list`, `describe`, `constraints_for`, `validate`, `where_is`, `match_file`, `learn_file`, `propose_patch` (#17's list plus `spaces`, which every call's `space` argument depends on). Experimental: `query`, `tables`, `instances`, `neighbors`, `path`, `propose_change`, `propose_bundle`, the resources. Alternative: `propose_change` stable too, since it only carries file text and the file format is stable.
3. **Answer fields.** Chosen: never removed, never retyped, new ones may appear, and a fixed word list such as `verdict` is closed for the major. Alternative: "not removed" only, which lets a fifth verdict word arrive in a minor release.
4. **A library crate is outside the promise.** Chosen: not covered; its own page if one is ever published. Alternative: promise the Rust API too.
5. **How 1.x treats a format 4 space.** Chosen: read it through the migrate steps in memory, refuse to save until `lorefile migrate` (W157). Alternative: refuse it outright until migrated (simpler; every agent stops on upgrade), or read and write both formats for all of 1.x (two spellings in every edit path).
6. **When a fix may change a verdict.** Chosen: only when the old answer was wrong by the docs or let something through; it ships with the five things in step 2a; a looser fix needs the owner's yes. Alternative: no verdict changes at all inside a major, which leaves a known wrong pass in place for a year.
7. **Saying "seen".** Chosen: `checked_with:` in `ontology.yaml` (format 5) silences W156 for changes up to that version; in 0.x such a warning stays until the space changes. Alternative: no key in any version.
8. **The describe-only slot's spelling.** Chosen: one `extra:` map per definition. Alternative: `x-` keys, as OpenAPI does (familiar; but every struct stops being strict and the unknown-key check moves out of the parser).
9. **What `extra:` may hold.** Chosen: text, numbers, true or false, or lists of them; 20 keys and 2,000 characters per definition (E038); W155 for a key spelled like a real one. Alternative: any YAML, no limit.
10. **The page may read display names from `extra:`**, first `icon`, listed as experimental. Alternative: Lorefile reads nothing under `extra:`, and an icon waits for a real key in format 6.
11. **A preview's revision.** Chosen: `preview: [approvals]` means `@1`, and `approvals@2` names a later shape; a copy refuses a revision it doesn't have. Alternative: names only, and a changed preview takes a new name (`approvals2`); or a map, `preview: {approvals: 2}`.
12. **A preview at the next major.** Chosen: its own decision each time: stable, still a preview, or withdrawn. Inside a major it may be replaced or withdrawn, and the copy that does so refuses the old shape (E036). Alternative: every preview becomes stable at the next major by default; or a copy keeps reading every revision published in its major, which makes a preview as costly to change as a stable key.
13. **Text-date arithmetic doesn't mark format 4.** Chosen: `ended_on - started_on` with no format 4 function stays format 3; 0.3.3 answers `unknown` for it, never a pass. Alternative: mark it when either side is a field declared `date` or `datetime`, which moves many untouched spaces to format 4 on their next save.
14. **Only a person turns a preview on.** Chosen: Lorefile never writes `preview:` by itself, and an agent's `set_preview` always waits. Alternative: write it in the save that brings the first preview key, as the format number is written in 0.x.
15. **How the key list is generated.** Chosen: a schema derived beside the parser in test builds (`schemars`, dev-dependency), cross-checked against serde's own "expected one of" answer. Alternative: serde's answer alone, no dependency, with a hand-kept list of structs and a test that the list is complete.
16. **A released list is compared with the release tag in CI.** Chosen: yes, so regenerating the file can't pass review by accident. Alternative: trust review of the diff.
17. **The level in `tools/list`.** Chosen: `_meta: {"lorefile/level": …}` on every tool, and "[experimental]" as the first word of experimental tools' descriptions only. Alternative: #17's "[stable since 1.0]" on every description.
18. **`propose_patch`'s ops move into a table** for 1.0, so their fields can be listed and guarded. Alternative: promise the op names only, and leave each op's fields experimental.
19. **Codes are reserved now.** Chosen: E036 (a preview this copy lacks), E037 (a preview key while off), E038 (`extra:` holds what it can't), W153 (a preview is on), W154 (on and unused), W155 (`extra:` key spelled like a real one), W156 (a check answers differently since a version), W157 (an older format, read and not saved). Alternative: take the next free numbers when 1.0 is built.
20. **The #19 fix and the guard ship in 0.3.5.** Chosen: steps N1 to N8 as a 0.3.5, before any phase 2 feature, so format 4 is exactly defined when the promise is written. Alternative: fold them into 0.4.0 with the hosted work.
