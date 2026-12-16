# Spec: Known questions, and "can this be answered?"

Written 2026-12-16 for Vinay to decide on. **Status: Decided 2026-12-16 by Vinay: every recommended answer accepted ("accept all"). Not built; ships in 0.4.22.**

**Base:** `main` at `8a27a08` (0.4.20).

**Covers** items 8 and 9 of the next-release list:
- **8.** Known questions with checked answers, plus benchmarks.
- **9.** A "can this be answered?" check.

**Builds on:** [2026-12-01-landscape-comparison.md](2026-12-01-landscape-comparison.md) Part 3, item 1 ("Known questions") and item 2 ("A check that expires"); [issue 77, review dates](2026-12-07-issue-77-review-dates.md); [chat cards](2026-12-15-chat-cards.md); [My branch](2026-12-15-my-branch.md).

**In one line:** Lorefile keeps the questions a business really asks, each with the recipe that answers it and the name of the person who checked it. Before an AI answers any question about the business's numbers or rows, it asks Lorefile one thing: "is this known, and if not, can it be answered at all?"

**Standing rules, unchanged:**
- Lorefile keeps the recipe. It never runs it, never holds a login, never fetches a row. The AI runs the recipe with its own login.
- Only a person makes a recipe "checked". No AI and no token can.
- Format 5 stays frozen. The new keys sit behind a preview switch.

---

## My review, in short

Both items are right for Lorefile, and they belong together. Six things I would change from the list as written:

1. **One tool, not two.** "Find a known question" (item 8) and "can this be answered?" (item 9) are the same moment for an AI: the user has just asked something. One call, `can_answer`, does both. It looks for a known question first, and when there is none it says what the space covers and what is missing.
2. **Reuse what exists.** "Who checked it, and when" is already the `checked` grade in `trust.yaml`, set through `record_check`. "Re-check date" is already `review_by`. The word matching is already `summary(task=…)`. This spec adds one kind of definition and one tool. It adds no new trust machinery.
3. **A check must be able to lapse.** A checked recipe that reads the metric `success` is wrong the day someone changes `success`. So a question's fingerprint covers the definitions it uses. Change one, and the check stops counting until a person looks again. No product we compared does this.
4. **The check in item 9 matches words, not meaning.** Lorefile has no language model. It can say "these words match these definitions, and this one has no data". It can't know that "churn" means "clients who did not renew". So its answer must say so, and it must let the AI send the names it plans to use, which Lorefile can check exactly.
5. **Benchmarks, kept small.** Comparing result rows needs a warehouse login. That stays with the AI. What Lorefile can test is whether an AI picks the right definitions for a question. That is version 1: a self-test in chat. No numbers are kept.
6. **The biggest risk is junk.** Vinay's space has 36 rules that ChatGPT filed as "open questions". A new place called "questions" invites the same. So a known question gets its own checks (it must be a question, it must name real definitions, it must have a recipe), and an AI's save is never called "checked".

One naming risk: Needs you already has "Open questions" (things a person must settle). This spec always says **"known questions"** (things people ask of the data, with a recipe). The two never share a list.

---

## The idea in one picture

```
TODAY                                          AFTER
"Which agreements have an open issue?"         "Which agreements have an open issue?"

ChatGPT  summary, describe, where_is           ChatGPT  can_answer("Which agreements have an open issue?")
         … works out a query itself            Lorefile CHECKED ANSWER. Priya Shah checked this recipe
         … Monday: status = 'open'                      on 1 Dec 2026. Here is the query to run.
         … Tuesday: status != 'closed'         ChatGPT  runs that query with its own login
                                                        "Checked answer (Priya Shah, 1 Dec): 3 agreements…"
Two days, two different answers.
Nobody knows which one is right.               Same recipe every day. A name stands behind it.


"What is our churn by partner?"                "What is our churn by partner?"

ChatGPT  guesses a query from table names      ChatGPT  can_answer("What is our churn by partner?")
         gives a confident number              Lorefile CAN'T BE ANSWERED YET.
                                                        Nothing here is called "churn".
                                                        Partner has no data source.
                                                        To fix: save what churn means; bind Partner.
                                               ChatGPT  "I can't answer that from Acme's definitions yet.
                                                        Two things are missing: …"
```

---

## What is true today

Checked on `main` at `8a27a08`:

| Question | Today |
|---|---|
| Does Lorefile keep questions? | No. The "How to use it" page (`renderUsage`, `src/ui/index.html`) shows sample questions, but it makes them up on the spot from the first entity, the first word and each metric ("What was success yesterday?"). Nothing is saved, nobody stands behind them, and an AI never sees them. |
| How does an AI find what bears on a question? | `summary(task="refund an order")` matches the task's words against names, also-called words, tags and descriptions (`task::rank`, `src/task.rs`). It answers in prose, cut to a word budget. It is built for "I am about to do X", and it puts actions and their guardrails first. `search` returns a list of hits. Neither gives a verdict or says what is missing. |
| Where is a recipe kept? | On a metric (`source: {connection, table, filter, measure}`), and on an entity's data binding (`where_is` returns `recipe` and `field_columns`). A function has `runs:`. A question that needs a filter, a grouping or a join on top of these has no home. |
| What does "checked" mean? | A grade in `trust.yaml`: `{grade: checked, by, at, of, against, note}` (`src/trust.rs`). An AI reports a check with `propose_patch(record_check)`; it waits, and a person confirms it in the page, in their name (`Server::record_check`, `src/mcp.rs`). It exists for a metric only (`patch.rs`: `"record_check" => &[("metric", "name")]`). |
| What goes stale? | `of` is a fingerprint of the definition. Edit the definition and the grade stops counting (W113). A metric's fingerprint also covers the sources it reads. |
| Is there a re-check date? | Yes, as the preview `review-by@1` (`src/review_dates.rs`): `review_by:` on a definition or a decision. Past the date, `validate` says W166, `summary` says "Past review", `describe` adds `past_review`. It never changes a grade or an answer. |
| What does a "known but missing" look like? | Spread over several places: "field no column feeds" (W133), "entities without data" (`page::facts`, `unbound`), open decisions (`decisions::to_settle`), proposed grades, retired definitions. No single call puts them together for one question. |
| Which tools draw a card? | Six (`card::TOOLS`, `src/card.rs`): the three saves, `describe`, `summary`, `needs_you`. |
| How does a new key get into the files? | A preview (`src/preview.rs`): a table of `(kind, key)` pairs. A file that uses one without the space naming the preview is an error (E037). An older copy of Lorefile refuses a space with a preview it doesn't know (E036). |

