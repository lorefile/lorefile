# Spec: A workspace kept in a bucket (slice B of access per space)

Written 2026-12-18 for Vinay to decide on. **Status: Decided 2026-12-18 by Vinay: every recommended answer accepted (all 14). Built 2026-12-18 on `claude/lane-bucket-4aaed4` for the next release; not released.** It is slice B of [access per space inside one workspace](2026-12-18-access-per-space-in-workspace.md) (decision 13 there): its own short spec, and a trial on the stand-in bucket before it is built, in the same release as slice A.

**Base:** `claude/spec-templates` at `ee7ac38` (0.4.26 and the two specs decided on 2026-12-18). Spec, plus one trial that is a test (`src/bucket/trial_workspace.rs`, ignored unless asked for). No feature code. Line numbers are `ee7ac38`'s.

**Builds on:**
- [#110, a space in a bucket](2026-12-10-issue-110-bucket.md): the folder is a working copy; each save swaps one small file, `current.json`, "only if it is still the version I read".
- [#115, a pass the app lends](2026-12-11-issue-115-bucket-pass.md): one `Opening` for every space a process opens.
- [Access per space](2026-12-18-access-per-space-in-workspace.md), Part 11: the four things this slice must do.

**What Part 11 asks of it:**
1. Each space still saves by itself, with one swap of its own `current.json`. #110's rule is untouched.
2. The workspace's people, tokens and connections are saved once for the workspace.
3. A bucket that holds one space today opens as a workspace of one space, with no copy step, and gains spaces later.
4. Spaces of one workspace may build on each other. Nothing outside the workspace is read.

**In one line:** the first space stays exactly where it is in the bucket, with the people, tokens and connections; every other space gets a `current.json` of its own in a folder under `spaces/`; and one small list, named in the first space's `current.json`, says which spaces there are.

Examples are made up: the agency **acme**, with Dana (the owner), Sam (a developer) and Priya (an analyst); its spaces `acme`, `acme-dev` and `client-globex`; its bucket `gs://restaurant/acme`.

---

## The bucket, before and after

```
TODAY (0.4.26): one space per bucket folder         AFTER: one workspace per bucket folder

gs://restaurant/acme/                               gs://restaurant/acme/
  current.json   acme: branches, cards, log           current.json   acme: branches, cards, log          (as today)
                 + people, tokens, connections                       + people, tokens, connections      (as today)
                                                                     + "spaces.json": "state/9c1e…"     (one new line)
  main/  drafts/  proposals/  state/                  main/  drafts/  proposals/  state/                 (as today)
                                                      spaces/5d2f0a…/current.json   client-globex: branches, cards, log
                                                      spaces/5d2f0a…/main/  drafts/  proposals/  state/
                                                      spaces/a8137c…/current.json   acme-dev: …
                                                      spaces/a8137c…/main/  …

  "New space": refused                               state/9c1e… (spaces.json, named by what it holds, never changed):
  (--bucket keeps one space)                           { "first": "acme",
                                                         "spaces": { "client-globex": "spaces/5d2f0a…",
                                                                     "acme-dev":      "spaces/a8137c…" } }
```

The folder on a server, its working copy:

```
TODAY                                                AFTER
lorefile serve --dir ./acme --bucket …               lorefile serve --dir ./acme-co --bucket gs://restaurant/acme

./acme/                                              ./acme-co/
  ontology.yaml  types/  .git                          .lorefile/   team.json  tokens.json  oauth.json  oauth.key
  .lorefile/  team.json  tokens.json  oauth.json …                  sign-out  auth.toml       the workspace's: one copy
              bucket/  lock  known.json  trying.json                bucket/  lock  trying.json  one per working copy
                                                       acme/           ontology.yaml  types/  .git  .lorefile/bucket/known.json
                                                       client-globex/  ontology.yaml  types/  .git  .lorefile/bucket/known.json
                                                       acme-dev/       …
```

Each space keeps its own history (its own `.git`), as each space in a bucket does today. The workspace's sign-in files are where a server of several spaces keeps them today: in the served folder's `.lorefile/`.

---

## What is true today

Checked on `ee7ac38`:

| Question | Today |
|---|---|
| Can `--bucket` keep a folder of several spaces? | No: refused in a sentence (`src/bucket/home.rs:418-420`, #110 decision 1). |
| Can a space in a bucket build on another? | No. Its folder is marked as standing alone (`rules::alone`, `home.rs:452`), so `uses: [{ space: … }]` reads nothing beside it (`src/compose.rs:135`, `:229-233`), and a space that uses one is refused at the start (`stands_alone`, `home.rs:265`). |
| What is in `current.json`? | One space: its branches and their packs, its cards, `private/`, the activity log, and the lists of who may come in: `team.json`, `tokens.json`, `oauth.json`, `oauth.key`, `sign-out` (`ACCESS`, `src/bucket/current.rs:17`), with the "last here" files beside them (`SEEN`, `:21`). |
| Can a later Lorefile add something to `current.json` that an older one keeps? | Yes, as a plain name under `files`: an older Lorefile keeps a plain name it doesn't know in the bucket and never writes it into its folder (`place_ok`, `place`, `current.rs:329-358`). Flags (0.4.22), usage (0.4.23) and settled suggestions (0.4.24) were added that way. A new key at the top of the file would be lost: `Current` keeps no key it doesn't know, so an older Lorefile's next save drops it. |
| Where is a space in the bucket? | Wherever its `Home` is pointed: the address's folder is a parameter (`Google::open(bucket, folder, opening)`, `src/bucket/google.rs:144`), and every space opened with one `Opening` shares its connections and its pass (#115). |
| What does a space's first save make? | Its history if it has none, and an `oauth.key` in its own `.lorefile/` (`src/bucket/home/meet.rs:136`), which goes into its `current.json` with the lists. |
| How does an app that embeds Lorefile keep a workspace? | As one space: its working copy is a folder with `ontology.yaml` at the top, so the space's id is the folder's name, which is the workspace's id (`Registry::discover`'s `single`, `src/spaces.rs:884-887`); its bucket address ends with the same id. |

---

## Acme's case, before and after

**Before (today).** Acme's server keeps `acme` in `gs://restaurant/acme`. Dana presses New space and types "client-globex": "this server was started on one ontology folder … start it on a folder that contains them". There is nowhere in the bucket for it.

**After.**

```
Dana, server 1     New space  client-globex                 → made. The bucket gets spaces/5d2f0a…/, and the
                                                              first space's current.json gains one line.
Server 2           its next look (within 2 seconds)         → client-globex is in the picker there too.
Sam, server 1      publishes "Deploy window" in acme-dev    → one swap of spaces/a8137c…/current.json
Priya, server 2    saves a suggestion in client-globex      → one swap of spaces/5d2f0a…/current.json
                   at the same moment                          neither waits for the other, nor tries again
Dana, server 2     adds Lee to the team                     → one swap of acme's current.json: the team is in one place
An old server      still on 0.4.26, on the same bucket      → serves acme as before, keeps the new line,
                                                              never sees the other spaces
```

---

## Part 1 · The layout

- **The first space stays where it is.** Its `current.json`, its packs and its files are where a one-space bucket keeps them. Nothing about it is copied, moved or rewritten. The page, the addresses and the picker show nothing different about it.
- **Every other space has a folder of its own**, `spaces/<number>/`, holding its `current.json` and its files exactly as a one-space bucket holds them. The number is random, given when the space is made (decision 2).
- **The list of spaces** is `spaces.json`: the first space's id and, for each other space, its id and its folder. Like every file but `current.json`, it is named by what it holds and never changed; the first space's `current.json` names it under `files`, so it changes with one swap of that file (decision 3).
- **The people, tokens and connections** stay in the first space's `current.json`, where they are today. No other space's `current.json` holds any of them, not even an `oauth.key` of its own (decision 4).
- **The first space's id**, while there is no list, is the last part of the bucket's address: `gs://restaurant/acme` → `acme`. The list records it when the second space is made, and it never changes after that.

## Part 2 · Saving

- **Each space saves by itself**, with one swap of its own `current.json`: #110's order of things, unchanged, once per space. Two people saving in two spaces on two servers never stand in each other's way.
- **One request saves one space.** Every kind of request this spec found changes one space (a promote queues its suggestion in the space it goes up to, and nothing in the one it leaves: #75 decision 4; a copy of a space reads the one it copies). A request that would change two spaces' files is refused before it runs, and a test pins it (decision 12). Making a space is the one request that writes two files, in Part 3's order.
- **The lists** are saved with one swap of the first space's `current.json`, as today. A change to the team and a save in the first space take turns on that file, as they do now; two servers' changes to the lists are lined up (`line_up`), so neither request is answered twice.
- **"Last here" times and sign-ins** that a request in another space leaves in the lists are saved after the space's own swap, and when that swap meets a newer file they wait in the folder for the next look, as an app's sign-in already does (`Home::access`).
- **A person removed on another server** (decision 5): before the swap of a space's `current.json`, the server asks for the first space's `current.json` "unless it is still the version my lists came from". If the lists moved, it brings them in, puts the folder back, and answers the request again, so somebody removed on another server is refused there too. One small extra call per save.
- **On one server, saves take turns** (decision 11): one lock for the whole working copy, as a one-space server has today. Reads share it.

## Part 3 · Making a space

Two steps, in this order (decision 6):

```
1. the new space's first save, into an empty spaces/<new number>/    (today's first save: "only if there is none")
2. one swap of the first space's current.json: spaces.json gains     (only if it is still the version read)
   "client-globex": "spaces/<new number>"
```

- **A server that stops between 1 and 2** leaves a folder that is on no list. Nobody reads it. What is on the list always exists.
- **Two servers make "client-globex" at the same moment.** Both do step 1, each at its own number. One swap goes in. The other reads the list again, finds the id taken, and says: "client-globex was made a moment ago on another server: it is in your picker." Its own folder stays in the bucket, on no list.
- **Two servers make two different spaces at once.** The second swap finds the list moved, reads it again, adds its own space and swaps again. Both spaces are listed; no request is answered twice.
- New space, its templates and "who opens it" are slice A's and the templates spec's. This part only decides where it lands.

## Part 4 · Opening and looking

- **A server on an empty folder** lays its working copy out as a workspace: the lists in `.lorefile/`, the first space in `<id>/`, then every listed space in a folder of its own, a few at a time. Spaces are read into memory when first asked for, as on plain folders (decision 7).
- **A server on today's kind of folder** (the folder is the space) goes on as it is: it serves the first space. When the bucket lists other spaces, its start lines and Settings › Storage say: "gs://restaurant/acme holds 3 spaces, and this server's folder holds the first one. To serve all of them, start it on an empty folder: lorefile serve --dir ./acme-co --bucket gs://restaurant/acme." New space there says the same.
- **A look** (at most every 2 seconds for reads) asks for the request's own space, the spaces it builds on, and the first space (the lists and the list of spaces): at most a few small calls, each answered "unchanged" with no body when nothing moved. A space made on another server is in the picker after the next look.
- **Before a save, the news of the space the request changes** comes in, with the first space's (the lists), and only those two can be put back (`Home::write_in`). The space is the one the request names, by id or name, else the one the page opens for its sender. What AIs read (0.4.23's `usage.json`) is written into that space with the save, and every other space's counts wait for a save of their own or for the timer. A change the request makes in any other space is no part of the save: that space's next look saves it, as a change made in a terminal is saved. Decided suggestions move out of the way only in a space the save changes, so a backlog in the first space never makes a save elsewhere "two spaces". A call that names no space, an AI app's, a step of a structure change, or the usage timer, still brings in every space and can put every space back (`Home::write`). *Found in the build, fixed after the release's review (S1, S5):* at first every save did this, which cost one bucket call, one look at the history and one look at the folder per space. With 50 spaces on the stand-in bucket, a save in one space took 459 ms and 53 bucket calls before the fix, and a page's two reads of the list of spaces took 0.67 ms; the lane's hand-over note has the numbers after.
- **The team's log** (`team-log.jsonl`, the access lane's) is the bucket's: saved with the lists, as the workspace's own files are, and put back with them when a save doesn't go in. So every server reads one log, a request answered again after another server saved first leaves one line, and a change that was not saved leaves none.
- **One `Opening`** for the whole workspace, as for a Host's spaces today: one pass from the app however many spaces there are.

## Part 5 · Spaces that build on each other

- **The workspace's folder stands alone, not each space** (decision 8): `rules::alone` marks `./acme-co/`, as a Host already marks the folder it is given. A space inside it reads the spaces beside it (`uses: [{ space: acme }]`), which are the workspace's own. `uses:` can't name a folder outside (`..` and absolute paths are refused today), so nothing outside the workspace is read.
- **A space's bases are brought in before it is read**, and a save in a space is checked against its bases as they were brought in. A base published on another server a moment later doesn't undo that save: the same as on plain folders, where Part 6 of the access spec already warns that a base's change "may make a blocking guardrail stop less" in a space built on it.
- **A space can only build on a space of its own workspace.** The canary test of slice A gains a space beside the working copy, outside the workspace, holding a word found nowhere else.

## Part 6 · An existing one-space bucket, and an older Lorefile

- **No copy step.** A bucket that holds one space is a workspace of one space as it is. Nothing in it is rewritten when a newer server opens it; the trial checks that opening it writes no file at all.
- **It gains spaces later** with Part 3: the first new space adds one line to the first space's `current.json` and new files under `spaces/`. Every file that was there stays, byte for byte.
- **An older Lorefile on a workspace's bucket** (decision 10) opens the first space as today, keeps `spaces.json` in the bucket (a plain name it doesn't know), and never sees the other spaces. Its saves keep the list (the trial's second test: 44 saves by today's code while 20 spaces were added). Once anybody's access is limited (slice A's `team.json` version 2), it signs nobody in but the owner. A first space that builds on another space fails to load there, with its sentence.

