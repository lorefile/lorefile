# Keep a decision's words as written; who confirmed it, where and the run day in their own fields (#67)

Status: build spec, written 2026-12-07 against main at a798749 (Lorefile 0.4.3, format 5). Covers issue #67 and its two open questions. Lane D with #77 and #76 (all three touch `decided:`, `review::by_person`, `patch::record_lines` and the validation codes); build order #67, #77, #76. Decisions are recommended defaults for the owner to confirm at the pre-tag reviews.

Examples are made up (Sam, a solo consultant whose agent sends invoices).

## Why

`learn_run` and Accept add sentences to a decision's `statement`, so the text no longer holds only the decision:

- `run::yes_words` (`src/run.rs:686-688`) appends "<name> said yes in the chat, the agent says." to a confirmed claim (`:704`, `:721`).
- `review::by_person` (`src/review.rs:1207-1232`), run at Accept from `kept_files` (`:1315`), overwrites `by` with the accepter, overwrites `at` with the Accept day, and appends " The run was on <day>." when it still fits `statement_ok`. The comment at `:1310-1313` says the Accept day is deliberate; `src/schema.rs:2193-2194` and README line 1631 say `at` is "the date it was decided (not the date a person accepted it)". The two disagree.

Seen on 0.4.3: a claim with one sentence about a hidden field became `statement: <the sentence>. <name> said yes in the chat, the agent says. The run was on 2026-12-06.` Sam searches decisions for "on the 1st" and every hit carries two sentences nobody decided; a tool that compares statements finds differences nobody made.

What exists: `Decision` (`src/schema.rs:2199-2231`, `deny_unknown_fields`) has `id`, `by`, `at`, `source` (one or many `{kind, ref, link}`), `statement`, `status`, `supersedes`, `private` and `extra: IndexMap<String, Yaml>` (format 5, rule 5: never read by a check, kept, shown and exported; at most 20 keys and 2,000 characters, plain values only, E038; W155 flags a key spelled like a real key). The statement rules are `decisions::statement_ok` (280 characters, one line, no quotes over 8 words). The page renders decisions at `src/ui/index.html:3903`, `describe` dumps the `decided` JSON, `decisions::Row::line` gives the one-line form for `list` and the `decisions` SQL table.

Rules kept: format 5 (no new key: the new facts live under `extra:`, decision 1); rule 5 (nothing under `extra:` changes a verdict, a mask, a grade or what a check runs: these are display facts); same verdicts; the trust fingerprint already excludes `extra` (`src/trust.rs:441-471`), so no grade resets.

## Before and after

```yaml
# before (0.4.3), after Accept on 2026-12-07 of a claim from a run on 2026-12-06
decided:
  - by: Sam
    at: 2026-12-07                 # the Accept day, though the docs say "the day it was decided"
    source: { kind: run, ref: "Invoice run, 2026-12-06#4" }
    statement: Invoices for Acme go out on the 1st. Sam said yes in the chat, the agent says. The run was on 2026-12-06.

# after
decided:
  - by: Sam                        # who accepted it
    at: 2026-12-06                 # the run day: the day it was decided
    source: { kind: run, ref: "Invoice run, 2026-12-06#4" }
    statement: Invoices for Acme go out on the 1st.
    extra:
      accepted_on: 2026-12-07
      confirmed_in: chat           # chat | page | none
      reported_by: agent           # agent | person
```

```
Decision on Invoice.schedule
  "Invoices for Acme go out on the 1st."
  Reported by an agent · confirmed in the chat · run 6 Dec
  Accepted by Sam, 7 Dec                      [Open run step 4]
```

## 1. The change

- `run::decision_for` (`src/run.rs:654-678`) writes the claim's own statement (or `default_statement`) and nothing more; `yes_words` is gone. It sets `extra.reported_by: agent`, `extra.confirmed_in: chat` when `said_yes` (else `none`), and `at = input.run_at` as today.
- `review::by_person` sets `by` to the accepter and `extra.accepted_on` to the Accept day; it leaves `at` and `statement` alone. A decision made by a person on the page (add_decision) gets `reported_by: person`, `confirmed_in: page`, `at` = the day given.
- `describe`, `list(kind="decision")` (`decisions::Row::line`) and the page render the three facts in words: "Reported by an agent · confirmed in the chat · run 6 Dec / Accepted by Sam, 7 Dec". `Row::line` keeps its shape and appends the words in its existing parenthesis.
- `reported_by` says who typed the words (an agent or a person); #76's `origin` (a preview) says where the fact came from; `reported_by: person` never implies `origin: person`.
- The three keys are Lorefile's: `set_extra` from an agent may not write them (refused by name, so an agent cannot forge "confirmed in the page"); a person may edit them on the page like any `extra`.
- Nothing is read by a check (rule 5), so `stability/format-5.txt` and the pins are untouched; `stability/answers.txt` gains the three fields where `describe` already lists `extra`.

