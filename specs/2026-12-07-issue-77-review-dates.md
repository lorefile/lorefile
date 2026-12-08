# Review dates: `review_by` on definitions and decided facts (#77)

Status: build spec, written 2026-12-07 against main at a798749 (Lorefile 0.4.3, format 5). Covers issue #77 and its two open questions. Lane D with #67 and #76; built second. Decisions are recommended defaults for the owner to confirm at the pre-tag reviews.

Examples are made up (Sam, a solo consultant with a day rate).

## Why

Lorefile records when a definition was decided (`decided[].at`) and who stands behind it (`trust.yaml` grades: proposed, accepted, checked), but never when a person should look at it again. A grade stops counting only when the definition's fingerprint changes (`trust::resolve`, `src/trust.rs:843`; W113), so an accepted price from January still reads "accepted" in September. The summary already tells an agent to say "unverified" for ungraded items (`Graded::line`, `src/trust.rs:818-839`); it says nothing about age. Sam writes "the day rate is 900 dollars" in January meaning to look again in June; in September an agent quotes 900 to a client and nothing warns.

Why a preview: `review_by:` is a new key, and format 5 is frozen (rule 1). Rule 4 allows a preview: a space names it in `preview:` (`lorefile preview on review-by`), the key is a real strict field in the code, E037 refuses the key in a space that has not named the preview, E036 refuses an unknown preview, W153/W154 say one is on or unused. The mechanism exists in `src/preview.rs` (`TABLE`, `KINDS`, `gate`, `set_in_manifest`, `is_preview_line` keeps preview keys out of `format-5.txt`) and has shipped nothing yet. `KINDS` covers every definition kind and `("decision", …)`, so `review_by` fits on both; it does not cover `trust.yaml`, so nothing is written there.

Rules kept: rule 1 (a preview, not a format change); rule 2 (a past date never changes a verdict: decision 2); rule 4 (opt-in, may change in 0.4.x); the trust fingerprint must ignore `review_by` so setting a date does not reset a grade (watch-out 1).

## Before and after

```yaml
# ontology.yaml
preview: [review-by]

# glossary.yaml
- term: day rate
  decided:
    - by: Sam
      at: 2026-01-10
      statement: The day rate is 900 dollars.
      review_by: 2026-06-30
```

```
$ lorefile validate --dir sam                                  (September)
W166 glossary.yaml: "day rate" is past its review date (2026-06-30). Look at it again, then set a new review_by.

$ lorefile summary --dir sam
…
Past review (2): day rate (since 30 Jun), Acme.payment_terms (since 1 Nov). Say "past review" when you use one of them.
```

Before: no warning anywhere; the agent quotes 900. After: validate, summary, describe and check all say "past review"; the verdict is unchanged.

## 1. The change

- Preview `review-by@1` in `preview::TABLE`: keys `review_by` on every definition kind in `KINDS` (entity, field, link, rule, action, metric, function, source, word, area, decision, …; not `space`, since a whole-space date is out of scope, and not `person`, which `KINDS` does not list, so a person entry gets none) as `Option<date>` fields with `#[serde(default, skip_serializing_if)]`; `is_preview_line` keeps them out of `format-5.txt`; `stability/previews.txt` gains its first line.
- **validate:** W166 for each item whose `review_by` is before today (`LOREFILE_NOW` respected, as every date check is), one line per item, with the fix. Registered in `stability/codes.txt` and `review::CODES`.
- **summary:** a "Past review (N): …" line beside the Trust line in `Ontology::summary_of` (`src/ontology.rs:2945-2947`) and in the map form (`:3366-3368`), capped at 5 names then "and N more"; each past item's own line is marked PAST REVIEW the way UNVERIFIED is (`Status::mark`). `task::summary` (the word-budget form) gets the same line when any shown item is past.
- **describe:** a sentence "Past its review date (2026-06-30): look at it again." beside the trust sentence (`Status::say`).
- **check:** when a check's rule, action or an input's entity is past review, one entry in `CheckReport.notes` ("<name> is past its review date (2026-06-30)."); the verdict and `results` are untouched (decision 2).
- **Setting a new date:** a patch op `set_review_by { kind, name, decision?, review_by }` (`decision` is a `decided[].id` to address one fact; without it the definition's own date) (an agent's waits for a person like every op; a person's on the page writes through the save gate), and a "Reviewed · next in [6 months]" button on the page beside the trust grade that calls it. Accepting a proposal that changes a definition does not touch its `review_by` (decision 3).
- Private: a private item's past-review line is held back with its name for a caller who may not see it, as every other sentence about it is.

## 2. Decisions

1. **Preview or format 6?** (Issue question 1.) Chosen: preview `review-by@1`. Alternative: wait for format 6. Reason: the mechanism is built and unused, the key is harmless to a copy that has it off, and a space that wants review dates today can have them.
2. **Does a past date change a verdict?** (Issue question 2.) Chosen: never; a note only. Alternative: `warn` for a check whose rule is past review. Reason: rule 2 (same space, same verdict) and the pins; a review date is about attention, not correctness.
3. **What sets a new date?** Chosen: a person's "Reviewed" (the page button, `lorefile review <kind> <name> --next 6m`, or the op), never Accept. Alternative: Accept of any change to the item moves the date. Reason: an accepted wording fix is not a review of the fact.
4. **A default review time for a whole space.** Out of scope, as the issue says.

## 3. Tests

- `tests/previews.rs`: a space with `review_by` and no `preview:` gets E037; with `preview: [review-by]` it validates; `lorefile preview list` shows `review-by@1`; the surface test regenerates `stability/previews.txt`.
- `tests/review_dates.rs` (new): W166 with `LOREFILE_NOW` after the date and nothing before it; the summary line in both forms and under a word budget; `describe`'s sentence; a check's note with an unchanged verdict (pinned verdict spaces gain no `review_by`, so the pins are untouched); `set_review_by` from an agent waits, from the page writes; a private item's name held back.
- `tests/grades5.rs`: setting `review_by` on a checked definition keeps its grade (the fingerprint ignores it).

## 4. Docs

README "Previews" (the first shipped preview, how to turn it on), a "Review dates" paragraph under decisions, the W166 row in "Validation codes", STABILITY.md's Previews row (`stability/previews.txt` now lists one), CHANGELOG ("Added", preview).

## 5. Build steps (after #67 on the same branch)

1. The preview entry, the fields, `HAS_TEST_PREVIEW`/surface handling, `previews.txt`, `format-5.txt` unchanged; the fingerprint exclusion.
2. W166 + codes; summary, describe, check notes.
3. `set_review_by` op and the page button.
4. Docs. Then #76.

## 6. Watch out

1. **The trust fingerprint.** `trust.rs:441-471` hashes a definition without some keys (`without(...)`) and treats `WORDS` (including `decided`) as words-only changes; `review_by` must be in `without(...)`, or every "Reviewed" click resets a checked grade to accepted.
2. `preview::TABLE` is empty outside test builds today (`src/preview.rs:91-92`); the first real entry must keep the test-only entries working and flip whatever `surface.rs:1057` assumes.
3. Shipped packs and examples never use a preview (rule 4); the fixtures for the tests live under `tests/fixtures/`, not `examples/`.
4. `summary`'s map form for large spaces has its own line budget; the Past review line counts against it.

## 7. Out of scope

Reminders by mail or chat (#74's events can carry W166); a space-wide default; a grade that expires.
