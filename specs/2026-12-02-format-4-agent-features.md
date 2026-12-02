# Lorefile on format 4: four features for agents, with no new format number

Status: a design, not built. It covers four issues that ship before 1.0: #12 (a summary that fits a word budget and a task), #10 (websites as a source kind), #11 (`learn_run`) and #9 (a personal pack). The freeze rules themselves (#17, #18, #19) have their own spec. #8 (library crate) and #16 (local and hosted sync) come later and are named here only where they touch these four. Every example below is made up: a shop, a solo consultant.

The product rules stay as they are:
- The ontology is not the data.
- Lorefile never executes an action, never opens a site and never holds a credential.
- Agents propose and people accept.
- Trust grades are as they were: proposed, accepted, checked.

## The one hard rule: nothing here needs format 5

Lorefile 0.3.x and 0.4.x stay on format 4. Format 5 comes once, with 1.0. So every part below had to pass one test: **a Lorefile 0.3.4 copy must still open a space that uses it.**

Three things pass that test, and this spec uses only these:

1. **Settings inside a source.** A source file already accepts any extra key (the `config` map on `SourceDef` in `src/schema.rs`). 0.3.4 keeps such a key and shows it.
2. **A value 0.3.4 keeps with a warning.** A source `kind:` it doesn't know is "declared only" (W138). A decision's `source.kind` it doesn't know is "kept as written" (W139).
3. **Things that are not file keys.** MCP tools and arguments, `propose_patch` ops, CLI flags, the proposal records under `.lorefile/`, and packs.

Where an issue asked for something that needs a new key, this spec says so and parks that part for format 5. The full list is in "Parked for format 5" near the end.

### What a 0.3.4 copy does with each feature

| Feature | In the files | What 0.3.4 does |
|---|---|---|
| #12 summary | nothing | Nothing to read. Its own `summary` ignores the new arguments. |
| #10 website source | `kind: website` and four settings in the source; `table:` on the binding | Loads. W138 once ("a kind Lorefile doesn't know: declared only"). `where_is` gives its plain "fetch with your own connector" answer and lists the settings. |
| #11 `learn_run` | `decided.source.kind: run` | Loads. W139 once per decision ("`run` is not one of …; it is kept as written"). `describe` and `list(kind="decision")` show it. |
| #9 personal pack | a pack; a copied space is plain format-4 files | A copied space loads as any format-4 space. A space that says `uses: [{ pack: personal }]` needs a Lorefile that ships the pack, as every new pack does. |

### Everything new in the MCP surface is experimental