---

## Part 1 · A known question

### Before and after

Acme works with data partners (Globex, Initech). Its space has `Agreement`, `AgreementIssue` and `Partner`, read from `acme_warehouse`. It has no metrics yet. Priya Shah runs partnerships. Sam Lee is the analyst.

**Before.** Priya asks ChatGPT every Monday: "Which agreements have an open issue?" ChatGPT reads the entities and writes a query. One week it treats `parked` issues as open. The next week it doesn't. Sam asks Claude the same question and gets a third list. Each answer sounds sure.

**After.** The question is kept once:

```yaml
# logic/questions.yaml
questions:
  - question: open_issues_by_agreement
    asks: Which agreements have an open issue?
    also_asked:
      - agreements with problems
      - what is stuck with our partners
    answer: >
      List every Agreement that has at least one AgreementIssue whose status is open.
      Show the partner's name, the issue and the day it was raised, oldest first.
      A parked issue is not open.
    uses: [Agreement, AgreementIssue.status, AgreementIssue.raised_on, Partner.name]
    params:
      partner: "Optional. One partner's key, like globex. Left out: every partner."
    run:
      connection: acme_warehouse
      sql: |
        select p.name, a.agreement_id, i.title, i.raised_on
        from agreements a
        join partners p on p.partner_id = a.partner_id
        join agreement_issues i on i.agreement_id = a.agreement_id
        where i.status = 'open' and ({{partner}} is null or p.partner_id = {{partner}})
        order by i.raised_on
    owner: Priya Shah
    review_by: 2027-03-01
```

```yaml
# trust.yaml (written by Lorefile, never by an AI)
trust:
  questions:
    open_issues_by_agreement: { grade: checked, by: "Priya Shah via page", at: "2026-12-01", of: "5c1e90ab77d2", against: "acme_warehouse", note: "Same 3 agreements as the partner tracker for the week of 30 Nov" }
```

Now every AI gets the same recipe, and says who checked it.

### The keys