## Part 6b · Room for rename, archive, spaces on a branch, delete, and a publish across spaces

*Added during the build, 2026-12-18, at the release's ask: the owner added these to the release, and other lanes build
them. The bucket only leaves room, so they fit without moving a file.*

`spaces.json` gives each space an entry, and keeps the folders of spaces deleted for good:

```json
{ "first": "acme",
  "spaces": { "acme":          { "name": "Acme Co" },
              "client-globex": { "folder": "spaces/5d2f0a1b2c3d4e5f", "name": "Client Globex" },
              "launch":        { "folder": "spaces/0123456789abcdef", "state": "branch", "by": "Sam" },
              "old-client":    { "folder": "spaces/a8137c0011223344", "state": "archived", "by": "Dana",
                                 "at": "2026-12-18T09:00:00Z" } },
  "retired": ["spaces/ffeeddccbbaa9988"] }
```

- **One list, one meaning** (fixed 2026-12-18, after the access lane's archive and this list were found to share the
  path `.lorefile/spaces.json` in two layouts that refused each other's keys). This is the workspace's list of spaces on
  a plain folder too (`src/space_list.rs`): there it has no `first`, no folder and nothing retired, and a space it
  doesn't name is live. Archive, restore and delete for good (`workspace::archive`, `restore`, `delete`, and the page,
  the command line and the library that call them), the page's and `/mcp`'s reach (`page_reach`, `caller_reach`) and the
  structure lane's merge all read and write it. The access lane's first shape, `{"version": 1, "archived": [...]}`, is
  read into it, and the next change writes it as this. A list that can't be read is said: every `/api/…` and `/mcp`
  request is answered 503 with why and the file's name, the owner's too, rather than every space hidden or none
  archived.

