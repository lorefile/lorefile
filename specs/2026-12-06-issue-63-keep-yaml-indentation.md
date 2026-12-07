# Keep a file's YAML indentation when a proposal changes it (#63)

Status: build spec, written 2026-12-06 against main at a798749 (Lorefile 0.4.3, format 5). Covers issue #63 and its open question. Its own lane (`src/patch.rs` and the other YAML writers). Decisions are recommended defaults for the owner to confirm at the pre-tag reviews.

Examples are made up (Sam reviews each change as a git diff).

## Why

When a proposal changes a file, several writers hand the whole file to `serde_yaml` (`serde_norway 0.9.42`, which has no indentation option) and it writes lists in its own style, flush left under their key, whatever the file did before. The whole-file fallbacks are at `src/patch.rs:618` (`edit_item`), `:1003` (`set_source_line`), `:1119` (`set_owner_mapping`) and `:2396` (`set_relationship_description`); `record_lines` (`:1751`, serde at `:1767`) renders a decision block for `constraints`, `terms` and `actions` and splices it in, which is the flush-left `decided:` the issue cites; `with_top_key` (~`:2258`) writes one top-level block the same way; `people.rs:618` and `:809`, `migrate.rs:709`, `edit.rs:523` (the manifest) and `edit.rs:3176` (`merge_yaml`) do the same elsewhere. `append_list_item` (`:134-173`) already detects the indent of the first `- ` line and pads serde's output to match, and `splice_item` (`:625-654`) re-indents an item to its key but leaves a nested list inside it flush with its key. `set_approval` edits one line in place (`set_approvals_text`, `:933-954`) and keeps everything else.

Seen on 0.4.3: a `learn_run` proposal added one site note and rewrote `sources/social.yaml` from

```yaml
notes:
  - The account switcher is the avatar, top right.
```

to

```yaml
notes:
- The account switcher is the avatar, top right.
- New posts start in Drafts.
```

In the same proposal `glossary.yaml` kept its two-space lists but put a nested `decided:` flush left, so one file now has two styles. Every shipped YAML file with a block list indents it under its key (242 of 456 files in `examples/`, 122 in `packs/`, 7 in `src/starter`, 99 in `tests/fixtures`; none flush left); five fixtures have flush-left top-level lists. Sam accepts "add a note" and the diff shows the whole `notes:` list as changed, hiding the one new line.

Rules kept: format 5 is about keys, values, kinds of file and rule functions (STABILITY.md rule 1); indentation is writer style, so `stability/format-5.txt` and the format guard are untouched; verdict pins hash their fixture files, which no writer rewrites; same space, same verdict.

## Before and after

```
sources/social.yaml, after accepting "add a note"

before (0.4.3)                              after
-  notes:                                    notes:
-    - The account switcher is the avatar.     - The account switcher is the avatar.
+  notes:                                  +   - New posts start in Drafts.
+  - The account switcher is the avatar.
+  - New posts start in Drafts.
```

Only the line the change touched is different; a file written flush left stays flush left.

## 1. The change

