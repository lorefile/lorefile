# Layers: a stated precedence for `uses:`, where each definition comes from, and a promote proposal (#75)

Status: build spec, written 2026-12-07 against main at a798749 (Lorefile 0.4.3, format 5). Covers issue #75 and its two open questions. Lane C with #71, built second. Decisions are recommended defaults for the owner to confirm at the pre-tag reviews.

Examples are made up (a 40-person company: the organisation, the sales team, Sam's own space).

## Why

A space already builds on others: `uses:` loads a shipped pack or a sibling space, up to 4 levels deep (`src/compose.rs:16`, `:160-203`); a definition this space writes again wins and W147 says so unless `overrides:` records it (`:714-805`, `src/validate.rs:266-281`). Three gaps: the order of two bases has no stated meaning (today the first base listed wins a base-versus-base clash, and the second is logged as an `Override` whose file is the first base's label, so W147 reads as this space's override); no proposal moves a definition or a decided fact from this space into a base (proposals belong to one space: one inbox, `proposals/<id>` and `imports/<id>` branches, `bundle.rs:68` refuses `..`); and an area has a `reviewer` (`src/schema.rs:212-217`, inherited by sub-areas through `areas::stewards`) that is shown and never used by Accept (`decide::accept` checks no reviewer; anyone signed in can accept). Sam finds a better meaning for "qualified lead" and copies the YAML into the team space by hand; nobody reviews it as a move.

One more fact: "Layers" already names the page's narrowing filter (README "Finding things with Layers", `/api/layers`, `tests/layers.rs`), so a manifest key called `layers:` would mean two things.

Rules kept: rule 1 (no new key: precedence is a documented rule on `uses:`, and promote is a proposal kind, not a file key; decision 1); rule 2 (precedence is *documented*, not changed, so no verdict moves; decision 2); agents propose and people accept (a promote waits in the target space's inbox for a person there); private definitions never move without `include_private` (a private definition is promoted only by a caller who may see it, and lands private).

## Before and after

```yaml
# ontology.yaml (sam)                      nearest first: the first listed base wins a clash between bases
uses:
  - { space: acme-sales }
  - { space: acme-org }
```

```
Glossary › qualified lead         from: sam (overrides acme-sales)
  [ Promote to acme-sales ]  → waits in acme-sales for: Sales lead (area Sales, reviewer)

$ lorefile propose promote --dir sam --term "qualified lead" --to acme-sales
Queued in acme-sales as p-20261207-1510-1 (promote from sam): waits for a person there.
```

Before: the order of bases is luck and the move is a copy by hand. After: the page says where each definition comes from, the order is a stated rule, and a promote is a proposal the team reviews.

## 1. The change

### 1a. Precedence, stated and shown

- The rule, written in the docs and in W147's words: **this space wins; among bases, the first listed wins** ("nearest first"). W147 for a base-versus-base clash now reads "acme-sales's Lead is used; acme-org's is shadowed (list order)" and names both bases instead of calling it this space's override.
- Every definition carries its layer (the `uses/<label>/` origin the loader already keeps): `describe` says "from acme-sales", the page shows a "from" chip on each definition and a Layers legend on the space's About card (the page's existing Layers filter keeps its name; the chip is "from").

### 1b. The promote proposal

- `lorefile propose promote --dir <this> --<kind> <name> [--decision <id>] --to <base space id>` (and the page button, and a new `propose_patch` op `promote`, an additive op on a stable tool, listed in `stability/mcp.txt`; an agent's waits like every op): `--decision <id>` promotes one decided fact as a single `add_decision` op in the target; without it the whole definition goes, its facts included. The CLI resolves `--to` as `compose` resolves `uses: {space}`: a folder beside this space (`src/compose.rs:160-178`); the page and MCP resolve it through `spaces::Registry`. It builds a proposal **in the target space's inbox** (`<target>/.lorefile/proposals/`, the target being a sibling the registry knows, never a shipped pack) of kind `promote` with: the definition's full text as the target would hold it (its `decided:` facts included), the source space and file, and the ops to add it (or replace the target's own older definition, shown as a diff). `via` is the person's ("Sam via CLI", "Sam via page") or the agent's.
- In the target, it waits like any proposal; its card says "promote from sam" and lists the reviewers of the target area (`areas::stewards`) as "for: Sales lead" (decision 3). Accept there goes through the target's save gate and history.
- After the promote lands, the lower space's copy is now identical to the base's: on the next load, W168 says "qualified lead is the same as acme-sales's; remove this copy" and a page button "Remove my copy" does it through the save gate (decision 4).

## 2. Decisions

1. **A `layers:` key, or an order rule for `uses:`?** (Issue question 1.) Chosen: an order rule on `uses:`, plus the "from" chip. Alternative: a `layers:` manifest key under a preview. Reason: no new key, no preview a person must switch on, no clash with the page's Layers filter, and `uses:` is already an ordered list.
2. **Which base wins.** Chosen: keep today's behaviour (the first listed wins) and state it as "nearest first". Alternative: reverse it so the last listed wins, as the issue's "highest first" list reads. Reason: reversing changes which rule applies in any space whose bases clash, which is a verdict change under rule 2 (an entry in `verdict-changes.toml`, W156 for every such space) for no gain a documented order does not give.
3. **Reviewers: shown or enforced?** Chosen: shown ("for: Sales lead") and recorded on the proposal; anyone signed in to the target may still accept, as for every proposal today. Alternative: only a listed reviewer may accept. Reason: no proposal in Lorefile is gated by name yet; #76's policy is where such a gate belongs, and it can read the reviewer list when the owner wants it enforced.
4. **Does the lower copy go away in the same change?** (Issue question 2.) Chosen: no; it is a change in a different space with its own history, so it is a second step: W168 and "Remove my copy". Alternative: queue a second proposal in the lower space automatically. Reason: two spaces' save gates and histories cannot be one commit, and an automatic proposal would surprise the lower space's owner.
5. **Promoting into a pack** is refused (a pack is the release's, rule 9).

## 3. Tests

- `tests/format4.rs` override tests gain the base-versus-base wording; a fixture with two clashing bases keeps today's winner (and the pinned verdict spaces are untouched).
- `tests/promote.rs` (new): two sibling spaces; promote a word from the lower to the upper → a `promote` proposal in the upper's inbox with the full text and "for: <reviewer>"; accept it there → the upper has it, history has one commit; the lower's next validate gives W168; "Remove my copy" removes it; promote of a private word without `include_private` is refused and with it lands private; promote into a pack is refused; an agent's `propose_promote` waits.
- The "from" chip and `describe`'s "from" line.

## 4. Docs

README "Packs and spaces built on others" (the order rule, the "from" chip, promote), "Validation codes" (W147's new wording, W168), CHANGELOG ("Added": promote; "Sentences agents read that changed": `describe`'s from line, W147's words).

## 5. Build steps (after #71 on the lane C branch)

1. W147's wording and the order rule in the docs; the "from" chip and `describe` line; tests.
2. The `promote` proposal kind: build, queue into the target, the card; tests.
3. W168 and "Remove my copy"; docs.

## 6. Watch out

1. A proposal written into another space's `.lorefile/` crosses a folder boundary: use the registry's path for the target (never a path from the request), take the target's `DECIDE_LOCK`, and refuse a target that is not a registered sibling.
2. `watch_dirs` already adds `compose::base_dirs` so a base's change reloads this space; a promote accepted in the base will make the lower space reread, which is when W168 appears.
3. The page's Layers filter (`/api/layers`) and the new "from" chip must not share a word in the UI copy; the legend is titled "Where definitions come from".

## 7. Out of scope

Layers across two stores or servers; automatic promote; enforcing reviewers (see #76); reversing the base order.