- **Rename** changes `name`, never the id or the folder.
- **State**: `live` (left out), `branch` with whose, or `archived`. The bucket keeps every listed space alike: who sees which is the access rules' to read.
- **Delete for good** takes the entry off and puts its folder in `retired`, which no new space is ever given. Only an archived space, never the first. Its files stay in the bucket, for a step of their own; every server closes it and moves its folder aside at its next look.
- **A key or a state this Lorefile doesn't know** makes the list unreadable, so nothing it says about who sees a space is passed over.
- **The workspace's other files**: any `.lorefile/workspace-<what>.json` in the workspace's folder is saved once, with the people, tokens and connections in the first space's `current.json` (a list of archived spaces kept that way on plain folders too, a publish across spaces that is under way). Two servers' saves of one clash, and the second request is answered again.
- **For the other parts of Lorefile**: archive, restore and delete go through `workspace::archive`, `restore` and `delete`, which work on both; `bucket::listed(root)` reads a bucket's list (`Ok(None)` when `root` is no workspace kept in a bucket, `Err` when its list can't be read); `bucket::relist(root, id, |l| …)` changes a name, a state or whose branch, inside a request that saves, and may list a space the same request is making; `bucket::unlist(root, id)` deletes for good. A publish across spaces runs as single-space saves, one `Home::write` each (as the usage timer runs one), in the order add first, remove after, with its record in `workspace-publishing.json`, so any server can finish it.