- **One writer for every rewrite: `patch::write_yaml(before: &str, value: &serde_yaml::Value) -> String`.** It reads the style from `before`:
  - the indent unit (the first indented line's width; 2 when none);
  - the list style: whether the first `- ` under a key is indented by the unit or flush with the key (the file's dominant style, decision 3), and the same for nested lists;
  - the line ending (`\n` or `\r\n`, as `tests/guard_hardening.rs` already requires) and whether the file ended with a newline.
  It serializes with serde and re-indents the result to that style: a pure text transform on serde's output (serde writes block lists flush left, so indenting them is a matter of adding the unit before each `- ` and the lines it owns, at each nesting). A file with no list at all gets the house style: indented lists, two spaces.
- Every whole-file fallback listed above goes through `write_yaml`; `record_lines`, `with_top_key` and `splice_item` re-indent nested lists the same way; `append_list_item` keeps its detection but reads the style from the same helper so the two cannot disagree.
- `people.rs render`, `migrate.rs:709`, the manifest at `edit.rs:523` and `merge_yaml` take the same path (comments are still dropped by a whole-file write; `review::comments_lost` keeps counting them for the review page).
- New files (`:2464`, `:2590`, `:2728`, `:2888`, `:2981`, `compose.rs:897`) are written in the house style, as `sheets::to_yaml` and `ossie::to_yaml` already do.

## 2. Decisions

1. **A `yaml_style:` setting in `ontology.yaml`, or detection only?** (Issue question 1.) Chosen: detection only. Alternative: a manifest key. Reason: rule 1 forbids a new key in 0.4.x outside a preview or `extra:`, and every file carries its own answer.
2. **Fix the fallbacks, or avoid them?** Chosen: both, in this order: the fallbacks write in the file's style (so no path is left behind), and `splice_item` stops flattening nested lists (so `edit_item` reaches its fallback less often). Alternative: only make the fallbacks rarer. Reason: a fallback that still rewrites the whole list defeats the diff.
3. **A file with two styles.** Chosen: the first list under a top-level key decides (the dominant style); a file that already mixes styles comes out consistent with that one, said in the CHANGELOG. Alternative: keep each list's own style. Reason: per-list tracking through serde's output is fragile, and a mixed file is the symptom this change removes.
4. **Comments.** Unchanged: a whole-file write still drops them, and the line-level writers (`set_line`, `set_approvals_text`, `splice_item`) still keep them. Comment preservation on a full rewrite is its own issue.
5. **The front-matter writer in `src/markdown.rs`** (notes, not space files; its test asserts a flush-left `tags:`) is unchanged.

## 3. Tests

- Unit tests in `src/patch.rs`: for each op that can fall back (`edit_item`, `set_source_line`, `set_owner_mapping`, `set_relationship_description`, `with_top_key`), a fixture with indented lists and nested lists comes back with only the intended lines different (compare line by line, not by parse); a fixture with flush-left lists stays flush left; a four-space file stays four-space; CRLF stays CRLF; a file with no list gets indented lists; the issue's `sources/social.yaml` case through the `learn_run` op.
- `tests/learn_run.rs`: `set_approval_changes_only_the_approval_line…` gains a sibling for `add_note` on an indented list.
- Every existing patch test and the shipped examples and packs re-validate byte-identical (they are never rewritten by this change; the test is that `lorefile validate` on all of them is unchanged).
- A round-trip test: for every YAML file under `examples/` and `packs/`, parse → `write_yaml(file, value)` → the result parses to the same value, and the indent of every `- ` line equals the original's (serde also rewrites quoting and block scalars, so byte equality is not the test). This is the strongest check that the transform matches the house style.

## 4. Docs

CHANGELOG ("Fixed": a changed file keeps its indentation; the dominant-style sentence), ARCHITECTURE.md (the patch module's paragraph: one writer, style detection), README's "Proposals from agents" if it mentions how files are written (check; probably nothing).

## 5. Build steps

1. `write_yaml` with its detection and the re-indent transform; unit tests on synthetic files, then the round-trip test over `examples/` and `packs/`.
2. Route the four `patch.rs` fallbacks and `with_top_key` through it; fix `splice_item`'s nested lists; the per-op tests.
3. The other writers (`people.rs`, `migrate.rs`, `edit.rs` manifest and `merge_yaml`).
4. Docs.

## 6. Watch out

1. serde's output for strings can change quoting (`'…'`, `"…"`, block scalars `|`); the re-indent must move whole scalar blocks with their lines, never split a multi-line string. Test with a description that has two paragraphs and one that starts with `- `.
2. Flow-style lists (`[a, b]`) are untouched by the transform; `approvals_flow` writes them on purpose.
3. A key whose value is an empty list (`tags: []`) has no `- ` lines; the first block list decides the style, not the first key.
4. The verdict pins (`tests/fixtures/verdicts/`) hash their spaces; nothing here rewrites those files, but a test that accidentally writes into a fixture would move a pin: write only into temp copies.
5. `merge_yaml` is Undo's fallback merge when `git merge-file` conflicts; its output must still parse identically; style is the only change.

## 7. Out of scope

A new format for files nobody changed; preserving comments on a whole-file rewrite; a `yaml_style:` key.
