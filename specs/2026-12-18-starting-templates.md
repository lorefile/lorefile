# Spec: Business templates, a starting shape for a new space

Written 2026-12-18 for Vinay to decide on. **Status: Decided 2026-12-18 by Vinay: every recommended answer accepted (all 13). Built for the next open-source release, with access per space. The release review (2026-12-18) changed the contents below: `revenue` moved out of the core, links say `via:`, a retainer is one shared thing, and the counts grew (SaaS + Services: 14 entities, 7 guardrails, 14 words, 12 questions).**

**Base:** `main` at `5ec7129` (0.4.26).

**Goes with:** [access per space in a workspace](2026-12-18-access-per-space-in-workspace.md). That spec makes one workspace hold many spaces. This one says what a new space starts from. Both are meant for the same release.

**In one line:** when someone makes a space, they pick what kind of business it is: D2C brand, SaaS, services, agency, or one or two of these together. The space starts with the usual entities, links, words, a few guardrails and the questions only they can answer. No fake company, no fake rows. Everything is theirs to rename or delete.

**Standing rules, unchanged:**
- Lorefile keeps definitions. A template is only definitions. It never runs anything and holds no login.
- Format 5 stays frozen. A template is plain format 5 YAML.
- An AI suggests and a person accepts. An AI may suggest a template, and a person accepts it like any other change.

---

## Why

The first thing a new owner meets is an empty space. In the app, a new workspace is exactly that: a name and `format: 5` (the app writes those two lines and nothing else). On the open-source page, "New space" offers three things, none of them a real starting point:
- **Blank:** one empty area.
- **Starter:** one tiny `Customer`.
- **A copy of an example:** a made-up company, with Lumen's lamps and kettles to delete first.

So people ask ChatGPT or Claude to "build the structure". Each attempt comes back a different shape, and it takes several rounds of prompting. Vinay hit this on day one, with a business that is both software and managed services. Our rule is to fix weak modelling in Lorefile, not in prompts ([fix in Lorefile](2026-12-16-README.md)). A template gives every AI the same good start.

## Before and after

Made-up example: Sam runs a software company that also sells managed services.

```
BEFORE                                            AFTER
------                                            -----
New space "sam-co"                                New space "sam-co"
  ( ) Blank                                         Start from (pick one or two)
  ( ) Starter                                         [ ] D2C brand     [x] SaaS
  ( ) Copy of Lumen (example)                         [ ] Agency        [x] Services
                                                    ( ) Blank
→ an empty space
                                                  → 14 entities, shared ones once (Customer, Invoice)
Sam asks ChatGPT "build my ontology":               7 guardrails, 14 words
  try 1: 31 entities, no keys                       12 questions waiting in Needs you
  try 2: different names, "Client" and              suggested packs: stripe, crm, amplitude
         "Customer" both there
  try 3: ... (5 rounds)                           Sam asks ChatGPT "finish my space":
                                                    it answers the 12 questions with Sam,
                                                    renames to Sam's words, deletes what
                                                    Sam doesn't use
```

## What a template is, next to what we already ship

| | Example | Pack | Template (new) |
|---|---|---|---|
| What it is | A made-up company with rows, to try Lorefile | What one tool's rows mean (Shopify, Stripe) | The shape of a kind of business |
| Rows | Yes, fake ones | No | No |
| How you get it | Copy it, or read it as `@lumen-ecommerce` | `uses:` it (linked, so updates reach you) | Copied into your space |
| Yours to change | Yes, once copied | No, you build on it | Yes, all of it |

## The first four templates

Every template comes with a **core** that is written once, whichever templates are picked:
- **`Customer`:** who pays you, whether a shop's buyer, a software account or a services client. Key `customer_id`.
- **`Person`:** someone at a customer or on your team. Names and roles only. Key `person_id`.
- **`Offer`:** what you sell. It has kinds: product, plan, service.
- **Words:** customer, currency. Not revenue: which rows carry it depends on how you sell, so D2C and the invoice part each say it (below).
- **Guardrail:** a customer's first paid day is not in the future.
- **Questions:**
  - "Which currency and time zone do you report in?"
  - "Is one customer a person, a household, a company, a workspace or a billing account?"
  - "In a sentence or two for this space's description, what does this business sell, and to whom?" A new space's description says only its name, the templates it started from and "What this business does is not written here yet." It is never an instruction to an AI.

