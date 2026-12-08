# Origin of each decided fact, and a space policy on which origins may change what (#76)

Status: build spec, written 2026-12-07 against main at a798749 (Lorefile 0.4.3, format 5). Covers issue #76 and its two open questions. Lane D with #67 and #77; built third. The layer part waits for #75. Decisions are recommended defaults for the owner to confirm at the pre-tag reviews.

Examples are made up (Acme Shop, whose agent reads supplier web pages).

## Why

A decision names its source's channel (`decided.source.kind`: gmail, slack, call, document, contract, meeting, url, run; the list may grow, W139 for an unknown one) but not its origin: `document` can be a person's note or a page an agent read. A space cannot say "this origin may not change that definition", and Accept has no second-approver rule: `decide::accept` (`src/decide.rs:47`) checks only that the proposal is pending, that a run's decider is a typed name, and that the space has not changed since the screen was shown. `approvals:` on actions names who approves an *action*, not a proposal. Acme's agent learns a new bank account for a supplier from a web page; a person accepts it with one click; a bad web page has changed payment details.

Why a preview: `origin` is a new decision key and `policy` a new manifest key; format 5 is frozen (rule 1) and the preview mechanism (see the #77 spec) allows new keys on existing kinds, including `decision` and the manifest (`("space", &["ontology"])` in `preview::KINDS`). It does not allow a new kind of file, which answers the issue's second question.

Rules kept: agents propose and people accept (a policy never accepts anything by itself, and a proposal that breaks one waits rather than vanishing); rule 1 (a preview); rule 2 (a policy never changes a check's verdict); the record of who accepted stays the only record of acceptance.

## Before and after

```yaml
# ontology.yaml
preview: [origin-policy]
policy:
  - when: { origin: web }
    deny: this_space                 # a web origin may change nothing here without a person's own decision
  - when: { entity: Supplier, fields: [bank_account] }
    approvers: 2

# a decision the agent proposed
decided:
  - by: Sam
    at: 2026-12-07
    origin: web                      # person | run | web | system
    source: { kind: url, link: https://supplier.example/bank }
    statement: Blue Supplies' account is CH93 0076 2011 6238 5295 7.
```

```
Proposal: Supplier.bank_account  (origin: web, from run "restock", step 14)
  Policy: payment details need 2 approvers. 1 of 2: Sam.
  [ Approve ]  [ Dismiss ]
```

Before: one click and the account is live. After: Sam's click is "1 of 2"; the change waits for a second, different person; the page and the library say so.

## 1. The change

### 1a. `origin` on a decision (preview `origin-policy@1`)

- `Decision.origin: Option<Origin>` with `Origin { Person, Run, Web, System }` (a closed word set inside the preview; it may change while the preview lasts).
- Filled from the *proposer*, never from the proposal's text: a decision an agent proposes gets `run` (from `learn_run`) or `web` (a `url` source), and an agent-written `origin: person` is refused at queue time ("only a person's own edit is a person origin"); a decision a person writes on the page gets `person`; `system` only when Lorefile writes the decision itself (migrate, a pack retirement). A person may set any value on the page. So a policy on `origin` cannot be bypassed by the agent that it is about.
- Shown by `describe`, `list` and the page; exported as any key.

### 1b. `policy` in `ontology.yaml` (same preview)

```yaml
policy:
  - when: { origin: web | run | person | system, kind: <definition kind>, name: <name>, entity: <Entity>, fields: [..] }   # any subset; all given parts must match
    deny: true                        # the change may not land in this space
    approvers: 2                      # or: how many different people must accept
# A policy governs only what lands in the space that holds it. A promote (#75) lands in the target
# space's inbox under the target's own policy, so there is no `layer:` here; `when: { from_space: <id> }`
# can be added later if a target wants a rule about where a promote came from.
```

- At most 20 entries; unknown keys are errors (as everywhere).
- **At queue time** (`propose`, `learn_run`, imports): each item the proposal touches (`BatchPlan.kinds`, or `review::compare` for a raw file) is matched; the proposal record gets `policy: { needs_approvers: N, denied: [reasons] }` and the page shows it ("Policy: payment details need 2 approvers").
- **At Accept** (`decide::accept`, after the pending check): a denied item makes the accept refuse with the reason, and the proposal stays pending with `blocked` set (the library's `Waiting.blocked`); a person may still take the fact as their own decision by editing it on the page (that is a person origin). For `approvers: N`, the first N−1 accepts by different people record `approvals: [{by, at}]` on the proposal and leave it pending ("1 of 2: Sam"); the Nth accept by a new person writes. The same person twice counts once.
- **The library:** `Accepted` (`src/api.rs:1456-1469`: id, summary, files, commit, commit_error) gains two experimental fields, `written: bool` (true for every accept today) and `approvals: Option<Approvals { have, need }>`; a partial accept returns `written: false`, `commit: None`, `approvals: Some(1 of 2)`; a denied one returns `Error::Refused` with the policy sentence.

## 2. Decisions

1. **Does a policy break refuse the proposal, or keep it waiting?** (Issue question 1.) Chosen: it waits, with the reason shown, and only a person's own edit can land the fact. Alternative: refuse and set aside. Reason: a refusal hides the information that an agent saw; a waiting proposal with "denied by policy" is the audit trail the issue wants.
2. **`policy.yaml` or a key in `ontology.yaml`?** (Issue question 2.) Chosen: a key in `ontology.yaml` under the preview. Alternative: its own file. Reason: a preview cannot add a kind of file in 0.4.x (`preview::KINDS`), and the manifest is where a space says how it is run.
3. **Where `origin` comes from.** Chosen: the proposer, as 1a says; an agent cannot write `person`. Alternative: trust a written value. Reason: a policy about web origins is only worth having if the agent it governs cannot relabel its own facts. `reported_by` (#67, in `extra`) says who typed the words; `origin` says where the fact came from; `reported_by: person` never implies `origin: person`, since the person may have read a web page.
4. **Two approvers means two people.** Chosen: different names, each through the usual name check; an agent never counts. Alternative: two accepts by anyone. Reason: the issue's example is payment details.

## 3. Tests

- `tests/previews.rs`: `origin`/`policy` without the preview → E037; with it → valid; `previews.txt` lists two entries after #77.
- `tests/policy.rs` (new): a web-origin proposal on a denied space waits with the reason on the page and in `Waiting.blocked`; a 2-approver item: first accept is "1 of 2" (proposal still pending, nothing written, activity line "Sam approved … (1 of 2)"), the same person again is refused, a second person writes; `origin` defaults from the source kind; a person's own page edit of a denied fact lands with `origin: person`; a check's verdict is unchanged with any policy (a pinned space gains none).
- Library: `Accepted.approvals` and the refusal sentence in `tests/library_alone.rs`.

## 4. Docs

README (a "Policy" paragraph under decisions and the Previews section), STABILITY.md Previews row, CHANGELOG ("Added", preview; the activity line wording).

## 5. Build steps (after #67 and #77 on the same branch)

1. `origin` field + default table; describe/list/page.
2. `policy` parsing (manifest, under the preview), matching of a proposal's items at queue time and in `decide::accept`; the approvals record; the page's "1 of 2".
3. Library `Accepted.approvals`; `api.txt`.
4. Docs.

## 6. Watch out

1. `decide::accept` takes `DECIDE_LOCK`; the approvals record must be written under it (two people clicking at once).
2. A raw-file proposal (`propose_change`) has no ops; match its items through `review::compare(before, after)`.
3. `approvals:` on actions (`src/approvals.rs`) is a different thing with a similar name; keep the words apart in every sentence ("approvers" for a policy, "approval" for an action).
4. `Accepted` is `#[non_exhaustive]`; the two new fields are additive, and a one-approver accept keeps `written: true` and its `commit`.

## 7. Out of scope

A trust score for web sites; origins of rows; a `from_space` condition for promotes (a later addition to the preview if a target space asks for it).