## Part 7 · An app that embeds Lorefile

- `Host::answer(name, dir, Some(address), ask)` takes a folder of spaces with a bucket: `name` is the workspace, `dir` an empty folder or a workspace's working copy, `address` the workspace's place in the bucket. `/s/<id>/…` in the request picks the space, as on plain folders (decision 13).
- Nothing new in the API: `ServeOptions::bucket`, `bucket_pass` and `Host` are as they are; a folder of spaces is no longer refused.
- **Moving an app's existing workspaces** (decision 14): nothing moves. Each existing bucket is a workspace of one space whose first space keeps its id (the workspace's). The app lays out new working copies as a workspace (no `ontology.yaml` at the top), and a workspace gains its second space the first time somebody makes one.
- What one hosted app must change is in its own note, outside this repository.

---

## Part 8 · Decisions

Each was a recommended default for Vinay to confirm; all were accepted on 2026-12-18.

1. **Where the other spaces go.** Chosen: each space after the first has its own `current.json` in `spaces/<number>/` inside the workspace's folder in the bucket; the first space stays where it is. Alternative A: every space in one `current.json`. Alternative B: move the first space under `spaces/` too, so every space is laid out alike. Reason: A breaks requirement 1: two people saving in two spaces would stand in each other's way on every save, and #110 already needs up to 20 tries for one busy space. B is a copy step (requirement 3), and a server not yet updated would keep writing the old place.