| Key | What it holds | Needed? |
|---|---|---|
| `question` | A short name, as a metric has one. `describe("open_issues_by_agreement")` opens it. | yes |
| `asks` | The question, as a person asks it. | yes |
| `also_asked` | Other ways people ask the same thing. | no |
| `answer` | The recipe in plain words: which rows, which filter, what to show. Never a result. | yes |
| `uses` | The definitions the recipe reads: entities, fields (`Entity.field`), metrics, functions. | yes, at least one |
| `params` | The parts a person may change, each with a sentence. Written `{{name}}` in the recipe, as a metric's filter already does. | no |
| `run` | What the AI runs with its own login. One of: `{connection, sql}` (a query for that warehouse), or `{connection, tool, params}` (a tool on another MCP server, as a metric's source is written). | no |
| `owner`, `caveats`, `tags`, `decided`, `extra`, `review_by` | As on a metric. | no |

When `uses` names one metric and there is no `run`, the recipe is the metric's own recipe. The question then only adds the words, the filter in `answer`, and the check.

**It never holds a number.** There is no key for a result. The note on a check ("Same 3 agreements as the partner tracker") is free text a person writes, as today.

### Where it lives, and why

**A preview, `known-questions@1`, and a new kind of file** whose top key is `questions:`. By habit it is `logic/questions.yaml`; a large space may keep one per area (`logic/partnerships/questions.yaml`). The preview also covers the `questions:` section of `trust.yaml`.

Why a preview, and not "encoded in existing keys" (the way "Not a person" lives in `people.yaml`):
- A question has its own shape: words, a recipe, parameters, a check. Hiding it inside a glossary word or a decision would mean every check that reads words or decisions has to learn to skip it. That is the kind of trick that made 36 rules look like open questions.
- A preview can be turned off, changed or withdrawn before 0.5. We will want to change this shape after a month of real use.

Why its own file, and not a key on a metric or in `ontology.yaml`:
- **Not on a metric.** Vinay's space has 11 entities and no metrics. Its questions are about rows ("which agreements…"). A question may also read two metrics. So a question can't hang off one metric.
- **Not in `ontology.yaml`.** A space may keep a hundred questions. That file is the space's front page.

What it costs: `src/preview.rs` gains one kind, "question", in `KINDS`, and the loader's `classify` learns one more top key. An older copy of Lorefile refuses a space that turns the preview on (E036). That is the stated cost of every preview. lorefile.dev runs one copy, so nothing breaks there.

### Grades: who stands behind it

The same three grades as a metric, in the same file, by the same code (`trust::Kind` gains `Question`):

| Grade | How it gets there | What an AI says |
|---|---|---|
| **proposed** | An AI saved it. | "Known question, not reviewed." |
| **accepted** | A person accepted it, or wrote it on the page. | "Known question, accepted by Sam Lee. Nobody has checked its result." |
| **checked** | A person confirmed a check: they ran the recipe (or watched their AI run it) and compared the result with something they trust. | "Checked answer. Priya Shah, 1 Dec 2026." |

- An AI reports a check with the existing `propose_patch(record_check)`, now with `kind: "question"`. It waits. A person confirms it on the page, and it becomes checked in their name. Nothing here is new except the kind.
- With My branch (0.4.20), a person's own AI saves a question to that person's branch. It is `proposed` there. Publish makes it `accepted`, as for any definition. It is never `checked` by publishing.

### When a check stops counting

**1. Something it uses changed.** The fingerprint (`of`) covers `answer`, `uses`, `params` and `run`, and also the fingerprint of each definition in `uses`: a metric's recipe, an entity's data binding. This is how a metric's fingerprint already covers its sources.

```
Before:  Priya checked open_issues_by_agreement on 1 Dec.
         On 9 Dec Sam points AgreementIssue at a new table.
         A plain grade would still say "checked by Priya".
After:   The AI says "Was checked by Priya Shah on 1 Dec 2026. AgreementIssue's data
         changed on 9 Dec, so the check no longer stands."
         Needs you: "1 known question needs a re-check: AgreementIssue changed."
```

Changing only the words (`asks`, `also_asked`, `caveats`, `owner`, `tags`) keeps it checked, as a metric's description does.

**2. Its re-check date passed.** `review_by:` on a question, read by the code that reads every other review date (`review_dates::all`). It is part of this preview, so a space doesn't have to turn on two switches.
- When a person confirms a check, the dialog offers **"Re-check by"**, filled in with three months from today. They may change it or clear it.
- Past the date: W166 as today, Needs you counts it, and the AI's sentence changes to "Checked by Priya Shah on 1 Dec 2026. Past its re-check date (1 Mar 2027)."
- The grade itself doesn't change, as issue 77 decided: a date is about attention. But the words **"Checked answer"** are only used when the check is current *and* not past its date. This is the one place where a review date changes what an AI says first.

### The checks on a known question

Each has a `fix` line the AI hears when it saves. Numbers are fixed at build time; the other specs of 16 Dec take W184 to W186, so these become W187 and up (W-a to W-d are placeholders).

| Code | When | The fix the AI hears |
|---|---|---|
| E (error) | `uses` names something that isn't in the space. | "No field `AgreementIssue.state`. Did you mean `status`?" |
| E (error) | `run.connection` is not a source. | "Name a source under `sources/`." |
| E (error) | `run.sql` is not one read-only statement (it must start with `select` or `with`, and hold one statement). The same test the `query` tool uses. | "A known question's query only reads. Take the rest out." |
| W-a | `asks` is not a question: it doesn't end in "?" and doesn't start with a question word, or it starts with an order ("Record…", "Keep…", "Always…"). | "This is a rule, not a question people ask. Put a rule in a description or a guardrail. Put something a person must settle in `decided` with `status: open`." |
| W-b | No recipe: no `run`, `uses` names no metric, and `answer` is under 12 words. | "Say how: which rows, which filter, what to show." |
| W-c | Two questions ask the same thing (the same words once capitals and punctuation are gone, or one's `asks` is in another's `also_asked`). | "Keep one. An AI picks between them at random." |
| W-d | `{{name}}` is used and not in `params`, or the other way round. | "Add `name` to `params` with one sentence, or take it out." |
| W-e | `run.connection` is not the source the `uses` entities are bound to. | "The query reads `old_warehouse`; Agreement is bound to `acme_warehouse`." |
| W-f | `answer`, `run` or a param holds what looks like a person's data or a secret (an email address, a key). The tests that already guard a decision's `statement` and a source's settings. | "A recipe holds no values from the data. Make it a parameter." |
| W-g | `uses` names a retired definition. | "Use `net_revenue`: `gross_revenue` was retired on 3 Nov." |
| W113 | The check no longer stands (above). | "Run it again and report the check (`record_check`)." |
| W166 | Past its re-check date (exists). | as today |

A question that uses a private definition is itself private: an AI that may not see the one doesn't see the other. It is counted, never shown, as today's private definitions are.

---

## Part 2 · What an AI can ask: `can_answer`

### One new tool

```
can_answer(question, uses?, test?)        read-only · experimental
```

- `question`: the user's question, as they asked it.
- `uses` (optional): the names the AI plans to use. Lorefile checks these exactly.
- `test` (optional): for the self-test in Part 5.

It answers with a verdict, a sentence to say, and lists:

| Verdict | Means |
|---|---|
| `checked` | A known question matches, and its check is current. Run its recipe. |
| `known` | A known question matches, but it is not reviewed, not checked, lapsed, or past its date. |
| `covered` | No known question. Every part of the question matched a definition, the entities have data, and nothing open is in the way. Build the answer from them. |
| `partly` | Some parts matched. `missing` says what is in the way. |
| `not_covered` | Nothing in the space is named for this. |

### Example 1 · A checked answer

```
can_answer("which agreements have an open issue with Globex?")

{
  "verdict": "checked",
  "say": "Checked answer. Priya Shah checked this recipe on 1 Dec 2026 against acme_warehouse. Re-check by 1 Mar 2027.",
  "known": [{
    "name": "open_issues_by_agreement",
    "asks": "Which agreements have an open issue?",
    "match": "close: 5 of 6 words. Use it only if it is the same question.",
    "answer": "List every Agreement that has at least one AgreementIssue whose status is open. …",
    "uses": ["Agreement", "AgreementIssue.status", "AgreementIssue.raised_on", "Partner.name"],
    "params": { "partner": "Optional. One partner's key, like globex. …" },
    "run": { "connection": "acme_warehouse", "sql": "select p.name, …" },
    "owner": "Priya Shah",
    "review_by": "2027-03-01"
  }],
  "how": "Run `run` with your own login for acme_warehouse. Change only the params. If you change anything else, say \"Based on a checked answer, changed: …\" instead of \"Checked answer\"."
}
```

### Example 2 · Not known, but covered

```
can_answer("how many agreements did we sign with Initech this year?")

{
  "verdict": "covered",
  "say": "No known question. Built from Acme's definitions: Agreement (accepted), Partner (accepted). Nobody has checked this recipe.",
  "known": [],
  "covers": [
    { "words": "agreements", "by": "entity Agreement", "grade": "accepted", "data": "acme_warehouse · agreements" },
    { "words": "sign", "by": "field Agreement.signed_on", "data": "column signed_on" },
    { "words": "Initech", "by": "row initech of Partner" }
  ],
  "missing": [],
  "matched_by": "words",
  "note": "Lorefile matched words, not meaning. Check with the user that these are the right things.",
  "next": ["where_is(\"Agreement\")"],
  "offer": "If the user says the answer is right, offer once to save it as a known question (propose_patch, op add_question). Send the recipe you ran, never its result."
}
```

### Example 3 · Can't be answered yet

```
can_answer("what is our churn by partner?")

{
  "verdict": "partly",
  "say": "Lorefile can't cover this yet. 3 things are missing.",
  "covers": [ { "words": "partner", "by": "entity Partner", "grade": "proposed" } ],
  "missing": [
    { "what": "nothing_named", "words": ["churn"],
      "add": "Ask the user what churn means here, then save it: add_term, or add_metric if it is a number." },
    { "what": "no_data", "on": "Partner",
      "add": "No source feeds Partner. Ask where its rows live, then set_source." },
    { "what": "open_question", "on": "Agreement.status",
      "question": "Does a paused agreement count as active?", "asked_of": "Priya Shah",
      "add": "A person settles this on the page, under Needs you." },
    { "what": "not_reviewed", "on": "Partner",
      "add": "An AI proposed Partner and no person has accepted it. Say so if you use it." }
  ],
  "matched_by": "words"
}
```

**The kinds of "missing"**, each from code that exists:

| `what` | Where it comes from today |
|---|---|
| `nothing_named` | `task::Ranked.unnamed`: the words that match no name, also-called word or tag |
| `no_data` | an entity with no source (`page::facts`, `unbound`), or a source still proposed |
| `no_column` | a field no column feeds (W133) |
| `no_metric` | the question asks for a number ("how many", "total", "average", "rate", "per") and no metric matched. Said softly: "a count of rows may do. If people ask this often, save a metric." |
| `open_question` | an open or conflicting decision on a matched definition (`decisions::to_settle`) |
| `not_reviewed` | a proposed grade (`trust`) |
| `retired` | `retired.rs`, with what to use instead |
| `past_review` | `review_dates::past` |
| `not_here` | the caller named something in `uses` that isn't in the space; the eight nearest names come back, as a wrong name does today |
| `private` | a count only: "1 definition this connection may not see" |

**With `uses`.** When the AI sends `uses: ["Agreement", "churn_rate"]`, Lorefile checks each name exactly, and `matched_by` reads `"names"`. This is the honest mode: the AI understands the question, and Lorefile knows the state of each definition.

### Why a new tool, and not part of `summary` or `search`

| Option | Why not |
|---|---|
| Inside `summary(task=…)` | `summary` is stable (STABILITY.md) and answers in prose under a word budget. A verdict and a `missing` list need structure. `summary`'s task form is tuned for "I am about to do X" and puts actions first. |
| Inside `search` | `search` returns hits. It has no idea of "missing". |
| Two tools (`find_question`, `check_answerable`) | An AI would have to choose. One question from the user should be one call. |

`can_answer` is built from the same parts: `task::rank` for the words, `where_is`'s readiness for data, `trust` for grades. It sits in `READ_TOOLS`. It is experimental, so it is not in `STABLE_TOOLS` or `CORE_TOOLS` yet.

### Small additions to tools that exist

| Tool | Gains |
|---|---|
| `summary` | One line: "Known questions: 12 (7 checked, 2 need a re-check). Before you answer a question about numbers or rows, call can_answer." |
| `describe("open_issues_by_agreement")` | The whole question: recipe, `trust` with `say`, `past_review`, its decisions. |
| `describe("Agreement")` | `questions`: the known questions that use it (names and grades). |
| `search`, `list` | `kind: "question"`, with the filters they have (`area`, `owner`, `grade`). A question's area is the area of the first entity it uses. |
| `propose_patch` | `add_question` (all keys above), `set_question` (change one; changing the recipe ends the check), and `kind: "question"` for the ops that take a kind: `record_check`, `set_review_by`, `set_owner`, `add_decision`, `set_extra`, `set_private`, `set_retired`. |
| `needs_you` | Two groups, counted: "known question needs a re-check" and "known question past its date". A proposed question already counts under "in use, not reviewed". |

### How any AI learns to do this alone

Fix it in Lorefile, not in prompts:
- **Server instructions** (`full_instructions`, `src/mcp.rs`) gain three sentences: "Before you answer a question about this business's numbers or rows, call `can_answer` with the user's question. Start your answer with its `say` sentence. When it says something is missing, tell the user what is missing instead of guessing."
- **The `say` sentence** comes from Lorefile, as `trust.say` does. The AI doesn't compose it.
- **The `offer` line** tells the AI when to offer a save: once, after the user says the answer is right. Not after every answer.
- **The checks** above catch a bad save and tell the AI the fix, so a junk question is corrected in the same chat.

---

## Part 3 · The page

**"Known questions" takes the place of "How to use it"** in the sidebar, under Use, second after Needs you. It has the same layout as the Entities page (the layout item 1 of this release gives every Build page): list, detail with tabs, Notes.

```
┌─ Contents ──────────┐┌─ Known questions ─────────────────────────────────────────────────────┐
│ Home                ││ What people ask about Acme, the recipe that answers it, and who       │
│ BUILD               ││ checked it. Your AI asks here first.                                  │
│ 1 Sources           ││                                                                       │
│ 2 Entities          ││ ┌ Try a question ─────────────────────────────────────────────┐       │
│ …                   ││ │ what is our churn by partner?                        [ Ask ] │       │
│ USE                 ││ └──────────────────────────────────────────────────────────────┘       │
│ Needs you        3  ││  CAN'T BE ANSWERED YET · 3 things are missing                         │
│ Known questions  2  ││  · Nothing here is called "churn"                  [ Add a word ]     │
│ Agents              ││  · Partner has no data source                      [ Open Partner ]   │
│ Review board        ││  · Open question on Agreement.status, asked of Priya Shah             │
│ …                   ││                                                                       │
└─────────────────────┘│ [ Find a question… ]            Grade: any ▾   Area: every ▾          │
                       │                                                                       │
                       │ CHECKED · 7                                                           │
                       │ ✓ Which agreements have an open issue?                                │
                       │   Priya Shah · 1 Dec 2026 · re-check by 1 Mar 2027                    │
                       │ ✓ How many agreements did each partner sign this quarter?             │
                       │   Sam Lee · 28 Nov 2026 · re-check by 28 Feb 2027                     │
                       │                                                                       │
                       │ NEEDS A RE-CHECK · 2                                                  │
                       │ ! Which partners have no signed agreement?                            │
                       │   Was checked by Sam Lee on 20 Nov. Partner's data changed on 9 Dec.  │
                       │                                                                       │
                       │ NOT CHECKED · 3                                                       │
                       │ ○ What did Globex counter-offer on the fee?   saved by ChatGPT for    │
                       │   Priya Shah · not reviewed                        [ Review ]         │
                       │                                                                       │
                       │ COULD ALSO ANSWER · worked out from the definitions, nobody checked   │
                       │ · What is an Agreement, and what do we track about it?                │
                       │ · Where does AgreementIssue data live?           [ Save as known ]    │
                       └───────────────────────────────────────────────────────────────────────┘
```

**One question, opened:**

```
┌─ Which agreements have an open issue? ─────────────────────────────────  ⋯ ─┐  ┌─ Notes ─────────┐
│ ✓ CHECKED · Priya Shah · 1 Dec 2026 · against acme_warehouse                │  │ Re-check by     │
│   "Same 3 agreements as the partner tracker for the week of 30 Nov"         │  │ 1 Mar 2027      │
│                                                                             │  │                 │
│ [ Recipe ]  Uses · 4   Checks · 1   YAML                                    │  │ People also ask │
│                                                                             │  │ · agreements    │
│ IN WORDS                                                                    │  │   with problems │
│ List every Agreement that has at least one AgreementIssue whose status is   │  │ · what is stuck │
│ open. Show the partner's name, the issue and the day it was raised, oldest  │  │   with our      │
│ first. A parked issue is not open.                                          │  │   partners      │
│                                                                             │  │                 │
│ YOU MAY CHANGE                                                              │  │ Owner           │
│ partner   Optional. One partner's key, like globex.                         │  │ Priya Shah      │
│                                                                             │  └─────────────────┘
│ WHAT YOUR AI RUNS · on acme_warehouse, with its own login          [ Copy ] │
│ select p.name, a.agreement_id, i.title, i.raised_on from agreements a …     │
│                                                                             │
│ Lorefile keeps this recipe. It never runs it.                               │
│                                                                             │
│ [ I checked it… ]   [ Edit ]                                                │
└─────────────────────────────────────────────────────────────────────────────┘
```

- **Try a question** runs `can_answer` through the page's `/api/tool` route, the route "Try it from here" uses today. The person sees what their AI sees.
- **I checked it…** opens the dialog a metric's check has: against what, a note, and "Re-check by" (three months, editable).
- **Uses** lists each definition with its grade, and links to it. A definition that changed since the check is marked.
- **Checks** is the question's history of checks: who, when, against what.
- **Could also answer** is today's made-up list from `renderUsage`, kept, and named for what it is. "Save as known" opens the form with the words filled in.
- The "Three steps" card from "How to use it" (how to connect an AI) moves to the top of the Agents page, where connections are.
- There is no Run button. lorefile.dev has no DuckDB, and Lorefile doesn't query a client's warehouse.

**On an entity's page**, the About tab gains one line: "Known questions · 3", linking to the list narrowed to that entity.

**Needs you** gains the two counted rows from Part 2.

**The app (lorefile-app):** no change is needed. The page and the MCP tool come from the library. A person turns the preview on in Settings › Previews. The app's card smoke test (`src/lore.rs`, three card tools) could add `can_answer` later.

---

## Part 4 · The chat card

`can_answer` becomes the seventh card tool (`card::TOOLS`). As for every card, `card::of` reads only the final text, after the private guards.

```
┌──────────────────────────────────────────────────────────────┐
│ ACME · CHECKED ANSWER                                        │
│ Which agreements have an open issue?                         │
│                                                              │
│ ✓ Checked by Priya Shah · 1 Dec 2026 · re-check by 1 Mar 2027│
│                                                              │
│ USES                                                         │
│ Agreement · AgreementIssue (status, raised_on) · Partner     │
│                                                              │
│ YOU MAY CHANGE   partner                                     │
│                                                              │
│ [ Open in Lorefile ↗ ]                                       │
│ Lorefile keeps the recipe. Your AI runs it with its own login.│
└──────────────────────────────────────────────────────────────┘

┌──────────────────────────────────────────────────────────────┐
│ ACME · CAN'T BE ANSWERED YET                                 │
│ What is our churn by partner?                                │
│                                                              │
│ 3 THINGS ARE MISSING                                         │
│ · Nothing here is called "churn"                             │
│ · Partner has no data source                                 │
│ · Open question on Agreement.status · asked of Priya Shah    │
│                                                              │
│ [ Open Known questions ↗ ]                                   │
└──────────────────────────────────────────────────────────────┘
```

The other states use the same card with a different first line: "KNOWN QUESTION · NOT REVIEWED", "KNOWN QUESTION · NEEDS A RE-CHECK", "NOT KNOWN · BUILT FROM ACME'S DEFINITIONS".

The card never shows the query. It is long, and the 8 KB limit is for rows people read.

**A limit to know about.** ChatGPT shows one card per answer: the last tool's. After `can_answer`, the AI calls its data tool, so in ChatGPT this card will often not be seen. That is why the `say` sentence matters more than the card: the words reach the person either way.

### How an AI says "checked answer"

The first line of the AI's answer is Lorefile's `say` sentence. The fixed forms:

| State | The sentence |
|---|---|
| checked, current | "Checked answer. Priya Shah checked this recipe on 1 Dec 2026 against acme_warehouse. Re-check by 1 Mar 2027." |
| checked, past its date | "Checked by Priya Shah on 1 Dec 2026. Past its re-check date (1 Mar 2027)." |
| check lapsed | "Was checked by Priya Shah on 1 Dec 2026. AgreementIssue's data changed on 9 Dec, so the check no longer stands." |
| accepted | "Known question, accepted by Sam Lee on 28 Nov 2026. Nobody has checked its result against real rows." |
| proposed | "Known question, not reviewed. An AI saved this recipe on 14 Dec 2026 and no person has looked at it." |
| covered | "No known question. Built from Acme's definitions: Agreement (accepted), Partner (accepted). Nobody has checked this recipe." |
| partly, not covered | "Lorefile can't cover this yet. 3 things are missing." |

Two rules the tool's answer states in `how`:
- "Checked answer" is said only when the AI ran the recipe as written, changing only the params.
- A close match ("5 of 6 words") is used only if it is the same question. When unsure, the AI asks the user.

Lorefile can't force an AI to obey. The self-test below measures whether it does.

---

## Part 5 · Benchmarks: a self-test

**What a benchmark is here:** the checked questions of a space, used as a test of whether an AI picks the right definitions.

**Before.** Sam connects a new AI app to Acme's space. He has no way to know whether it reads the definitions well, short of asking a few things and reading the answers.

**After.** Sam says "Test yourself on Acme's known questions."

```
AI        list(kind="question", test=true)
Lorefile  12 checked questions, the words only, no recipes:
          1. "what is stuck with our partners"          ← one of also_asked, so the wording differs
          2. "How many agreements did each partner sign this quarter?"
          …
          For each: decide which definitions you would use, then call
          can_answer(question, uses=[…], test=true). Don't open the question first.

AI        can_answer("what is stuck with our partners", uses=["Agreement", "Partner"], test=true)
Lorefile  { "test": { "found": "open_issues_by_agreement", "same": false,
                      "left_out": ["AgreementIssue"], "extra": [] },
            … then the recipe, as in Part 2 }
…
AI        "Self-test on Acme: 10 of 12. I missed AgreementIssue on question 1, and used a
           retired metric on question 7."
```

- **What is compared:** the entities and metrics in the AI's `uses` against the recipe's `uses`. Fields are not compared: two right queries may read different columns.
- **Where the number comes in:** the test's answer also says "If you can reach acme_warehouse, run both your own query and the checked recipe, and say whether they agree." The AI does that with its own login. Lorefile sees neither result.
- **What is kept:** nothing, in version 1. The result is in the chat. Keeping a tally ("ChatGPT, 14 Dec: 10 of 12") needs the usage store that item 11 of this release designs; it should land there, as counts only.
- **What this doesn't do:** it doesn't compare result rows (Databricks compares the first 5,000). That needs a login to the warehouse, which Lorefile never has.
- **Honest limit:** the AI marks its own test, and it could open the question first. This is a check of ability, not a guard against cheating. A script that runs the test from outside is left for later.

---

## Lorefile's rules kept

| Rule | How |
|---|---|
| Keeper, not executor | A question holds a recipe as text. No code path runs `run.sql`. The page has no Run button. `can_answer` reads only the space's files. |
| No credentials | `run.connection` is a source's name. The check W-f warns on anything that looks like a secret or a person's data in a recipe. |
| No rows | No key holds a result. The self-test compares names. A check's note is a person's own words, as today. |
| People decide | An AI's question is `proposed`. Only a person's confirmed check makes it `checked`. An AI's `set_review_by` waits for a person, as today. |
| Format 5 frozen | Everything new is behind `known-questions@1`. With the preview off, a space reads exactly as it does today. |
| Made-up names | Acme, Globex, Initech, Priya Shah, Sam Lee throughout, in the spec, tests and README. |
| Fix it in Lorefile | Seven checks with `fix` lines; the `say`, `how` and `offer` lines; three sentences in the server instructions. No prompt for any one AI. |
| Private stays private | A question that uses a private definition is private. `can_answer` counts what the caller may not see, and never names it. The card is built from the final text. |

---

## Decisions for Vinay

Each has my recommendation.

1. **Where known questions live.** A preview, `known-questions@1`, with its own file kind (`questions:` in `logic/questions.yaml`) and a `questions:` section in `trust.yaml`. The other ways: a key on a metric (fails for a space with no metrics, like yours), a list in `ontology.yaml` (crowds the front page), or encoded in the glossary (a trick that every check must learn to skip). **Recommend: the preview with its own file.**
2. **The name.** "Known questions" everywhere, never "questions" alone, so it is never mixed up with Needs you's "Open questions". **Recommend: yes.**
3. **May a recipe hold a query?** Yes: SQL, or a tool call on another MCP server, as text. Lorefile refuses a query that isn't one read-only statement, and warns on values that look like a person's data. The other way is words only, which leaves each AI to write its own query, the problem we are fixing. **Recommend: allow the query.**
4. **Who makes it "checked".** Only a person, through the check flow metrics have (`record_check`, confirmed on the page). An AI's save is "not reviewed". Publishing a branch makes it "accepted", never "checked". **Recommend: yes.**
5. **A check lapses when something it uses changes.** Change the metric or the data binding, and every question that reads it needs a re-check. This is strict: one change to a busy metric may un-check twenty questions. Needs you shows them as one row. **Recommend: yes. A stale "checked" is worse than a long list.**
6. **The re-check date.** `review_by` on a question, inside this preview. Offered as three months when a person confirms a check; they may clear it. Past the date the grade stays, but the AI no longer says "Checked answer". **Recommend: yes, three months.**
7. **Item 9 as a tool.** One new experimental tool, `can_answer`, which finds a known question and, when there is none, says what is covered and what is missing. Not inside `summary` (stable, prose) or `search` (hits only), and not two tools. **Recommend: one new tool.**
8. **Where the page goes.** "Known questions" under Use, in place of "How to use it"; the made-up sample questions stay as "Could also answer"; the connect steps move to Agents. The other way: a third tab on Logic, beside metrics and functions. **Recommend: under Use, replacing "How to use it".**
9. **A card for `can_answer`.** A seventh card. ChatGPT will often not show it, because the data tool's answer comes last. **Recommend: build it, and rely on the `say` sentence.**
10. **Benchmarks, version 1.** A self-test in chat that compares which definitions the AI picked. No result rows compared, no expected numbers kept, no tally stored until item 11's usage store exists. **Recommend: this small version.**
11. **When an AI offers to save a question.** Once, after the user says the answer is right. Not after every answer. **Recommend: yes.**
12. **`can_answer` in the small tool set (`--tools core`).** Not yet: it is experimental, and `core` is five stable tools. **Recommend: leave it out for now.**
13. **Ship in two slices.** Slice A: the format, the checks, the grades, `can_answer`, the save ops, and a plain list page. Slice B: the full page, the card, and the self-test. **Recommend: both in this release if time allows; slice A alone is worth shipping.**

---

## Build steps

**Slice A**

1. **The preview and the shape.** `preview.rs`: `known-questions@1`, a new kind "question" in `KINDS`. `schema.rs`: `QuestionDef` (strict keys) and `QuestionsFile`. `loader.rs` `classify` and `preview.rs` `definitions`: the top key `questions`. `ontology.rs`: `ont.questions`, name clashes with other definitions refused as for a metric.
2. **Grades.** `trust.rs`: `Kind::Question`, the `questions:` section, a fingerprint that covers the recipe and each used definition's fingerprint. W113 worded for a question ("AgreementIssue's data changed on 9 Dec").
3. **Review date.** `review_dates.rs` reads a question's `review_by` under this preview; `preview.rs` lists the key.
4. **The checks.** `validate.rs`: the three errors and W-a to W-g, each with its `fix`. The read-only test shared with `query`; the personal-data and secret tests shared with decisions and sources.
5. **Save ops.** `patch.rs`: `add_question`, `set_question`; `kind: "question"` on `record_check`, `set_review_by`, `set_owner`, `add_decision`, `set_extra`, `set_private`, `set_retired`. `proposals::store_check` for a question.
6. **`can_answer`.** A new module (`src/answer.rs`) on `task::rank`, with the verdict, `covers`, `missing`, `say`, `how`, `offer`. `mcp.rs`: the tool, `READ_TOOLS`, the private guards, `call_hidden` for a caller who may not see private definitions.
7. **Tools that exist.** `summary`'s line, `describe` of a question and `questions` on an entity, `search` and `list` with `kind: "question"`, `needs_you`'s two groups (`needs.rs`).
8. **Guidance.** Three sentences in `full_instructions` and one in `core_instructions`.
9. **A plain page.** The list with the grades, the detail with Recipe and YAML, "I checked it…".
10. **Docs and pins.** README ("Known questions", "What an agent can ask", "Validation codes", "Previews"), CHANGELOG, `stability/previews.txt`, `stability/mcp.txt` (through `LOREFILE_BLESS=1 cargo test surface`). One example space gains three questions with the preview on. Not a shipped pack: packs never use a preview.

**Slice B**

11. **The full page.** Try a question, the sections, Uses and Checks tabs, Notes, "Could also answer" with "Save as known", the line on an entity's page, the connect steps moved to Agents.
12. **The card.** `card.rs`: `can_answer` in `TOOLS`, its subset of the text; `ui/card.html`: the states in Part 4.
13. **The self-test.** `list(kind="question", test=true)` and `can_answer(…, test=true)`.

## The tests that prove it

- **Format.** A space with `questions:` and the preview off is refused (E037). With it on, it loads. A copy that doesn't know the preview refuses the space (E036). `tests/format_guard.rs` stays green: no format 5 key changed.
- **Checks.** One test per code, each asserting the `fix` words. "Record the counter-offer without assuming it was accepted" as `asks` gets W-a. A query with `delete` or two statements is an error.
- **Grades.** An AI's `add_question` is proposed. A person's confirmed check makes it checked in their name. Changing `answer` or `run` ends the check; changing `also_asked` doesn't. Changing the binding of a used entity ends the check, and W113 names the entity.
- **An AI can't grade.** `propose_change` on `trust.yaml` is refused as today; `record_check` on a question waits for a person.
- **Review date.** Past the date: W166, the `say` sentence changes, the grade doesn't.
- **`can_answer`.** The three examples in Part 2, word for word. The exact words of `asks` and of each `also_asked` give `match: "same"`. `uses` with a wrong name returns `not_here` with near names. A question that uses a private definition is not returned to a caller who may not see it, and the count says 1.
- **Never runs.** A test that a question whose `run.connection` is readable here (a CSV source) still executes nothing: no `DataLayer` read happens in `can_answer`.
- **Card.** `card::is_subset` holds for every state. The card never carries `run`.
- **Self-test.** With `test=true`, `list` returns no recipe; `can_answer` without `uses` is refused; `same` is true when the entities and metrics match, whatever the fields.
- **Small spaces unchanged.** With the preview off, `summary`, `describe`, `search`, `list` and `needs_you` answer byte for byte as in 0.4.20 on the shipped examples.

## Size

| Part | Size |
|---|---|
| Slice A: format, grades, checks, ops (steps 1–5) | M · 5 days |
| Slice A: `can_answer`, existing tools, guidance (steps 6–8) | M · 4 days |
| Slice A: plain page, docs (steps 9–10) | S · 2 days |
| Slice B: full page (step 11) | M · 3 days |
| Slice B: card (step 12) | S · 1 day |
| Slice B: self-test (step 13) | S · 2 days |
| **All** | **L · about 17 days** (slice A alone: about 11) |

## Risks

- **Junk questions.** AIs may save every question they are asked. Guarded by the `offer` rule (once, after the user says it is right), W-a, W-b and W-c, and by "not reviewed" on every AI save. If it still happens, the fix is a tighter check, not a prompt.
- **Word matching overclaims.** `covered` means "the words match", not "the answer will be right". The answer says so (`matched_by: "words"`, the note), and the `say` sentence for `covered` ends "Nobody has checked this recipe." The `uses` mode is exact.
- **A close match used for a different question.** "Open issues" and "open issues raised this month" share most words. A close match never says `same`, and the `how` line tells the AI to ask.
- **Lapsed checks pile up.** A change to a hub entity ends many checks at once (decision 5). Needs you shows one row per cause, not one per question.
- **A query that drifts from the metric.** A question may name `success` and carry its own SQL with a different filter. The fingerprint ends the check when `success` changes, and a person who checks it is expected to compare. A check that parses SQL against the metric is left out.
- **Text of queries in git.** A query names tables and columns. That is no more than a binding says today. W-f guards values.
- **Two previews meet.** A question's `review_by` is read under `known-questions`, a metric's under `review-by`. The message for each names its own preview.
- **A long tool list.** One more tool for the AI to choose from. Its description starts with when to call it, and `summary` points at it.

## Left out

- Running a recipe, on the page or anywhere.
- Comparing result rows, and keeping expected numbers.
- A stored tally of self-tests, and a test run by a script from outside (after item 11's usage store).
- Suggesting known questions from what AIs asked and found no match for (Snowflake's suggestion queue). It needs the usage counts of item 11; `can_answer` is the place those counts would come from.
- Checking a query's SQL against the definitions (do the tables match the bindings?).
- Known questions in the Ossie, OWL and Markdown exports, in sheets, and as a table in `query`. The one-file export carries them, as it carries every file.
- A metric-style `variants:` for one question on several warehouses.
- `can_answer` in `--tools core`, and making it stable.
