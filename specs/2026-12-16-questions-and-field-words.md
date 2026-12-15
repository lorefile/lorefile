# Spec: Real questions, decided notes, and other names for fields

Written 2026-12-16 for Vinay to decide on. **Status: Decided 2026-12-16 by Vinay: every recommended answer accepted ("accept all"). Not built; ships in 0.4.21.**

**Base:** `main` at `8a27a08` (0.4.20). One of six specs for the next release. It covers items 2, 7 and 12 of the list Vinay saw.

**Builds on:** the self-checks of 0.4.18 and 0.4.19 (W175 to W183), People and "Not a person" (0.4.19), and My branch (0.4.20, [2026-12-15-my-branch.md](2026-12-15-my-branch.md)).

**In one line:** Needs you asks a person only real questions. An AI's own notes are saved as decided, with a name. A field can have other names, as an entity can.

**Standing rules, unchanged:**
- Lorefile keeps the ontology. It never executes and never holds credentials.
- People decide. Nothing here accepts, publishes or merges.
- Format 5 stays frozen. This spec adds **no key** to any file (Part 3 says how).
- A bad model is fixed by a check and by the guidance Lorefile gives every AI, never by a prompt.

**The three parts:**

| Part | Item | What changes | Size |
|---|---|---|---|
| 1 | 2 | A new check, W184: an open entry that is a rule, not a question. Needs you groups those apart. `by:` checks go as far as they can without guessing. | M, 3 days |
| 2 | 7 | W183's advice and the guidance say: why you chose something is `status: decided`, with the person's name. | S, 1 day |
| 3 | 12 | A word may point at a field: `means: Client.onboarding_contact`. Search, `describe`, the page and the Ossie export read it. | M, 4 days |

The codes W184 and W185 are the next free ones in `stability/codes.txt` today. If another spec in this release takes one first, these move up; the numbers are settled at build.

---

## Part 1 · Needs you holds only real questions (item 2)

### Before and after

Priya Shah runs the space `acme`. Her ChatGPT read a contract thread with the partner Globex and saved what it learned.

**Before (today).** ChatGPT writes its own working rules as open questions:

```yaml
# types/agreement_term.yaml
entity: AgreementTerm
decided:
  - by: Acme                      # the company, not a person
    at: 2026-12-14
    source: { kind: gmail, ref: globex-fee-thread }
    statement: Record the counterproposal on implementation fee without inferring acceptance.
    status: open                  # it is a rule, and nobody is being asked anything
```

```
Needs you · 50
Open questions · 50
  Record the counterproposal on implementation fee without inferring acceptance.
      on Agreement term · asked by Acme, 14 Dec                                  [Show]
  Keep status as open text because new agreements can add states.
      on Agreement term · status · asked by Acme, 14 Dec                         [Show]
  Which tables hold each brand's spend?
      on Brand · asked by Priya Shah, 12 Dec                                     [Show]
  … 47 more
```

Only 14 of the 50 are questions. Priya can't answer "Record the counterproposal…": there is nothing to answer. The 14 real questions are lost among the 36 rules.

**After.** When ChatGPT saves that entry, the answer to its save says:

```
Saved to your branch as s-3f2a91c0d4. It adds 1 warning:
W184  the open entry on entity AgreementTerm is not a question: "Record the
      counterproposal on implementation fee without inferring acceptance." It
      reads as a rule for how to record things. Needs you is for questions a
      person answers.
fix:  If it is a rule for how to record or read something, add it to the
      description of the entity or field it is about, and take the entry out of
      `decided:`. If a person chose it, keep it and make it `status: decided`,
      with `by` the person and `at` the day. If you do need an answer, write it
      as the question, ending in "?". Send the fix with replaces.
```

ChatGPT sends the corrected save. The rule now lives where every AI reads it:

```yaml
entity: AgreementTerm
description: >
  One term of an agreement. A counterproposal is recorded as its own term;
  it never means the other side accepted.
```

And for what is already in the space, Needs you splits the two apart:

```
Needs you · 15
Open questions · 14
  Which tables hold each brand's spend?
      on Brand · asked by Priya Shah, 12 Dec                                     [Show]
  … 13 more

Saved as questions, but they read as rules · 36                          [Show all]
  An AI saved these as open questions. Nobody is being asked anything.
  Tell your AI:  "Fix the W184 warnings in this space."                    [Copy]
  ┌───────────────────────────────────────────────────────────────────────────┐
  │ Record the counterproposal on implementation fee without inferring …      │
  │   on Agreement term · by Acme, 14 Dec        [It's decided ▾]  [Show]     │
  │ Keep status as open text because new agreements can add states.           │
  │   on Agreement term · status · by Acme, 14 Dec  [It's decided ▾]  [Show]  │
  └───────────────────────────────────────────────────────────────────────────┘
```

### What is true today

| Question | Today |
|---|---|
| What is an open question? | A `decided:` entry with `status: open` on the definition it is about (`schema::Decision`, `src/schema.rs`). `status: conflict` is two sources that disagree. |
| What does Needs you list? | Every open or conflict entry that no later decision replaces: `decisions::to_settle` (`src/decisions.rs`), read by `needs::of` (`src/needs.rs`, group `open_questions`), by `/api/settle` (`src/serve.rs`) and by the page (`settleRow`, `renderNeeds` in `src/ui/index.html`). Nothing reads the statement's words. |
| What checks a decision? | W139 (`decisions::problems`): a `by`, a date, a known status, a statement that isn't a quote. Nothing asks whether an open entry is a question. |
| What pushes an AI to file open entries? | `MODEL_RULES` (`src/mcp.rs`): "leave it out and ask with a `decided:` entry, `status: open`", and five `fix` lines in `validate::fix_for` (W175, W176, W182, W183) that end "ask it as an open question" or "say why in a decision". None says what an open entry is **not**. |
| What checks `by`? | W181 (`decision_checks` in `src/validate.rs`): `by` is the same text as the entry's own `source.ref` when that source is a document, a link, a file or a contract; or `by` is a name a person marked **Not a person** on People. `owner_ok` (W139) refuses an address. Nothing else: `by: Acme` passes. |
| Can an AI change one entry's status? | Only by sending the whole file again (`propose_change`). No `propose_patch` op changes a decision that is there. |

### The design

**1. A new check, W184: an open entry that reads as a rule.** In `decision_checks`, beside W181. It looks at each entry that is `status: open` (never `conflict`, never a skip or a waiver, never one a later decision replaced, never a private one). It warns when both are true:

- the statement has no `?` anywhere, and
- its first words are an instruction: `Record`, `Keep`, `Treat`, `Use`, `Store`, `Model`, `Track`, `Capture`, `Preserve`, `Leave`, `Never`, `Always`, `Do not`, `Don't`, `Avoid`, `Ensure`, `Represent`, `Maintain`, `Retain`, `Note that`.

It stays quiet when the instruction word is followed by an asking word ("Record **whether** Globex accepted the fee", "Keep **or** drop the old status"): that may be a job for a person. When in doubt it says nothing, as W175's `reads_open` does. The list lives in one constant next to `OPEN_STARTS`, with a function `decisions::reads_as_rule(statement)` that the check and Needs you both call, so they can never disagree.

The message quotes the statement (cut at 120 characters). The `fix` is the one in the wireframe above. W184 joins `agent_fixable` (`validate.rs`), the review sentences and the code list in `src/review.rs`, `stability/codes.txt` and the README table. It is a warning: it never changes a verdict and never refuses a save.

Because every propose answer lists the warnings a change adds, each with its `fix`, an AI hears W184 the moment it saves such an entry. That is the main effect: the 36 would not have been saved.

**2. The guidance says what an open entry is.** `MODEL_RULES` gains (Part 2 has the full text): an open entry is a question a person must answer, written as a question ending in "?". A rule for how to record things goes in a description.

**3. Needs you groups them apart; it does not hide them.** `needs::of` splits `to_settle` with `reads_as_rule`:

- `open_questions`: the real questions, as today.
- a new group, `not_questions`, words "Saved as questions, but they read as rules". It counts **once** in the total, however many it holds (as "Your branch" does), and carries `items: 36`.

So the pill reads 15, not 50. Hidden would be wrong: the check reads words, and a real question that starts "Keep" must stay where a person sees it. The same split goes to `/api/settle` (each row gains `reads_as_rule: true`; a `part=questions|rules` parameter), to the Review board's To settle, and to the line `summary` gives an AI:

```
Needs you: 15 (14 open questions, 1 more). 36 open entries read as rules, not
questions (W184): fix them when the user asks, `validate` lists each with its fix.
```

