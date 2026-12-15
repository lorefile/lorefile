# Spec: Named releases, and telling owners by email

Written 2026-12-16 for Vinay to decide on. **Status: Decided 2026-12-16 by Vinay: every recommended answer accepted ("accept all"). Not built; ships in 0.4.23.**

**Base:** `main` at `8a27a08` (0.4.20). Items 14 and 15 of the next-release list.

**Builds on:** [My branch](2026-12-15-my-branch.md) (0.4.20), [events for a host, #74](2026-12-07-issue-74-events-for-a-host.md), [a small team, #108](2026-12-10-issue-108-team.md), [the bucket, #110](2026-12-10-issue-110-bucket.md).

**In one line each:**

- **Releases.** A person puts a name on `main` as it is now ("December release"). AIs can say how what they read relates to it, History lists it, and there is a way back that goes through Publish like any other change.
- **Email.** Lorefile says, in its events and in one new answer, *who something waits for*. The closed app turns that into mail. Open-source Lorefile still sends nothing.

**Standing rules, unchanged:**

- Lorefile keeps the ontology. It never executes, never holds credentials, never sends mail.
- `main` changes only when a person says so. No token marks a release, goes back to one, accepts or publishes.
- Format 5 is frozen. **Neither item adds a key to any file of a space.**
- Never a force push. Going back is a new commit.

---

# Part A · Named releases (item 14)

## A1 · Before and after

Priya Shah keeps the space `acme`. On 15 December she and Sam Lee agree the model is good enough for the board pack. On the 16th, ChatGPT saves four more things and Priya publishes them. On the 18th the finance team asks: "the numbers moved, what did the model say when we signed off?"

**Before (today).** There is no name for "what we signed off". Priya opens History, scrolls to the 15th, and guesses which commit it was. Her AI can only say "I read main". To go back she would undo four changes one by one, newest first.

**After.**

```
15 Dec   Priya presses  History › Mark a release
           Name   [ December release            ]
           Note   [ Agreed with Sam for the board pack ]
           main now: 11 entities · 0 errors · 3 warnings · 2 open questions
           [ Mark the release ]

16 Dec   ChatGPT saves 4 things, Priya publishes.

18 Dec   Finance asks ChatGPT "what did we sign off?"
ChatGPT  summary
Lorefile Latest release: December release, 15 Dec, by Priya Shah.
         main has 4 changes since (Partner, Client.partner_id, weekly_impressions, 1 word).
ChatGPT  describe weekly_impressions, release: "december-release"
Lorefile Read from the December release (15 Dec, by Priya Shah), not from main:
         weekly_impressions is not in it. It was added on 16 Dec.
ChatGPT  "In the December release (15 Dec, by Priya Shah) there was no weekly_impressions.
          It was added the day after."
```

And the way back, if the four changes were a mistake:

```
History › December release › Go back to this release…
  This puts 4 definitions back as they were on 15 Dec, as ONE save on your branch.
  Nothing changes for anyone else until you publish it.
  [ Put it on my branch ]

Header:  Your branch · 1 save not published · Publish
Publish: "Go back to the December release" · changes 3 files · [Show] [Take out]
         [ Accept all and publish ]
```

**The History page:**

```
History                                                    [ Mark a release ]

RELEASES
  ⚑ December release · Priya Shah · 15 Dec · "Agreed with Sam for the board pack"
      main has 4 changes since      [ What changed since ]  [ Read it ]  [ Go back… ]
  ⚑ November release · Priya Shah · 28 Nov                  [ What changed since ]  …

main · what everyone's agents read
│
● Publish 4 saves · Priya Shah · 16 Dec
│
⚑ December release · Priya Shah · 15 Dec
● Accept: … · 14 Dec
```

## A2 · What is true today

Checked on `main` at `8a27a08`:

| Question | Today |
|---|---|
| Is there any name on a point of `main`? | No. History is a list of commits (`/api/git/log`, `branch::lanes`). |
| Does Lorefile's git know tags? | No. The `History` trait (`src/history/mod.rs`) has `update_ref`, `delete_ref`, `refs`, `tip`, `commit_tree`, but nothing makes or lists a tag, in either backend (`shell.rs`, `builtin.rs`). |
| What does Push send? | One branch: `refs/heads/<branch>:refs/heads/<branch>` (`builtin.rs`, `push`). Fetch brings one branch. No tag travels. |
| What does the bucket keep? | Branches only. `current.json` has `branches: { name → tip, packs }` (`src/bucket/current.rs`), filled from `packs::heads`, which reads `refs/heads/*`. A tag would not be saved, and a second server would never see it. Any branch name that passes `packs::branch_ok` is kept. |
| What does Sync do to commits? | It can *replace* this copy's commits that the shared copy never had (replay, `src/sync.rs`), and it moves open drafts along (`WORKING_REFS`). A name pointing at a replaced commit would be left behind. |
| Can Lorefile read the space as it was? | The pieces are there: `Repo::read(rev, files)` (`src/branch.rs`), `History::tree_blobs`, and `loader::load_with(root, overrides)`, which is how a person's branch is laid over `main` (`serve::view_for`). Nothing reads a whole older commit yet. |
| Is there a way back? | One change at a time: Undo (`edit::undo`), through the save gate, as an "Undo: …" commit. |
| What do agents read? | `main`, or `main` with their person's branch laid over it (`READS_MAIN`, `READS_BRANCH`, `src/mcp.rs`). Checks always answer from `main`. |

## A3 · The review: what I would change in the ask

**1. Don't pin agents to the latest release. Keep `main`.** This is the big one. Pinning sounds safe, but it brings back the problem My branch just fixed, one level up: Priya publishes, and everyone's agents still read last month's model until somebody remembers to mark a release. Worse, a guardrail she fixed and published would not bind until the next release. Publish and Accept are already the person's gate. A release is a *name* on a point of `main` and a way back, not a second gate.

**2. A real git tag is the obvious carrier, and the wrong one for now.** Three things are in the way, all checked in the code:

- the bucket keeps only branches, so a tag needs a new section in `current.json` and a new layout number (and hosted is the case that matters first);
- neither git backend can make, list or send a tag;
- Sync can replace the commit a tag points at.

The simpler carrier already works everywhere: **a branch-shaped name, `releases/<slug>`**, exactly as `drafts/…` and `proposals/…` are today. The bucket saves it with no change. Two servers can't both make the same one (the `current.json` swap refuses the second). On a git host it can still *show* as a tag (A4, Share).

**3. "Roll `main` back" should not be a new road to `main`.** Put the difference on the person's branch as one save. Then Publish, the checks, Ask for review, `--require-review`, the policy and the events all apply with no new code path, and nothing changes for anyone until a person publishes.

**4. Checks never read a release.** `validate` answers from `main`, as it does for a branch. Otherwise an agent could pick the release whose guardrail suits it.

## A4 · The design

### What a release is

One small commit and one name:

```
refs/heads/releases/december-release  →  commit R
    R's parent:   the commit of main it marks (M)
    R's files:    exactly M's (nothing changes)
    R's author:   Priya Shah, 15 Dec 2026 10:02     ← who and when
    R's message:  Release: December release          ← the name
                  
                  Agreed with Sam for the board pack ← the note
                  
                  Lorefile-Release: december-release
                  Lorefile-Release-Of: <M>
```

- Made with `commit_tree` and `update_ref(new, old: None)`: create only, never moved. The folder never leaves `main`, and `main` does not move, so nobody's branch becomes "behind".
- The name: 1 to 60 characters. The slug is worked out from it (`december-release`); a slug in use is refused: "There is already a release called December release (15 Dec)."
- The note: up to 500 characters, optional.
- A new module, `src/releases.rs` (`mark`, `list`, `get`, `files_at`, `since`, `go_back`). It does **not** join `branch::Kind`, so nothing that walks drafts, proposals and imports (Needs you, lanes of waiting work, `Repo::list`) starts counting releases.
- Needs what a branch needs: the space's history is its own (`Repo::of`) and the server may write. Otherwise: "Releases need this space's own history. Start history first."

**Format:** nothing in the space's files. No preview switch, no encoded entry. A release lives in git only, like a draft.

### Who may mark one

A person on the page who may publish to `main`. Never a token, never an agent, never over MCP: there is no MCP tool that marks, removes or goes back. With `--require-review` a person may still mark one: it changes no definition.

The dialog shows `main`'s state first (errors can't be there; warnings and open questions are counted, from `needs::of`). It never blocks: the person decides.

