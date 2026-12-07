# Add rows and fields to an entity from a used pack without an override (#71)

Status: build spec, written 2026-12-07 against main at a798749 (Lorefile 0.4.3, format 5). Covers issue #71 and its two open questions. Lane C with #75 (both edit `src/compose.rs`), built first. Decisions are recommended defaults for the owner to confirm at the pre-tag reviews.

Examples are made up (Sam starts from the personal pack).

## Why

A space built with `lorefile new me --from pack:personal` uses the pack, and a used definition is read-only in three ways: a CSV binding lives on the entity (`TypeDef.source`), so binding rows needs a definition of the entity; a space definition with the same name replaces the pack's in full (`compose::merge`, `src/compose.rs:714-805`: a used definition whose name already exists is not added and is recorded as an `Override`), so a one-row `entity: Routine` loses every pack field and W104 says PER-004 reads a missing field; and `set_row` on a used entity fails with "reading uses/pack-personal/types/work.yaml: No such file or directory" because `edit_type_file` reads `t.file`, a `uses/<label>/…` label that is not a path (`src/patch.rs:3533-3604`, `:587`). `packs/personal/README.md:51-55` says the way out is to write the entity again, which gives W147 and needs an `overrides:` hash. Sam wants two projects, three accounts and a `rate` field on Project, and has to copy three entities.

Why a preview: the loader picks a file's kind by its top-level key and an entity file requires `entity:` (format-5.txt line 131); a new top-level `extend:` file would be a new kind of file, which rule 1 forbids and a preview cannot add (`preview::KINDS` lists definition kinds, not file kinds). A new key *on* an entity is what a preview can add. So the shape is an entity file with one extra key (decision 1).

Rules kept: rule 1 (a preview, `extend@1`); rule 9 (a pack's definitions are the release's; the pack's fields, rules and later updates still apply, since nothing is copied); rule 2 (a check on Project answers as before; new rows are data, a new field is additive); W147 stays for a real override.

## Before and after

```yaml
# before: a copy, W147, an override hash
entity: Project
description: …            # every pack field written again
properties: { … 5 fields … , rate: { type: number, unit: USD } }
instances: [ … ]

# after
preview: [extend]          # ontology.yaml

# types/my-rows.yaml
entity: Project
extend: true               # adds to the used Project; nothing is replaced
properties:
  rate: { type: number, unit: USD }
instances:
  - { project_id: acme-site, name: Acme Shop site, status: active, rate: 90 }
```

```
$ lorefile validate --dir me
✓ valid · 7 types · 5 relationships · 6 rules · 4 actions · 0 errors · 0 warnings
  Project: 5 fields from pack personal, 1 added here · 1 row here
```

`set_row` from an agent on Project now writes into `types/my-rows.yaml`.

## 1. The change

- Preview `extend@1`: key `extend: true` on `entity` (and `entities` list items). With the preview off, the key is E037 as every preview key is.
- `compose::merge`: a space entity with `extend: true` whose name exists in a base is **merged** onto the base's definition instead of replacing it: the base's description, fields, kind, source and rules stay; the space's `properties` are added (a name that already exists in the base is an error, E0xx "`rate` already exists on Project from pack personal; a change to a pack field needs an override"); the space's `instances` are appended to the base's rows (a key that already exists in the base is an error too); `source`, `description`, `extends` and other keys on an `extend: true` file are errors ("an extension adds fields and rows; to change X, copy the entity"). No `Override` is recorded, so no W147. An `extend: true` entity whose name is in no base is E0xx "Project is not a used entity".
- Which file owns which part: the loader keeps, per field and per row, the file it came from (the `uses/<label>/` label or the space file), so `validate`'s count line, `describe` ("rate: added here") and `where_is` can say it, and `set_row`/`set_type_description` know where to write.
- `set_row` on a used entity: with an `extend: true` file for it, writes the row there; without one and with the preview on, creates `types/<entity-slug>.yaml` with `entity`, `extend: true` and the row; with the preview off, refuses with "Project comes from pack personal; turn on the `extend` preview (`lorefile preview on extend`) or copy the entity" (decision 3, the issue's second question). The same for a field op on a used entity: it is refused ("a pack field needs an override") unless it adds a new field through the extension.
- A pack update that later adds a field with the same name as an extension's field: E0xx at load with both files named; the fix is a rename or an override.

## 2. Decisions

1. **`extend: Project` or `entity: Project` + `extend: true`?** (Issue question 1, and the file-kind rule.) Chosen: `entity:` + `extend: true`. Alternative: the issue's `extend: Project` top-level key, or `add_to:`. Reason: a new top-level key is a new kind of file, which 0.4.x cannot add even as a preview; the flag form keeps the file an entity file the loader already knows, and `extends` (a kind of) stays a different word with a different value shape (a name, not `true`).
2. **What `set_row` says until the preview is on.** (Issue question 2.) Chosen: the sentence above naming the pack and the preview, not the file error. Reason: the file error is a bug's words.
3. **Only additive.** A change or removal of a pack field still needs an override (out of scope in the issue); an extension that tries is refused by name.
4. **Rows live in the space's file.** The pack's inline rows stay the pack's; the space's rows are the space's; `instances` on an extended entity always carries a `from` column (`pack personal` or the space file), an additive column in its answer.

## 3. Tests

- `tests/personal_pack.rs`: the issue's three attempts, now: a binding on an extension (a csv source on `extend: true`? no, `source` is refused: a binding needs a copy; test the refusal sentence); a one-row extension keeps all pack fields (no W104) and no W147; `set_row` from an agent writes into the extension file; with the preview off, the sentence; `describe Project` says "rate: added here"; a pack field with the same name is E0xx; a rule from the pack (PER-004) still runs over the added rows; the `validate` count line.
- `tests/previews.rs`: `extend: true` without the preview → E037; `previews.txt` lists it.
- `tests/format4.rs` override tests unchanged (a plain copy is still an override).

## 4. Docs

`packs/personal/README.md` (steps 40-60 replaced by the extension), README "Packs and spaces built on others" (an "Add to a used entity" paragraph) and "Previews", the new E codes in "Validation codes", CHANGELOG ("Added", preview).

## 5. Build steps

1. The preview entry and key; the loader's per-part origin; `compose::merge` for extensions; the error codes; tests.
2. `set_row` and the field ops on used entities; the sentences; tests.
3. `describe`/`where_is`/`validate` words; docs. Then #75 on the same branch.

## 6. Watch out

1. `compose::merge` re-sorts definitions by file path (`:577-590`); an extension's file sorts beside the base's label and must not change rule evaluation order.
2. `private::pushed` (`src/private.rs:532`), `migrate.rs:1721` and `ontology.rs:2336` treat `uses/` files as not the space's; an extension file *is* the space's and its rows are pushed by Share: W161 applies to a private field added by an extension.
3. The trust fingerprint of Project: fields added here change the entity's fingerprint only if the fingerprint covers properties; check `trust.rs:441-471` and keep a pack entity's `checked` grade when only an extension's rows change (rows are data).
4. Sheets export (`sheets::to_yaml`) writes entities whole; an extended entity exports as the merged view with a note, never as a copy that would then be an override on import.

## 7. Out of scope

Changing or removing a pack field; the copy path (`examples add @personal --copy-to`); extensions of a rule, action or metric (fields and rows only).