New tools, arguments and ops are allowed, because they are not file keys. Each one is experimental until the stability promise (#17) lists it. Each new tool or argument starts its description with "[experimental]", the marker the format-freeze spec (decision 17) picks for 1.0, so nothing is reworded later.

| New | Where | Issue |
|---|---|---|
| `task`, `max_words` | arguments of `summary` | #12 |
| `--task`, `--max-words` | flags of `lorefile summary` | #12 |
| `url` | argument of `where_is` | #10 |
| `add_site_page`, `add_site_note` | `propose_patch` ops | #10 |
| `pages`, `notes` | fields of the `add_source` op | #10 |
| `learn_run` | a tool | #11 |
| `set_approval` | a `propose_patch` op | #11 |

One new warning code: **W158** (a website source that is not shaped right; W153 to W157 are reserved by the format-freeze spec). No new error codes.

---

## Step A: a summary that fits a budget and a task (#12)

### Before

`summary` has one argument, `area`. An agent gets the whole space (about 4,000 tokens), a map of a large space, or one area in full. An assistant with room for 500 words cannot ask for 500 words. An agent about to refund an order cannot ask for what bears on refunds; it pieces that together from `search`, `describe` and `constraints_for`.

### After

```json
{ "name": "summary", "arguments": { "task": "refund an order", "max_words": 500 } }
```

```
lorefile summary --task "refund an order" --max-words 500
```

Both arguments are optional. With neither, `summary` answers exactly as it does today, byte for byte.

| Call | Answer |
|---|---|
| `summary()` | Unchanged. |
| `summary(area="Orders")` | Unchanged. |
| `summary(task="refund an order")` | What bears on the task, in at most 600 words (the default). |
| `summary(task="…", max_words=300)` | The same, in at most 300 words. |
| `summary(max_words=300)` | The whole space, cut to 300 words by importance. |
| `summary(area="Orders", task="…", max_words=300)` | The task, looked for inside that area only. |

`max_words` is a whole number from 100 up. Under 100 is refused in words ("a summary needs at least 100 words to say what it left out"). The existing ceiling of about 6,000 tokens still applies on top.

### What the agent gets

A task that matches:

```
# acme-shop · for: "refund an order"   (412 of 500 words)

Action  refund_order(order: Order)
  approval: Store manager
  checks: OR-004 (block) only captured payments refund
          OR-007 (block) not more than what is left on the order
          OR-011 (warn)  refunds after 60 days need a note
Entities
  Order: one checkout. key order_id. links: Refund, Customer
  Refund: money returned. key refund_id · binding unverified
Words
  "return" -> Refund · "chargeback" -> not a Refund (see Dispute)

Left out: 31 metrics, 6 actions, 3 areas.
More: describe("Order"), constraints_for("refund_order")
```

A budget with no task:

```
# acme-shop · short summary   (287 of 300 words)
52 entities · 61 links · 38 rules · 14 actions · 4 data sources

Actions (approval)
  refund_order (Store manager) · cancel_order (none) · create_discount_code (Marketing lead)
Blocking rules
  OR-004 only captured payments refund · OR-007 not more than what is left
Areas
  Orders (12): Order, Refund, Customer
  Marketing (31): Campaign, Ad, Audience

Left out: 40 metrics, 22 warning rules, 9 words, every field.
More: summary(task="…"), summary(area="Orders"), describe("Order")
```

A task that matches nothing:

```
# acme-shop · for: "book a flight"   (291 of 300 words)
Nothing here matches "book a flight". This is the whole space, cut to 300 words.

(the short summary above)
```

The History line that `summary` adds today is left out of a budgeted answer. It is about the repository, not the task, and it costs words.

### How the task is matched

Plain text, no embeddings. The same fields `search` reads, but word by word.

1. **Task words.** Lower case, split on anything that is not a letter or digit. Drop words under three letters and a short stop list (the, and, for, with, from, into, this, that, please, need, want, how, what, can, you, our). So "refund an order" becomes `refund`, `order`.
2. **A word matches** a name, an also-called word, a tag or a description when one of that text's words starts with the task word or the other way round, and the shorter of the two has four letters or more. So `refund` matches `refunds`, `refunded` and `refund_order`. It does not match inside another word: `an` no longer matches `plan`, which `search`'s substring matching would.
3. **Score.** Per task word: 3 for a name or an also-called word, 2 for a tag, 1 for a description. Add them up. Anything above zero is a hit: actions, entities, guardrails, metrics, functions, words, sources.
4. **One hop.** From a hit action: its input entities, the guardrails it runs, who approves it, the function it `does:`. From a hit entity: the actions that take it, the guardrails on it, the names of linked entities, where its rows live. From a hit guardrail: what it applies to. From a hit word: what it means. A hop item gets half its parent's score and is not followed further.

### What is kept when it does not all fit

The header and the two footer lines are set aside first. Then items go in by tier, best score first within a tier. An item goes in whole or not at all; nothing is cut mid-line.

| Tier | What |
|---|---|
| 1 | Hit actions, with approval and their blocking guardrails |
| 2 | Hit entities, with the blocking guardrails on them |
| 3 | Words |
| 4 | Hop entities, warning guardrails |
| 5 | Metrics, functions, sources |

Two rules protect the agent:

- **An action is never shown without its blocking rules.** If the rules do not fit, the action's line says how many there are and the call that lists them: `checks: 4 blocking, not shown: constraints_for("refund_order")`. A short summary must never make an action look freer than it is.
- **A definition that is proposed or unverified says so on its line**, as the full summary does. The budget never drops that mark.

`Left out:` counts what the space has and the answer did not show. `More:` gives at most three exact calls.

### The issue's open questions

1. **Words or tokens?** Words. They are model-neutral, a person can count them, and the header can state them exactly. A token count would be a guess that differs per model. The README gives the rule of thumb Lorefile already uses for its own ceiling (about four characters to a token) for anyone who needs to convert. The count is of the whole answer, header and footer included, split at spaces.
2. **A task that matches nothing?** Say so in one line, then give the short summary within the same budget. The agent learns the task is not modelled and still gets a map, in one call. A bare "no match" would cost a second call every time.
3. **Should `ontology://summary` take the same parameters?** No. A resource is loaded by a client with no arguments, usually into a system prompt. It stays as it is. The tool is how an agent asks for a cut.

### Touching #8

The logic lives in one new module (`src/task.rs`) as a function from a compiled space and three options to text. The library crate can expose it later without a rewrite. This spec does not change the crate's planned `summary(None)` signature.

### Not done

Semantic search. A token budget. A budget on `describe` or `search`. `--area` on the CLI's `summary`.

### Tests (`tests/summary_task.rs`, plus unit tests in `src/task.rs`)

- With no new argument, `summary` is byte-identical to before, on a small space and on a large one.
- "refund an order" on the e-commerce example: the answer names `refund_order`, its approver and each of its blocking guardrails; it names no marketing metric.
- The answer never has more words than `max_words`, for 100, 300, 600 and 2,000, on every shipped example. The header's count equals the real count.
- A budget too small for an action's rules gives the count and the `constraints_for` call, never the action alone.
- `an` in a task does not match `plan`; `refunds` matches `refund_order`.
- A task with no hit starts with "Nothing here matches" and stays within the budget.
- `max_words: 50` is refused in words. `area` plus `task` looks only inside the area.
- A proposed definition keeps its "unverified" mark under the smallest budget that shows it.
- The CLI prints the same text as the MCP tool for the same arguments.
- `ontology://summary` is unchanged.

---

## Step B: websites as a source kind (#10)

### Before

A browser agent's "system" is often a website. Today a person can write `kind: website` with any settings. It compiles, gets W138, and no tool understands it. `where_is` says "fetch the rows with your own website connector". Which account to use, and the site's quirks, live in prompts. The shop in the issue posted from the wrong account twice.

### After: the shape, using only what format 4 accepts

```yaml
# sources/social.yaml
connection: social
kind: website
description: The brand's page on a social network.
url: https://social.example
account: Acme Shop            # the name the site shows when signed in; never a login
pages:
  posts:      /acme/posts/*
  inbox:      /acme/inbox/*
  publishing: /acme/publishing_tools
notes:
  - The account switcher is the avatar, top right. Check the name before posting.
  - Scheduled posts live under Publishing tools, not the feed.
sensitivity: internal
```

```yaml
# types/post.yaml
type: Post
properties:
  post_id: { type: string, key: true }
source: { connection: social, table: posts, key: post_id }
```

- `url`, `account`, `pages` and `notes` are settings. A source accepts any setting, so none is a new key.
- The binding uses its existing `table:` field to name a page. The issue proposed a new `page:` key on the binding; a binding refuses unknown keys, so that would need format 5. `table:` also has to be there anyway: 0.3.4 gives E012 for a binding with no `table:`.
- `key:`, `columns:` and `filter:` on the binding work as they do today. `filter: { author: Acme Shop }` is said in words: "Keep only the rows where author is Acme Shop."
- A metric can name a page the same way (`source: { connection: social, table: insights }`), for a number a person reads off a page.

**Two accounts on one site are two sources.** The shop has `social_brand` (`account: Acme Shop`) and `social_owner` (`account: Sam Rivera`), both with the same `url`. `Post` binds to `social_brand`. That is the whole fix for "posted from the wrong account": the answer to `where_is("Post")` names one account.

### URL patterns

A page's pattern is a path that starts with `/` (joined to the source's `url`), or a full `https://` address for a page on another host of the same site.

