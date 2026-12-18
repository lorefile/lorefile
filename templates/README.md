# Business templates

A template is the shape of a kind of business that a new space starts from: the usual entities with their keys, their links, the business's words, a few guardrails, and the questions only the owner can answer. It is copied into the space, and from then on it is the space's own to rename or delete. Experimental: a template's contents may change between releases; a space made from one never changes.

```
lorefile templates                              # the list, with what each brings
lorefile init sam-co --template saas,services   # a new folder from two templates
```

On the page: New space › pick one or two. An empty space's home offers them too, as one change a person accepts. An AI reads `list_templates` and suggests one with `propose_patch {op: add_template, templates: [...]}`, which always waits for a person.

## How the folder is laid out

```
templates/
  README.md          this file (not compiled in as a template)
  _core/             written into every space made from templates, once
    template.yaml    name, version and the core's area
    types/           Customer, Person, Offer
    glossary.yaml    customer, currency
    constraints/     core.yaml
  _shared/           parts more than one template needs, written once
    invoice/         Invoice and the word revenue (SaaS, services, agency)
    work/            Engagement, Retainer (a kind of Engagement), Deliverable, TimeEntry (services, agency)
  d2c/  saas/  services/  agency/
    template.yaml    name, title, one line, version, order, the shared parts it needs, suggested packs, its areas,
                     and `with:` what picking another template with it means
    types/  glossary.yaml  constraints/  relationships/   plain format 5 files
```

`build.rs` compiles the folder into every build, the library's and an app's with `choose-packs` too, so every install has the templates with no download. `template.yaml` is never copied into a space.

## The rules a template keeps

- **Definitions only.** No `instances:`, no `data/`, no sources, no bindings, no `uses:`. Where the rows live is the first thing the owner's AI fills in. A template may suggest packs (`suggested_packs:`); it never uses one.
- **Every entity has a key**, named `<entity>_id`, whose description says to map it to the owner's own system's id (the binding's `columns:`) or rename it. A kind (`extends`) has its parent's.
- **Every link says `via:`**, the field on its own side that holds the other end's key, so renaming a key breaks no link.
- **A word points at what answers it.** A total is a field (`revenue` means `Order.total`); a ratio or a count over several fields is the entity (`ROAS` means `Campaign`, `AOV` means `Order`), with its recipe in the description. Never the price list for revenue.
- **What you sell is a kind of `Offer`** (`extends: Offer` with `where: {kind: product}`), so two templates' offers sit side by side under one entity.
- **Questions, not guesses.** Each template asks a few questions as `decided:` entries with `status: open`, `by: Space owner`, an `id`, written as a question ending in "?". Never a default that looks settled ("refunds come off revenue"), and never a `block` guardrail that answers one of them. A new space's description says only what it is and that what the business does is not written yet; the core's question `what-we-sell` asks for it.
- **No two parts define the same entity, and no two write the same file.** Something two templates need goes in `_core` or `_shared` with one meaning. Words and areas with the same name are merged, item by item, the first part's kept; a word that names an entity of the space with another meaning is left out.
- **Every combination compiles clean.** `tests/templates.rs` makes each template alone and every combination (15 for four) and fails on any error or warning. Open questions are no warning.
- **Generic only.** No real company, client or person anywhere in a template: they are copied into strangers' spaces.
- **File shapes the merge reads.** A glossary is `terms:` with each word starting `  - term:`; a guardrails file is `constraints:` with each starting `  - id:`; an entity's `decided:` comes last, each entry starting `  - id:`. A test holds every file to it.

## Proposing a new template

Open an issue or a pull request with:

1. The business it fits, in one line, and what it shares with the four (which core and shared parts it needs, which new shared part, if any).
2. Its folder: `template.yaml`, one entity per file under `types/`, its words, 1 or 2 guardrails and 3 or 4 open questions.
3. A run of `cargo test --test templates`: it now makes every combination with yours.

Marketplace (buyers, sellers, listings, take rate), B2B sales-led and retail with stores are the next ones asked for.