2. **A space's folder is a number, not its id.** Chosen: `spaces/<number>/`, a random number given when the space is made; the list says which id is where. Alternative: `spaces/<id>/`. Reason: two servers making one id at once land in two places, and only one goes on the list (the trial's race); a rename later moves no file; and an id made again later starts empty, never inside an old space's files.

3. **The list of spaces.** Chosen: `spaces.json`, named by what it holds, which the first space's `current.json` names under `files` as a plain name, so it changes with one swap of that file. Alternative: a second small file swapped on its own (`workspace.json`), or finding the spaces by listing the bucket. Reason: a plain name is how 0.4.22 to 0.4.24 added flags, usage and settled suggestions: a Lorefile from before keeps it and leaves it alone, so an older server never drops the list. A second swapped file is a second thing to keep in step with the lists. A listing costs more with every file, and can't tell which of two folders for one id is the real one.

4. **The people, tokens and connections.** Chosen: saved once, where they are today, in the first space's `current.json`; no other space's `current.json` holds any of them, not even an `oauth.key` (today's first save makes one: the build stops that for every space but the first). Alternative: a `current.json` for the lists alone at the workspace's top, the first space moved under `spaces/`. Reason: no copy step, and it is today's code path: everything #110 and its fixes learned about the lists (nobody removed comes back, two servers' changes lined up, a list changed in a terminal) holds as it is. The cost: a change to the team and a save in the first space take turns on one file, as they do today.

5. **A save for somebody removed on another server.** Chosen: before a space's swap, ask for the first space's `current.json` "unless unchanged"; if the lists moved, bring them in and answer the request again. Alternative: no check: a request already on its way when the removal lands on another server is saved. Reason: today one swap carries both the lists and the space, and such a save is answered again (`Mine::clashes`). Keeping that costs one small call per save. What is left is the swap itself, a few tenths of a second, which is the same as a request that arrived just before the removal; the person's next call is refused either way.

6. **Making a space.** Chosen: the new space's first save into an empty, new folder, then one swap that puts it on the list; two at once with one id: the first swap wins, the other is told in a sentence and its folder stays on no list; two different ids at once: both listed. Alternative: the list first, then the space. Reason: a list that names a space with no `current.json` would stop every server that opens the workspace; in this order, what is listed always exists, and what a stopped server leaves is read by nobody.

7. **What a server fills, and when.** Chosen: at the start, the lists, the first space and every listed space, a few at a time; spaces are read into memory when first asked for; a space made elsewhere is filled at the next look. Alternative: fill a space only when a request first asks for it. Reason: with every listed space on disk, the server's list of spaces is its folders, as on plain folders, and a space's bases are always there before it loads. A space's files are text, small on disk; what costs memory (loading it) is already done only when asked. Worth looking at again if a workspace has hundreds of spaces.

8. **Building on each other.** Chosen: the workspace's folder stands alone, not each space; a space reads the spaces of its own workspace; a save is checked against its bases as they were brought in. Alternative: a save in a space also waits for "the base is still version N". Reason: a space doesn't own its base, and refusing saves whenever a busy base publishes would stall every space built on it; plain folders don't do it either.