Two **shared parts** are written once when more than one template needs them:
- **`invoice`** (SaaS, services, agency): `Invoice`, with `kind: invoice | credit_note` so credit notes are told apart; guardrail: an invoice's amount is not negative; the word **revenue** (`Invoice.amount`, invoices less credit notes) with the question "What counts as revenue: do refunds, discounts and tax come off, and is it counted when billed or when paid?"
- **`work`** (services, agency): `Engagement` (a project, signed for a total, or a retainer), `Retainer` (a kind of Engagement, with its monthly fee and the hours it covers), `Deliverable` and `TimeEntry`, both on an engagement. Guardrails: a time entry is between 0 and 24 hours; a deliverable is due after its engagement starts. Words: retainer, billable hours, utilisation. Questions: "What is inside a retainer, and what is extra work?", "Is a retainer's revenue counted when invoiced or spread over its months?", "Which hours are billable?"

**Every link says `via:`,** the field holding the other end's key, so renaming a key (which each key's description allows) breaks no link. **A word points at what answers it:** a total at its field (`revenue` → `Order.total`), a ratio or a count at its entity (`ROAS` → `Campaign`), with the recipe in its description.

A template's own sellable thing is a kind of `Offer`. It uses `extends` with `where: {kind: …}`, which format 5 already has. So SaaS's `Plan` and services' `Service` sit side by side under one `Offer`, and a customer can buy both.

### 1. D2C brand (`d2c`): you sell products online
- **Areas:** Catalogue, Orders, Marketing.
- **Entities:**
  - `Product` (a kind of Offer)
  - `Variant`
  - `Order`
  - `OrderLine`
  - `Refund`
  - `Channel`
  - `Campaign`
