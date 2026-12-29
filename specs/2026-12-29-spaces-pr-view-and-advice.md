# Spaces an AI can make, one view of a branch, and advice (0.4.38)

Status: asked for on 2026-12-29, built as 0.4.38 with the hosted app's matching change. File format 5 does not change.
Everything new below is experimental. Names are made up: Acme is the business, Globex and Initech are its customers.

## What went wrong

An AI was asked to set up a customer in a workspace that had an internal space and a shared base. It

1. could not make a space through MCP, so it told the person to publish an unrelated draft and then clicked through the page;
2. wrote the customer's connections and tables as rows of text in a "source audit" entity, with no source at all, and
   Lorefile said "After this: 0 warnings";
3. put call notes, contacts and approvals in the customer's space, which a customer key can read;
4. asked nothing first and recommended nothing after.

The person then read one change split over several saves, each a paragraph, on a page whose lists were indented wrongly,
through a native dropdown, with "Signing you in…" flashing now and then.

## 1. An AI can make a space

A new tool, `make_space`, beside `spaces`. A tool, not an op of `propose_patch`: an AI looks for a tool first.

```
make_space(name: "Client Globex",
           description: "Globex's data and words: orders, ads, revenue",
           builds_on: ["acme-base"], template: "", internal: false)
```

| Who asks | What happens |
| --- | --- |
| A person's own AI, when that person may make spaces (every space, Editor or Owner) and the connection isn't kept to some spaces | The space is made now. No publish, no other draft touched |
| The owner's agent token, or a connection that writes directly, with editing on | The same |
| Anybody else who may suggest | A suggestion for a person, in Needs you: Make it, or Dismiss |
| A workspace with a required review | Refused, as the page's own New space is: AI apps read a new space at once, so it is made on the server's computer |
| A reader, a customer key, a server kept to one space, a key of no person's given one space | Not offered the tool, and refused if it calls it |

**Choice:** a connection set to "suggest" still makes a space now when it is a person's own AI. An empty space changes
nothing anybody agreed on, and the person already has the button.

The answer says three things in plain words, and the exact next call:

```
{ "made": "client-globex", "builds_on": ["acme-base"],
  "who_opens_it": "Everybody who opens every space here. Nobody kept to some spaces, until they are added.",
  "internal": false,
  "customer_keys": "No customer key reads it. 1 key-making key could make one for it: shopfront-server.",
  "next": "Use space: \"client-globex\" in your next call.",
  "ask_first": [ … ] }
```

- On the page, somebody who owns every space may put the internal mark on a space too. Taking it off stays with whoever holds the
  login token.
- `internal: true` marks it internal. Only somebody who owns every space may; anybody else's space is made unmarked and says so.
- A key's name is told to somebody who owns every space only; others hear that the owner can see it.
- An id an archived space holds, or one still on somebody's list or key, is refused and says so: a new space is never
  handed to an old key quietly.