9. **A one-space bucket.** Chosen: a workspace of one space as it is, with no step: the first space's id is the last part of the bucket's address until the list records it; a server started on an empty folder lays it out as a workspace; one on today's kind of folder goes on serving the first space and says how to serve the rest. Alternative: a server moves today's folder into a workspace's folder by itself; or a copy command. Reason: a working copy is a copy, and starting on an empty folder is how a server joins a bucket already (#110 decision 8); moving a folder somebody may also use with git would surprise them. Worth knowing: a server whose folder was named unlike its bucket's address (`--dir ./work --bucket gs://restaurant/hr`) called its space `work`; as a workspace it is `hr`, and a token limited to `work` reaches nothing. The start lines name any token or connection limited to an id the workspace doesn't have.

10. **An older Lorefile on a workspace's bucket.** Chosen: allowed: it serves the first space and keeps the list; no layout number changes. Alternative: raise `current.json`'s layout once a workspace has two spaces, so an older Lorefile refuses the whole bucket. Reason: during an app's rolling update old and new machines answer side by side for minutes; the first space keeps working there, and nothing an older server does can reach the other spaces, whose files it never reads. Slice A's `team.json` version 2 already makes it sign in only the owner once anybody is limited.

11. **On one server, saves take turns.** Chosen: one lock for the whole working copy, as one space's server has today; reads share it. Alternative: a lock per space and its bases. Reason: it keeps #110's order of things as it is, and it is what was tried; a save holds it for a few tenths of a second. A lock per space is a later change if one server's saves start to queue.

12. **One request, one space.** Chosen: a request saves at most one space's `current.json`, plus the lists' bookkeeping in the first space's; a request that would change two spaces is refused before it runs, and a test pins that none does. Making a space is the one exception, and its two writes go in Part 3's order. Alternative: a save across two spaces, as two swaps. Reason: two swaps can't go in together, and half a save is what #110 was built never to leave.

13. **The app's `Host`.** Chosen: one Host name per workspace, given a folder of spaces and the workspace's address; the request's path picks the space. Alternative: one Host name per space. Reason: who opens what (slice A) is decided per workspace, and an app already keeps one name per workspace.

14. **Moving an app's existing workspaces.** Chosen: nothing moves; each is a workspace of one space, and gains its second space when a person makes one. Alternative: a batch that rewrites every workspace's bucket before the release. Reason: requirement 3, and a batch over every customer's bucket is the riskiest kind of change, for no gain.

---

## Trial

Run on 2026-12-18, on this computer, with the stand-in bucket every bucket test uses (`tests/support/bucket.rs`: whole files, generations, "only if it is still version N", 10 ms a call). No real bucket and no Google project. The code is `src/bucket/trial_workspace.rs` (commit `64af61f`), two tests that are ignored unless asked for:

```
cargo test --lib bucket::trial_workspace -- --ignored --nocapture --test-threads=1
```

**What it stands on.** Each space is today's `Home`, unchanged, pointed at its own place: the first space at `acme/`, another at `acme/spaces/<number>/`. The one new step on the bucket, putting a space on the list (Part 3), is a small probe in the test: one swap of the first space's `current.json` that adds `spaces.json`, retried when the file moved. So the trial tries the layout and the order of saves for real, with the code that will do them. It does not try what the build adds around them (below).

**Test 1: three servers, two spaces, all at once.** One run:

```
1. server "old", on today's kind of folder, makes a one-space bucket: acme, Sam on the team, 2 publishes
2. server "a" opens it on an empty folder, as the first space of a workspace       → checked: no file written
3. "a" makes the space "globex": its first save under spaces/, then the list's swap → checked: every file of the
                                                                                     one-space bucket the same, byte
                                                                                     for byte; acme's current.json
                                                                                     changed by one line only
4. server "b" opens on an empty folder, and finds globex through the list
5. at the same moment:  old, a, b each publish R times in acme       (3 threads, the first space's current.json)
                        a, b each publish R times in globex          (2 threads, globex's own current.json)
                        old, a, b each add P people to the team      (3 threads, the first space's current.json)
                        a fourth server makes 3 more spaces, one after another
                        two more servers make "northwind" at the very same moment
6. server "c" opens on an empty folder: the first space, then every space the list names
```

Then it checks: every save a server was told went in is in what "c" has, in the right space; every save told "not saved" is not; everybody told "added" is on the team, and nobody twice; no other space's `current.json` holds a list; every space made is on the list once; of the two that made "northwind", exactly one was told it was made, and it is the one on the list; the first space keeps its number; no file of the one-space bucket went.