## 2. Decisions

1. **Schema keys or the decision's `extra`?** (Issue question 1.) Chosen: `extra`, with the three names above. Alternative: a preview `decision-fields@1` adding real fields to `Decision`. Reason: rule 5 is made for display facts no check reads; `extra` is on in every format 5 space with no preview a person must switch on; the trust fingerprint already ignores it; and when format 6 comes, `lorefile migrate` lifts the three keys into fields. The alternative is right if the owner wants them validated as closed word sets today.
2. **Is `accepted_on` needed?** (Issue question 2.) Chosen: yes. Alternative: rely on the commit and the proposal record. Reason: a decision travels in exports and sheets where the commit does not; and the page's "Accepted by Sam, 7 Dec" line needs it without a git lookup. Named `accepted_on`, not `accepted_at`, so W155 (a key spelled like a real key: `trust.yaml` has `accepted_at`) stays quiet; the builder confirms W155's rule and adjusts the names if any still trips it.
3. **`at` stays the day it was decided.** Chosen: fix `by_person` to the documented meaning; the CHANGELOG's "Upgrading" says Accept no longer moves `at`. Alternative: keep the Accept day and change the docs. Reason: the schema, the README and the issue agree; only the comment at `review.rs:1310` disagrees.
4. **Old decisions.** Out of scope, as the issue says; `migrate` can split them later. A decision whose statement already carries the two sentences is left as written.

## 3. Tests

- `src/run.rs` unit tests: `the_claims_own_statement_keeps_the_yes_or_gives_way_to_the_default` (`:1537`) becomes "keeps the claim's words and records the yes in extra"; the 280-character fallback still works without the appended words.
- `tests/fixes_0_3_6.rs:529` `s8_…_the_decision_names_who_accepted` asserts `by: Sam`, `at` = the run day, `extra.accepted_on` = today, and no "The run was on" in the statement.
- `tests/learn_run.rs`: a confirmed claim → `confirmed_in: chat`, `reported_by: agent`; an unconfirmed one → `confirmed_in: none`; a page `add_decision` → `reported_by: person`, `confirmed_in: page`.
- `tests/extra.rs`: an agent's `set_extra` on `accepted_on` is refused by name; a person's page edit is not.
- W155 does not fire on the three names (a fixture with all three).
- `describe` and `list` words checked against the wireframe's two lines.

## 4. Docs

README "Decisions: who decided, when and where" (the three facts, and `at` means decided), "Extra: values no check reads" (the three Lorefile-owned keys), CHANGELOG ("Changed" + "Upgrading": Accept no longer appends sentences or moves `at`; "Sentences agents read that changed": `list` and `describe` lines), ARCHITECTURE.md (`learn_run` paragraph).

## 5. Build steps

1. `run::decision_for` and `yes_words`; the `extra` facts; run tests.
2. `review::by_person`; the s8 test; `record_lines` writes `extra` in the file's style (lane Y's #63 lands first; if not yet, use today's writer).
3. `set_extra` refusal by name; rendering in `Row::line`, `describe`, the page.
4. Docs. Then #77, then #76 on the same branch.

## 6. Watch out

1. `patch::record_lines` (`src/patch.rs:1751-1783`) appends a `decided:` block textually and falls back to a whole-item rewrite when the text and serde disagree; an `extra:` map inside the block must round-trip through both paths.
2. `decisions::keep` (`src/decisions.rs:312`) carries decisions through rewrites; it must carry `extra` too (it should already, as a field).
3. Sheets drop decision `extra` (`src/sheets.rs:3018-3019`); say so in the docs: the three facts do not travel through sheets.
4. `statement_ok` still refuses mail headers and long quotes; a claim's own words that fail it fall back to the default statement as today, now without the appended sentences.

## 7. Out of scope

The 280-character limit and W139; old decisions; a schema field for the facts (the alternative in decision 1).
