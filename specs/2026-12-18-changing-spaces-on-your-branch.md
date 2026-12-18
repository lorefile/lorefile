# Spec: Changing a workspace's spaces on your branch

Written 2026-12-18. **Status: the rules are decided** (the parent session's design, shown to Vinay on 2026-12-18; Vinay asked for it in this release, not later). Where the code forces another choice, the decision says so and why. Being built on `claude/lane-structure-90f55b`, cut from `claude/release-next`.

**Builds on:**
- [My branch](2026-12-15-my-branch.md): a person's AI saves to that person's branch (`drafts/<id>`), and one Publish takes it to `main`.
- [Access per space in a workspace](2026-12-18-access-per-space-in-workspace.md): one workspace, many spaces, a role per person per space.
- [A workspace in a bucket](2026-12-18-workspace-in-a-bucket.md) (slice B, the bucket lane): one request saves one space.
- [#75, layers and promote](2026-12-07-issue-75-layers-and-promote.md): moving one definition between spaces, with what belongs to it.

**What Vinay asked for:** changing the structure of spaces (move, merge, split, new spaces) ships in this release, done on a person's branch and published like any change.

**In one line:** you make a space, move definitions between spaces, merge one space into another or split one, all on your branch; your own AIs work in the new shape at once; everyone else keeps reading `main` until one Publish puts it all live, in an order that never loses a definition.

**Standing rules, unchanged:**
- Lorefile keeps the ontology. It never executes and never holds credentials.
- `main` changes only when a person says so: Publish, or an Accept.
- Every save runs every check. Errors are refused.
- Format 5 stays frozen: no new keys outside a preview.
- Who opens what is kept beside the sign-in files, never in a space's YAML.

Examples are made up: the agency **acme**, with Dana (the workspace's owner), Lee (an account lead), Sam (a developer) and Priya (an analyst who opens every space as an Editor, so she may make a space: access decision 14).

---

## The idea in one picture

```
MAIN (what everyone reads)                  PRIYA'S BRANCH (what Priya and her AIs read)

  client-globex                               globex-us  (client-globex, renamed)
    Order  Campaign  Customer                   Campaign  Customer  Order (retired stub → globex-eu)
    Region  Refund  … (14 definitions)          … 2 definitions
                                              globex-eu  (new, on Priya's branch only)
                                                Order  Region  Refund  … 12 definitions, moved
                                                who opens it: Lee (Owner)

  Sam keeps editing client-globex on main.    One Publish:
  Lee, Dana and Sam see no globex-eu.           1 globex-eu goes live   2 adds the 12
                                                3 removes them from client-globex
                                                4 renames it globex-us   5 (nothing to archive)
```

---

## What is true today

Checked on `claude/release-next` at `df54bce`:

| Question | Today |
|---|---|
| Where does a person's change go? | To their branch in that space, `drafts/<id>` (`branch::draft_id`; an app's person `host_draft_id`). Each space is its own git repository (`branch::Repo::of`): a branch never spans two spaces. |
| What does Publish do? | One merge commit on that space's `main` (`edit::publish_branch`, `publish_draft`), then the branch goes. One space at a time. |
| Can a definition change spaces? | Only up into a base, by promote (#75): a copy queued in the base's inbox; the lower space's copy stays until a person removes it (W168). Nothing moves sideways, and nothing is ever removed by it. |
| Can a space be made? | Yes, straight away, by the owner or a person who opens every space as Editor or Owner (`Registry::plan_space`, access decision 14). It is live for everybody it opens for at once. |
| Rename, archive, restore, delete for good? | Being built by the access lane, straight away (Part 14 of the access work): `workspace::rename`, `archive`, `restore`. An archived space is hidden from everybody but the owner (`Reach::archived`). |
| Can a rule name another space's definition? | Yes: `defined("client-globex:entity:Order")` and `accepted(...)` (`rules::resolve_ref`, format 4). A link, a metric or a field can name only definitions its own space has (its own or from its bases). |
| `retired: use:` | Names a definition of the same space; anything else is W163 "names nothing" (`retired::use_problem`). |

---

## Priya's week, before and after

**Before (today).** Globex opens a European arm with its own rules. Priya wants `client-globex` split in two. Today she would: make `globex-eu` (live at once, empty, in everybody's picker); copy 12 files by hand; delete them from `client-globex` on her branch and publish there; publish the copies in `globex-eu`; and find, by reading, every guardrail in other spaces that says `client-globex:Order`. For a day the definitions are in both places or in neither, depending on which Publish went first. Sam's edit to `Order` on Tuesday is lost in the copy.

**After.**

```
Mon  Priya   New space on my branch: "globex-eu" · who opens it: Lee (Owner)
             → seen by Priya, Dana, and whoever could accept her branch. Not in Sam's picker.
     Priya   Split client-globex… → globex-eu, ticks 12 definitions
             → one change: 12 moves. Her ChatGPT, asked "where is Refund defined?",
               answers "globex-eu (on your branch, not yet published)".
Tue  Sam     edits Order's description in client-globex, on main.
Wed  Priya   Update my branch
             → "Sam's change to Order followed it to globex-eu.
                3 new things in client-globex since you started: Coupon, Voucher, Gift card. Move any?"
     Priya   renames client-globex "Globex US" (the manifest's name:, an edit on her branch)
Thu  Priya   Ask for review
             → one card in Lee's Needs you:
               "Priya: new space globex-eu, 12 definitions moved from client-globex,
                client-globex renamed Globex US"
Fri  Lee     Accept → Publishing… 1 of 4 steps · 2 of 4 · 3 of 4 · 4 of 4 · Published
             → globex-eu is in Lee's, Sam's and Dana's pickers, with its 12 definitions;
               client-globex has 2 plus 1 retired stub (Campaign still links to Order).
```

---

## Part 1 · What goes on your branch, and what is straight away

| On your branch (reviewed, then one Publish) | Straight away (not on a branch) |
|---|---|
| Make a space | Who opens what (the owner; a space's Owners) |
| Move a definition to another space | Archive and restore (the owner) |
| Merge one space into another | Delete for good (the owner, from Archived) |
| Split a space (a new space plus moves) | |
| Rename a space (its manifest's `name:`) | |

- **Your own AIs work in your branch's structure at once.** My branch already lays a person's branch over `main` in each space for their AIs and their page; a new space on the branch is a space like any other to them, and a moved definition is in its new home.
- **Everyone else keeps reading `main`** until Publish.
- **Rename is a branch edit** of the manifest's `name:`, made like any edit of `ontology.yaml`. The card names it ("client-globex renamed Globex US"). The space's id, its folder, stays: tokens, people's access, `uses:` and rules name the id. The access lane builds rename (and archive, restore, delete for good) straight away; on a branch it is this edit.

---

## Part 2 · A new space on your branch

```
New space                                                    on your branch · nobody else sees it yet
 Name          [ globex-eu                  ]
 Start from    (•) Blank   [ ] D2C brand  [ ] SaaS  [ ] Services  [ ] Agency   (one or two)
 Who opens it  Priya     Owner     you made it
               Dana      Owner     the workspace's owner, always
               Lee       [ Owner ▾ ]                          [Take away]
               + Add someone from the team  [ Sam ▾ ] as [ Reader ▾ ]   [Add]
 ⓘ It goes live at Publish, for these people. Until then: you, Dana, and whoever could accept your branch.
 [ Make it on my branch ]
```

- **Who may make one is unchanged** (access decision 14): the workspace's owner, or somebody who opens every space as Editor or Owner.
- **Seen by:** you, the workspace's owner, and whoever could accept your branch (Part 7). Nobody else: it is not in their picker, their AIs' `spaces`, or any list, and `/s/globex-eu/` answers "no space named 'globex-eu'" (access Part 4's sentence).
- **At Publish it goes live** with its "who opens it": each person added gets that role there (`team::set_role`, one line in the team's log each).
- **Its folder is made at once** (decision 2): a blank `ontology.yaml` named as typed, its own history begun, and listed as "on a branch" in the workspace's record (Part 9), written first so nobody else ever sees it before it says so. What you move into it is on your branch there.
- **From templates, in one step:** the business templates' files (the templates spec's `Source::Templates`) go on your branch in the new space, in the same save that makes it; its `main` stays blank until Publish.
- **On a workspace kept in a bucket** its entry on the list of spaces says `branch` and whose (slice B's `relist`), and `live` from Publish's first step.
- **Discard** takes it away again: nobody else ever saw it, so the folder goes.

---

## Part 3 · A move

**A move is one change that keeps its identity**, never an unrelated remove plus add.

```
Order                                                      client-globex › Order
 [ Move to… ▾ ]   globex-eu (on your branch)  ·  acme-base  ·  client-northwind
```

```
Move Refund to globex-eu                                                  the preview sheet, nothing written
 ✗ In globex-eu, after the move: Refund's link refund_of goes to Order, which isn't there.
 Goes with it   [x] Order
 [ Move them together ]   Cancel

Move Order, Refund to globex-eu
 Moves                 Order (a retired stub stays here: something still names it) · Refund
                       OR-001 (comes with Order) · basket (comes with Order) · refund_of (comes with Refund)
 Copied there, and     the source shop_db
 kept here too
 Areas                 Order in Sales · Refund in Sales
 Pointed at its        client-northwind › NW-3: client-globex:entity:Order → globex-eu:entity:Order
 new home
 Checked against the data here; at its new home it is graded again at Publish, and checked there again: Order
 [ Move on my branch ]   Cancel
```

The preview (`/api/structure/preview`) plans the move and writes nothing; Move on my branch then makes it.

- **One move id** (`m-…`), one entry in the record, and one commit on your branch in each space: "Moved out: entity Order to globex-eu" and "Moved in: entity Order from client-globex", each ending `Lorefile-Move: m-…`. History on both sides says where it went or came from.
- **Several at once:** a move takes a list. Definitions that link to each other move together, and the links go with them.
- **What belongs to it goes with it** (release review B1, B2): a link kept in a file of its own (`relationships/*.yaml`) whose `from` moves; a guardrail whose `applies_to` is a moved entity, link or action; a word whose `means` names a moved entity or one of its fields. Each is a move of its own kind in the same change, shown "comes with Order" in the preview and "came with Order" on the card, and taken back by the same Undo. One that something staying in the old home still names (an action's `checks` naming a guardrail) stays there instead, and the preview ("Stays here") and the answer say so: "ACC-001 stays in acme, since something there still names it". A link may be moved by name too (`link:p_of_q`).
- **A source it reads is copied** (B6): when the new home has no source of that connection, it is copied there (into a sources file of its own, else `sources/<connection>.yaml`) and stays in the old home too, since other definitions there may read it. The preview and the card say so.
- **Its area goes with it** (S17): an entity listed in an area in the old home is listed in an area of the same name in the new home, made there with its description when it isn't there; one in a sub-area keeps its own `area:` line, and the sub-area is made. The old home's area list loses it (a retired stub keeps its place).
- **Who may:** Suggester or better in both spaces, as promote (access decision 8). A new space on your own branch counts as yours.
- **What moves:** an entity, a word, a metric, an action, a guardrail, a function (promote's six kinds) or a link in a file of its own, the whole of its text: fields, links it holds, decided facts and open questions, inline rows.
- **Checked like any save,** in both spaces, with your branch laid over `main`. An error refuses the whole move, nothing written, with a sentence: "In globex-eu, after the move: E003 … Customer stays in client-globex: move the entity Customer too." The page's preview ticks what it needs; nothing suggests `uses:`, which a space can't take onto a sibling (S18).
- **Left behind** (decision 5): nothing when nothing in the old space names it. A retired stub when something there still does (a link, a metric, a word's `means`, a guardrail), or a space builds on the old space:
  ```yaml
  entity: Order
  retired:
    since: 2026-12-15
    use: globex-eu:entity:Order
    reason: Moved to globex-eu.
  ```
  `use:` names the new home the way a rule names another space's definition (`space:kind:name`). No new key. W163 takes such a `use:` as written, and what still names the stub is told a change it can make (B3): "link Campaign.order goes to Order, retired on 15 Dec 2026 when Order moved to globex-eu: move this link to globex-eu too, or remove it."
  A stub asks nothing (B4): its open questions moved with it, so the stub keeps none, and a stub's questions are never in Needs you.
  It names its new home only when everybody on the team who opens the old space opens the new one too; otherwise it says `reason: Moved to another space.` with no `use:`, and the commits say "to another space" (decision 23).
- **Pointed at its new home:** every rule in any space that names it by reference (`defined("client-globex:entity:Order")`, `accepted(...)`) is changed on your branch to the new home, and the card lists each. A link or a metric in the old space can't name another space's definition (format 5 has no such link): that is what the stub is for.
- **Its grade** is given again at Publish by whoever publishes it, as for any publish. Its decided facts travel in its text. One that was checked against the old home's data is said so in the preview, on the card and in the answer ("checked against client-globex's data: graded again at Publish, and checked in globex-eu again"), never reset in silence.
- **Refused:** a definition that comes from a base (`uses:`), one kept in `private/`, a private one asked by an AI without `include_private`, a shipped space, a target that already has the name (outside a merge, Part 4), a target archived or gone, a move up into a space the old one builds on (that is promote's: "client-globex builds on acme-base: a definition goes up into a base by promote"), and a move that would leave the old space with no entity at all ("client-northwind would have no entity left, and a space needs one: merge client-northwind into globex-eu instead, or keep an entity in client-northwind"). A space may both gain and lose on one branch (decision 7).

---

## Part 4 · Merge "A-EU" into "A"

```
Merge client-globex-eu into client-globex
 Moves            14 definitions
 Same name        Order: [ Keep client-globex's ▾ | Take client-globex-eu's | Keep both, renamed [        ] ]
 Copied           the sources eu_shop_db, eu_ads (into client-globex; client-globex's own of the same name stay)
 Stays in the     1 known question, 1 field set (these stay in the archived space)
 archived space
 People           Kim opens client-globex-eu and not client-globex.
                  Give Kim the same role in client-globex?   ( ) Yes   ( ) No
 At Publish       client-globex-eu is archived, never deleted. Restore gives it back whole.
 [ Merge on my branch ]
```

- **Moves everything** of the space's own (the six kinds and its links kept in files of their own), as moves: identity kept, History says "moved from client-globex-eu". Its entities keep their areas (Part 3).
- **Copies its sources** into A, every one A has no source of that name for (B6); A's own of that name are A's. The merge's answer and the card say which.
- **Then archives A-EU at Publish** (archived, never deleted). A-EU's files are left as they were (decision 6), so Restore gives it back whole.
- **A-EU's people are not added to A by themselves:** the review asks, per merge, yes or no. Publish waits for the answer.
- **Clashes** (the same name on both sides) are shown, with three choices each: keep A's (A-EU's stays in the archive), take A-EU's (it replaces A's on your branch), or keep both with A-EU's renamed (the new name you type, nothing filled in for you; every definition the merge moved from A-EU that named it, a link's `to`, a word's `means`, a guardrail's `applies_to`, follows the new name in the same save, and back when the choice changes: B5). Publish waits for every choice. A choice may be changed until Publish: the move an earlier choice made is taken back out of A first, so there is no Undo and redo.
- **Things added to A-EU on `main` later** are moved too, at Update my branch; Publish refuses a merge whose space gained something since the last Update ("client-globex-eu has 2 new things since your last Update my branch: update first, so they move too").
- **Who accepts:** archiving is the workspace's owner's, so a branch with a merge is published by the workspace's owner (decision 8).

---

## Part 5 · Split

A split is a new space on your branch plus moves of the definitions you tick. Its "who opens it" is set in the draft (Part 2).

```
Split client-globex…
 New space   [ Globex EU ]    who opens it: Lee (Owner)  [change]
 Move        [x] Order  [x] Region  [x] Refund  [ ] Campaign  [ ] Customer  [ ] OR-002 guardrail  …   12 ticked
             (an entity's guardrails, words and links go with it)
 [ Split on my branch ]
```

The new space is called what was typed ("Globex EU": its manifest's `name:`), its id made from it (`globex-eu`), on its `main` with the space (walk 1). The sheet lists entities, words, metrics, guardrails, actions and functions.

---

## Part 6 · Publish, in an order that never loses anything

1. **New spaces go live** (with their "who opens it").
2. **Moved definitions are added at their new homes:** each space that gains publishes your branch there. A space that also loses (X moves A → B and Y moves B → A on one branch) publishes everything but what leaves it (My branch's "publish some saves").
3. **They are removed from their old homes:** each space that loses publishes your branch there (what was left of it).
4. **Renames, and the rest:** each other space your branch's structure touches (a rename, a rule pointed at a new home) publishes.
5. **Merged-away spaces are archived.**

- **Each step is one space's save** (the bucket lane's rule: one request, one space), and so is each write of the record of it. On a workspace kept in a bucket each is one `home.write`; the request that publishes is not one save of its own (it makes several).
- **At the end, one event of its own,** `structure_published`, beside each space's `space_changed`: whose branch, who published it, the card's first line, and the spaces made, definitions moved, merges, renames and spaces archived, in words. The app can mail it.
- **A "publish in progress" record** is kept at the workspace's level (Part 9), written before step 1 and after each step. Any server can finish an interrupted publish: it reads the record, checks each step against what is there, and goes on.
- **Until it's finished,** a moved definition may exist in both places, never in neither: every add comes before any remove.
- **The page shows** "Publishing… 2 of 4 steps · Finish" on every page of the workspace, for everybody who could accept the branch, with Cancel the publish for its person, the workspace's owner and whoever may accept it (decision 22). Somebody else whose Publish waits on it is told only "Another publish is in progress in this workspace: try again shortly." (no names, branch or steps).
- **Only what was accepted lands** (decision 21): each space's saves are pinned when the publish begins; a save added or corrected since stops the step. Finish is the publish in progress, answered for its person, the workspace's owner and whoever may accept it; each step needs an Editor or an Owner there (decision 20).
- **A step that is refused** (an error, the space's policy, a change on `main` that overlaps) stops the publish there, with the sentence. Nothing before it is undone, nothing after it runs, and Finish tries again once the cause is fixed.
- **Refused before step 1:** a space your branch moves things into that was archived or deleted after your branch began ("globex-apac was archived on 16 Dec, after your branch began: restore it, or move Order somewhere else"); a definition another branch already moved away (Part 8); a merge question unanswered.
- **The per-space Publish, Discard and Take out** of a branch whose structure touches that space are refused, with "Your branch changes spaces: publish it as one, from the banner" (decision 9).

---

## Part 7 · One review card for the whole branch

```
Needs you › asked of you
┌───────────────────────────────────────────────────────────────────────────────────────┐
│ Priya: new space globex-eu, 12 definitions moved from client-globex,                  │
│ client-globex renamed Globex US                                    asked 18 Dec 10:30 │
│                                                                                       │
│  New space    globex-eu · opens for Lee (Owner)                                       │
│  Moves        client-globex → globex-eu: Order, Region, Refund, OR-001 (came with     │
│               Order), … (12) · the source shop_db copied into globex-eu, kept in      │
│               client-globex too · Order in the area Sales                             │
│  Left behind  Order, as a retired stub (Campaign links to it)                         │
│  Pointed      client-northwind › NW-3 now names globex-eu:entity:Order                │
│  Rename       client-globex → "Globex US"                                             │
│  Other saves  client-globex: 1 · globex-eu: 0                                         │
│  After this   0 errors · 1 warning                                                    │
│                                                                                       │
│  [ Accept and publish ]     Not now, with a reason                                    │
└───────────────────────────────────────────────────────────────────────────────────────┘
```

- **Accepted by** an Editor or Owner in every space it touches, or the workspace's owner. A new space on the branch counts as touched; the person must open it (an "every space" Editor or Owner does). A merge needs the workspace's owner (decision 8).
- **With `--require-review`,** never your own: the banner says Ask for review where Publish was. The owner's login token never accepts a branch of nobody on the team, whatever name is typed.
- **Accept carries what was seen:** the card's `seen`; a branch changed since is looked at again first (decision 21). A save a space's policy holds is listed with Take it out (decision 22).
- **Other saves:** per space, the saves on the branch that aren't the change of structure's own (page edits, an AI's); they are published with it. **After this:** the errors and warnings the spaces it touches would hold, checked with the branch laid over `main`.
- **The header's chip** ("Branch · 3 · Publish") in a space the branch's structure touches opens the banner's one Publish (or Ask for review), not that space's own.
- **The banner** on every page of the workspace, for its person, only while their branch changes spaces:
  ```
  Your branch changes spaces · new globex-eu · 12 moves · 1 rename   Publish   Update my branch   Undo…
  ```
- **Where it starts** (walk 5): Move to… on a definition's page (an entity, a word, a metric or a function on the Logic page, a guardrail, an action); New space on my branch, Split… and Merge into… in the header's ⋯ menu, where the person may change the space. No bar on every Home.

---

## Part 8 · Others keep working while you restructure

**Update my branch** (it exists) also follows moves:

| On `main`, since your branch began | Update my branch |
|---|---|
| Sam changed `Order` in client-globex; your branch moved `Order` to globex-eu | His change follows it to globex-eu by itself. |
| …and you also changed `Order` in globex-eu | A clash, named, with both sides shown: "Order was changed on main in client-globex (description) and on your branch in globex-eu (description): keep yours, or take main's." |
| Somebody added Coupon to client-globex, which your branch splits | It stays where it is. The update says "3 new things in client-globex since you started: Coupon, Voucher, Gift card. Move any?" |
| Somebody added something to client-globex-eu, which your branch merges away | It is moved too (Part 4). |
| Sam's branch moved `Order` to globex-apac and was published | Your move of `Order` is a clash: "Order was moved to globex-apac by Sam's branch (published 16 Dec). Undo your move, or move it on from globex-apac." The second branch to publish gets it, whichever began first. |
| Something in client-globex now links to `Order` | Your branch leaves a retired stub instead of removing it (Part 3). |

---

## Part 9 · Where it is kept

**At the workspace's level, beside `team.json`**, as the workspace's own files (`.lorefile/workspace-<what>.json`, the names a workspace kept in a bucket saves with its lists), never in a space's YAML and never in git:

| Record | What it holds |
|---|---|
| `workspace-branch-<id>.json` | One person's structure changes: their new spaces (with "who opens it"), moves, merges (with their clash choices and the people question), the ask for review. |
| `workspace-publishing.json` | The publish in progress: whose branch, who publishes, each step and whether it is done. One at a time per workspace. |
| `workspace-moving-<id>.json` | A move under way: what each space's save writes and the entries the record gets. Gone once every save is in; any server that finds it finishes it (each save is found again by its `Lorefile-Move:` line), or takes back what went in when a step is refused. |
| `workspace-suggested-<id>.json` | An AI's suggested move, merge or split, waiting for a person (Part 10). |

```json
{ "version": 1, "draft": "priya", "person": "Priya", "began": "2026-12-15T09:02:11Z",
  "spaces": [ { "id": "globex-eu", "name": "globex-eu", "open": [ { "name": "Lee", "role": "owner" } ] } ],
  "moves": [ { "id": "m-3f2a91c0", "kind": "entity", "name": "Order", "from": "client-globex", "to": "globex-eu",
               "stub": true, "pointed": [ "client-northwind:NW-3" ], "by": "Priya via page", "at": "…" } ],
  "merges": [] }
```

- A record is read and written whole, "only if it is still the version I read", so two servers never both change it.
- **One interface for the bucket** (`structure::Records`): read, write-if-unchanged, remove, list. This release fills it for a plain folder; a bucket saves the same files with its lists (slice B). Nothing else in this work reads a path.
- **A workspace kept in a bucket** (slice B) saves one space per request. So every change of structure is a run of saves, each of one space or of the workspace's own files (`structure::Saves`; on a bucket each is one `home.write`): a move is its record of the move under way, one save for each space, then the person's record; a new space is its record, then the space with its list entry; Publish is one save per step and one per write of its record (decision 16).
- **Which space is archived** is read from slice B's list on a bucket (state `archived`), from the access lane's list on a plain folder: on a bucket `.lorefile/spaces.json` is slice B's list of spaces, never the access lane's archived list (decision 17).
- **The definitions themselves** stay where My branch keeps them: on `drafts/<id>` in each space. The record only ties them together.

---

## Part 10b · The command line

The same, on the folder (access is the server's: there the person is everybody's Owner, as `lorefile mcp` over stdio is):

```
lorefile space new globex-eu --as Priya [--from template:saas] [--open Lee=owner]
lorefile space move client-globex entity:Order entity:Region --to globex-eu --as Priya
lorefile space split client-globex Order Region --new globex-eu --as Priya
lorefile space merge client-globex-eu --into client-globex --as Priya
lorefile space update --as Priya
lorefile space status --as Priya            # the card, and a publish under way
lorefile space publish --as Priya --by Lee  # or finishes one under way
```

---

## Part 10 · AIs

An AI may suggest a move, a merge or a split through `/mcp`, with `propose_patch`:

```
propose_patch  op: move         { names: [{kind, name}], to, reason }
propose_patch  op: merge_space  { into, reason }                (space: the one merged away)
propose_patch  op: split_space  { new_space, names: [{kind, name}], reason }
```

- **It always waits for a person,** like `add_template`, whatever the connection may write. The answer says so: "Suggested: split client-globex into globex-eu with 12 definitions. It waits for Priya on the page; nothing changed."
- **A move is checked when it is sent** (S14), as the preview checks it, against `main` and the person's branch: one that can't go says what it needs ("This move can't go as it is: … move the entity Order too. Send the move again with what it needs in `names`."), and nothing is kept.
- **The description tells AIs to move, never to copy** (S13): "To put a definition in another space, send move: never an add there and a delete here, which makes a second definition and loses who decided it."
- **An archived space isn't there** to an AI, over HTTP or stdio (S15): not in `spaces`, and `summary` answers "no space named '…'". A stdio session reads the list once, when it starts.
- **Accepting it is when any new space is made,** on the branch of whoever accepts it.
- **Who may suggest:** Suggester or better in every space it names, as a move needs. A Reader is refused with access Part 5's sentence.
- The tool's description says each op, and that it waits for a person.

---

## Decisions

1. **What "on your branch" means across spaces.** Chosen: your branch in each space it touches (`drafts/<id>`, as My branch) plus one record at the workspace's level that ties them together. Alternative: one git history for the whole workspace. Reason: each space has its own history, its own bucket file and its own Publish today (code-forced); the record is the one thing that spans spaces, and it holds no definition.

2. **A new space on a branch.** Chosen: its folder is made at once with a blank manifest on its `main` and its history begun, and the record marks it "on a branch"; only its person, the owner and whoever could accept the branch see it. Alternative: keep it inside the record until Publish. Reason: the maker's AIs and page then read it through the same per-space machinery as every space (code-forced: My branch lays a branch over a space that exists); Discard removes the folder, which nobody else saw.

3. **Rename.** Chosen: an edit of the manifest's `name:` on the branch; the id stays. Alternative: change the id (the folder). Reason: tokens, people's access, `uses:` and rules name the id; the access lane's rename keeps it too.

4. **A move keeps its identity.** Chosen: a move id, one record entry, a commit on each side naming it, History on both sides. Its grade is given again at Publish. Alternative: a remove and an add. Reason: a reviewer sees one move, and Update can follow a change to it.

5. **What a move leaves behind.** Chosen: nothing when nothing names it; a retired stub, `use: <space>:<kind>:<name>`, when something in the old space still names it or a space builds on the old one. W163 reads a `space:kind:name` in `use:` as written. Alternative: always a stub; or never, refusing the move. Reason: nothing built on it breaks; format 5 already has `retired:` and the reference form, so no new key (code-forced: a link can't name another space's definition). An older Lorefile shows W163 on the stub: a warning, never a refusal.

6. **What a merge leaves in the merged-away space.** Chosen: its files as they were; it is archived whole at Publish. Alternative: remove what moved, then archive. Reason: Restore gives it back whole, and a remove there would be a save nobody reads (it is archived next).

7. **A space that both gains and loses on one branch.** Chosen: allowed; its Publish is split in two saves: step 2 publishes everything on the branch there but the saves that take a moved definition out of it (My branch's "publish some saves", which lines the rest up after), and step 3 publishes what is left. Alternative: refuse it. Reason: a swap (X from A to B, Y from B to A) is a real case, and two saves of one space keep "every add before any remove". Code-forced: when a later save on the branch changed the same lines as the save that takes a definition out, step 2 can't publish without it and stops with "press Update my branch" (rare: a person edited the file a definition just left).

8. **Who accepts a merge.** Chosen: the workspace's owner, since a merge archives a space and archive is the owner's. Alternative: an Owner of the merged-away space. Reason: one rule for archive, straight away or at Publish.

9. **Per-space Publish of a branch that changes structure.** Chosen: refused there, with a sentence pointing at the banner's one Publish; plain edits in a space the structure doesn't touch keep their own Publish. Alternative: publish that space alone. Reason: publishing the old home before the new one would leave a definition in neither.

10. **Publish order and resume.** Chosen: the five steps, each one space's save, a workspace-level "publish in progress" record any server finishes; each step is checked against what is there before it runs again. Alternative: one save across spaces. Reason: a bucket can't swap two files together (#110, slice B decision 12).

11. **Update my branch follows moves.** Chosen: a change on `main` to a moved definition follows it unless you changed it too (then a clash, both sides shown); new things in a split space stay and are named; new things in a merged-away space move; a definition another branch moved away first is a clash for the second to publish. Alternative: refuse the update. Reason: others keep working; nothing is lost and nothing is decided silently.

12. **One card.** Chosen: one card for the whole branch, accepted by an Editor or Owner in every space it touches or the workspace's owner; `--require-review` never your own. Alternative: a card per space. Reason: a split is one decision; accepting half of it would leave definitions in neither place.

13. **Archived or deleted after the branch began.** Chosen: Publish refused, with the sentence to restore it or pick another space. Alternative: publish into it anyway. Reason: an archived space is hidden from everybody but the owner; moving definitions into it hides them.

14. **AIs.** Chosen: `move`, `merge_space` and `split_space` ops of `propose_patch`, always waiting for a person; Accept puts it on the accepter's branch and makes any new space then. Alternative: straight onto the AI's person's branch. Reason: a new space and a change of structure are a person's to make (rule 11); the AI suggests.

15. **The bucket.** Chosen: every workspace-level read and write goes through one interface (`structure::Records`) this release fills for a plain folder, with the records named as a workspace's own files (`workspace-*.json`), which slice B saves with the lists. Alternative: read the files by path. Reason: the bucket keeps the same files with no bucket code; nothing else changes.

16. **On a workspace kept in a bucket.** Chosen: every change of structure is a run of saves, each one `home.write` of one space or of the workspace's own files (`structure::Saves`); the request that makes them isn't one save of its own (`Does::Steps`), it brings in every space's news first, and each save brings in what came since. A move keeps a record of the move under way (`workspace-moving-<id>.json`) before its first save, and each save is found again by its `Lorefile-Move:` line, so a bucket's retry, or a server finishing what another began, never makes it twice. A new space on a branch is listed `branch` (by its person) in the save that makes it, `live` at Publish's step 1. Alternative: one save across spaces. Reason: slice B saves one space per request (its decision 12); a half-saved move is the one thing this work must never leave. Code-forced: a move is several saves, so between them a server may stop: the record of the move under way is what lets the next one finish it.

17. **Archived, on a bucket.** Chosen: read and written through slice B's list of spaces (state `archived`); on a plain folder through the access lane's (`workspace::archive`). Alternative: the access lane's on both. Reason (code-forced): on a bucket both lanes name `.lorefile/spaces.json`, in two layouts that each refuse the other's keys; reading the access lane's there fails closed (every space hidden from everybody but the owner), and writing it would overwrite slice B's list. Said to the parent session as a clash between the two lanes, to settle in one of them. Settled the same day in slice B: one list of spaces for both, on a plain folder too (`src/space_list.rs`); `publish::archived` and `archive` now call `workspace::is_archived` and `workspace::archive`.

18. **One event for a published change of structure.** Chosen: `structure_published` (`Event::StructurePublished`, experimental), the workspace's, beside each space's `space_changed`: whose branch, who published it, the card's first line, and the spaces made, moved, merged, renamed and archived, in words. Alternative: only `space_changed` per space. Reason: an app mails one message for one decision.

19. **The command line.** Chosen: `lorefile space new | move | merge | split | update | status | publish --as <person>`, on the folder, the person everybody's Owner there. Alternative: none. Reason: what the page and `/mcp` do, a terminal does too; access is the server's (access spec, Part 13 watch 2).

20. **A Publish goes only where its record says, by whoever may publish there** (security review, B2). Chosen: the steps come from the spaces the record touches (a rename counts only in one of them; a rename anywhere else is that space's own edit), and each step that writes a space is refused unless whoever publishes is an Editor or an Owner there, or the workspace's owner. Alternative: every space whose `name:` the branch changes. Reason: a person's branch in a space they may only suggest in never reaches `main` that way.

21. **A Publish publishes what was accepted, no more** (security review, B3). Chosen: when it begins, the publish pins each space's saves on the branch (`<save id> <last commit>`); a step refuses a save added or corrected since ("changed since this publish began: Cancel the publish, then publish it again or ask for a review again"). Update my branch's own saves are pinned as they are made, so "Update my branch, then Finish" still works. An Accept carries `seen` (the card's short word for the branch as shown); one that no longer matches, or a branch changed since its ask, is refused ("look at it again"). Finish takes the publish in progress, never a branch the body names, and is answered by its branch's person, the workspace's owner or whoever may accept it; to anybody else there is none. Alternative: pin commits (then Update would stop every Finish). Reason: what a reviewer accepted is what lands.

22. **Cancel, and Take out from the banner** (security review, S5). Chosen: the branch's person, the workspace's owner, or whoever may accept the branch (who may have begun the publish by accepting it) may Cancel a publish in progress: the steps done stay done, nothing is in neither place, and Publish (or an Accept) begins it again. A save a space's policy holds is named before step 1 ("hr's policy holds 1 save on your branch… take it out"), and the card lists it with Take it out (`/api/structure/take_out`), never one of the change of structure's own saves. Alternative: hold the whole publish. Reason: one AI save must not stop every structure publish in the workspace.

23. **Who reads what of a change of structure** (security review, B4, S2, S4, S6 and nits; engineering review, S2, S3). Chosen: a failed structure request carries the publish in progress only to whoever the GET shows it to; somebody who may only read, everywhere, changes no space (403); the owner's login token can't accept a branch whose person is nobody on the team (its own), whatever name is typed; an AI's suggestion is answered only by somebody it is for, who may suggest in its space; a stub names its new home (`use:`, "Moved to globex-eu.") and the commits name the other space only when everybody on the team who opens the one opens the other, else "Moved to another space."; a merge names who opens the merged-away space only to the workspace's owner and its Owners (others see how many); a caller who otherwise reaches every space gets an AI reach that leaves branch spaces out; a branch space the workspace's list marks `branch` (a plain folder's list now does too) and no readable record accounts for is hidden from everybody but the owner (fail closed); the move preview loads nothing of a space the caller may not change; `propose_patch move` answers a private definition as one that isn't there. Alternative: show the new home's name and let readers see it. Reason: access per space, Part 4: a client's space isn't named to people who can't open it.

24. **The per-space Ask and Accept of a branch that changes spaces** (engineering review, B1). Chosen: refused with decision 9's sentence, like Publish, Discard and Take out; such asks are left out of the space's Needs you; the page's Ask and Publish open the branch's one card. Reason: an Accept in one space could leave a moved definition in neither place.

25. **Every structure write is a save** (engineering review, B2; security review, S3; E-S6). Chosen: Ask for review, Not now and setting an AI's suggestion aside go through `Saves` like every other structure write, and the records refuse a change outside a save on a bucket's working copy, as the list of spaces does. A space made on a branch asks first about an id still on somebody's list (clear, or keep: the workspace's owner only). `team.json` is version 2 while a space is on somebody's branch, so an older Lorefile signs nobody in but the owner. Reason: nothing is lost under two servers, and nothing an older Lorefile can't read is shown or published by it.

---

## Tests

- **Priya's week, end to end** (`tests/structure.rs`, over HTTP): new space on her branch, unseen by Sam and listed for Dana; a split of 12 definitions with one stub; Sam's change to `Order` on `main` followed by Update; the rename; Ask for review; Lee accepts; five steps; every definition in exactly one live place; Sam's picker shows globex-eu.
- **An interrupted publish finished by another server:** step 2 done, the server stopped; a second server on the same folder shows "Publishing… 2 of 4" and Finish completes it; nothing in neither place at any step.
- **Each clash:** a change on `main` to a moved definition you also changed; new things in a split space ("Move any?"); new things in a merged-away space moved at Update; two branches moving one definition (the second refused); merge name clashes, each of the three choices.
- **Access in both spaces:** a move needs Suggester or better in both; a Reader is refused with the sentence, nothing written; a new space on a branch is hidden from a person who couldn't accept it.
- **`--require-review`:** Priya can't publish her own; Lee accepts.
- **AIs:** `move`, `merge_space` and `split_space` are queued and change nothing until a person accepts; a Reader's AI is refused.
- **On a bucket** (`tests/structure_bucket.rs`, the real program on the stand-in bucket): Priya's week (a space on her branch listed `branch`, the move, Sam's change followed, Publish, a server that opens the bucket after has it all, list `live`, records gone); an interrupted publish finished by a second server (step 3 refused, the server killed, a second server on an empty folder shows "2 of 3 steps", Update, Finish; a third server has both changes and one place for the definition).
- **A space that both gains and loses** (four steps, add to both then remove from both), **the preview** (a move that can't go alone names what it needs; a preview writes nothing), **the card's lines**, **the event**, **a template start**, **a changed merge choice**, and **the command line** (`tests/structure.rs`).
- **The release review's findings** (`tests/structure.rs`): an entity takes its guardrails, words, a link in a file of its own (and that link's guardrail), the source it reads (copied) and its area, and its stub asks nothing; keep both, renamed, points what the merge moved at the new name and back; the words people and AIs are given (move not copy, a move checked when an AI sends it, no `uses:` hint, "an entity", a move up into a base is promote's, a split keeps the typed name); the page (a metric moves as a metric, the ⋯ menu, no pre-filled name); a Services space merges into a SaaS one, an archived space is gone over stdio, and `space --help` says every command.
- **The engineering and security reviews** (`tests/structure.rs`, written failing first): a branch that changes spaces is never asked or accepted in one space; a Publish goes only where its record says and where the publisher may; only its person or a reviewer finishes it, only what was accepted, and failed requests tell nothing of it; the owner never accepts their own branch under another name; an id still on somebody's list asks first; an AI's suggestion is answered only by whoever could see it; a held save is said first, taken out, and a publish cancelled; a stub names its new home only when everybody who reads the old one opens it; branch spaces stay hidden from AIs and when a record can't be read; the preview, the AI and the merge card tell nothing more; `team.json` is version 2 while a branch makes a space. On a bucket (`tests/structure_bucket.rs`): an ask and a Not now go into the bucket and a second server sees them. The access canary (`tests/team_access.rs`) asks every structure route.
- Unit tests: the record's write-if-unchanged; a long branch id's record name; who sees a space on a branch; a stub's text; a rename; W163's sentence for a definition moved to another space, and a stub's questions not to settle.

---

## Build steps

1. The record and its interface (`src/structure/records.rs`), the plan types, and hiding a space on a branch (`Reach`).
2. A move: plan both sides, stub, pointers, commit on both branches (`src/structure/moves.rs`).
3. New space, split, merge (with clashes and the people question).
4. Publish: the step plan, the publish-in-progress record, resume (`src/structure/publish.rs`).
5. Update my branch following moves (`src/structure/update.rs`).
6. The card, the HTTP routes (`/api/structure/*`), the per-space guards.
7. The page: Move to… with its preview sheet, Merge into…, Split…, New space on my branch (blank or templates), the banner, the header chip, "Publishing… · Finish".
8. `/mcp`: the three ops, queued for a person.
9. A workspace kept in a bucket: `Saves`, the record of a move under way, list states; the event; the command line.
10. Tests, docs.

## Not in this spec

- Moving sources, areas, field sets, questions and bindings (a merge lists them as staying in the archived space).
- Changing a space's id.
- A move up into a base: that stays promote (#75).
- An MCP tool to publish or undo a branch's structure: the page and the command line do those.