`list(kind="decision", status="open")` still returns all 50, so nothing an AI could read yesterday is gone; the 36 lines end "(reads as a rule, W184)".

**4. One small op, so the fix is one line and not a whole file.** `propose_patch` gains `set_decision_status`:

```
set_decision_status {kind, name, field | link | row | binding | when (as add_decision),
                     decision (its `id`, or the day it was made when it has none),
                     status: decided, by (optional), at (optional)}
```

It changes `status` on one entry that is there, and `by` or `at` when given. Naming an entry by its day follows the rule `supersedes` already has (one entry with no id on that item that day; otherwise it says "give it an id"). It goes where every save goes: a person's branch, or a suggestion. It only ever sets `decided`: reopening a settled decision is a new open entry, as today.

The page's **It's decided ▾** button sends the same op into the person's draft. The menu offers "decided by: Priya Shah (you)" first, then the name written. So a person can clear a rule without an AI. **Show** opens the definition, as today.

**5. `by:` naming a company or the space.** What can be checked without guessing:

| Case | Can Lorefile know? | Proposal |
|---|---|---|
| `by` is the space's own name (`name:` in `ontology.yaml`: space `acme`, `by: Acme`) | Yes. A space is never a person. | **Add to W181**, with the reason "which is this space's name". |
| `by` is the name of a source here (`by: globex_weekly`) | Yes. A source is a system. | **Add to W181**, "which is a source here". |
| `by` is a name a person marked Not a person | Yes, today (W181). | Unchanged. In Priya's space this is the fix for the 36 that exist: on People, "Acme" shows with 36 decisions; **Not a person** is one click, and all 36 then warn with their fix. |
| A person's own AI raises a question, and `by` is nobody Lorefile knows | Yes, since 0.4.20: Lorefile knows which person the AI acts for (`Server::mine`). | **New save-time check, W185**, below. |
| `by: Globex`, a company nobody marked, saved by a caller with no person | No. "Globex" could be a team or a nickname. | **Nothing.** No list of company names, no reading "Ltd" or "Inc" off the end. The guidance already says a company is never a `by`. |

**W185** is a self-check (`src/self_check.rs`, with W177 to W180): it looks only at what one save adds. When the caller is a person's AI, and the save adds a `status: open` entry whose `by` is neither that person, nor a name People has (an owner, an entry in `people.yaml`, a team member), it asks:

```
W185  you raised a question `by: Acme`. Nobody here goes by Acme, and you work for
      Priya Shah.
fix:  A question you raise is `by` the person you work for. If a person or team
      called Acme asked it, leave it as it is.
```