### What agents read (My branch, Part 3, plus one row)

| Who | Reads by default | May also ask for |
|---|---|---|
| Everyone's agents | `main` (unchanged) | a release, read-only: `release: "december-release"` |
| A person's own AI | `main` + their branch, marked (unchanged) | a release: then **only** the release, never the branch laid over it |
| Checks (`validate`, `check`, `constraints_for`) | `main` | nothing else: `release` is refused, "checks answer from main" |

**MCP, all additions (answers grow, nothing stable is lost):**

- `summary` gains one line and `"release": { "name", "id", "at", "by", "changes_since", "changed": ["Partner", …up to 10] }`. With no release yet: nothing is added.
- A new read tool, `releases`: the list, newest first; with `name`, what changed since it, in `review::compare`'s words.
- `describe`, `search`, `list`, `summary`, `neighbors`, `path` take an optional `release`. The answer then starts "Read from the December release (15 Dec, by Priya Shah), not from main" and carries `"read_from": { "release": … }`. An unknown name is refused with the list.
- The server instructions (`READS_MAIN`, `READS_BRANCH`) gain one sentence: "When it helps the user, say how what you read relates to the latest release (`summary` says it). Say 'the December release' only for what you read with `release`."
- The argument goes on each call, not on the connection: the hosted app's AI connections keep no session (#116).