- `*` stands for exactly one path segment. `/acme/posts/*` covers `/acme/posts/123`, not `/acme/posts/123/edit`.
- `**` stands for any number of segments. `/acme/inbox/**` covers everything under the inbox.
- Everything after `?` or `#` is ignored. A trailing `/` is ignored. The host is compared without regard to case; the path with it.
- When two patterns cover an address, the one with the longer fixed start wins; a tie goes to the one written first.

No regular expressions. A person has to be able to read a pattern and say what it covers.

### What the agent gets

`where_is("Post")`:

```json
{
  "type": "Post",
  "key": "post_id",
  "connection": "social",
  "kind": "website",
  "table": "posts",
  "page": "posts",
  "open": "https://social.example/acme/posts/*",
  "signed_in_as": "Acme Shop",
  "notes": [
    "The account switcher is the avatar, top right. Check the name before posting.",
    "Scheduled posts live under Publishing tools, not the feed."
  ],
  "readable_here": false,
  "recipe": {
    "how": "browse",
    "words": "Open https://social.example/acme/posts/* with your own browser tool, signed in as Acme Shop. Check that name on the page before you act. Lorefile never opens a site."
  },
  "trust": { "grade": "accepted" }
}
```

`where_is(url="https://social.example/acme/posts/123?ref=mail")`, for an agent that is already on a page and wants to know what it is looking at:

```json
{
  "url": "https://social.example/acme/posts/123",
  "connection": "social",
  "page": "posts",
  "pattern": "/acme/posts/*",
  "holds": ["Post"],
  "signed_in_as": "Acme Shop",
  "notes": ["…"],
  "hint": "This is the page `posts` of `social`. It holds Post. You should be signed in as Acme Shop."
}
```

The part after `?` is dropped before anything else happens. It is not matched, not echoed and not written to the activity log: an address's query can carry a session or a person's details.

An address no source covers:

```
No website source here covers https://other.example/x.
Sites known: social (https://social.example), webmail (https://mail.example).
```

`instances("Post")` says where the rows are instead of "0 rows", as it does for a file a person hands over: "Post's rows are on a website (`social`, page `posts`). Open it with your own browser tool."

`describe("social")` adds a `site` block: the address, the account name, each page with its full address and the entities bound to it, and the notes. `summary` gives the source one line: `- social (website): The brand's page on a social network. · signed in as Acme Shop · 3 pages`.

### What the page shows

The source's page gets a Site block above "What it holds":

```
social                                                    website
The brand's page on a social network.
---------------------------------------------------------------
Site        https://social.example
Signed in   Acme Shop        agents check this name before acting
Pages       posts        /acme/posts/*            Post
            inbox        /acme/inbox/*            Reply
            publishing   /acme/publishing_tools   (no entity)
Notes       - The account switcher is the avatar, top right.
            - Scheduled posts live under Publishing tools.
---------------------------------------------------------------
Lorefile never opens this site and holds no login for it.
```

### Secrets

Everything W130 does today carries over unchanged: a password inside an address is shown as `user:***@host` and warned about; a setting that looks like a token is hidden from `where_is` and warned about. For a website source the new Lorefile adds three checks:

- A setting named like a session (`cookie`, `cookies`, `session`, `session_id`, `otp`, `totp`, `recovery_code`, `pin`) is W130, by its name alone.
- `account` holding an `@` is W158: "an account is the name the site shows, not a login or an address".
- A note that looks like it holds a secret hides the notes from `where_is` and gets W130, as any setting does.

The ops refuse all three outright, before anything is queued.

### W158: a website source that is not shaped right

One warning, said once per problem:

- no `url`, or one that is not an `https://` or `http://` address;
- `pages` that is not a map of name to pattern, or a pattern that is neither a path nor an `https://` address, or one with regex characters (`( ) [ ] { } ^ $ | \ +`);
- a binding on a website source whose `table:` names no page ("`social` has no page `post`; its pages: posts, inbox, publishing");
- `notes` that is not a list of one-line texts;
- `account` with an `@` in it.

W138 no longer fires for `kind: website`: the new Lorefile knows the kind.

### How an agent saves what it learns about a site

- `add_source {connection, kind: "website", url, account, description, pages, notes}`. The op already takes `url` and `account`; `pages` and `notes` are new fields.
- `add_site_page {connection, page, pattern}`: adds or changes one page.
- `add_site_note {connection, note}`: adds one note. One line, at most 200 characters, no address and nothing that looks like a secret.
- `set_source {type, connection, table}` binds an entity to a page, as it binds one to a table today. On a website source it refuses a `table` that names no page.

A page or a note an agent adds **always waits for a person**, even on a server that writes clean changes straight away. See the answer to open question 3.

### The issue's open questions

1. **Is `account` a plain name, or a link to an `Account` entity?** A plain name. A source's setting cannot point at a row: rows are data, and the personal pack is not in every space. A checked link from a source to an entity would be a new key with meaning, so it is parked for format 5. A person who uses the personal pack writes the same name in both places.
2. **Globs or regexes?** Globs, as above. Two wildcards cover the cases in the issue, and a person can read them.
3. **Do notes get trust grades?** Not in format 4. `trust.yaml` grades four kinds (metric, binding, word, guardrail) and refuses a key it doesn't know, so a fifth kind is a format change. Parked. Two things cover the risk meanwhile. The entity's binding to its page is graded as every binding is, so `where_is` already says "proposed" for an agent's guess at where Post lives. And an agent's note or page is never written without a person accepting it, so every note an agent reads was accepted by someone. Who learned it, and from which run, sits in the source's `decided:` list (format 4 already allows `decided:` on a source; see Step C).

### Not done

