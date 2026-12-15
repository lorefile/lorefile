# Spec: What AIs read, and "This answer is wrong"

Written 2026-12-16 for Vinay to decide on. **Status: Decided 2026-12-16 by Vinay: every recommended answer accepted ("accept all"). Not built; ships in 0.4.22 (the flags) and 0.4.23 (the usage counts).**

**Base:** `main` at `8a27a08` (0.4.20: My branch and chat cards).

**Covers** items 11 (learning from usage) and 13 (a "This answer is wrong" flag) of the next-release list.

**Builds on:** [2026-12-15-chat-cards.md](2026-12-15-chat-cards.md) (a card's button only opens a Lorefile page), [2026-12-15-my-branch.md](2026-12-15-my-branch.md) (a person's AI is known as that person's), [#74 events for a host](2026-12-07-issue-74-events-for-a-host.md), [#110 the bucket](2026-12-10-issue-110-bucket.md) and [#77 review dates](2026-12-07-issue-77-review-dates.md).

**In one line:** Lorefile counts which definitions AIs ask for, shows "read 14 times this week" on each, and asks "still needed?" about the ones no AI reads. A person who gets a wrong answer presses "This is wrong", writes one line, and the definitions behind that answer land in Needs you.

**Standing rules, unchanged:**
- Lorefile keeps the ontology. It never executes, never holds credentials, never fetches a client's rows.
- People decide. A count, a flag or an AI never accepts, publishes or changes a definition.
- Format 5 is frozen. **Neither item adds a key to the YAML files.** Both keep their notes beside the history, in `.lorefile/`, the way suggestions and "last used" times are kept today.

---

## The idea in one picture

```
TODAY                                          AFTER

ChatGPT asks describe(Partner) 14 times.       Partner's page: "AIs read this 14 times this week · last today"
Nobody knows.                                  PartnershipIssue's page: "No AI has read this in 30 days"
                                               Needs you: "4 definitions no AI has read in 30 days · still needed?"

ChatGPT says "Globex sends data daily."        The card under the answer has [ This is wrong ↗ ].
It is weekly. Priya tells ChatGPT so.          Priya presses it, writes "Globex sends weekly, not daily", Send.
The chat ends. The definition stays wrong.     Needs you: "Answer flagged as wrong · Partner · Priya Shah · today"
The next person gets the same wrong answer.    Sam (the owner) fixes Partner, or records why it is right.
```

---

## My review, before the design

I read the code first. Five things in the items as written would go wrong, and the design below changes them.

1. **`summary` must not count as a read of each definition.** `summary` names every definition in the space (or in one area), and most AIs call it first in every chat. If each name it returns counted, every definition would be "read today" for ever, and "no AI has read this" would never fire. The same goes for `search`, which returns up to 15 hits whether or not the AI uses them. So the design counts two different things: **asked for by name** (a read) and **shown in a list** (not a read).

2. **"Not read" does not mean "wrong".** The item says to ask "still right?". A definition no AI asks for is more likely unused than wrong. Asking a person to re-check 30 unused definitions is work with no pay-off. The honest question is **"still needed?"**, asked once for the whole group. Whether a definition is still *right* is what review dates (`review_by`, W166) and item 13's flags are for.

3. **Needs you is already too full.** Vinay's space has 50 open items of which 14 are real (item 2 of this release fixes that). One Needs you item per unread definition would undo that fix on day 30. The design adds **one line for the whole group**, and only when the space is in real use.

4. **The log can't be an event stream on hosted.** `src/events.rs` tells a host what happened through a callback. The hosted app registers none today, and one event per read would mean one Firestore write per MCP call. Counting inside Lorefile, in memory, and writing a small file now and then is far cheaper.

5. **A flag can't be a decision in the YAML.** That was my first idea: an open decision on the definition already shows in Needs you. It fails three ways. A person who may only read can't save one. A member's save goes to their own branch (0.4.20), so the owner would not see the flag until the member publishes it. And one wrong answer usually used several definitions, while a decision sits on one. A flag is a note waiting for a person, like a suggestion, so it is kept the way suggestions are kept.

**A simpler version, if the release is tight:** build Part 2 (flags) alone. It needs no storage design on hosted beyond one more folder, costs nothing per MCP call, and closes the loop a person feels at once. Part 1's counts can follow one release later; nothing in Part 2 depends on them.

---

# Part 1 · What AIs read (item 11)

## Before and after

Sam runs the space `acme`. It has an entity `Partner` that ChatGPT and Claude ask about every day, and an entity `PartnerScorecard` that someone modelled in October and no AI has asked for since.

**Before.** Both look the same on the page. Sam has no way to see which definitions carry the work and which are dead weight. When he tidies up, he guesses.

**After.**

```
Entities › Partner                                            ⋯
A company that sends Acme data.
accepted by Sam Lee · 2 Dec          AIs read this 14 times this week · last today      ← new line
──────────────────────────────────────────────────────────────────────
About | Fields | Links | Data | Graph | YAML
```

```
Entities › PartnerScorecard                                   ⋯
A monthly score for each partner.
accepted by Sam Lee · 20 Oct         No AI has read this in 30 days                     ← new line
```

```
Needs you (9)
  …
  4 definitions no AI has read in 30 days · still needed?                    [ Look ]   ← one line, new
```

```
Still needed?                                                              (the sheet behind "Look")
AIs connected to acme asked for 212 definitions by name in the last 30 days. Not these:

  PartnerScorecard      entity      last read 4 Nov     [ Keep ]   [ Open ]
  scorecard_grade       metric      never               [ Keep ]   [ Open ]
  PS-001                guardrail   never               [ Keep ]   [ Open ]
  "tiering"             word        last read 9 Nov     [ Keep ]   [ Open ]

Keep: stop asking about this one for 90 days. Nothing in the definition changes.
Open: go to it, to fix its description, or to delete it the usual way.
```

## What is true today

Checked on `main` at `8a27a08`:

| Question | Today |
|---|---|
| Does Lorefile record what an AI reads? | No. A read leaves no trace. `.lorefile/activity.jsonl` (`proposals::log`, `src/proposals.rs`) gets a line for saves and reviews only. |
| What does a host hear? | `events::emit` (`src/events.rs`) collects typed events during a call and tells the host's callback after the answer is sent. There are events for proposals, saves, token use and checks (`events::check`, emitted at the end of `mcp::Server::call_tool_plain`). None for a read. The hosted app sets no callback (`lore.rs`, `options()`). |
| Where would a read be seen? | Every tool call passes through `Server::call_tool_plain` (`src/mcp.rs`). By its last lines the answer has been through the private guard (`Self::scrubbed`), so it holds only what this caller may see. That is the one place to count. |
| What do the read tools return? | `describe(name)`: one definition. `where_is(type)`: one entity and its source. `constraints_for(name)`: one action or entity and its rules. `validate` / `check`: one action and the rules that ran. `search`: up to 15 hits. `list`: a page of rows. `summary`: the whole space or one area. |
| Is anything kept beside the history today, changed often? | Yes: `.lorefile/tokens-used.json` (`src/tokens.rs`): each token's last use, kept in memory and written at most every 300 seconds (`USE_SAVE_EVERY`). And `team-seen.json`. The bucket carries both (`SEEN`, `src/bucket/current.rs`) and lines two servers' copies up with `line_up` / `both`, where the later time wins. "A save of them never stands in another one's way." |
| What is `.lorefile/`? | Lorefile's own folder in a space: git-ignored, never pushed by Share. Tokens, the activity log, suggestions' cards. |
| Does anything say "look at this again"? | Review dates (preview `review-by`, `src/review_dates.rs`, W166): a date a person set. And grades (`src/trust.rs`): a grade stops counting when the definition changes. Neither knows about use. |
| Where does Needs you come from? | `needs::of` (`src/needs.rs`): one function for the page and for MCP's `needs_you` and `summary`. What only the page's caller knows comes in through `needs::Around`. |
| Does search rank by anything learned? | No. `Ontology::search` scores the words only. |

## The design

### 1.1 What counts

| The AI calls | Counted as | For which definitions |
|---|---|---|
| `describe(name)` | **read** | that definition |
| `where_is(type)` | **read** | that entity, and the source it names |
| `constraints_for(name)` | **read** | that action or entity; each rule returned is **shown** |
| `validate`, `check` | **read** | the action, and each rule that ran |
| `neighbors`, `path` | **shown** | the entities returned |
| `search`, `list` | **shown** | each hit returned |
| `summary` | counted once, for the space (or the area asked for) | no single definition |
| `query`, `tables`, `instances`, `match_file`, every save | not counted | |

- **read** = the AI asked for this definition by name. This is what "read 14 times this week" shows and what "no AI has read this" looks at.
- **shown** = it came back in a list. Kept as a second number and shown small ("shown in search 40 times"). It never stops the "still needed?" question, and nothing else uses it.
- Only answers that are not errors count. A refused name counts nothing.
- Only MCP calls from a connected AI count. The page's own requests, its "Call it from here" box, the command line and the library's direct calls do not.

### 1.2 What is kept, and what never is

One small file, `.lorefile/usage.json`:

```json
{
  "v": 1,
  "counting": true,
  "since": "2026-12-16",
  "space": { "last": "2026-12-16", "days": { "2026-12-16": 31 } },
  "read": {
    "entity:Partner":           { "last": "2026-12-16", "total": 96, "days": { "2026-12-16": 5, "2026-12-15": 9 }, "shown": 40 },
    "metric:weekly_impressions": { "last": "2026-12-14", "total": 12, "days": { "2026-12-14": 2 } }
  },
  "keep": { "entity:PartnerScorecard": "2027-03-16" }
}
```

**Kept:** a definition's kind and name, a count per day, the last day, a running total.

**Never kept:**
- rows, or any value from a row;
- the words of a `search`, or any other argument an AI sent (they come from the user's question);
- who asked: no person, no AI app, no token, no address;
- the time of day.

**Private definitions are never counted**, by name or otherwise. A caller who can't see one gets a refusal, which counts nothing. A caller who can see one is the owner's own AI, and the count would put the private name into a file the bucket carries. The definition's page says "Private: reads are not counted."

**Definitions that exist only on a person's branch are not counted** until they are published. `Server::marked` already knows which names those are (`mine.marks`).

**Daily counts are kept 35 days.** Older days are dropped when the file is written; `last` and `total` stay. That is enough for "this week", "last 30 days" and "last read 4 Nov". The file for Vinay's space (11 entities) would be under 5 KB. A space of 2,000 definitions, all read, stays under 1 MB.

### 1.3 Where it lives

`.lorefile/usage.json`, beside `tokens-used.json`. Not in git: a commit per read would bury the real history, and counts are not the ontology. Not pushed by Share. Not in the one-file export.

**On a server (`lorefile serve`, and an app's `Host`):** counts are added up in memory, per space, and written:
- with every save the server makes anyway (no extra write);
- when the space closes on that server;
- otherwise at most once every 10 minutes, and only if something was read.

**With a bucket:** `usage.json` joins the files the bucket carries beside the history (`SEEN` in `src/bucket/current.rs`), with one new rule. Today two servers' copies are lined up by "the later value wins", which is right for times and wrong for counts. Counts need adding: `new = theirs + (ours − base)`. That is one new function beside `both`, used for this file only. `last` and `keep` stay "later wins".

**Cost on hosted.** No bucket write per MCP call. A space read all day by one instance writes at most 6 times an hour. At Google's list price for writes (about half a cent per thousand; to check against the real bucket) that is a few cents a month for a space that is never idle, and nothing for an idle one.

**What can be lost.** A Vercel instance that is frozen or killed loses the counts it had not written: at most 10 minutes of reads. The page says "about" nowhere, but the README will: counts are a guide, not an audit log.

**Over stdio (`lorefile mcp`):** not counted in the first release. Several stdio processes can run on one folder, and a working copy of a bucket must not be written by them at all (`bucket::refuse_elsewhere`).

### 1.4 The off switch

- **Per space:** Settings gains one row, "Count what AIs read: On · Off", with the sentence "Names of definitions and a count per day. Never rows, never the question, never who asked." Off sets `"counting": false` and deletes the counts. It is a person's click on the page, allowed to whoever may edit the space.
- **Per server:** `lorefile serve --no-usage`, and `ServeOptions::usage(false)` for an app (experimental). Nothing is counted or written, and the page shows no usage lines.
- **Default: on.** The file never leaves the space's own storage, and it holds nothing a person with access to the space can't already see.

### 1.5 What the page shows

- **On a definition** (entity, metric, guardrail, action, word, source, function, link): one line beside the grade line.
  - "AIs read this 14 times this week · last today"
  - "AIs read this twice in the last 30 days · last 2 Dec"
  - "No AI has read this in 30 days" (or "No AI has read this yet", for one made after counting began)
  - nothing at all while counting is off, or in its first 7 days ("Counting since 16 Dec" in Settings only).
- **In a list** (Entities, Logic, Guardrails…): a "Read" column with the 30-day number, sortable, so "least read first" is one click. This fits item 1 of the release (every Build page a list with detail).
- **In Needs you:** one group, `kind: "unread"`, "4 definitions no AI has read in 30 days · still needed?". It appears only when all of these hold:
  - counting has been on for 30 days or more;
  - AIs read at least 20 definitions by name in those 30 days (a space nobody uses yet has nothing to learn from);
  - the definition is older than 30 days, is not private, and has no "Keep" still running.
  - It counts as **1** in the Needs you total, however many definitions it lists, like "Your branch" does.
- **Keep** writes the definition's name and a date 90 days out into `usage.json` (`keep`). It changes no YAML and no grade. Deleting a definition stays the page's ordinary delete, a person's edit with its checks.

### 1.6 What AIs hear

- `needs_you` (and the Needs you card) gains the same group and count as the page, since both read `needs::of`. An AI asked "what should I tidy up?" can name the four.
- `describe` does **not** gain the counts. An answer that changes with every call would break "ask twice, get the same", and an AI has no use for its own read count.
- **Search is not ranked by counts** (decision 8).

### 1.7 Lorefile's rules, kept

| Rule | How |
|---|---|
| Keeper, not executor | Counting reads Lorefile's own answers. Nothing is fetched or run. |
| People decide | A count changes nothing. "Keep" and delete are a person's clicks. No W-code is added: `validate` must give the same answer from the same files, and counts are not in the files. |
| Format 5 frozen | No key in any YAML file. One file in `.lorefile/`. |
| Private stays private | Counted from the answer after the private guard; private names never written. |
| Fix it in Lorefile | Nothing depends on an AI behaving: the server counts its own answers. |

---

# Part 2 · "This answer is wrong" (item 13)

## Before and after

Priya Shah asks her ChatGPT, connected to `acme`: "How often does Globex send us data?" ChatGPT calls `describe(Partner)` and `describe(globex_weekly)` and answers "daily". It is weekly: the source's description says "refreshed every day", which was written about the file check, not the delivery.

**Before.** Priya tells ChatGPT it is wrong. ChatGPT apologises. If she thinks to ask, it may send a suggestion. More often the chat ends, the description stays, and Sam's Claude gives the same wrong answer on Thursday.

**After.** Under the answer, the card of the last call has a second button:

```
┌──────────────────────────────────────────────────────────────┐
│ LOREFILE · acme                                              │
│ globex_weekly · source                                       │
│ Globex's impressions file. Refreshed every day.              │
│ status proposed · owner Sam Lee                              │
│                                                              │
│ [ Open globex_weekly in Lorefile ↗ ]   [ This is wrong ↗ ]   │
└──────────────────────────────────────────────────────────────┘
```

It opens Lorefile's page, signed in as Priya, on one small sheet:

```
This answer is wrong
What did your AI get wrong? One or two sentences, in your own words.
┌──────────────────────────────────────────────────────────────┐
│ It said Globex sends data daily. Globex sends it weekly,     │
│ on Mondays.                                                  │
└──────────────────────────────────────────────────────────────┘
Which definitions did the answer use?
  [x] globex_weekly   source   · owner Sam Lee
  [ ] Partner         entity   · owner Sam Lee          + Add another…

Sam Lee will see this in Needs you. Lorefile keeps your note and these names.
It never sees or keeps the chat.
                                              [ Cancel ]   [ Send ]
```

Sam's Needs you:

```
Needs you (10)
  Answers flagged as wrong (1)
    "It said Globex sends data daily. Globex sends it weekly, on Mondays."
    on globex_weekly · Priya Shah · today                                    [ Look ]
```

```
Flag f-20261216-1                                                  (the sheet behind "Look")
Priya Shah, 16 Dec: "It said Globex sends data daily. Globex sends it weekly, on Mondays."

  globex_weekly   source   not changed since the flag        [ Open ]

[ It's fixed ]   [ It's right as it is… ]   [ Not about a definition… ]
```

Sam opens `globex_weekly`, changes the description to "Sent every Monday. The file check runs daily.", publishes. The sheet now says "globex_weekly · changed since the flag, by Sam Lee today", and **It's fixed** closes it. Priya's flag shows "Fixed by Sam Lee, 16 Dec" under Needs you › Recently closed.

Had the definition been right (Globex changed to daily last week and Priya did not know), Sam presses **It's right as it is…**, writes "Globex moved to daily delivery on 9 Dec.", and that sentence is saved as a decision on `globex_weekly`, by Sam. The next AI that reads the source reads the decision too.

## What is true today

| Question | Today |
|---|---|
| Can a person say an answer was wrong? | Only by editing the definition, or by asking their AI to send a suggestion. Nothing records "this was wrong" by itself. |
| What can a card's button do? | Open a Lorefile page, nothing else (chat cards, decision 4). `card.html` calls no tool. Links are built only from the server's own page address (`link_base`): `?review=<id>`, `?publish=<save>`, `#entities/<name>` (`Server::open_link`, `src/mcp.rs`). At most two buttons. |
| Which cards are there? | Save, entity (`describe`), health (`summary`, already two buttons), Needs you (`src/card.rs`). ChatGPT draws one card per answer: the last tool's. |
| Does Lorefile know which chat or which answer a call belongs to? | No. MCP does not say. On hosted, MCP runs without sessions (`mcp_sessions(false)`, `lore.rs`), so two calls of one chat may reach two servers. |
| Where do notes that wait for a person live? | A suggestion is a small file, `.lorefile/proposals/<id>.json`, with its branch. A review asked of someone is `.lorefile/draft-reviews/`. The bucket carries both folders (`CARDS`, `src/bucket/current.rs`). Setting one aside touches only `.lorefile/` (`/api/proposals/dismiss`). |
| How does Lorefile know a definition changed? | `trust::fingerprint` (`src/trust.rs`): a short print of a definition as compiled. A grade keeps it as `of:` and stops counting when it no longer matches. |
| How is "why" recorded on a definition? | A decision (`schema::Decision`): `by`, `at`, `statement`, optional `source`, and `extra:` for plain values no check reads. |
| Who is the person on the page? | Their sign-in: typed name locally, the app's member on hosted (`identify`, #113). |

## The design

### 2.1 How the flag knows which answer and which definitions

**It does not know the answer, and does not need to.** Lorefile never sees the AI's answer, only the tool calls before it. What Lorefile can fix is a definition. So a flag is "a person says an answer built on these definitions was wrong, and here is what was wrong", and the two parts come from the two places that know them:

- **What was wrong** comes from the person: one note, typed on Lorefile's page. The person saw the answer; Lorefile did not.
- **Which definitions** come in the link that opened the page, and the person confirms them.

The link is a new address on the page, built like `?review=` and `?publish=`:

```
https://lorefile.example/s/acme/?flag=source:globex_weekly,entity:Partner
```

Three things write that link:

1. **The entity card's second button.** It names the one definition the card drew. This is the only card change: `describe`'s card goes from one button to two. The health card already has two, and the save and Needs you cards are not answers about a definition.
2. **The text answer.** `describe`, `where_is`, `constraints_for` and `validate` gain `flag_at`, beside `open_at`: the link for that one definition. The server's instructions to AIs gain one sentence: "When the person says an answer was wrong, give them the `flag_at` link. If the answer used several definitions, join their names with commas in one link." So an AI that used three definitions hands over one link with three names, and a client that draws no card still gets a link.
3. **The page itself.** Every definition's ⋯ menu gains "An AI got this wrong…", which opens the same sheet with that definition ticked.

The sheet lists the names from the link, ticked, and offers "Add another…" (the page's ordinary Find). Names the signed-in person can't see are dropped without a word, so a link can't be used to test whether a private name exists.

A link carries names only: no token, no chat id, no text. A link somebody made up does no harm: it opens a sheet, and nothing is kept until a signed-in person presses Send.

**Why not a tool the AI calls to file the flag?** It is decision 10's option B. It would be one click fewer. But it would let any connected AI fill Needs you by itself, and the note would be the AI's version of what the person said, written by the same AI that got it wrong. The brief says a person flags. The link keeps it that way.

**Why not remember each connection's last reads on the server?** Option C. It would tick the right boxes without the AI's help. But it means keeping who read what and when, which Part 1 refuses to keep, and on hosted the next request may reach a server that remembers nothing.

### 2.2 What a flag is

One small file, `.lorefile/flags/f-20261216-1.json`:

```json
{
  "id": "f-20261216-1",
  "by": "Priya Shah",
  "at": "2026-12-16T10:04:00Z",
  "note": "It said Globex sends data daily. Globex sends it weekly, on Mondays.",
  "about": [ { "kind": "source", "name": "globex_weekly", "of": "3f9a1c2e70b4" } ],
  "state": "open"
}
```

- `by` is the page's signed-in person, never typed into the sheet.
- `note`: the person's own words, at most 500 characters, plain text. It is drawn as quoted text everywhere, never as a heading or a button, as cards already do with anything a person or an AI wrote.
- `of` is the definition's fingerprint when flagged (`trust::fingerprint`), so the sheet can say "changed since the flag".
- `state`: `open`, then one of `fixed`, `right`, `aside`, with `closed_by`, `closed_at` and `why`.

**Kept:** the note, the names, the prints, who and when. **Never kept:** the answer, the question, the chat, the AI app, rows.

It is not in git and not in the YAML, for the reasons in "My review" point 5. It is carried by the bucket as suggestions' cards are: `flags` joins `CARDS`. It gets a line in the activity log, and an event for a host (2.6).

**A flag about a private definition** is kept as any other, since `.lorefile/` is not pushed by Share. People and AIs who may not see private definitions see the flag without that name ("a private definition"), through the same `Masker` events use, or not at all when every name in it is private.

### 2.3 Who may flag

Anyone signed in to the page, including someone who may only read, and on a server started without `--allow-edit`. A flag edits nothing. A person may have at most 20 open flags in a space; the 21st is refused with "close or wait for one of your 20 open flags first". A second flag by the same person on the same definitions while the first is open adds its note to the first.

### 2.4 In Needs you

A new group, `kind: "flags"`, "Answers flagged as wrong", placed after "Your branch" and before "Open questions". One row per open flag: the note (two lines at most), what it is on, who, when. `needs::Around` gains the open flags, as it carries waiting suggestions today.

Everyone who may edit sees every open flag. A flag on something you own (the definition's `owner`, or its area's owner or reviewer) is listed first and marked "yours".

### 2.5 Closing a flag

Three ways, each a person's click on the page, each asking who they are as every decision on the page does:

| Button | What it does | What is written |
|---|---|---|
| **It's fixed** | Closes the flag. Offered in bold once a flagged definition has changed on `main` since the flag ("changed since the flag, by Sam Lee today"). Allowed before that too, with a "nothing changed yet. Close anyway?" line. | The flag's `state: fixed`. No YAML. |
| **It's right as it is…** | Asks for one sentence of why. Saves it as a decision on the flagged definition: `by` the person closing, `at` today, `statement` their sentence, `extra: { answers_flag: f-20261216-1 }`. With two definitions ticked, the person picks which one the sentence belongs on. | An ordinary page edit: it goes to that person's branch and is published as any edit is. The flag closes when the decision reaches `main`; until then it reads "answered, not yet published". |
| **Not about a definition…** | Asks for a why ("The AI misread a correct definition", "The warehouse rows were wrong"). | The flag's `state: aside` and the why. No YAML. |

The decision in the second row uses only keys format 5 already has. `extra:` on a decision holds plain values no check reads, which is what `answers_flag` is. This is the "encoded in existing keys" way, as "Not a person" lives in `people.yaml`. No preview switch is needed.

A deleted definition closes its part of a flag by itself; a flag with nothing left to point at closes as fixed.

The person who flagged sees the outcome: Needs you › Recently closed lists "your flag on globex_weekly: fixed by Sam Lee, 16 Dec" for 14 days.

### 2.6 What AIs and hosts hear

- **`describe`** of a definition with an open flag gains `flagged`: "A person flagged an answer that used this as wrong on 16 Dec. It is not settled. Say so when you use it." It carries the date and the count, never the note. This is what stops Thursday's wrong answer before Sam has acted.
- **`needs_you`** lists the group as the page does, notes included, for callers who could see them on the page. A person's own AI asked "fix what's flagged" can then send the fix to their branch, with a new optional argument on the save, `answers_flag: "f-20261216-1"`. That only makes the flag's sheet say "a save by ChatGPT for Sam Lee, not yet published, says it answers this". Closing stays a person's click.
- **Events** (#74): `Event::AnswerFlagged { space, id, by, about, at }` and `Event::FlagClosed { space, id, by, state, at }`, names masked as every event's are. Item 15 (tell owners by email) can send its mail from the first.
- **No new MCP tool.** `stability/mcp.txt` gains keys (`flag_at`, `flagged`, `answers_flag`), loses none.

### 2.7 The hosted app

Nothing must change in lorefile-app for flags to work: the sheet is Lorefile's page, the sign-in is the app's (`identify`), the link goes to the app's address like every other card link, and the files ride the bucket. Read-only, I found one thing to check in the build: after sign-in the app must return to a `?flag=` address as it does for `?review=`.

### 2.8 Lorefile's rules, kept

| Rule | How |
|---|---|
| Keeper, not executor | A flag is a note. Nothing runs. |
| People decide | A person files it, on the page. A person closes it. An AI can say its save answers a flag; that closes nothing. A flag never lowers a grade or changes a verdict: `flagged` is words in `describe`, not a check. |
| Lorefile never stores the chat | It stores the person's note and definition names. It has no chat id and never asks for the answer's text. |
| Format 5 frozen | Flags live in `.lorefile/flags/`. The one YAML write is a decision with an `extra:` value, both existing keys. |
| A card can't make anything happen | The new button opens a page, like the first. `card.html` still calls no tool. |

---

## Decisions for Vinay

| # | Question | Options | Recommended |
|---|---|---|---|
| 1 | What counts as "an AI read this"? | **A. Asked for by name (`describe`, `where_is`, `constraints_for`, `validate`). `search` and `list` hits are "shown", a second small number. `summary` counts for the space only.** B. Everything any answer returns, as the item was written. | **A.** With B every definition is read every day, and nothing is ever stale. |
| 2 | Where do the counts live? | **A. One file beside the history, `.lorefile/usage.json`, carried by the bucket like `tokens-used.json`.** B. In the space's git. C. In the app's Firestore, from events. | **A.** B buries the real history under count commits. C leaves local Lorefile with nothing and costs a database write per call. |
| 3 | What is kept? | **A. Definition names, a count per day for 35 days, the last day and a total. No person, no AI app, no search words, no time of day.** B. Also which AI app. C. Also the words of searches that found nothing. | **A.** C is the most useful thing left out (it shows what people ask for that the space lacks), but search words come from the user's question. Worth its own decision later, off by default. |
| 4 | Private definitions, and ones only on a person's branch? | **A. Never counted.** B. Counted in a second file that stays on the computer. | **A.** Simplest, and no private name is written anywhere new. |
| 5 | On or off, and for which servers? | **A. On by default, for `lorefile serve` and an app's Host. Off per space in Settings, off per server with `--no-usage`. Not over stdio yet.** B. Off until a person turns it on. | **A.** It holds nothing a member can't already see, and it stays in the space's own storage. Off by default means no data on the day you want it. |
| 6 | How often may hosted write counts to the bucket? | **A. With every save, when a space closes, and otherwise at most every 10 minutes. A killed instance can lose up to 10 minutes.** B. On every call. | **A.** Counts are a guide. B is a bucket write on every MCP call. |
| 7 | The Needs you question | **A. One line for the group, "N definitions no AI has read in 30 days · still needed?", only after 30 days of counting and 20 reads in them. Keep stops asking for 90 days.** B. One item per definition, "still right?", as the item was written. | **A.** Unread means unused more often than wrong, and Needs you must stay short (item 2). |
| 8 | Do counts rank `search`? | **A. No.** B. Yes, most-read first (Genie's OntoRank). C. Only to break ties. | **A.** Ranking by reads feeds itself: what is read rises, is read more, and a new definition never surfaces. Vinay's space has 11 entities; word matching is enough. Look again when a space has thousands. |
| 9 | Where does a flag live? | **A. A small file in `.lorefile/flags/`, like a suggestion's card.** B. An open decision in the YAML. | **A.** B fails for read-only people, hides the flag on the flagger's branch until published, and fits only one definition. |
| 10 | How does a flag know which definitions? | **A. The link names them: the card's button for its own definition, `flag_at` in the text answers, and the AI joins several names in one link. The person confirms on the page.** B. A new MCP tool the AI calls to file the flag. C. The server remembers each connection's last reads. | **A.** A person files it, in their words. B lets an AI fill Needs you. C keeps who read what. |
| 11 | What does a flag keep of the answer? | **A. The person's note (500 characters) and the names. Never the answer, the question or the chat.** B. Also the answer's text, pasted by the person. | **A.** The note says what was wrong. Pasted answers bring in rows and other people's data. |
| 12 | Who may flag? | **A. Anyone signed in to the page, readers too. 20 open flags a person.** B. Only people who may edit. | **A.** The people who get wrong answers are mostly the ones who only read. |
| 13 | How does a flag close? | **A. Three ways: It's fixed · It's right as it is (the why is saved as a decision on the definition) · Not about a definition (the why stays on the flag).** B. Fixed or dismissed only. | **A.** "Right as it is" is the valuable one: the reason reaches every AI that reads the definition next. |
| 14 | What do AIs see of a flag? | **A. `describe` says "flagged on 16 Dec, not settled" with no note. `needs_you` lists flags with notes. The entity card gets the second button.** B. Nothing until it is closed. | **A.** It stops the same wrong answer the same week. The note stays out of `describe` so a person's words don't spread to every caller. |

---

## Build steps

**Part 2 first (flags).** It stands alone.

1. `src/flags.rs`: the file, ids, open / close, the 20-a-person cap, joining a repeat. Activity lines and the two events beside them (`tests/events_sites.rs` pairs them). `flags` joins the bucket's `CARDS`.
2. `src/serve.rs`: `GET /api/flags`, `POST /api/flags` (any signed-in person, not under `is_write`), `POST /api/flags/close` (who may edit). "It's right as it is" goes through the page's ordinary decision edit with `extra.answers_flag`. A publish or accept that changes a flagged definition marks it "changed since".
3. `src/needs.rs`: `Around.flags` and the `flags` group; `needs::words` says "1 answer flagged".
4. `src/mcp.rs`: `flag_at` beside `open_at` (`Server::flag_link`), `flagged` in `describe`, `answers_flag` on the saves, one sentence in `instructions()`. `src/card.rs`: the entity card keeps `flag_at`; `card.html` draws the second button.
5. `src/ui/index.html`: `?flag=` becomes `#flag/…` at load (as `?publish=` does), the flag sheet, the Needs you group and its sheet, "An AI got this wrong…" in the ⋯ menu, Recently closed.
6. README (Needs you row, cards, a short section), `STABILITY.md`, `stability/mcp.txt`.

**Part 1 second (counts).**

7. `src/usage.rs`: the in-memory counts per space, the file, the 35-day trim, `keep`. The count is taken at the end of `Server::call_tool_plain`, after the private guard, from the tool's name, its arguments and the names in the answer; skipped for private names, branch-only names, errors and callers that are not connected AIs.
8. Writing: with a save, at close, and the 10-minute limit. `--no-usage` and `ServeOptions::usage`.
9. Bucket: `usage.json` beside the `SEEN` files, with the adding line-up.
10. `src/needs.rs`: the `unread` group and its three conditions. `src/serve.rs`: the usage lines in the page's data, `POST /api/usage/keep`, the Settings switch.
11. `src/ui/index.html`: the line on each definition, the Read column, the "Still needed?" sheet, the Settings row.
12. README, `ARCHITECTURE.md`, `STABILITY.md` (experimental).

## Tests that prove it

**Flags**
- Priya's case end to end over HTTP: `describe` answers with `flag_at`; `POST /api/flags` as a read-only person makes `f-…`; the owner's `needs_you` lists it first; `describe` says `flagged`; an edit to the definition marks "changed since"; "It's fixed" closes it and `flagged` is gone.
- "It's right as it is" writes one decision with `extra.answers_flag`, and the space still passes `validate` with no new warning. The flag closes only when it is on `main`.
- A `?flag=` link naming a private definition, opened by a person who can't see private: the name is not on the sheet and not in the answer.
- A flag on a private definition: the event and `needs_you` for a caller who can't see it carry no name.
- The 21st open flag is refused. A repeat joins the first.
- `card.html` still contains none of `tools/call`, `ui/message`, `ui/update-model-context`, `resources/read`. `card::is_subset` holds for the entity card with `flag_at`.
- `git status` is clean after a flag is filed and after "It's fixed".
- Bucket: a flag filed on one server is in the other's Needs you; two servers closing one flag leave one outcome.
- A server without `--allow-edit` takes a flag and refuses "It's right as it is".

**Counts**
- `describe(Partner)` twice: `read` is 2. `summary` and `search` returning Partner: `read` stays 2, `shown` and the space's count move.
- A private definition read by a caller who may: no line in `usage.json`. Asked for by a caller who may not: nothing counted.
- A definition only on a person's branch: not counted until published.
- A day 36 days old is gone after a write; `last` and `total` stay.
- `validate` and `lorefile validate` give the same diagnostics with and without `usage.json`.
- The `unread` group: absent on day 29, absent with 19 reads, present with 30 days and 20 reads; counts 1 in the total; "Keep" removes one name for 90 days.
- Off in Settings deletes the counts and the lines. `--no-usage` writes no file.
- A thousand reads in a minute make no write until the limit, then one.
- Bucket: two servers count 3 and 4 reads of one definition; the bucket ends with 7.
- `git status` is clean after any number of reads. The one-file export holds no `usage.json` and no flags.

## Size

| Part | Size |
|---|---|
| Flags: store, API, events, bucket folder | M, 1.5 days |
| Flags: page sheets, Needs you group, card button, MCP keys | M, 2 days |
| Flags: tests and README | S, 1 day |
| Counts: counting, file, switch, write limits | M, 2 days |
| Counts: bucket line-up by adding | M, 1 day |
| Counts: page lines, column, Needs you group, sheet | M, 1.5 days |
| Counts: tests and README | S, 1 day |
| **Both** | **L, about 10 days** (flags alone: 4.5) |

## Risks

- **The bucket.** `usage.json` is the first file there whose numbers add up instead of "later wins", and `flags` is a third folder of cards. Both touch `src/bucket/current.rs`, the most delicate code in the project. An older server on the same bucket must leave both alone, not drop them; the build has to prove that before anything else.
- **AIs won't always hand over the link.** A flag from a client with no card depends on the AI passing `flag_at` on, and on it joining names when it used several. The page's "Add another…" covers a short list. If links come in thin, option B of decision 10 is the fallback.
- **Flags that are not about a definition.** Many wrong answers come from the warehouse's rows or the AI's own reasoning. Those close as "Not about a definition". If most flags end there, the sheet should ask "what kind of wrong?" up front. Watch the first month.
- **Notes can hold anything.** A person may paste a customer's name into the note. It stays in `.lorefile/`, is never pushed by Share, never goes into `describe`, and is capped at 500 characters. The sheet says "in your own words".
- **Lost counts on hosted.** Up to 10 minutes on a killed instance. Acceptable for a guide; said in the README.
- **Counts make people delete.** "No AI has read this" on a guardrail does not mean the guardrail is useless: a rule is read when its action is checked, which may be rare. The sheet's words for a guardrail are "not checked in 30 days", and delete keeps its own checks.
- **Item 2 of this release** adds a check that an open item is a real question. Flags are not decisions, so it does not touch them. The "It's right as it is" decision is saved as decided, never open.

## Not in this spec

- Ranking search by reads (decision 8).
- Keeping the words of searches that found nothing (decision 3, option C).
- Which AI app or which person read what.
- Counting over stdio (`lorefile mcp`).
- A tool for an AI to file or close a flag.
- Flagging an answer by its text, or keeping any part of a chat.
- Mail to the owner when a flag arrives: item 15, which can listen for `AnswerFlagged`.
- Tying a flag to a known question (item 8): once known questions exist, a flag could name the one it was an answer to.
- A chart of reads over time. The numbers are in `usage.json` for whoever wants one.