It is one of the "asks" warnings (`self_check::asks`): the AI looks, and may leave it. It never fires on a decided entry (a new person's name is normal there) and never for a caller with no person.

### Lorefile's rules kept

- Nothing is rewritten for the AI. Lorefile warns and says the fix; the AI or the person makes the change, and a person publishes it.
- No guessing: W184 reads the statement's first words and a question mark; W181 and W185 compare names Lorefile already holds.
- Format 5 is untouched: no new key, no new status word.
- A private decision is never quoted by W184 or W185.

---

## Part 2 · An AI's notes are saved as decided (item 7)

### Before and after

The entity `AgreementTerm` has a field `status`, type `string`. Its rows say `draft`, `sent`, `signed`, `sent`, `draft`. W183 fires: a few values that repeat should be an `enum`.

**Before (today).** The `fix` ends: "…otherwise ask the user, or keep `string` and say why in a decision on the field." ChatGPT keeps `string` and says why, as an open entry:

```yaml
status:
  type: string
  decided:
    - by: Acme
      at: 2026-12-14
      statement: Keep status as open text because new agreements can add states.
      status: open
```

Two things go wrong. Needs you gains a "question" nobody can answer. And W183 goes quiet anyway, because it skips any field that has a decision of any status (`if !p.decided.is_empty() { continue; }`, `entity_row_checks` in `src/validate.rs`).

**After.** The `fix` says who decides and how it is saved. ChatGPT asks Priya in the chat, she says "keep it as text, new deals add states", and it saves:

```yaml
status:
  type: string
  description: The term's state, as free text. New agreements can add states, so it is not a fixed list.
  decided:
    - by: Priya Shah
      at: 2026-12-16
      statement: Status stays free text; new agreements can add states.
      # no status: it is decided
```

Needs you gains nothing. The field's page shows "Decided by Priya Shah, 16 Dec".

### What is true today

- `validate::fix_for("W183")`: "…declare it only if you were told the list is complete…; otherwise ask the user, or keep `string` and say why in a decision on the field."
- `fix_for("W182")`: "If someone decided it doesn't apply, keep that as a decision on the row, with the `by` and `source` you were told."
- `MODEL_RULES` uses "open" three times, always as the thing to do when unsure. It never says a reason or a choice is `decided`.
- The `propose_patch` and `propose_change` tool descriptions say "an open question is a decision with `status: open`", and the `decided` text lists `status decided|open|conflict` with no word on which is which.
- A decision with no `status:` is decided (`Decision::status_word`). A decided one needs `at` (W139).

### The design

**1. W183's `fix`, new text:**

> For a date: give the field `type: date`. For a few values: `type: enum` says these are all its values, so declare it only if you were told the list is complete, with `values:` written exactly as the warning lists them. If you were not told, ask the user now. If they say it stays text, keep `string`, say why in the field's description, and record their choice as a decision on the field that is already made: no `status` (or `status: decided`), `by` the person who said it, `at` today. Never `status: open` for a reason or a choice: open is only for a question a person still has to answer. If you can't ask now, leave the field as it is and ask one real question on it ("Are draft, sent and signed all the values `status` can have?", `status: open`).

**2. W182's `fix`** gains the same five words: "keep that as a decision on the row, **already made (`status: decided`)**, with the `by` and `source` you were told".

**3. `MODEL_RULES` gains three sentences**, after "it lands in To settle for a person":

> An entry is `status: open` only when it is a question a person must answer: write it as the question, ending in "?". A rule for how to record or read something ("Record a counterproposal without inferring acceptance") is not a question: put it in the description of the entity or field it is about. Why something was chosen ("status stays text, new deals add states") is a decision already made: `status: decided`, `by` the person who chose it, `at` the day; if nobody chose it but you, say it in the description and record no decision.

**4. Tool descriptions (`tool_list` in `src/mcp.rs`):**
- `propose_patch` and `propose_change`: "an open question is a decision with `status: open`" becomes "a question a person must answer is a decision with `status: open`, written as a question; a rule goes in a description, and a choice already made is `status: decided`".
- The `decided` paragraph: "`status` decided (the default: somebody chose this) | open (a question nobody has answered yet) | conflict (two sources disagree: name both)".
- `set_decision_status` (Part 1) is listed with the other ops.

**5. W183 keeps its one quiet rule.** A field with any decision stays skipped. A real open question on the field ("is the list complete?") rightly quiets W183 while it waits. A rule filed as open is now W184's job.

### Lorefile's rules kept

- The AI never writes that a person decided something they didn't: `by` a person only when that person said it. Its own reasoning goes in a description, with no decision.
- No format change. No new code: this part is words only.

---

## Part 3 · Other names for a field (item 12)

### Before and after

`Client` has a field `onboarding_contact`. At Acme, people say "point of contact" or "POC".

**Before (today).** A word can only mean a whole entity (or a link, an action, a metric). So the AI writes the other names into the description, or not at all:

```yaml
onboarding_contact:
  type: string
  description: The person at the client who runs onboarding. Also called point of contact or POC.
```

```
User      Who is the POC for Globex?
ChatGPT   search("POC")
Lorefile  Nothing matches "POC".            # the description scores too low to lead anywhere
ChatGPT   I couldn't find a POC field. Do you mean the account owner?
```

The Ossie export carries no other names for the field, so a tool reading the export can't match "POC" either.

**After.** A word points at the field:

```yaml
# glossary.yaml
terms:
  - term: point of contact
    means: Client.onboarding_contact
  - term: POC
    means: Client.onboarding_contact
    description: Short for point of contact.
```

```
User      Who is the POC for Globex?
ChatGPT   search("POC")
Lorefile  word "POC": the field onboarding_contact of Client. Short for point of contact.
ChatGPT   describe("POC")
Lorefile  "POC" is a word for the field `onboarding_contact` of `Client`. … (Client's card,
          the field first)
ChatGPT   Globex's point of contact is Sam Lee.
```

On the page, the entity's Fields tab:

```
Client › Fields
┌──────────────────────┬─────────┬────────────────────────────────────────────────┐
│ Field                │ Type    │ What it is                                     │
├──────────────────────┼─────────┼────────────────────────────────────────────────┤
│ client_id      key   │ string  │ The client's id.                               │
│ onboarding_contact   │ string  │ The person at the client who runs onboarding.  │
│                      │         │ Also called  “point of contact”  “POC”   + Add │
│ signed_on            │ date    │ The day the agreement was signed.              │
└──────────────────────┴─────────┴────────────────────────────────────────────────┘
```

And the Words page:

```
Words
  “POC”               means  Client · onboarding contact (a field)     Clients     [Looks right]
  “point of contact”  means  Client · onboarding contact (a field)     Clients     [Looks right]
  “account”           means  Client                                    Clients     Accepted
```

### What is true today

| Question | Today |
|---|---|
| What can a word mean? | `glossary_term.means` is "text, required" in `stability/format-5.txt`. W108 warns when `Ontology::kind_of(means)` finds nothing: an entity, a link, an action, a guardrail, a source, a metric, a function or a field set. Not a field. |
| Is `Entity.name` already a way to name something? | Yes, for a link: `Ontology::relationship("Client.partner")` splits on the dot. |
| What does `add_term` take? | An entity only (`patch.rs`: "`{}` is not an entity here"). |
| What does search do with a field? | A field's name and description raise its **entity's** score (35 and 20, `search_hits`). There is no hit for a field, and no other name to match. A word is its own hit, scored 95 on the term, with "means …" as its line. |
| What does `describe` do with a word? | A word for an entity opens the entity. A word for a metric, a function or an action opens that, with "`ARR` is a word for metric `stripe_mrr`" (`Ontology::describe`). |
| What does the page show? | "Also called" chips on an entity (`e.also_called`, from `plane.rs`), and the Words page, where each word opens its entity. A field row shows no words. |
| What does the Ossie export write? | `ai_context.synonyms` on a **dataset**, from the words that mean its entity (`ossie.rs`, the datasets loop). Fields get none. The import reads synonyms on datasets and metrics back into words; not on fields. |

### The design

**The format question: words that point at a field. No new key.**

| | A. A word that means `Entity.field` (**proposed**) | B. A preview key `also_called:` on a field |
|---|---|---|
| Files | No new key. `means:` holds `Client.onboarding_contact`. | A new key on `property`, behind `lorefile preview on field-words`. |
| An older 0.4 copy reading the space | Reads everything. Warns W108 on that word ("means `Client.onboarding_contact`, which does not exist"). | **Refuses the whole space** (E036) while the preview is on. |
| What each other name gets | All a word has today: a description, `in:` (which area says it), who decided it, a grade and **Looks right**, private, retired, and W117 when one word means two things. | A bare list of text. None of those, unless built again. |
| Where a person looks | The Words page lists every other name, for entities and fields alike. | Two places: Words for entities, each entity's file for fields. |
| Cost | One resolver, used by everything that reads `means`. | A preview, its gate, its tests, and a later decision to make it stable. |

A is the "an entry encoded in existing keys" way, as "Not a person" is in `people.yaml`. It widens what a `means:` value may name, which the format file already allows; it needs Vinay's yes all the same (decision 6).

**1. One resolver.** `Ontology::word_target(means)` answers what a word points at: an entity, a link, an action, …, or a field (`entity`, `field`). Rules:

- Everything `kind_of` finds today keeps its meaning. So `Client.partner`, a link, still means the link, even if a field has that name too. No existing space changes.
- Otherwise, `Entity.field` where the entity has that field: its own, one from a parent (`extends`), or one from a field set it includes.
- Otherwise nothing, and W108 warns as today.

Every reader of `g.means` goes through it. Today most compare `g.means == t.name`, which simply never matches a field word, so nothing breaks before they are moved over.

**2. Saving one.** `add_term {term, means, description}` accepts `means: "Client.onboarding_contact"`. The refusal for an unknown name says both forms: "name an entity, or a field as `Entity.field`". The tool description says "means (an entity, or a field written `Entity.field`)". `MODEL_RULES` gains one sentence:

> When people call a field something else ("POC" for `onboarding_contact`), save it as a word that means `Entity.field`, never as text in the description.

**3. Search.** A word is already a hit. For a field word its line becomes "the field onboarding_contact of Client", then the word's description, and its `next` says `describe("Client")`. A search for the field's own name behaves as today.

**4. `describe`.**
- `describe("POC")` returns Client's card with `word.words`: "\"POC\" is a word for the field `onboarding_contact` of `Client`: Short for point of contact." and `word.field: "onboarding_contact"`.
- `describe("Client")`: each entry of `properties[]` gains `also_called: ["point of contact", "POC"]` when it has any. An added key, listed in `stability/answers.txt`.
- A task's context (`task.rs`) includes field words when their entity is in scope, as it includes entity words.

**5. The page.**
- Fields tab: the chips and **+ Add** in the wireframe. Add opens the same small form the entity's "Also called" uses, and saves an `add_term` into the person's draft.
- Words page: the "means" column reads "Client · onboarding contact (a field)" and opens the entity on its Fields tab, at that row.
- The jump box (`PL.entities`, `also_called`) also matches field words and lands on the same row.
- A review card says: people say "POC" for the field onboarding contact of Client.

**6. The Ossie export and import.**
- Export: each dataset field with words gains `ai_context: { synonyms: ["point of contact", "POC"] }`, as the dataset has for its entity. The words stay in the carried glossary too, so a round trip loses nothing. Field words never leak into the dataset's own synonyms.
- Import: `ai_context.synonyms` on a field becomes a word that means `Entity.field`.
- The build checks the field-level `ai_context` shape against the Ossie version the repo's tests pin before writing it.

**7. The other readers of `means`**, each a small change: the RDF export (a `skos:altLabel` on the field's IRI), the markdown export (words under the field), `private.rs` (a word for a private field or a private entity is hidden with it), `retired.rs` (a word for a retired field is warned, as for a retired entity), `sheets.rs` (the words sheet already carries `means` as text; the check on import learns the field form).

**8. Checks.** W108 learns the field form and nothing else changes: a word for a field that was renamed or removed warns, and W117 fires when "POC" means two fields. No new code.

### Lorefile's rules kept

- Format 5: no new key. An older copy still reads the space and warns once per field word.
- A word is a definition a person reviews: an AI's field word waits on the person's branch or as a suggestion, like any word.
- Nothing is fetched or executed; a word is text about a field.

---

## Decisions for Vinay

| # | Decision | Recommendation |
|---|---|---|
| 1 | **How wide is W184?** (a) Narrow: an open entry with no "?" that starts with an instruction word ("Record", "Keep", …). (b) Strict: any open entry with no "?". | **(a).** It catches the 33 "Record…" and "Keep…" entries and stays silent on a person's own "Owner of the feed not confirmed yet". The guidance asks every AI for a "?" anyway; widen later if rules still slip through. |
| 2 | **Needs you: hide the rule-like entries, or group them?** | **Group**, counted once, with a line saying how to fix them. Hidden, a wrong guess by the check would bury a real question. |
| 3 | **Add the small op `set_decision_status` and the page's "It's decided" button?** | **Yes.** Without it, fixing 36 entries means the AI resends whole files, and a person has no fix of their own. It only ever sets `decided`. |
| 4 | **W181 also fires when `by` is the space's own name or a source's name?** | **Yes.** Both are certain. No company-name lists, no reading "Ltd" off a name. |
| 5 | **W185: a person's AI raises a question `by` a name nobody here has?** | **Yes**, as a question the AI may leave. It is the case that made 36 entries `by` the company, and Lorefile now knows who the AI works for. |
| 6 | **Field words: a word that means `Entity.field` (A), or a preview key `also_called:` on the field (B)?** | **A.** No new key, older copies keep reading the space, and each name gets a description, a grade and the two-meanings check for free. |
| 7 | **When a field and a link on one entity share a name, which does `Entity.name` mean?** | **The link, as today**, so no existing word changes meaning. Rare; W108's text says so. |
| 8 | **The AI's own reasons with nobody's say-so: a decision, or the description?** | **The description, with no decision.** A decision names a person who chose; an AI's reasoning is not that. |

---

## Build steps

**Part 2 first (words only), then Part 1, then Part 3.** Parts 1 and 2 share `MODEL_RULES`, so they are one lane; Part 3 can be a second lane.

1. **Guidance (S).** `fix_for` W183 and W182; `MODEL_RULES`; the `propose_patch`, `propose_change` and `decided` descriptions. Update `stability/mcp.txt` and the README's "Modelled so agents can use it".
2. **W184 (S).** `decisions::reads_as_rule`; the check in `decision_checks`; `fix_for`, `agent_fixable`, `review.rs` (sentence and code list), `stability/codes.txt`, the README table.
3. **Needs you (M).** `needs::of` split and the `not_questions` group; `needs::words` and `glance`; `/api/settle`; `renderNeeds`, `settleRow` and the board's To settle; the chat health card (`card.rs`) reads the new group as "more".
4. **`set_decision_status` (S).** The op in `patch.rs`, its entry in the tool list, the page button.
5. **`by` (S).** Two more cases in W181; W185 in `self_check.rs`, called where the propose answer knows the caller's person.
6. **Field words (M).** `Ontology::word_target`; W108; `add_term`; search; `describe` and task context; the page (Fields tab, Words, jump box, review card); Ossie export and import; RDF, markdown, private, retired, sheets.
7. **Docs.** README: Words, W108, W181, W184, W185, the Ossie section. CHANGELOG.

## The tests that prove it

- **W184:** "Record the counterproposal … without inferring acceptance." and "Keep status as open text because …" warn. "Which tables hold each brand's spend?", "Record whether Globex accepted the fee", "Keep or drop the old status?" and a `status: conflict` entry don't. A private one is never quoted. A replaced one is skipped. Every open statement in `examples/` and `tests/fixtures/` that is a question stays clean; the two fixtures that say "Record the onboarding context while leaving … unconfirmed." (`agency-onboarding`, `agency-handoff`) are the "before" case and now warn, which is the point.
- **Needs you:** a space with 14 questions and 36 rules gives total 15, `open_questions` 14, `not_questions` 1 with `items: 36`; `list(kind="decision", status="open")` still gives 50.
- **`set_decision_status`:** by id, and by day; refused when two entries share the day; refused for any status but `decided`; W184 is gone after it.
- **W181:** `by` equal to the space's name, and to a source's name, warn; a person whose name equals neither doesn't.
- **W185:** a person's AI adds an open entry `by: Acme` and is asked; `by` the person, or a name in People, is not; a caller with no person is never asked; a decided entry is never asked.
- **Guidance:** `fix_for("W183")` contains "`status: decided`" and "Never `status: open`"; `MODEL_RULES` contains the three sentences; the instructions test in `mcp.rs` still passes.
- **Field words:** W108 is quiet for `Client.onboarding_contact` and warns for `Client.no_such_field`; a field from a parent and one from a field set resolve; a name that is both a link and a field means the link; `add_term` saves one; search finds "POC"; `describe("POC")` says the field; `describe("Client")` lists `also_called` on the field; W117 fires for one word on two fields; a word for a private field is hidden; the Ossie export writes `ai_context.synonyms` on the field and the import brings it back as the same word.
- **Older copies:** a fixture with a field word loads on the 0.4.20 reader with W108 and no error (the format guard's own test covers the keys).
- **Live retry:** ChatGPT on a fresh space is told what Priya was told. It saves no open entry that is a rule, records "status stays text" as decided by her, and saves "POC" as a field word. This is the release's usual live check.

## Size

About **8 days** in all: Part 2 one day, Part 1 three days, Part 3 four days.

## Risks

- **W184 reads English.** A question in another language with no "?", or a rule that starts with a word not on the list, passes. That is the safe side: it stays in Open questions, as today.
- **A real question that starts "Keep".** It moves to the second group, still on the page, with Show. Adding a "?" brings it back.
- **36 warnings at once** in a space like Priya's. They are grouped in Needs you and each is one click or one op. `validate` lists them one by one, as it does W181.
- **Older copies warn on field words** (W108). The hosted app runs one version, so this only shows when someone opens a space with an old command line.
- **A renamed field leaves its words behind.** W108 says so; the rename op (where there is one) should carry them, which is checked at build.
- **Two specs taking W184.** Numbers are settled at build, in one commit to `stability/codes.txt`.

## Left out

- Moving a rule into a description for the person in one click. The page offers "It's decided" and Show; writing a good description is the AI's or the person's job.
- A check on descriptions that say "also called …" as text. Worth adding once field words exist; not in this release.
- Other names for a link, an action or a metric: they already work, since a word may mean any of those.
- Guessing that a name is a company. Not now, not later.
- Reopening a decision with `set_decision_status`. A new open entry does that.