Ten runs, the last version of the test: four with R = 6 publishes and P = 3 people, two with R = 20 and P = 6 (three servers each publishing 20 times in the first space, as #110's "60 quick publishes"), and four where the stand-in breaks calls: one call in 17 gets no answer and is not done, one in 23 is done and its answer is lost.

| Runs | Saves told "saved" | Told "not saved" | Calls cut off | Answers lost (of them swaps) | Swap tries: the first space's file / the files under `spaces/` |
|---|---|---|---|---|---|
| 4 × R6 P3 | 39 each | 0 | 0 | 0 | 58 to 71 / 21 |
| 2 × R20 P6 | 117 each | 1 each, "Others are saving…" | 0 | 0 | 132, 144 / 54, 55 |
| 2 × R6 P3, calls broken | 39 each | 0 | 18, 20 | 13, 14 (4, 2) | 57, 65 / 22, 24 |
| 2 × R20 P6, calls broken | 118 each | 0 | 53, 44 | 40, 34 (9, 12) | 159, 138 / 69, 53 |

**What held, in every run:**
- **Nothing lost, nothing false.** 704 saves were told "saved", in both spaces and on the team, and every one is in the bucket. The 2 told "not saved" are not.
- **Two spaces save by themselves** (requirement 1). Globex's saves only ever swapped globex's own `current.json`, and never waited for the first space's traffic: the files under `spaces/` saw 1.15 to 1.5 tries per save (globex's two servers, and each new space's first save).
- **The team is saved once** (requirement 2). 9 or 18 people added on three servers at once in each run: all of them there, nobody twice, and no other space's `current.json` named a list.
- **No copy step** (requirement 3). Opening a one-space bucket as a workspace wrote 0 files in each of the 10 runs. Making the second space left every file of the one-space bucket as it was, and changed the first space's `current.json` by the one `spaces.json` line.
- **Making spaces** (decision 6). 50 spaces made, all listed; 10 races of two servers for one id, each with exactly one winner, and the loser's folder on no list (10 folders, read by nobody).
- **Broken calls** (#110's machinery, now in two places at once): 135 calls cut off and 101 answers lost, 27 of them swaps of a `current.json`; every save was still told the truth.

**Test 2: a Lorefile without workspaces keeps the list** (decision 10). Today's code saves the first space 44 times (40 publishes, 4 people) while another thread puts 20 spaces on the list in 36 to 51 swaps. At the end all 20 are on the list; today's code never wrote `spaces.json` into its folder; and a new server of today's kind fills an empty folder from that bucket and saves, with the list kept.

**How many times.** Three times on 2026-12-18 as the test grew: 6 runs, then 10, then 10 (the table is the last), and Test 2 each time. Every check held every time.

**What it found:**
1. **A key in every space.** Today's first save makes an `oauth.key` in the space's folder, so every other space's `current.json` held one (6 of 6, every run). Only the first space's is used. The build stops it (decision 4; Watch out).
2. **The first space's file is the busiest** (the cost of decision 4). It carries its own saves, the team and the list of spaces: 1.5 to 2 tries per save, against 1.15 to 1.5 for the files under `spaces/`. In the two heavy runs without broken calls, nine writers hit it in the same instant (three publishes, three team changes, the space-making thread and the two racers), and one save in each run was told, after 20 tries, "Others are saving the same thing right now, so this was not saved". That is #110's answer for any busy space today, and it was true: nothing of it went in. Real traffic is far lighter; if it ever isn't, the lever is decision 11's lock per space and taking the "last here" times off that file, not moving the lists.
3. **Nothing broke** in the layout or the order of saves.

**What it did not try** (each is a build step with its own test):
- The build's own pieces: one lock and one `trying.json` per working copy (in the trial each space had a lock of its own, so one server's two spaces saved side by side; with decision 11 they take turns); the lists in the workspace's `.lorefile/` (the trial kept them in the first space's folder, where today's `Home` looks); which space a request is in; one request, one space.
- The check for somebody removed on another server (decision 5).
- `uses:` between two spaces in a bucket: today's `Home` marks each space's folder as standing alone, so the trial couldn't (decision 8).
- `Host`, a real bucket, a release build's speed.

---

## Watch out

- **A new space's first save makes an `oauth.key`** (`meet.rs:136`), and the trial found one in every other space's `current.json`. Only the first space keeps one.
- **The lists' lock.** A `lorefile team add` in a terminal waits while a save is going on, by looking for `trying.json` beside the lists (`list_lock` in `src/bucket/mod.rs`). With the lists in the workspace's `.lorefile/`, the note must be there too: one per working copy (decision 11 makes that natural).
- **Every space folder says it is a working copy** (`.lorefile/bucket/known.json`), so a command in a terminal on `./acme-co/client-globex` is refused as it is today (`refuse_elsewhere`).
- **The first save lists the bucket's folder** and refuses files it doesn't know (`meet.rs:127-133`): the first space's first save must leave `spaces/` alone.
- **A space's history is its own repository.** A folder of spaces that is one git repository is refused with `--bucket`, as one space inside another repository is today (`meet.rs:341`), with the sentence naming the space.
- **Paths from `spaces.json` are data from outside**, as paths from `current.json` are: an id must be a space id (`slug`), and a folder must be `spaces/` and a number, or the list isn't used.
- **Nothing is ever deleted** from the bucket in this version (#110 decision 3): a space that lost a race stays as files on no list.
- **The cookie's name** ends with the bucket address's mark (`Home::mark`): one for the workspace, so signing in once covers every space, on every server.

## Tests

- **`tests/bucket_workspace.rs` (new; the real program, the stand-in):** the trial, as a test: a one-space bucket made by one server, opened as a workspace by two more on empty folders, which make a second space; all three save in both spaces and on the team at the same moment; a fourth server on an empty folder has every space, every save each was told went in, and nobody twice on the team. Also: a server on today's kind of folder goes on and says how to serve the rest; a stop between a new space's first save and the list leaves nothing listed; two servers make one id at once; `uses:` between two spaces of a workspace in a bucket works, and a space outside the workspace, with a word found nowhere else, is never read.
- **`src/bucket` unit tests:** a person removed on one server between another server's look and its swap is refused there (decision 5); a request that would change two spaces is refused with nothing changed; opening a one-space bucket uploads nothing; no other space's `current.json` holds a list or a key; a `spaces.json` naming `../x` or a folder that isn't a number is refused.
- **Host** (`tests/host_bucket.rs`): a workspace of two spaces through `Host::answer`, `/s/<id>/` picking each; one `Opening`, one pass for both.
- **Slice A's canary** (`tests/team_access.rs`) once more with a bucket.
- **A real bucket:** the ignored test `on_a_real_bucket` (`tests/bucket.rs:1083`) gains the workspace's steps; the session that started the build runs it.

## Docs

- **README**, "Keep a space in a bucket": a workspace in a bucket, its layout in one picture, "start on an empty folder to serve all its spaces".
- **CHANGELOG**: Added: a bucket keeps a workspace of several spaces. Upgrading: nothing to do; an existing bucket is a workspace of one space; an older Lorefile keeps serving its first space.
- **STABILITY.md**: `--bucket` and `ServeOptions::bucket` on a folder of spaces, experimental like the rest of the bucket.
- **ARCHITECTURE.md**: the layout and the order of a save, beside #110's.

## Build steps

About 9 days, an estimate, after slice A's steps 1 to 3 (the role per space and the route are what pick a request's space).

1. A `Home` keeps one book per space: its folder in the bucket, its working folder, and whether it keeps the lists; the lists placed in the workspace's `.lorefile/`; one lock and one `trying.json` per working copy; no `oauth.key` but the first space's. The trial's run as a unit test, failing. (2 days)
2. Opening: an empty folder laid out as a workspace and filled, every listed space a few at a time; today's kind of folder goes on serving the first space and says how to serve the rest; the first space's id from the address. (1.5 days)
3. Requests: the space a request is in (`/s/<id>/`, `/mcp`'s `space`), what a look asks for (its space, its bases, the first space), one request one space, the check for somebody removed elsewhere (decision 5). (2 days)
4. Making a space: the two steps, the race, `spaces.json`, the sentences. (1 day)
5. `rules::alone` on the workspace's folder; `uses:` between spaces in a bucket; the canary's space outside the workspace. (0.5 day)
6. `Host` and the library on a folder of spaces with a bucket; one `Opening`. (1 day)
7. The tests above, the real-bucket steps, docs. (1 day)

Stacked on the release branch with slice A and the templates, and tested once on the release pull request.

## Not in this spec

- Deleting or renaming a space kept in a bucket (core has neither today; a space's folder being a number leaves room for a rename).
- A lock per space on one server (decision 11 says when it would be worth it).
- Moving a space from one workspace to another.
- S3 and other clouds (#110 decision 10).
- Deleting files nobody reads any more: a lost race's folder, old packs (#110 decision 3).