**How a release is read.** `releases::files_at` lists R's files and gives `loader::load_with` an override for each (and "gone" for each file `main` has that R hasn't). It is cached by R's id: a release never changes, so the cache never goes stale. Two are kept in memory.

**Private definitions** live outside the history (`private/`), so a release holds none. Reading one shows the public view to everybody. The spec says so in the answer: "A release keeps no private definitions."

### The way back

**Go back to this release…** makes one save on the person's branch: every definition file as R has it. It goes through the same gate as any save (`edit::check_many`; an error refuses it, in words). The save's card says "Go back to the December release: puts back 4 definitions". From there it is an ordinary save: Show, Take out, Publish, or Ask for review.

- If the person's branch already has saves, it goes on top as the next save, and the card says so.
- Grades are not rewound: each definition the go-back changes is graded like any published change, by the publisher. `trust.yaml`, `people.yaml`, proposals, tokens and the activity log are left alone.
- Published, it is one merge commit on `main`, "Publish 1 save", with the go-back commit inside. Undo undoes it.
- **What changed since** is the same comparison without the save (`review::compare` between R and `main`), for looking before deciding.

### Share: Push, Pull, Sync

- **Push** sends `main` as today, then each release whose marked commit the shared copy has, as a tag there: `refs/heads/releases/<slug>` → `refs/tags/release/<slug>`. On GitHub the release shows under Tags. A release whose commit is not on the shared copy yet waits for the push that sends it.
- **Pull** brings `refs/tags/release/*` into `refs/heads/releases/*`. Only that folder: a tag somebody made by hand (`v1.0`) is never read as a release. One that isn't shaped as above (no trailer, or its parent isn't on `main`) is left out, in one line.
- A release name that exists on both sides with different commits: this copy keeps its own and says so. Never overwritten, never forced.
- **Sync** moves a release along when it replaces the commit it marks, as it moves drafts: the new commit is found by `Lorefile-Replayed: <old>`, and the marker is made again with the same author, date and words.
- **A space in one file** (`acme.tar`, #99) does not carry releases in this version.

### The bucket (hosted)

No change to `current.json`, no new layout number. `releases/december-release` is a branch to the bucket: its marker commit goes up in a small pack with `main`'s, and the swap of `current.json` saves it or doesn't. Two servers that mark the same name at the same moment: one wins, the other answers "There is already a release called…". Tests prove both (below).

### The page

- **History:** the RELEASES list and a flag on `main`'s lane (A1). **Mark a release** is top right.
- **The header** on `main`: nothing new. (A chip "4 changes since December release" was considered and left out: the header is full.)
- **After a Publish:** the toast adds a link, "Mark a release".
- **Read it** opens the space read-only as the release has it, with a bar across the top: "You are reading the December release (15 Dec, by Priya Shah). Back to main." No edit button works there.
- **Remove** (in the release's ⋯ menu): takes the name away, nothing else. `main` and History keep every commit. Refused once the release was pushed to a git host ("it is shared: remove it there first").

### Events

One new event, experimental, for `--events-log`, `--events-webhook` and `on_event`:

```json
{ "kind": "release_marked", "space": "acme", "name": "December release", "id": "december-release",
  "commit": "<M>", "by": { "name": "Priya Shah", "via": "page" }, "note": "Agreed with Sam…", "at": "…" }
```

`release_removed` likewise. Going back sends what any save and Publish send.

## A5 · Rules kept

- **People decide.** Only a person on the page marks, removes or goes back. Going back still needs Publish.
- **Keeper.** Nothing runs; nothing is fetched.
- **Format 5.** No file of the space changes shape.
- **Never a force.** A release is create-only; go-back is a new commit; a clash on Pull keeps both sides as they are.
- **Fix it in Lorefile.** The AI is told what it read by the answer itself (`read_from`), not by a prompt.

## A6 · Build steps, tests, size

| # | Step | Proves it | Days |
|---|---|---|---|
| 1 | `src/releases.rs`: mark, list, get, remove; activity line + `release_marked` | A release on `main` is listed with name, note, who, when; `git rev-parse --abbrev-ref HEAD` stays `main`; `main`'s tip unchanged; a second with the same slug is refused; an agent token gets 403; both git backends | 2 |
| 2 | Read at a release: `files_at`, the cache, `release` on the read tools, `releases` tool, `summary`'s line | Priya's case end to end over MCP; `validate` with `release` is refused; a person's AI reading a release sees none of its branch; a file added after the release is "not in it"; `stability/mcp.txt` loses no line | 2.5 |
| 3 | Go back, and What changed since | Go back makes one save on the branch; `main` unchanged until Publish; after Publish every definition file equals the release's; a go-back that would not compile is refused; with `--require-review` it goes by Ask for review | 1.5 |
| 4 | The page: list, flag on the lane, Mark dialog, Read it bar, Remove | Browser checks on a phone width too; nothing in Needs you counts a release | 2 |
| 5 | Bucket | Two servers mark the same name at once: one wins; a release marked on server 1 is read on server 2 within one look (2 s); no layout change (`current.json` of 0.4.20 still loads) | 0.5 |
| 6 | Push, Pull (both backends), Sync moves it along | Against a git server on the same computer: the tag `release/december-release` is there after Push; a fresh clone + Pull lists the release; a hand-made tag is ignored; Sync with a replaced marked commit keeps the release on `main`'s line; nothing is forced | 2.5 |
| 7 | README §11, ARCHITECTURE, STABILITY, CHANGELOG, server instructions | | 0.5 |

**Size: L, about 11 to 12 days.** Steps 1 to 5 (8.5 days) are the hosted case and can ship alone; step 6 only matters for a space shared through a git host.

**Risks:**

- *Reading an old release with a newer Lorefile.* A release marked before a format move holds older files. `load_with` already refuses an older format in words; the answer would be "this release is in format 4: it can be listed and compared, not read". Format 5 is frozen for 1.x, so this is a later worry, but the test goes in now.
- *Large spaces.* Reading a release compiles the whole space once (then cached). Fine at 11 entities; at the airport example's size it is seconds on first read. Two cached releases cap the memory.
- *`releases/…` shows as a branch* in `git branch` on the person's computer (as drafts and proposals do), and as a tag on the git host. Slightly odd, and honest in the README.
- *Step 6 touches Push*, which has had the most platform trouble. It is last so it can be cut.

**Left out:** renaming a release; an MCP tool that marks or goes back; pinning a connection or a space to a release (decision 1); restoring one definition from a release (Undo and the definition's own history cover it); releases in the one-file export; signing a release.

---

# Part B · Tell owners by email (item 15)

## B1 · Before and after

Sam Lee owns the metric `weekly_impressions` in `acme`. Priya asks for a review of her branch at 09:40. Overnight another team's agent left a suggestion on Sam's metric and an open question: "Is a week Monday to Sunday here?"

**Before (today).** Nothing tells Sam. Priya's branch waits until Sam happens to open the page; she messages him by hand. The suggestion and the question sit in Needs you beside 48 other items that are not his.

**After.** At 09:40, one mail:

```
From:    Lorefile <notify@…>
To:      sam.lee@acme.example
Subject: Priya Shah asks you to review 3 saves in acme

Priya Shah asked for a review of her branch in acme.
  "Partner link and the weekly number, for the board pack."

  3 saves · 4 definitions change · 1 warning

  [ Review it ]   → https://…/s/acme/#review/draft-priya

You get this because you can accept changes in acme.
Fewer emails · Stop emails from acme
```

And at 08:00 the next morning, only because something of his waits:

```
Subject: acme: 2 things wait for you

WAITING FOR YOU IN ACME
  A suggestion on weekly_impressions, which you own      [ Review ]
     from Globex's agent, yesterday 22:14
  An open question on weekly_impressions                 [ Answer ]
     "Is a week Monday to Sunday here?"

ALSO OPEN IN ACME (nobody in particular)
  12 open questions on definitions with no owner         [ See them ]
```

On the page, Needs you gains the same split: **For you (2)** | **Everyone (50)**.

## B2 · What is true today

| Question | Today |
|---|---|
| Does Lorefile send mail? | No, and it must not: "Lorefile calls nothing on the network by itself" (README, Install). |
| What does it tell a host? | `Event`s (`src/api.rs`, `src/events.rs`), to `--events-log`, `--events-webhook` (the `webhook` feature) and the library's `on_event`: `proposal_created`, `proposal_accepted`, `proposal_approved`, `proposal_dismissed`, `proposal_reopened`, `proposal_taken_back`, `branch_saved`, `space_changed`, `check_blocked`, `check_passed`, `token_used`, `events_dropped`. Told after the answer is complete, never inside a lock. Private definitions are masked. |
| Does **Ask for review** send an event? | **No.** `/api/draft/ask` in `src/serve.rs` says `// event: none (a draft is the person's own until it is accepted or published)`. The same for "Not now" on a branch and "looked again". This is the one case where a named person waits on another, and the host hears nothing. |
| Does an event say who it waits for? | No. `proposal_created` has `actor`, `files`, `summary`. No owner, no link. |
| Does Lorefile know who owns what? | Yes, by name: `people::owners(ont)` (metrics, guardrails, areas and more), an area's `owner` and `reviewer` (`src/schema.rs`), and `people::person_of`, which joins a sign-in name ("samlee at acme.example") to the person it spells ("Sam Lee"), exact matches only. Owners are names, never addresses (README, "People and areas"). |
| Does Needs you know what is *mine*? | Partly. `needs::of` (`src/needs.rs`) takes an `Around` per caller for their branch and what was asked of them. Open questions and suggestions are everybody's: all 50, for everyone. |
| Does the app use events? | **No.** In lorefile-app at `origin/main` (58fc464, on Lorefile 0.4.20) nothing sets `ServeOptions::on_event` (`src/lore.rs`, `options`). |
| Does the app send mail? | **No.** No mail code, no provider, no scheduled job (`vercel.json` has none). `src/site.rs` has a test that the Privacy and Terms pages make "no promise the app can't keep (it sends no email…)". Those pages must change with this. |
| What does the app know? | Members by Google address, with roles (`workspaces/<name>`: `member_emails`, `roles`, `settings`, `src/firestore.rs`). It names each caller to Lorefile as "sam.lee at acme.example" (`caller_name`, `src/oauth.rs`). It runs as Vercel functions of at most 60 s. |

(The local checkout of lorefile-app is 23 commits behind; I read `origin/main` with `git show`, and changed nothing.)

## B3 · The review: what I would change in the ask

**1. Don't build the digest from events. Build it from one question: "what waits for this person?"** Events can be dropped (`events_dropped`), the app's functions are short-lived, and an event says what happened, not what still waits. If Sam accepts the suggestion at 23:00, an event-fed digest would still mail him about it at 08:00. So core gains one answer, worked out where Needs you is worked out, and the app asks it when the digest is due. Events are for the one mail that should go at once, and for marking a workspace "something changed, look tomorrow morning".

**2. Most of the list should never be a mail at once.** "A save to publish" is your own AI's save: you were in the chat, and it gave you the link. Mailing you about it is noise. Only a person waiting on a person goes at once: Ask for review, and its answer.

**3. Owners are names; mail needs addresses. Keep the addresses in the app.** `people.yaml` says "Names only: no emails, no logins", and it travels with exports. The join from "Sam Lee" to an address lives in the app, filled in from the match Lorefile already makes, and fixed by hand on Members.

**4. Most open questions have no owner.** In a real space looked at for this review, 36 of 50 open items name a company, not a person, as who raised them. Item 2 of this release cuts the list to real questions; even so, an unowned question mails nobody. It shows as a count in the workspace owner's digest. That is right: mail to everyone about everything gets filtered in a week.

## B4 · The design

### What core adds (open source, sends nothing)

**a. Three events** (experimental, like `branch_saved`):

| Event | When | Carries |
|---|---|---|
| `review_asked` | Ask for review on a branch | `space`, `id` (`draft-priya`), `person` (whose branch), `by`, `saves`, `says`, `for`, `page`, `at` |
| `review_answered` | A reviewer accepts it (all or part) or says Not now | `space`, `id`, `person`, `by`, `answer`: `accepted` / `part` / `not_now`, `left` (saves that stayed), `why`, `for` (the asker), `page`, `at` |
| `release_marked` | Part A | as in A4 |

`tests/events_sites.rs` already makes every activity line pair with an event or a note; the three `// event: none` notes in `serve.rs` become emits.

**b. Two fields on the events that wait for someone** (`proposal_created`, `review_asked`, `review_answered`; answers grow):

- `for`: the names this waits for. For a suggestion: the owner of each definition it changes, else that definition's area's owner and reviewer; empty when none has one. For an ask: empty means "everyone who may accept". Names as the space writes them ("Sam Lee"), each once.
- `page`: where on the page it is, as a fragment (`#review/p-20261216-1`, `#review/draft-priya`), so a host never has to know the page's addresses. The host puts its own address in front, as the app does for cards.

Private definitions: `for` and `page` are masked like `files` and `summary` are today. An event about a private definition names no owner.

**c. One answer: what waits for a person.** `needs::for_person(ont, name, around)`, beside `needs::of`:

```json
{ "person": "Sam Lee", "signs_in_as": "samlee at acme.example",
  "total": 2,
  "items": [
    { "kind": "suggestion",    "on": "weekly_impressions", "why": "you own it",
      "words": "A suggestion on weekly_impressions", "from": "Globex's agent", "at": "…", "page": "#review/p-…" },
    { "kind": "open_question", "on": "weekly_impressions", "why": "you own it",
      "words": "Is a week Monday to Sunday here?", "at": "…", "page": "#metric/weekly_impressions" } ],
  "nobody": { "open_questions": 12, "suggestions": 1 } }
```

What counts as "for you":

| Kind | For whom |
|---|---|
| A branch asked for review | everyone who may accept, but the asker |
| Your branch came back (Not now) | you |
| A suggestion waiting | the owners of what it changes, else the area's owner and reviewer |
| An open question on a definition | its owner, else the area's owner |
| A review date that has passed (preview `review-by`) | its owner |
| A metric or guardrail with no owner | nobody: counted under `nobody` |
| Your own branch, not published | **not** in this answer by default (decision 9) |

A name is "you" by the join Lorefile already has (`people::person_of`: the sign-in name, the person it spells, and `also:` spellings). Teams are not people: an item owned by "Growth team" is for nobody.

Where it shows:

- the page: Needs you gets **For you | Everyone** (the app's members and a small team's people; with one unnamed owner, no split);
- MCP: `needs_you` gains `"for_you"` for a person's own AI, so it can say "two things wait for you";
- HTTP: `GET /api/needs?for=me`, answered for the signed-in caller only. A host asks it as each member, through the sign-in it already checks (`identify`). Nobody can ask for someone else's.

**Nothing else.** No address, no template, no schedule, no "notify" setting in the space. The open-source page gets the split and the events; a person running Lorefile alone can point `--events-webhook` at their own script.

### What the app does (closed, lorefile-app)

**1. Hear events.** `options(...).on_event(...)` in `src/lore.rs`. The callback does two cheap things and never fails a request:

- `review_asked` and `review_answered`: put one row in Firestore, `outbox/<id>` (workspace, kind, for, page, words, made at). The id is made from the event, so a repeat writes the same row.
- anything that may leave something waiting (`proposal_created`, `space_changed`, `review_*`): set `workspaces/<name>.notify_dirty = true`.

**2. Send at once.** After the answer goes back, the same request sends the outbox rows it just made (one HTTPS POST each to the provider). A row that failed stays; the scheduled job sends it within 15 minutes. A row is marked sent before the next is tried, and the provider is given the row's id as an idempotency key, so nobody gets one mail twice.

**3. The daily digest.** A Vercel scheduled job (`/_app/jobs/notify`, every 15 minutes, checked by Vercel's own secret header) does two things:

- sends outbox rows left over;
- for each workspace with `notify_dirty` whose members' 08:00 has come: asks Lorefile `GET /api/needs?for=me` as each member who wants the digest, sends one mail to each whose `total` is over 0 and whose items differ from the ones last sent (a print of the item ids is kept per member), then clears the flag. A workspace nobody touched is never opened.

**4. Who gets what.**

- Recipients are members of that workspace, at the moment of sending, who have signed in at least once. Never an address from the space's files; never someone removed.
- "Everyone who may accept" is the app's roles: Owner and Editors (or the Owner alone when `owner_accepts` is on).
- A name in `for` becomes a member by Lorefile's join. Where that finds nobody, Members shows it once: "Sam Lee owns 3 things here and gets no email. Is that one of you? [ sam.lee@acme.example ▾ ]". The answer is kept in the workspace's document (`owner_names { "Sam Lee": "sam.lee@…" }`), never in the space.

**5. Settings and unsubscribe.**

```
Your account › Email
  acme          ( ) Off   (•) Daily summary and review requests   ( ) Review requests only
  harbor-pine   (•) Off   ( ) Daily summary and review requests   ( ) Review requests only
  Daily summary at  [ 08:00 ▾ ]  [ Europe/London ▾ ]
```

- Every mail ends with "Fewer emails" (opens that page) and "Stop emails from acme": a signed link that works in one click without signing in, plus the `List-Unsubscribe` and `List-Unsubscribe-Post` headers mail providers now expect.
- A hard bounce or a spam complaint (the provider tells the app by webhook) turns that address off, and Members says so.
- Caps: one digest a day per person per workspace; at most 5 at-once mails a day per person per workspace, the rest roll into the digest.

**6. What a mail may contain.** The masked words Lorefile gives: a definition's name, the one-sentence summary, a question's text, who and when, a link. Never YAML, never a field's values, never a row, never anything private (the hook is the non-private one, and the test proves it). A workspace setting, "Emails name no definitions", cuts it to counts and links (decision 8).

**7. Privacy and Terms** gain a short section (what is mailed, to whom, how to stop, the provider's name as a processor), and the `site.rs` test changes with them.

### The email provider: options

I have not picked one for you, and no key is typed by me or kept in either repository: it is a Vercel environment variable you set.

| | Fits because | Watch out for |
|---|---|---|
| **Resend** (recommended) | One HTTPS POST with a bearer key: about 40 lines with the `ureq` the app already uses. Idempotency keys, a bounce/complaint webhook, a Vercel integration. A free tier that covers the first months. | A younger company; the free tier has a daily cap, so the first paid plan comes early if digests grow. |
| **Postmark** | The same simple API. The best name for getting transactional mail delivered, and it keeps transactional mail on its own stream. | No lasting free tier; a little more per mail. |
| **Amazon SES** | By far the cheapest at volume. | A new AWS account beside Google Cloud, a request to leave its sandbox before it mails strangers, and request signing to write and test. Days more work for no gain at this size. |

Whichever it is sits behind one function, `mail::send(to, subject, text, html, id)`, so changing later is one file. Prices and free limits change: check each one's page before you choose. You also add three DNS records for the sending domain (SPF, DKIM, DMARC); the provider shows them.

## B5 · Rules kept

- **Nothing on the network unless asked.** Open-source Lorefile gains events and an answer. It opens no connection.
- **No credentials.** The provider's key is the app's, in Vercel. Lorefile never sees it.
- **People decide.** A link opens the page; nothing in a mail accepts or publishes. No "Accept" button in the mail.
- **Names only in the space.** No address is written to any file of a space.
- **Private stays home.** Masked events; the per-person answer follows what that person may see on the page.
- **Fix it in Lorefile.** "Who does this wait for?" is answered once, in `needs.rs`, for the page, the AI and the app alike.

## B6 · Build steps, tests, size

**Core (open source): M, about 4 days.**

| # | Step | Proves it | Days |
|---|---|---|---|
| 1 | `review_asked`, `review_answered`; `for` and `page` on the three events | Ask, accept part, Not now each tell one event with the right `for`; a suggestion on Sam's metric says `for: ["Sam Lee"]`; one on an unowned entity falls to its area's owner; a private definition names no owner; `tests/events_sites.rs` still pairs every site | 1.5 |
| 2 | `needs::for_person`, `/api/needs?for=me`, `needs_you`'s `for_you` | Sam's case: 2 items, with why; a team owner is nobody's; accepting the suggestion takes it off the next answer; one member can't read another's | 1.5 |
| 3 | The page: For you / Everyone | Browser check; with one unnamed owner there is no split | 0.5 |
| 4 | README (events table, Needs you), STABILITY, CHANGELOG | | 0.5 |

**App (closed): M to L, about 7 days**, after a provider is chosen and the domain's DNS is set.

| # | Step | Proves it | Days |
|---|---|---|---|
| 5 | `on_event`, the outbox, `notify_dirty` | An Ask writes one row; the same event twice writes one row; a failing Firestore never fails the request | 1 |
| 6 | `mail::send` behind the chosen provider; at-once sending | Against the provider's test mode: one mail per recipient, none to the asker, none to a removed member; a repeat sends nothing | 1.5 |
| 7 | The scheduled job and the digest | Sam's case: one digest with 2 items; nothing waits → no mail; same items next day → no mail; 1,000 untouched workspaces → none opened | 2 |
| 8 | Settings page, one-click unsubscribe, bounce webhook, caps | The unsubscribe link works signed out and can't be made for someone else; a bounce turns the address off | 1.5 |
| 9 | Members: "gets no email, is that one of you?"; Privacy and Terms | | 1 |

**Risks:**

- *The first mail to land in spam sets the tone.* Set SPF, DKIM and DMARC before the first send; start with review requests only for your own workspace.
- *A function that ends before the mail is sent.* That is why the row is written first and the job sweeps: the worst case is 15 minutes late.
- *Opening many workspaces at 08:00.* Only dirty ones are opened, spread over the job's runs; each open is a bucket read the app already does for a page view.
- *A wrong join* (two Sam Lees). Lorefile's join is exact and refuses doubt; the Members line lets a person fix it; a mail says why you got it.
- *Mail holds business words* outside the workspace. Hence decision 8.

**Left out:** Slack or Teams (the same outbox could feed them later); mail from a self-hosted Lorefile (use `--events-webhook`); invitations to new members; a weekly "what changed" newsletter; mentions; replying to a mail to answer a question; per-area subscriptions.

---

# Decisions for Vinay

| # | Question | Options | Recommended |
|---|---|---|---|
| **Releases** | | | |
| 1 | What do agents read by default? | **A. `main`, as today. A release is a name and a way back; an AI may read one on request.** B. Everyone's agents read the latest release until the next one is marked. C. A setting per space. | **A.** B means a published change, a fixed guardrail included, reaches nobody until someone remembers to mark a release: the wait My branch just removed. C can come later if a client asks. |
| 2 | What carries a release? | **A. A branch-shaped name, `releases/<slug>`, on a small marker commit; shown as a tag on a git host.** B. A real git tag everywhere. | **A.** It works on the bucket today with no layout change, and two servers can't clash. B needs tags added to both git backends, to the bucket's `current.json`, and to Push, about 4 more days, for the same result on the page. |
| 3 | How does "go back" reach `main`? | **A. As one save on your branch, then Publish (or Ask for review).** B. Straight to `main`, as one commit. | **A.** No new road to `main`; review, checks and policy apply as they are. One more click. |
| 4 | Who may mark a release? | **A. Anyone who may publish to `main`, on the page only.** B. The owner only. | **A.** It changes no definition. The app can narrow it by role later. Never a token or an agent, either way. |
| 5 | Can a release be removed? | **A. Yes, the name only, until it was pushed to a git host.** B. Never. | **A.** A typo should not live for ever. History keeps every commit either way. |
| 6 | Do Push and Pull carry releases in this release? | **A. Yes, as the last build step, cut if it slips.** B. Later. | **A**, cuttable: hosted (the bucket) needs none of it, so the release doesn't wait for it. |
| **Email** | | | |
| 7 | What is mailed at once, and what waits for the daily summary? | **A. At once: Ask for review, and its answer. Daily, only when something waits: suggestions and open questions on what you own, passed review dates.** B. Everything at once. C. Daily only. | **A.** Only a person waiting on a person is urgent. |
| 8 | What may a mail contain? | **A. Names and one-line summaries, never values, rows, YAML or anything private; a workspace setting cuts it to counts and links.** B. Counts and links only, always. | **A.** A mail that says what waits gets opened. The setting is there for a careful client. |
| 9 | Does your own unpublished branch get a mail? | **A. No.** B. A line in your digest once it is 2 days old. | **A** for now: your AI already gave you the link. B is one row in the table if you miss it. |
| 10 | Who is mailed about a question or suggestion nobody owns? | **A. Nobody; the workspace owner's digest shows the count.** B. Every member. | **A.** B is how notifications get filtered. The count nudges someone to name owners. |
| 11 | Where does "Sam Lee" → an address live? | **A. In the app (Firestore), filled in from Lorefile's exact match, fixed by hand on Members.** B. In `people.yaml`. | **A.** `people.yaml` is "names only" and travels with exports. |
| 12 | The default for a member | **A. On: daily summary and review requests, with one-click stop.** B. Off until they turn it on. | **A.** Members joined a workspace to work in it, and the mail only comes when something is theirs. B means nobody ever hears. |
| 13 | The provider | **A. Resend.** B. Postmark. C. Amazon SES. | **A**, with B a fine second. You create the account and set the key in Vercel. |
| 14 | Does the digest come from state or from events? | **A. From one answer, "what waits for this person?", asked when the digest is due. Events only for at-once mail and to mark a workspace as changed.** B. Collected from events. | **A.** It can't mail about something already handled, and the page, the AI and the mail agree. |

# The order I would build in

1. Core B (events + "for you"): 4 days. It also fixes Needs you for a team on its own, with no app work.
2. Releases steps 1 to 5: 8.5 days.
3. App mail: 7 days, once the provider and DNS are ready.
4. Releases step 6 (Push, Pull, Sync) if there is time.

Both parts add experimental surface only. Nothing stable changes, and no file of a space changes shape.