**What it builds on is asked once.** When other spaces here build on a base the caller opens and `builds_on` isn't
sent, the call is answered once with a question that names both: "say what it builds on. client-initech here builds on
acme-base … send builds_on: [\"acme-base\"] for one more customer, or builds_on: [] when it shares nothing with them". An
internal space, or one made from a template, isn't asked.

**The fixed list.** Every tool's `space` was an `enum` fixed when the connection started, so a strict client refused a
new name. It is now a plain string whose description names the spaces and says a newer one works too.

**In the hosted app**, a member kept to some spaces gets the suggestion, and the app notes the workspace's list of
spaces again after a call that made one.

## 2. Entities sit under their sub-area

```
BEFORE                             AFTER
Data                               Data
     Data Contracts                  Data Contracts
  LaunchEvent                          LaunchEvent
    ShopifyOrder (kind)                  ShopifyOrder (kind)
```

One rule: each level is one step right of the one above (area, sub-area, entity, kind of an entity), folded, filtered,
paged and at phone width. A long name wraps or is cut; it never moves left.

## 3. The whole branch as one change

```
Publish                        [All changes] [By save (4)]
All changes · 4 saves          2 sources · 11 entities · 11 tables connected
  Changes | Files
  globex_warehouse (BigQuery) …
```

- `GET /api/draft/all[?draft=<id>]`: the net result of every save still in, against main. Something made in save 1 and
  corrected in save 3 shows once, as it ends up; something added and taken out again doesn't show.
- `GET /api/draft/all/files[?draft=<id>]`: the combined diff, as a save's Files.
- A save that was taken out is left out. Private definitions, policy holds and the shared-shape warning (W197) show or
  hide as on a save's card.
- All changes is what opens; By save keeps today's cards. A branch of one save is that save, opened.
- Over both: which warnings the branch brings, in a line ("To fix: 1 entity lists where data lives as notes:
  InitechSourceAudit"), with a link to what to do about each. "After this: 1 warning" alone didn't say which.

## 4. Lists, not a paragraph

One shape, `changelist`, from one place (`src/changelist.rs`), for the chat card, Publish, History and Needs you:

```
{ "title": "Globex's ad and revenue tables",
  "line": "2 sources · 11 entities · 11 tables connected",
  "sources": [ { "name": "globex_warehouse", "kind": "BigQuery", "op": "add",
                 "tables": [ { "table": "ads_insights", "entity": "MetaAdsInsights", "op": "add" } ], "total": 8 } ],
  "sources_total": 2,
  "groups": [ { "kind": "entity", "op": "change", "words": "2 entities changed", "total": 2,
                "items": [ { "name": "Contact", "area": "Work", "says": "3 rows written" } ] } ],
  "to_fix": { "total": 3, "words": [ "2 entities have no key: AdDay, Promo" ] } }
```

```
GLOBEX · SAVED TO YOUR BRANCH
Globex's ad and revenue tables
2 sources · 11 entities · 11 tables connected
globex_warehouse (BigQuery)
  ├ ads_insights         → MetaAdsInsights
  └ 6 more
To fix · 3   2 entities have no key · 2 look like one entity
```

- `op` is `add`, `change` or `remove`; every list carries its `total`, so what isn't shown is counted.
- A definition is listed once however much of it changed. An entity drawn beside its table isn't listed a second time. A private one, or one held back, is left out as it is today.
- An answer to an AI folds long groups; the page is sent more and folds them itself.
- `show_user`: the same as a short Markdown list, for an AI app that draws no card. The instructions tell the AI to show it.
- What was written before 0.4.38 (a commit, a suggestion) has only the old sentence: the page splits it into a count and
  a folded list.

## 5. Our own space switcher

A panel under the space's name, in place of the native list. The hosted app's workspace picker looks and works the same.

```
[ Client Globex ▾ ]
┌──────────────────────────────────────┐
│ Find a space…                        │
│ ACME WORKSPACE                       │
│   acme-internal        main internal │
│   acme-base                          │
│     Client Globex ✓      2 to publish│
│     Client Initech         1 question│
│ ＋ New space                          │
└──────────────────────────────────────┘
```

Arrow keys, Home, End, Enter, Escape, typing to find; focus goes back to the button. About 12 spaces fit unscrolled;
New space is always in view. At phone width it takes the width of the screen.

## 6. Sources written as notes (W199)

An entity with no table of its own whose fields **and rows** list systems and tables is asked about at save time and
listed on the page. It takes evidence, not one word: a field named for where data lives (`connection`, `dataset`,
`system`, `destination`) that holds a data store or a table, **and** a second sign that agrees (another such field). An
entity whose *name* says it is a list of sources (`SourceSystem`) needs one field, of any name. A shipment's warehouse, a
flight's connection, a restaurant's table and a supplier who uses SAP stay quiet, and so does an entity bound to a real
table. When only one sign is there, it says nothing.

It says what to send instead, using only what the rows say:

> SourceAudit keeps where data lives as a note (BigQuery, Google Sheets), and no check, search or query reads a note:
> this space has no source. Record each system with `add_source {connection: <its name>, kind: bigquery}` … and connect
> each entity to its table with `set_source`; ask for a table's name you don't have, never make one up.

A table's name is read out of words only when it is quoted, or dotted or underscored after a word that says table ("our 3
stores, from orders to returns" names none), and a person is asked before it is connected. The note is over once every
system and every table in it is recorded. A dataset, a folder or an app that is still only in the note is named before
anybody is asked to take the note out.

A description that names a table is asked about too, when a word before the name says so ("from `globex_dw.orders`"). A
list of an app's events in brackets (`invoice.paid`) is no table.

## 7. Which space something belongs in

Worked out from the spaces the caller may open, never from another. **Wrong advice is worse than none**, so whose each
space is comes first. **It is said, or asked, never guessed** (two reviews found one customer's notes offered to another
customer's space, taken for the business's own by a word in its description, then by one in its name, which that
customer's own people may change):

| A space is | when |
| --- | --- |
| the business's own | it is marked internal (told to the workspace's owner alone), or its `purpose` is the ready answer "Our own business, for our team only" |
| a customer's | its `purpose` or `readers` is a ready answer that says so, or a customer key reads it (told to the owner alone) |
| not known | nobody said, or two signs disagree |

No word in an id, a name or a description decides it. An answer is a sign only when the owner, or somebody who edits the
space, gave it. A space others build on is read by all of them, so it is never the business's own.

**Into the business's own space**, from a customer's: an entity with no table behind it that is about working with the
customer (contacts, emails, messages, call notes, approvals, onboarding, roadblocks, renewals), or one the business's own
space has already.

| Known to be the business's own | What the step says |
| --- | --- |
| one space, or one of several that keeps such notes already | "Move CallNote to acme-internal", asked, with the exact `move` |
| several | which of them, by name, and no place filled in |
| none | which space keeps them, and no name at all |

It is asked when the space is known to be a customer's, or when its id says `client` or `customer` and it builds on a base,
or one of the spaces is known to be the business's own. That word is good for a question, never for an answer, and a
department ("customer-care") on its own hears nothing.

**The entity is there already.** A move never puts rows into it, and nothing here compares two rows to say whether they are
the same thing: two people may both be `sarah`, two projects both `website`. The step says "acme-internal has Contact
already. Shall I add these there?" and its call only reads that entity. After a yes the AI adds the rows as an ordinary
save, told in fixed words: read that entity, its keys and what its rows name, first; use keys nobody uses there and never
write over a row; when a row names something whose key means another thing there, add that thing under a key of its own
(`globex-website`) and point the row at it; then say what stays here, and take the rows it added out of this space: taken
out of use is not enough, since whoever reads this space still reads its rows.

**The entity isn't there, and names one that both spaces have as their own** (CallNote names Project): the step asks whether
they are the same ones, and offers no button; if they are not, this space's own go there first under keys nobody uses, the
rows here are pointed at those keys, and then it moves. The move itself is never refused for it and no row is read. Its
preview, its answer, the card and Publish say "CallNote names Project, and acme-internal has a Project of its own: these
rows will name the ones there", by the entities' names alone, and only to somebody who may see that entity and the field
that names it.

**Into a customer's space: never.** No step offers to put something where a customer reads it. An entity's table that carries
a word only another customer's space has (`globex_orders` in `client-initech`) is asked about, with no place offered, and only
in a space known to be a customer's. In the business's own space, or one marked internal, nothing is said: its tables about a
customer are its own (what the team's hours on them cost).

**A move of an entity whose name the new home has** is refused, by anybody: rename one, merge the spaces and choose, or add
the rows there as a normal save, each under a key nobody uses there. The refusal names no row, key or value. When main gets
an entity of the same name at the new home after the move, Update my branch and Publish hold until the move is undone. Undo
is worked out in every space before anything is written: everything goes back, or nothing does. A thing moved twice before
Publish goes to `main` in its last home alone. What stays behind for a link keeps its fields and no row. Nothing moves
without a person's yes, and nothing is lost unsaid. Which space is *marked* internal is told only to the workspace's owner;
an Editor gets the question without it.

## 8. Ask first, then keep recommending

**Five questions** for a space with next to nothing in it, each with ready answers: what it is for, who will read it, which
systems hold the data, which three questions it must answer, what must stay internal. In `make_space`'s answer, in
`summary` while the space is near empty, and on the page after New space. `propose_patch` op `setup_answers` keeps them,
alone or among other ops. A space marked internal and a shared base are asked nothing, and Not now on the questions stops them in every answer and
on the page.

**Whose word counts.** An answer by the owner, or by somebody who edits the space, counts for everybody; one by somebody
who may only suggest is shown with their name and counts for them and their AI. The same holds for Not now. Nobody's words
are put inside another person's step: it says who answered and when, and where to read it. "What must stay with your
team" is shown to whoever opens every space, and to who wrote it. Only a ready answer (also with something beside it: "One
customer's data and numbers: Globex"), or a whole "no", "none", "nothing" or "not sure", is acted on; other words are kept
and shown. When neither `purpose` nor `readers` holds a ready answer, `setup_answers` says so and gives the words to send.

**At most three next steps** after each save, in `needs_you` (which counts the rest, `next_steps_more`), and on Home: each with `why`, `ask` (the question for the
person, if there is one) and `call` (what to send). Ranked: what leaks or misleads first, then what stops an answer, then
tidying.

| Step | When |
| --- | --- |
| `belongs_elsewhere`, `customer_elsewhere` | item 7: our notes in a customer's space, one customer's table in another's |
| `mark_internal` | a space is said to be the business's own and isn't marked (the owner only) |
| `keep_inside` | they said what must stay with the team, and the business's own space says nothing of this customer |
| `ask_first` | nobody said what a new space is for |
| `notes_as_sources`, `leftover_audit` | item 6; the note is still there once the sources are |
| `connect_tables` | a source whose description names tables no entity reads (the exact ops come back), a source nothing reads, or entities with no table |
| `no_key` | an entity with no key, or with only the stand-in key Lorefile wrote |
| `maybe_one` | two entities that are probably one |
| `shared_shape` | the base has a shape a new table fits and nothing links them |
| `rows_of_another` | one customer's notes made an entity of their own (`GlobexNote`) where the space keeps such things as rows already (`CallNote`) |
| `typed_results` | results typed in as rows that belong to another MCP |
| `name_repeated` | the customer's name starts every entity in that customer's own space |
| `questions` | tables are connected and no number is defined, though they said what the space must answer |

The first step is also said in words in the save's own `note`, which an AI that skips `next_steps` still reads.

A step about many of the same writes four calls out and names the rest, so it never pushes what a save found out of its
answer.

`not_now` (the op, and the page's Not now) sets a step aside in that space until it is brought back; a step about more
than it can name is set aside whole. A person has a bounded number of them, and of `make_space` suggestions waiting.

A blank in a call (`<the connection you use>`) is refused by every op that takes words, keys or names when it is sent as
it is. A server that takes no edits keeps no answer, and leaves no suggestion nobody could accept.

**Where it is kept.** `.lorefile/workspace-advice.json` at the workspace's top: the answers, and what was set aside, by space. Not in
the ontology's files (format 5 is frozen), and not in `spaces.json`, which an older Lorefile would refuse to read.
`.lorefile/` already travels with a bucket.

This is Lorefile's own logic: checks, ranks and words. No model, no other MCP, no warehouse, no credential.

## 9. "Signing you in…" (the hosted app)

The app's cookie holds Google's one-hour token and ran out after 55 minutes with nothing renewing it. The page now gets a
session of the app's own, made by the server after it checks Google's token, renewed while it is used, and checked
against the person's sign-out and membership on each request. The trade-off is written in the app's own note.

## Page routes

| Route | Answer |
| --- | --- |
| `GET /api/draft/all`, `GET /api/draft/all/files` | item 3 |
| `GET /api/next-steps` | `{may_answer, new, questions, answered, steps, more, set_aside}` |
| `POST /api/next-steps/answers` `{answers: {id: text}}` | the same, after |
| `POST /api/next-steps/not-now` `{id, back?}` | the same, after |

A step is `{id, kind, title, why, ask?, call, do: {label, go}}`: `go` is a place on the page (`#…`); a move is
`do: {label, post: {path, body}}` and the page asks once more before it sends it.

## What trying it showed

Fresh agents, a small and a middle-sized model, were given only the connection and one plain message ("Set up our customer
Globex. Their data is in BigQuery and two sheets. Here are my call notes: …"), then answered as a person would. What they
stumbled on was changed here, never in the message.

| What an agent did | What Lorefile does now |
| --- | --- |
| Named a source with a hyphen | Takes it, written with underscores |
| Sent a Google Sheet as `csv` | Names `google_sheets`, and says so |
| Wrote tables into a source's description | Gives back the calls that connect them |
| Sent the setup answers among other ops | Takes them there |
| Made a customer's space that builds on nothing, beside others on a shared base | Asks once what it builds on |
| Proposed a second internal space | The question about what stays internal names the one there is |
| Made `UmbrellaClinicsNote`, a new entity, for one customer's notes | `rows_of_another`: add rows to `CallNote` |
| Sent the whole save again to correct one part, and was refused | The whole takes the first one's place; when it leaves something out it is asked first (`whole: true`) |
| Asked the same question twice after a correction | The later one takes the earlier one's place |
| Put entities in an area the space doesn't list | Lists the area with them |
| Read the save's `note` and skipped `next_steps` | The note says the first step |
| Sent a key of two fields as a list, which was dropped, then as two `key: true`, which was refused | Takes both, on `add_type` as on `set_key` |
| Made an entity the base already has, and was only told "already exists" | Says it comes from the base, and to add its own table as a kind of it |
| Hid two fields (`set_private`) with the rest of its work, then could no longer read the branch it was writing | Refused with what does keep values out (`sensitivity: personal`); hiding on purpose is sent alone and says what follows |
| Kept the contacts out of the customer's space, and wrote them nowhere | `keep_inside`: rows to fill in the internal space |
| Asked "are Google's ads and Meta's one?" about two kinds of one shared shape | Not asked when each reads a table of its own |
| Wrote contacts' names into the new space's description | `make_space` says who reads a description |
| Did the first next step and stopped, asking for ids and column names nobody had | The note names every step that waits for nobody, and says a key or a column can come later |
| Connected its own table to an entity of the base, and was refused with words about previews | Says the base's entity is shared, and to add a kind of it and connect that |

The last round was three runs of the small model, two customers. Each made the space on `acme-base`, asked its questions
once with ready answers, added both systems as sources, put the contacts and the call notes in `acme-internal`, and made up
no table and no column. One also connected all four tables; the other two left the tables for when the columns are known.

## Not in this release

Nothing of the nine is left out. An AI still can't archive, delete or rename a space, or change who opens one.