- Lorefile opening, scraping or signing in to anything.
- Notes per page (a page's value stays one pattern). Notes on other source kinds.
- A placeholder for the key inside a pattern (`/posts/{post_id}`), so `where_is` could give one row's address.
- A function's `auth: session_only` is unchanged. It says how a function runs; the website source says where things are.

### Tests (`tests/website_source.rs`, plus unit tests in `src/site.rs`)

- The source above validates with no warning. The same file under 0.3.4's rules (unknown kind) is still only a warning: a fixture pins that the space has no errors when `website` is treated as unknown.
- `where_is("Post")` gives `open`, `signed_in_as`, the notes and `readable_here: false`, and no `config` block.
- Globs: `*` is one segment, `**` is many, the query and fragment are ignored, the longer fixed start wins.
- `where_is(url=…)` finds the page; an address with `?token=…` never appears in the answer or the log; an unknown address lists the known sites.
- A binding whose `table:` names no page is W158 and the op refuses it, naming the pages.
- `account: sam@social.example` is W158. A `cookie:` setting is W130 and is never shown.
- `add_site_note` and `add_site_page` are queued even with edits allowed; a note with an address is refused.
- Two sources on one `url` with different accounts: each entity's answer names its own account.
- `describe("social")` has the `site` block; `summary` has the one line; `instances("Post")` gives the hint.
- An export (Ossie, Turtle) and import of the space keeps the four settings.

---

## Step C: `learn_run` (#11)

### Before

Agents learn from runs, not only from files: "the export lives under Reports", "this action needs the manager's approval", "the date column is in the shop's time zone". Today an agent saves such a fact with `propose_patch`. The closest source kind for "my own run, step 14" is `url` or `document`, which points nowhere. The reviewer cannot see what happened in the run.

### After

One call takes a short step log and the agent's claims, checks them, and queues one proposal. Each claim points at the step that showed it, and the review screen puts that step beside the claim.

```json
{
  "name": "learn_run",
  "arguments": {
    "run_name": "weekly newsletter, 5 Dec",
    "run_at": "2026-12-05",
    "steps": [
      { "n": 14, "action": "send_newsletter", "result": "Refused: lists over 500 need approval" },
      { "n": 22, "action": "observe", "result": "Draft saved automatically (every 30s)" }
    ],
    "claims": [
      { "op": "add_constraint", "applies_to": "send_newsletter",
        "name": "Large lists need approval", "rule": "list_size <= 500",
        "severity": "block", "evidence_step": 14 },
      { "op": "set_type_description", "type": "Draft",
        "text": "A newsletter being written. It autosaves every 30 seconds.",
        "evidence_step": 22 }
    ],
    "reason": "Learned during the weekly newsletter run.",
    "answers": { "by": "Sam", "confirmed": [1] }
  }
}
```

### What ends up in the files

Only what format 4 already holds. Each accepted claim is the op's normal change, plus one entry in that definition's `decided:` list:

```yaml
constraints:
  - id: NL-003
    name: Large lists need approval
    applies_to: send_newsletter
    rule: list_size <= 500
    severity: block
    decided:
      - by: Sam
        at: 2026-12-05
        source: { kind: run, ref: "weekly newsletter, 5 Dec#14" }
        statement: Learned from step 14 of the run weekly newsletter, 5 Dec.
```

- `kind: run` is a new **value**, not a new key. 0.3.4 keeps it and says W139. The new Lorefile adds `run` to the kinds it knows.
- `ref` is the run's name, `#`, and the step's number. A claim may cite up to three steps; each becomes one `source` entry.
- `statement` is the agent's own sentence if it sends one (`statement` on the claim), under the rules every decision's statement already follows. Left out, it is the line above.
- `by` is a person, because a decision's `by` is never an agent (the existing owner rule). It is the person the run was for.
- `list(kind="decision", source_kind="run")` already answers "what did runs teach us, and when".

### What a claim may be

A run teaches facts about how things are. It does not change how numbers are counted or who owns what.

| A claim may use | For |
|---|---|
| `set_type_description`, `set_property_description`, `set_relationship_description` | what a thing is, a unit, a time zone |
| `add_term` | a word the site or the user uses |
| `add_constraint` | a limit the run hit |
| `set_approval {action, requires_approval_from}` (new op) | "this needs the manager's yes" |
| `add_site_page`, `add_site_note` (Step B) | where things are on a site, and its quirks |
| `set_source`, `add_source` | where an entity's rows live |
| `add_type`, `add_property`, `add_relationship`, `add_action` | a thing the run found that the space lacks |

Not allowed in a claim: anything that changes a recipe (`add_metric`, `add_variant`, `set_filter`, `set_row`), owners and areas, skips, `record_check` and `add_decision`. The refusal names `propose_patch` as the way to send those.

The issue notes that a remark which is not a guardrail has no kind of its own (`kind: reading` in BACKLOG.md). That is a new file kind, so it is parked for format 5. Until then such a remark goes where it belongs today: a description, or a site note.

### What Lorefile checks, and what it does not

Per claim (a failed check refuses that claim, not the whole call):

1. It names an `evidence_step`, and that step is in `steps`.
2. Its op is in the table above, and it plans cleanly against today's files, like any `propose_patch` op.
3. If the claim is on an action and the cited step's `action` names a different action in the space, the answer carries a note for the reviewer ("step 14 is about `send_newsletter`; the claim is on `publish_post`"). It is not refused.
4. Its text (a rule, a description, a note, a statement) holds no address, no run of seven or more digits, nothing that looks like a secret, and no passage of more than eight words copied from a step.

Per step: `action` is at most 80 characters and `result` at most 300, one line each. A step with an address or something that looks like a secret refuses the call, so it is never stored.

Lorefile does **not** judge whether a step proves a claim. It checks that the step exists and puts it in front of a person. The person judges.

### Nothing is saved until the user has answered

As `learn_file` does. Two things need the user:

- **Whose run was it?** `answers.by`, a name or a role.
- **A claim that changes what agents may do**: a blocking guardrail, or a change of approval. The user says yes in the chat first, and the agent lists those claims' numbers in `answers.confirmed`. One left out of `confirmed` is not saved, and the answer says to ask.

Without `answers`, the call is a dry run:

```json
{
  "saved": false,
  "would_save": [
    { "n": 1, "saves": "guardrail on send_newsletter: Large lists need approval (block)", "step": 14, "needs": "the user's yes" },
    { "n": 2, "saves": "description of Draft", "step": 22 }
  ],
  "refused": [],
  "questions": [
    "Who was this run for? (a name or a role)",
    "Claim 1 would block send_newsletter for lists over 500. Does that always hold?"
  ],
  "next": "Nothing was saved. Ask the user these questions in your own words, then call learn_run again with the same steps and claims, and `answers`."
}
```

With `answers`:

```json
{
  "saved": true,
  "queued": "p-0142",
  "run": "weekly newsletter, 5 Dec",
  "claims": [
    { "n": 1, "saves": "guardrail on send_newsletter: Large lists need approval (block)", "step": 14 },
    { "n": 2, "saves": "description of Draft", "step": 22 }
  ],
  "refused": [],
  "already_known": [],
  "review_at": "http://127.0.0.1:7070/s/sam/#agents/p-0142",
  "say": "Saved 2 things from the run as one change. A person accepts it in Lorefile (Agents › To review)."
}
```

What a run teaches **always waits for a person**. It is never written straight away, even on a server that allows edits, as `propose_bundle` never is. A claim that is already true of the space is listed under `already_known` and saves nothing. The same run sent twice is not queued twice; a changed version replaces the waiting one, as `learn_file` does.

### What the review screen shows

```
An agent learned 2 things  ·  run: weekly newsletter, 5 Dec  ·  for Sam
Claude Code, 5 Dec 16:02: "Learned during the weekly newsletter run."
---------------------------------------------------------------
1. Guardrail on send_newsletter: Large lists need approval (block)
   rule       list_size <= 500
   shown by   step 14 · send_newsletter
              "Refused: lists over 500 need approval"
   Sam said yes to this in the chat.
   [Keep]  [Leave out]

2. Description of Draft
   after      A newsletter being written. It autosaves every 30 seconds.
   shown by   step 22 · observe
              "Draft saved automatically (every 30s)"
   [Keep]  [Leave out]
---------------------------------------------------------------
[Accept both]   [Set aside]
```

"Leave out" takes one claim out before Accept. The rest are planned again on today's files, the way a stale proposal is replayed today. If a kept claim needs a left-out one (a guardrail on an action that claim 1 adds), the page says so and Accept waits. The button reads "Accept 1 of 2" when something is left out.

After Accept, the definition's page shows the decision as any other:

```
Decided
  Sam · 5 Dec 2026 · run weekly newsletter, 5 Dec#14
  Learned from step 14 of the run weekly newsletter, 5 Dec.
  [See the step]      (only while the proposal's record is on this computer)
```

### Where the step text lives

In the proposal's record under `.lorefile/proposals/`, and nowhere else. Only the steps a claim cites are kept; the rest are dropped before anything is written. That folder is not part of the file format, is not committed, and is not exported or pushed. This matters for #16: when a local copy follows a hosted one, the YAML carries the pointer and the step text stays on the computer where the run was reviewed.

### The issue's open questions

1. **Is the quoted step kept after Accept, or only the pointer?** Only the pointer goes into the YAML. `decided:` has no place for a quote: its source takes `kind`, `ref` and `link` and refuses any other key, and a `statement` refuses a long quote on purpose (W139). A `quote:` key is parked for format 5. The quote is capped at 300 characters and stays with the proposal's record, where the page can still show it.
2. **Should several runs grade a claim higher?** No. Grades stay proposed, accepted, checked, and only a person moves them. A new grade, or a count kept in `trust.yaml`, is a format change. A claim that is already in the space answers `already_known` and saves nothing.
3. **Max steps per call?** Up to 200 steps may be sent, and only the cited ones are kept, each at most 300 characters. At most 20 claims per call. The cap on steps is a size guard, not a storage limit, so there is no reason to make an agent trim its log to 50 by hand.

### Touching #8

The checks and the plan live in one new module (`src/run.rs`): steps and claims in, a list of ops (each with its `decided:`) and a list of refusals out. It writes nothing. The library crate's `propose` can take those ops later.

### Not done

Storing a run's whole log. Lorefile guessing facts from a log. Replaying a run. Screenshots or page dumps as evidence. A count of how many runs showed the same thing.

### Tests (`tests/learn_run.rs`, plus unit tests in `src/run.rs`)

- The example above, without `answers`: nothing is saved, two questions come back.
- With `answers`: one proposal, two claims, each with `decided.source` `{kind: run, ref: "weekly newsletter, 5 Dec#14"}` (and `#22`); the space validates with no W139.
- A claim with no `evidence_step`, or one naming a step that was not sent, is refused; the other claim still saves.
- A blocking guardrail not in `confirmed` is not saved and the answer says to ask. A description needs no confirmation.
- `by` missing, or naming an agent, saves nothing and asks.
- A step with an address refuses the call. A claim that copies nine words from a step is refused. A claim with a phone-length number is refused.
- `add_metric` as a claim is refused, naming `propose_patch`.
- It is queued, not written, with edits allowed. It is refused on a shipped example and for a read-only connection.
- Uncited steps are not in the proposal's record. No step text is in any YAML file after Accept.
- The review answer carries each claim with its step. "Leave out" claim 2 and Accept writes claim 1 only; leaving out a claim another needs is refused in words.
- The same run sent twice is not queued twice; a changed one replaces the first.
- A claim that changes nothing is `already_known`.
- A decision with `kind: run` loads in a fixture checked against 0.3.4's list of kinds with a warning and no error.
- `set_approval` on its own through `propose_patch` changes only the action's approval line and keeps the file's comments.

---

## Step D: a personal pack (#9)

### Before

Every pack and example is about a business. A person who wants an agent to know their projects, accounts, folders and routines starts from a blank space or bends a shop. "Ask before sending" lives in a prompt.

### After

A pack `packs/personal`, built like `packs/agency-client-starter`: plain YAML, format 4, zero errors and zero warnings on its own. It is a pack only. Nothing in `src/` changes for it.

```yaml
# packs/personal/ontology.yaml
name: personal
version: 0.1.0
format: 4
description: One person's work, for the agents that help with it. Projects, where things live, routines and preferences. Names only, never a password.
params:
  owner:
    description: Your name, as agents should say it. You approve what the actions here ask approval for.
    default: Owner
domains:
  - name: Me
    types: [Person, Preference]
  - name: Work
    types: [Project, Account, Folder, Routine, Site]
```

Seven entities:

| Entity | Fields | Links |
|---|---|---|
| Person | `person_id` (key), `name`, `role` (me, client, collaborator, other), `time_zone`, `working_hours` (in words) | |
| Preference | `preference_id` (key), `topic` (writing, meetings, money, tools, other), `text`, `strength` (always, usually) | |
| Project | `project_id` (key), `name`, `status` (active, paused, closed), `client_id`, `started_on` | `for_client` to Person, via `client_id` |
| Account | `account_id` (key), `name`, `service`, `shown_as` (the name the service shows when signed in), `used_for`, `project_id` | `for_project` to Project, via `project_id` |
| Folder | `folder_id` (key), `name`, `place` (in words: "Drive › Clients › Acme"), `project_id` | `in_project` to Project |
| Routine | `routine_id` (key), `name`, `schedule` (in words: "every Friday 9am"), `needs_review`, `project_id` | `for_project` to Project |
| Site | `site_id` (key), `name`, `url`, `used_for`, `account_id` | `signs_in_with` to Account |

`Account` says `forbidden: [password, passcode, token, secret, cookie, api_key, recovery_code, otp]`. Declaring one of those fields is an error, and a row passed to a check with one is refused before any rule runs.

Four actions, each `requires_approval_from: "{{owner}}"`:

| Action | Inputs |
|---|---|
| `send_message` | `account: Account`, `project: Project?` |
| `send_invoice` | `project: Project`, `account: Account` |
| `publish_post` | `site: Site`, `account: Account` |
| `run_routine` | `routine: Routine`, `reviewed: boolean` |

Five guardrails. Each is a condition for one step, so by the placement test each sits on its action, not on the entity:

| Id | On | Rule, in words | Severity |
|---|---|---|---|
| PER-001 | `send_invoice` | the project is active | block |
| PER-002 | `send_message` | when the account belongs to a project, it is this project | block |
| PER-003 | `publish_post` | the account is the one this site signs in with | block |
| PER-004 | `run_routine` | a routine that needs review has been reviewed | block |
| PER-005 | `send_message` | the project is not closed | warn |

The issue's sample put PER-001 on `Project`. Since 0.3.0 an action runs every rule on its inputs' entities, so that rule would also block a plain message about a closed project with the words "only active projects get invoices". On the action it says what it means.

A short glossary: "client" means Person, "login" means Account, "recurring task" means Routine, "engagement" means Project.

One row ships: `Person` `me`, with `name: "{{owner}}"` and `role: me`. No other rows. An agent that calls `instances("Project")` on a fresh space gets nothing, which is true.

### Two ways to start, both of which exist today

**Copy it (the way the pack's README leads with).** In the page: New space, copy from `@personal`. The seven files are then yours. You set your name in `ontology.yaml` (`params: { owner: Sam }`), and agents can add your projects and accounts with `set_row`, each waiting for your Accept.

**Build on it.** `lorefile new me --from pack:personal --param owner=Sam` writes one `ontology.yaml` that `uses:` the pack. Nothing is copied, so a later version of the pack reaches you. The cost: a used definition is read-only, so to add rows you write the entity again in your space, which `validate` reports as an override (W147), as the agency starter's README already explains for its settings row.

For a business with forty client spaces, building on a shared base is the point. For one person there is one space and the rows are the content, so copying is the better default. Both stay documented.

A param's value cannot hold a quote, so a name like O'Neil is written without the apostrophe in `--param`, or edited into the copied file by hand. This is the existing rule for every param.

### What an agent gets

`summary` on a space copied from the pack, with one project and one routine added:

```
# me — ontology summary
One person's work, for the agents that help with it.
7 types · 5 relationships · 5 rules · 4 actions · 0 data sources

## Me
- Person: you and the people you work with. Names and roles only.
- Preference: how you like things done.

## Work
- Project -> Person
- Account -> Project. A login by name only. Never a password.
- Folder -> Project
- Routine -> Project
- Site -> Account

Blocking rules: PER-001 invoices go to active projects only · PER-002 a project's account is used for that project · PER-003 a post goes out from the site's own account · PER-004 a routine that needs review is reviewed first
Actions (all need Sam's yes): send_message, send_invoice, publish_post, run_routine
```

And the check that stops the wrong account:

```
validate("send_message", { account: "personal-mail", project: "acme" })
  FAIL PER-002: `personal-mail` is for the project `home`, not `acme`.
  requires_approval_from: Sam
```

### The issue's open questions

1. **Is `Person` one row or many?** Many. You are the row `me`; clients and collaborators are rows too, so a Project can say whose it is. Names and roles only. Contact details stay in your address book, which a source can point at.
2. **Should `Account` use `forbidden:`?** Yes, with the list above. It is one line, format 4 already has it, and it turns "never store a password" from a sentence in a README into something `validate` refuses.
3. **Should a Preference's text default to `sensitivity: personal`?** No. Since 0.3.4 a personal value is shown as `•••` to agents as well as people, so the agent could not read the preference it is meant to follow. The field says `sensitivity: internal`. Keeping some definitions out of summaries and exports for everyone but the owner is #15, which is format 5.

### How it meets Step B

`Site` is a plain entity: a name, an address, which account signs in. The pack ships no website source, so it does not depend on Step B and can be built at the same time. Once Step B is in, a person who wants page maps and notes for a site adds a `kind: website` source beside the pack; the pack's README says so in two lines.

### Not done

Real data, contacts or files. Calendar or mail syncing. A "Personal" button in the page's new-space picker (`@personal` already appears in the copy list, like every pack). Entity names are plain (`Account`, not `PersonalAccount`): a space that also loads an ad-platform pack uses `prefix:` on one of them.

### Tests (`tests/personal_pack.rs`; the existing pack tests pick the folder up by themselves)

- The pack validates with zero errors and zero warnings (already asserted for every folder in `packs/`).
- It round-trips through Ossie and Turtle (already asserted for every pack).
- `lorefile new me --from pack:personal --param owner=Sam` gives a space that validates, and `describe("send_invoice")` says approval is Sam's.
- A copy of the pack with `params: { owner: Sam }` validates with no warning, and `set_row` on `Project` plans cleanly.
- `send_invoice` on a closed project fails PER-001. `send_message` about a closed project warns PER-005 and does not mention invoices.
- `send_message` with another project's account fails PER-002; with no project it passes.
- `publish_post` with an account the site does not sign in with fails PER-003.
- `run_routine` with `needs_review: true` and `reviewed: false` fails PER-004.
- A row for `Account` carrying `password` is refused before any rule runs. A copy that adds a `token` field to `Account` is an error.
- Loaded with `meta-ads` under `prefix: Meta`, the space has no duplicate entity.

---

## Parked for format 5

Each of these needs a new key, or a new meaning for a file older copies read strictly. None is built here. Each could arrive with format 5 at 1.0, or through the describe-only slot and previews of #18.

| Part | Issue | Why it cannot be format 4 | What stands in meanwhile |
|---|---|---|---|
| A `page:` key on a binding | #10 | A binding refuses unknown keys | `table:` names the page |
| `account` as a checked link to an `Account` entity or row | #10 | A setting that points at a definition is a key with meaning | A plain display name |
| Trust grades for a site's notes | #10 | `trust.yaml` grades four kinds and refuses a fifth | An agent's note always waits for a person; provenance in `decided:` |
| The quoted step inside `decided:` | #11 | `decided.source` takes `kind`, `ref`, `link` only; `statement` refuses long quotes | The pointer in YAML; the quote in the proposal's record |
| A note kind of its own (`kind: reading`) | #11 | A new kind of file item | A description or a site note |
| A higher grade for a claim several runs support | #11 | A new grade or a count in `trust.yaml` | `already_known`; people set grades |
| Preferences hidden from everyone but their owner | #9 | That is #15 (private definitions) | `sensitivity: internal`, readable by agents |

Nothing in #12 is parked. It adds no file content at all.

---

## Build steps

For a build session on Opus 5.5. One commit per step. No step changes the format: `FORMAT` stays 4, no struct in `src/schema.rs` gains a field, and no existing key changes meaning. If a step seems to need a new key, stop and write it down; do not add it.

The steps are ordered so that two steps never edit the same file at the same time. Wave 2 is four steps that each own their files outright and can run side by side. Wave 3 is three steps that share `src/mcp.rs` and other files, so they run one after another.

### Step 1: names and seams (alone, first)

Small on purpose, so that wave 2 never touches a shared file.

- `src/main.rs`: declare three new modules, `task`, `site` and `run`.
- Create `src/task.rs`, `src/site.rs` and `src/run.rs`, each with its doc comment and nothing else.
- `src/schema.rs`: add `"run"` to `DECISION_SOURCES`. `src/decisions.rs`: the one message that spells the kinds out by hand lists `run` too.
- `src/sources.rs`: add `"website"` to `KNOWN_KINDS`.
- Fix the unit tests that count either list.

Done when: the build is green, a source of `kind: website` no longer gets W138, and a decision with `kind: run` no longer gets W139.

### Wave 2: four steps, side by side

Each step edits only the files named. If a step needs a helper that is private in another module, it writes down which, works without it, and leaves the change to its wave 3 step.

| Step | Owns | Does |
|---|---|---|
| 2a (#12) | `src/task.rs` | Task words, matching, scoring, the hop, the tiers, the word count, the three renderings (task, short, no match). Unit tests for each rule in "Tests" that needs no MCP call. |
| 2b (#10) | `src/site.rs` | Read a source's four settings into a site; globs and the address lookup; dropping the query; the W158 problems as a list of sentences; the rules for a note's and a page's text. Unit tests. |
| 2c (#11) | `src/run.rs` | Parse steps and claims; the per-step and per-claim checks; the allowed ops; build each op with its `decided:`; the questions and the dry-run answer. It plans nothing against files yet. Unit tests. |
| 2d (#9) | `packs/personal/**`, `tests/personal_pack.rs` | The whole pack and its README, modelled on `packs/agency-client-starter`. This step is complete on its own and may also run alongside any wave 3 step. |

### Wave 3: three steps, one after another, in this order

| Step | Edits | Does |
|---|---|---|
| 3a (#12) | `src/ontology.rs` (only to make helpers visible), `src/mcp.rs`, `src/main.rs`, `tests/summary_task.rs` | The `task` and `max_words` arguments on `summary`, each marked experimental; the handler; `--task` and `--max-words` on the CLI. `ontology://summary` untouched. |
| 3b (#10) | `src/sources.rs`, `src/data.rs`, `src/validate.rs`, `src/patch.rs`, `src/ontology.rs`, `src/review.rs` (the list of codes), `src/mcp.rs`, `src/ui/index.html`, `tests/website_source.rs` | `where_is` for a website binding and for `url`; the `browse` recipe; the `instances` hint; `describe`'s `site` block and the summary line; W158 and the three secret checks; `pages` and `notes` on `add_source`; `add_site_page` and `add_site_note`, always queued; the Site block on the source's page. |
| 3c (#11) | `src/patch.rs`, `src/proposals.rs`, `src/mcp.rs`, `src/serve.rs`, `src/review.rs`, `src/ui/index.html`, `tests/learn_run.rs` | `set_approval`; the `learn_run` tool, in the propose tools, always queued; the run's record on the proposal (run name, date, who for, each claim with its cited steps); the review answer and screen; "Leave out" with a replay of the kept ops; one sentence in the agent instructions offering `learn_run` after a run. |

3c comes after 3b because a claim may use `add_site_page` and `add_site_note`.

### Step 4: the words (alone, last)

- `README.md`: `summary`'s new arguments under "What an agent can ask"; a website source under "A source"; `kind: run` under "Decisions"; `learn_run` beside `learn_file` in the end-to-end steps; the personal pack in the Packs table and under `lorefile new`; W158 under "Validation codes".
- `CHANGELOG.md`: one entry, saying in its first lines that the file format is still 4 and listing what is experimental.
- Rebuild `docs/tutorial.html` with `scripts/build-tutorial.py`, as after any README change.
- Do not write `STABILITY.md`; that belongs to #17. Hand its spec the table of experimental items at the top of this one.

### After the steps

The usual release review (engineer, security, ontology) before any tag. Two things for the security read in particular: that no address query, step text or setting that looks like a secret reaches a log, an export or a YAML file; and that `learn_run` and the two site ops can never write without a person.

---

## Decisions to confirm

Each is the choice this spec recommends, with the alternative.

**The summary (#12)**

1. **The budget is counted in words**, split at spaces, header and footer included. Alternative: `max_tokens`, estimated at four characters a token, which matches what agents pay for but is a guess per model.
2. **A task that matches nothing says so, then gives the short summary** within the budget. Alternative: answer "no match" and nothing else, which costs the agent a second call.
3. **`ontology://summary` stays as it is.** Alternative: a resource template that takes the same two parameters.
4. **A task with no budget gets 600 words.** Alternative: no cap below the normal ceiling, which makes `task` alone much longer than people expect from "what bears on this".
5. **Matching is word by word with a stop list**, not `search`'s substring matching. Alternative: reuse `search` exactly, where "an" matches "plan" and half the space scores.
6. **An action is never shown without its blocking rules or a count of them.** Alternative: fill purely by score, which can show an action and drop the rule that blocks it.
7. **`max_words` starts at 100.** Alternative: any number, with answers that are only a header and a footer.

**Websites (#10)**

8. **The binding's `table:` names a page in the source's `pages:`.** Alternative: write the path straight into `table:` and have no `pages:` map, which reads better in a 0.3.4 copy but scatters a site's map across entity files.
9. **The site's address is `url`**, a setting the `add_source` op already writes. Alternative: `base_url`, as the issue wrote it.
10. **`account` is a plain display name.** Alternative: a link to an `Account` entity, which needs format 5.
11. **Globs: `*` is one segment, `**` is many.** Alternative: regular expressions, which few people can read aloud.
12. **Notes carry no grade, and an agent's note or page always waits for a person.** Alternative: write them straight away on a server that allows edits, as other clean patches are, which would put unreviewed quirks in front of agents with no mark.
13. **`where_is` also takes a `url`** and says which page it is. Alternative: leave it out; then patterns are only ever shown, never matched, and an agent on a page has to work out the page itself.
14. **Two accounts on one site are two sources.** Alternative: an `accounts:` list on one source with an account per page, which is more to get wrong.
15. **`notes:` is read for website sources only.** Alternative: every source kind (a note on a warehouse is as useful), which changes what `where_is` returns for spaces that already have a setting called `notes`.

**`learn_run` (#11)**

16. **Provenance is `decided.source: { kind: run, ref: "<run>#<step>" }`; the step's text is not in the YAML.** It stays with the proposal's record on the computer. Alternative: none in format 4; a `quote:` key is parked.
17. **A decision's `by` is the person the run was for**, asked for when missing. Alternative: the agent's name, which the existing rule ("never an agent") refuses and which would list an agent among the people who decide.
18. **A blocking guardrail or a change of approval needs the user's yes in the chat first** (`answers.confirmed`). Alternative: no chat question beyond whose run it was, leaving the review screen as the only gate.
19. **What a run teaches is always queued**, never written straight away. Alternative: follow the server's edit mode, as `propose_patch` does.
20. **One proposal per run, and the reviewer can leave claims out.** Alternative: all or nothing, as `propose_patch` with several ops is today; simpler to build, but one wrong claim throws away four right ones.
21. **Several runs do not raise a grade; a known fact answers `already_known`.** Alternative: add one decision per run to the definition, so its page shows how often it was seen, at the price of a proposal each time.
22. **Up to 200 steps in, only cited ones kept, 300 characters each, 20 claims.** Alternative: 50 steps, which makes the agent trim its log by hand for no saving.
23. **A claim may use a fixed list of ops** and none that changes a recipe, an owner or an area. Alternative: every `propose_patch` op, which lets a run's side observation change how revenue is counted.
24. **A new op `set_approval`** changes who approves an existing action. Alternative: leave it to `propose_change` with the whole file, which loses the per-claim review.

**The personal pack (#9)**

25. **`Person` is many rows; you are the row `me`.** Alternative: one row for the owner only, with clients as plain text on a project.
26. **`Account` forbids password, token and similar fields.** Alternative: say it in the README only.
27. **A Preference's text is `internal`, not `personal`.** Alternative: `personal`, which masks it from the agent that needs it.
28. **The README leads with copying the pack; building on it with `uses:` is the second way.** Alternative: `uses:` only, as the issue wrote it, which leaves agents unable to add a row until the person overrides each entity.
29. **Each guardrail sits on its action.** Alternative: PER-001 on `Project`, as the issue's sample has it, which blocks unrelated actions with the wrong words.
30. **Only the row `me` ships.** Alternative: example rows to replace, which an agent might act on.
31. **`Site` is a plain entity and the pack ships no website source.** Alternative: wait for Step B and ship one, which ties the pack to Step B and stops it being built alongside.
32. **A fourth action, `run_routine`**, so "needs review" is a rule and not only a field. Alternative: the issue's three actions.

**All four**

33. **Each new tool, argument and op starts its description with "[experimental]"**, as the format-freeze spec (decision 17) shows levels in 1.0. Alternative: wait for 1.0 and mark nothing, which leaves agents with no warning in between.
34. **These ship in the next 0.3.x release**, since 0.4.0 is kept for hosted and none of them needs it. Alternative: hold them for 0.4.0.