- An order names the channel and, when there is one, the campaign it is credited to. A variant has a `cost`.
- **Words:** revenue (`Order.total`), AOV, new customer, returning customer, net revenue, contribution margin, ROAS, MER.
- **Guardrails:** a refund is no more than its order; a line's quantity is above 0.
- **Questions:**
  - "What counts as revenue: do refunds, discounts, tax and shipping come off?" (with a template that invoices, the invoice part's revenue is kept instead)
  - "Which orders are not revenue: wholesale, staff, test?"
  - "Is a customer new at their first order ever, or again after some months without one?"
  - "Is a guest checkout with the same email the same customer as one with an account?"
  - "Which channel and campaign get the credit for an order: last click, a survey, a model?"
  - "Which costs come off for contribution margin: shipping, payment fees, ad spend?"
- **Suggested packs:** `shopify`, `meta-ads`, `google-ads`, `stripe`.

### 2. SaaS (`saas`): customers subscribe to your software
- **Areas:** Product, Billing.
- **Entities:**
  - `Plan` (a kind of Offer)
  - `Subscription`
  - `User` (a login on your product)
  - `Usage`
  - `Invoice` (shared)
- **Words:** MRR, ARR, churn, net revenue retention, active user, trial.
- **Guardrails:** a subscription ends after it starts; a running subscription has at least 1 seat (one that has ended may have 0).
- **Questions:**
  - "Does MRR count annual plans divided by 12?"
  - "When does a trial become a customer?"
  - "What makes a user active: a sign-in or a key action?"
  - "Is churn counted in customers or in revenue?"
- **Suggested packs:** `stripe`, `amplitude`, `crm`.

### 3. Services (`services`): managed services, consulting, retainers
- **Areas:** Delivery, Billing.
- **Entities:**
  - `Service` (a kind of Offer)
  - `ServiceLevel` (an SLA)
  - `Engagement`, `Retainer`, `Deliverable`, `TimeEntry` (shared, `work`)
  - `Invoice` (shared)
- **Words:** SLA breach, scope change; and the shared retainer, billable hours, utilisation.
- **Guardrails:** a promised level's target is above 0; and the shared two.
- **Questions:**
  - "What does 'on time' mean in your SLA?"
  - and the shared three.
- **Suggested packs:** `crm`, `stripe`.

### 4. Agency (`agency`): you work for brands, and the brands have their own customers
This is the B2B2C case: agency → client brands → the brands' shoppers. The agency's own space holds the first two levels. **Each client brand gets its own space**, made from the D2C (or SaaS) template. That keeps one client's data away from another's. With [access per space](2026-12-18-access-per-space-in-workspace.md), an analyst can then be given just one client.
- **Areas:** Clients, Work.
- **Entities:**
  - `ClientBrand` (a kind of Customer)
  - `Report`
  - `Engagement`, `Retainer`, `Deliverable`, `TimeEntry` (shared, `work`): hours spent on a retainer sit beside the hours it covers
  - `Invoice` (shared)
- **Words:** scope creep, sign-off, client space; and the shared retainer, billable hours, utilisation.
- **Guardrails:** a report marked sent says who at the client signed it off, a warning only (many clients don't sign off).
- **Questions:**
  - "Does someone at the client sign off a report's numbers before it is sent?"
  - "Does every client brand get its own space?"
  - and the shared three.
- **Picked with D2C brand,** the page and `list_templates` (the template's `with:`) say: "Agency and D2C brand together means you also sell products of your own. A client brand's shop goes in a space of its own: make it with Add a client space."
- **Next step:** the page offers one button, "Add a client space", which makes a space from D2C. Measurement agencies can keep using the `agency-client-starter` pack for client spaces instead.
- **Suggested packs:** `crm`, `google-sheets`.

**Later, not in this release:** Marketplace (buyers, sellers, listings, take rate), B2B sales-led (`examples/b2b-sales` shows the shape), and retail with stores.

---

## Where you pick one

### The page: New space
```
New space
  Name   [ sam-co                    ]

  Start from   (pick one or two)
  ┌──────────────────────┐ ┌──────────────────────┐
  │ D2C brand            │ │ SaaS              ✓  │
  │ You sell products    │ │ Customers subscribe  │
  └──────────────────────┘ └──────────────────────┘
  ┌──────────────────────┐ ┌──────────────────────┐
  │ Services          ✓  │ │ Agency               │
  │ Managed, consulting  │ │ You serve brands     │
  └──────────────────────┘ └──────────────────────┘
  ( ) Blank: just the name. Your AI can suggest a template later.

  You start with: 14 entities · 7 guardrails · 12 questions · no rows
  Suggested packs: stripe · crm · amplitude   (add them after, one click each)

  Or copy an example ▸  (Lumen shop, Northstar SaaS, Meridian B2B sales …)

  [ Make space ]
```

### An empty space's home page
This covers spaces that already exist, including a new app workspace today.
```
This space is empty.
  Start from a template:  [D2C brand] [SaaS] [Services] [Agency]
  or ask your AI: "suggest a structure for my business"
```
Picking from here suggests the template as one change, which a person accepts. It doesn't write straight away.

### Your AI (ChatGPT, Claude)
```
You:  set up my Lorefile, we're a software company that also does managed services
AI:   (calls list_templates) Lorefile has templates for this. SaaS + Services fit you:
      14 entities, 7 guardrails, 12 questions. Shall I suggest them?
You:  yes
AI:   (propose add_template {templates: [saas, services]}) Suggested as one change.
      Accept it in Needs you, then I'll ask you the 12 questions.
```
- A new read tool, **`list_templates`**, lists each template with its counts, entities, questions and suggested packs.
- A new propose op, **`add_template {templates, reason}`**, adds them to the current space as **one change a person accepts**.
- The agent guidance (the rules every AI reads) gains one line: *when a space is empty or nearly so, offer the templates before inventing a structure, and ask which describe the business.*

### The command line and the library
```
lorefile templates                              # the list, with counts
lorefile init sam-co --template saas,services   # a new folder from two templates
lorefile init sam-co                            # unchanged: today's small starter
```
- **API:** `POST /api/spaces {name, from: "template:saas,services"}`.
- **Library:** `Registry::plan_space(name, "template:saas,services")` and `templates::list()`, so an app that embeds Lorefile can offer the same cards on its own "Create workspace" screen.

---

## How it is built

- **A new top-level folder, `templates/`, beside `packs/`.** `build.rs` embeds it the same way it embeds packs, so every install has the templates with no download.
  ```
  templates/
    README.md          how to write one; contributions welcome
    _core/             Customer, Person, Offer, the core words and questions
    _shared/           invoice (Invoice, revenue), work (Engagement, Retainer, Deliverable, TimeEntry)
    d2c/  saas/  services/  agency/
      template.yaml    name, one line, shared parts it needs, suggested packs, version
      types/ glossary.yaml constraints/ …   (format 5 files, one entity per file)
  ```
- **What gets written.** Making a space from templates writes:
  - `_core`;
  - each shared part once;
  - each template's files;
  - a manifest whose `extra:` says `started_from: [saas@1, services@1]` (format 5 already has `extra:`).

  `template.yaml` is not copied into the space.
- **Combining.**
  - Templates never define the same entity. Shared things live in `_core` or `_shared`.
  - Areas and glossaries with the same name are merged, item by item, the way `merge_yaml` already matches list items by name.
  - A test proves every combination compiles.
- **Questions.** A question is a `decided:` entry with `status: open` on the definition it is about. That is what MODEL_RULES already asks for, so it lands in To settle and Needs you with no new kind.
- **Keys.** Every entity has a key (`customer_id`, `order_id` …). Its description says to map it to your own system's id with the binding's `columns:`, or rename it; every link says `via:`, so either is safe. There are no sources and no bindings. Where the rows live is the first thing the owner's AI fills in.
- **Adding to a space that has definitions.** What exists wins: the template adds only what is missing. The answer lists what it skipped ("`Customer` is already here: kept yours"). The new parts' links to `Customer` still point at your `Customer`. In a space with actions, the templates' guardrails are left out and named: none of its actions takes a template's new entities, so each would only warn (W127). A space whose description says what the business does already isn't asked again.
- **New space source.** `plan_space` gets a fourth kind beside Blank, Starter and Copy: `Source::Templates(Vec<String>)`.

## Decisions

1. **What we call it.**
   - *Chosen:* "template". The page says "Start from", the folder is `templates/`, the flag is `--template`.
   - *Alternative:* "starter" or "blueprint".
   - *Reason:* it's the word everyone uses, Vinay included.
   - *Watch out:* the word is already used twice inside Lorefile.
     - `src/starter/templates/` holds the empty file skeletons for "add an entity" and so on. Rename that folder to `src/starter/skeletons/`. It's internal, so no user sees a change.
     - `lorefile import --template sheets` makes empty sheets. Leave it; it's a different command.
2. **The first four.**
   - *Chosen:* D2C brand, SaaS, Services, Agency, plus Blank.
   - *Alternative:* add Marketplace and B2B sales-led now.
   - *Reason:* these four cover the businesses we know and the people we talk to. Each template must be right more than there must be many.
3. **Combining.**
   - *Chosen:* any number can be picked; the page suggests one or two. Core and shared parts are written once.
   - *Alternative:* only one template per space.
   - *Reason:* real businesses are mixed (software plus services, brand plus wholesale). One-only sends people back to prompting.
4. **Copied, not linked.**
   - *Chosen:* copied into the space.
   - *Alternative:* `uses:` like packs, so improvements reach the space.
   - *Reason:* a template is a starting point you change and delete freely. A linked one would fight every rename. Packs stay linked because they describe a tool, which you don't redefine.
5. **No rows, no made-up company.**
   - *Chosen:* definitions only.
   - *Alternative:* start from the examples (Lumen and the rest).
   - *Reason:* deleting someone else's lamps is the first chore today. Examples stay as examples, for trying Lorefile out.
6. **Questions, not guesses.**
   - *Chosen:* each template carries 3 or 4 questions, plus the core's 3, as open decisions in Needs you.
   - *Alternative:* fill in common defaults ("refunds come off revenue").
   - *Reason:* those answers differ per business, and a wrong default looks settled. A question makes the AI ask the person.
7. **Suggested packs are shown, not added.**
   - *Chosen:* shown after the space is made, one click each.
   - *Alternative:* add them automatically.
   - *Reason:* a pack brings a tool's definitions you may not use (not every D2C brand is on Shopify).
8. **AI apps may suggest a template, never apply one.**
   - *Chosen:* `add_template` always waits for a person, even when the server lets that AI write directly. It adds to the current space and never makes a new space.
   - *Alternative:* follow the connection's normal level.
   - *Reason:* it adds 10 to 20 definitions at once, and a person should see them before they become what every AI reads. Making spaces stays with people (and, with access per space, with owners).
9. **Adding to a space that isn't empty.**
   - *Chosen:* allowed. What exists wins, and the skipped list is shown.
   - *Alternative:* only empty spaces.
   - *Reason:* many spaces start with a few hand-made definitions, and the template should still help.
10. **Remember where it started.**
    - *Chosen:* `extra: {started_from: [saas@1, services@1]}` in the manifest, shown on the space's About.
    - *Alternative:* nothing.
    - *Reason:* when a template improves, we can later say "your space started from saas@1; here is what changed". That's not in this release, and nothing is changed for you.
11. **What happens to "Starter".**
    - *Chosen:* the page's "Starter" card gives way to the templates. `lorefile init` with no flag still writes it, because the README tutorial uses it.
    - *Alternative:* keep both on the page.
    - *Reason:* two kinds of "start here" on one form confuse people.
12. **Experimental at first.**
    - *Chosen:* templates and `add_template` are marked [experimental] in STABILITY.md for 0.4.x. A template's contents may change between releases; spaces already made never change.
    - *Alternative:* stable now.
    - *Reason:* the first owners will show us what each template gets wrong.
13. **Generic only.**
    - *Chosen:* no real company, client or person names anywhere in a template. The ontology reviewer checks every template in the release review.
    - *Alternative:* ship one built from a real business.
    - *Reason:* it's the open-source repo, and templates are copied into strangers' spaces.

## Watch out

- **A template must pass its own checks.** Each one alone, and every combination (15 for four templates), must compile with no errors. The only warnings allowed are its open questions. Otherwise the very first thing a new owner sees is a warning.
- **The guidance must not grow long.** One line in MODEL_RULES; the rest goes in `list_templates`' answer.
- **`choose-packs`.** The app builds with only the packs it names. Templates must not depend on that feature: they don't `uses:` packs, they only suggest them.
- **Names in combinations.** Two templates may both want an entity called `Report` or `Account`. Those go in `_shared/` with one meaning, or get distinct names (`Report` in agency, never in SaaS). The combination test catches a clash.
- **Under `--require-review`, the page makes no new space** (`REVIEW_NEW_SPACE`). The empty-space card and `add_template` still work there, because they go through review.

## Tests

- **`tests/templates.rs`:**
  - each template alone, and every combination, compiles with only its own open questions as warnings;
  - core and shared parts appear exactly once;
  - no `instances:`, no `data/` and no sources;
  - `started_from` is written;
  - an unknown name is refused with the list.
- **`tests/cli.rs`:** `lorefile templates` lists four; `init --template saas,services` writes a space that `validate`s; `init` without the flag still writes the starter.
- **`tests/serve_inprocess.rs`:** `POST /api/spaces` with `from: template:d2c` makes the space; `Registry::plan_space` the same through the library.
- **`tests/mcp_http.rs`:**
  - `list_templates` answers.
  - `add_template` on an empty space queues one change, and a person's Accept writes it.
  - On a space with its own `Customer`, the answer lists `Customer` as kept and the new links point at it.
  - With a `direct` token it still waits.
- **The page:** the New space form shows the four cards, and picking two shows the combined counts; an empty space's home shows the card.
- **`build.rs`:** the embedded templates match the folder, and an app build with `choose-packs` still has them.

## Docs

- **README:** a new "Start from a template" section near "Spaces: one server, many ontologies", plus one line in the tutorial saying `lorefile init --template` exists.
- **`templates/README.md`:** how a template is laid out and how to propose a new one.
- **STABILITY.md:** the Experimental lines.
- **CHANGELOG:** "Added".

## Build steps

1. **Content first** (about 3 days). Write `_core`, `_shared` and the four templates, with descriptions, keys, links, words, guardrails and questions. Write the combination test before any code uses them. The ontology reviewer reads every template.
2. **Making a space** (about 2 days). Embed `templates/` in `build.rs`; add `Source::Templates`, the merge, `started_from`, `lorefile templates` and `init --template`; rename the skeletons folder.
3. **The page** (about 2 days). The New space cards, the combined counts, the empty-space card, suggested packs, and "Add a client space" on an agency space.
4. **Your AI** (about 1.5 days). `list_templates`, the `add_template` op (always queued), and the one guidance line.
5. **Docs and tests** (about 1 day).

**Size:** about 9 to 10 days in core. An app that embeds Lorefile adds its own "Create workspace" cards through the library: about 1 to 2 days, after the access spec's "many spaces per workspace" change.
