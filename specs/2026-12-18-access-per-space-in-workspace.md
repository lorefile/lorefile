# Spec: Access per space inside one workspace

Written 2026-12-18 for Vinay to decide on. **Status: Decided 2026-12-18 by Vinay: every recommended answer accepted (all 16). Not built; planned for the next open-source release, with the starting templates. Slice B (a workspace kept in a bucket) gets its own short spec and a trial first (decision 13).**

**Base:** `main` at `5ec7129` (0.4.26). Spec only: no code changes.

**Builds on:**
- [#78, access per space](2026-12-07-issue-78-access-per-space.md): a token or an OAuth connection reaches only the spaces it names (built in 0.4.5).
- [#108, a small team](2026-12-10-issue-108-team.md): people, their own AI apps, review (built in 0.4.10, experimental).
- [#113, the page trusts an app's sign-in](2026-12-11-issue-113-page-identify.md).
- [#75, layers and promote](2026-12-07-issue-75-layers-and-promote.md): a space that builds on another.
- [My branch](2026-12-15-my-branch.md): a person's AI saves to that person's branch.
- Written beside this one: `specs/2026-12-18-starting-templates.md` (the templates offered when a space is made).

**What Vinay asked for:**
- One Lorefile workspace is one company. Inside it, spaces keep things apart: a company base, a dev space, one space per client.
- The owner gives a person only some spaces. The dev team sees only the dev space. An analyst gets one client's space.
- Per space: who may read, who may suggest, who may approve.
- A person's AI apps (ChatGPT, Claude) see and query only that person's spaces.
- The rules live in open-source core, so self-hosters get them too. An app that embeds Lorefile only shows a members screen and passes who is signed in.

**In one line:** each person gets a role in each space they may open, a space they may not open isn't there for them, and their AI apps follow them.

**Standing rules, unchanged:**
- Lorefile keeps the ontology. It never executes and never holds credentials.
- `main` changes only when a person says so: Publish, or an Accept.
- Format 5: nothing here is in a space's YAML files. Who opens what is kept beside the sign-in files, never in the ontology.
- No check's verdict changes. Who is on the team never decides what a guardrail says.

Examples are made up: the agency **acme**, with Dana (the owner), Lee (an account lead), Sam (a developer) and Priya (an analyst), and two client brands, Globex and Northwind.

---

## The idea in one picture

```
TODAY (0.4.26)                                   AFTER
one server folder, four spaces                   the same folder, the same four spaces

  acme-base         Dana Lee Sam Priya            acme-base         Dana · Lee reads · Priya reads
  acme-dev          Dana Lee Sam Priya            acme-dev          Dana · Sam edits
  client-globex     Dana Lee Sam Priya            client-globex     Dana · Lee owns · Priya suggests
  client-northwind  Dana Lee Sam Priya            client-northwind  Dana · Lee owns

  Everyone on the team opens every space,        Each person opens only their spaces, with a role
  and so does each person's ChatGPT or Claude.    in each. Their AI apps follow them.
```

---

## What is true today

Checked on `main` at `5ec7129`:

| Question | Today |
|---|---|
| Can one server hold many spaces? | Yes. `lorefile serve --dir ./acme-co` on a folder whose sub-folders each hold an `ontology.yaml` (`Registry::discover`, `src/spaces.rs:816`). A folder that is itself one space is `single`: one space, and no other can be made (`plan_space`, `src/spaces.rs:1031`; the page says so, `SPACES.single`, `src/ui/index.html:5085`). |
| Can a token or an OAuth connection be limited to spaces? | Yes (#78). `Grant.spaces` and `Stored.spaces` (`src/tokens.rs:96`, `:129`), the OAuth grant's `spaces` (`src/oauth.rs:572`, `:720`). Another space answers 404 "no space named '…'", the sentence an unknown space gets (`src/serve.rs:6799-6803`, `src/mcp.rs:4622`). |
| Can a **person** be limited to spaces? | No. `team.json` keeps a name, an id and hashes, with no space list and no role (`Person`, `Stored`, `src/team.rs:35-53`; `VERSION = 1`). A person opens every space. `Me::reaches` only looks at a person an app signed in (`src/serve.rs:440`). |
| Does a person have a role? | No. Every person on the team edits, publishes and accepts. The only difference is the owner (the login token): Team, the agent token and the share address are the owner's (`OWNER_ONLY`, `src/serve.rs:977`). |
| Do a person's AI apps follow the person? | Only in name. "Connect my AI" makes a token with `spaces: None`, so it reaches every space (`add_theirs`, `src/tokens.rs:372-389`). The Allow page offers every space of the server to any signed-in browser (`src/serve.rs:5418`). |
| Are there roles anywhere in core? | Three levels, for a person an app signs in (#113): `read`, `propose`, `direct`, one for the whole server, plus a list of spaces (`HostMe`, `host_refusal`, `src/serve.rs:379-386`, `:503`). The gate and its tests exist; they are not per space and not for Lorefile's own people. |
| Who can do what, elsewhere? | `--require-review` (nobody lands their own change); `policy:` with `approvers: 2` (preview `origin-policy@1`, `src/policy.rs`); an area's `owner` and `reviewer`, shown and not enforced (`areas::stewards`, `src/areas.rs:62`); private definitions (`set_private`). |
| Can a space build on another? | Yes, on a plain folder: `uses: [{ space: acme-base }]` reads the folder beside it (`src/compose.rs:234`). |
| Can a **bucket** hold several spaces? | **No.** `--bucket` keeps one space and refuses a folder of several (`src/bucket/home.rs:419`, #110 decision 1). A space kept in a bucket, or opened by an app's `Host` among other people's, may build on packs only, never on a space beside it (`src/compose.rs:232`). Part 11 and decision 13 deal with this. |

---

## Acme's case, before and after

Acme serves `./acme-co` with four spaces. `acme-dev` and both client spaces build on `acme-base` (`uses: [{ space: acme-base }]`).

**Before (today).** Dana adds Sam and Priya on Settings › Team. Both open all four spaces. Sam's Claude is asked about an invoice bug and calls `spaces`: it lists Globex's and Northwind's spaces, and `describe Campaign, space: client-globex` answers with Globex's definition. Priya, who works on Globex, can read Northwind's guardrails and accept a suggestion there.

**After.**

```
Dana (the owner)   Settings › Team
  Sam     only acme-dev, as Editor
  Priya   acme-base as Reader, client-globex as Suggester
  Lee     acme-base as Reader, client-globex and client-northwind as Owner

Sam's page         the picker shows acme-dev. /s/client-globex/ → 404 "no space named 'client-globex'"
Sam's Claude       describe Campaign, space: client-globex → no space named 'client-globex'
                   (it has no `spaces` tool and no `space` argument: it reaches one space)

Priya's page       acme-base (read only) and client-globex (she suggests)
Priya's ChatGPT    saves "ROAS for Globex counts returns" → on Priya's branch in client-globex
                   Priya presses Ask for review → Lee's Needs you → Lee accepts
                   the same save aimed at acme-base → refused: "Priya can only read acme-base,
                   so you can't suggest changes there. You can in: client-globex."

Lee                lets a new analyst into client-northwind himself; Dana isn't needed.
                   The log says: 18 Dec 10:02 · Lee · gave Priya client-northwind as Reader.
```

---

## Why who-opens-what is not a guardrail

A fair question: guardrails already say what may happen, and access will get finer, so why not write access as guardrails?

- **Guardrails are the company handbook.** They hold rules about the business ("a refund over $500 needs a manager"), kept in the space's files, read by every AI.
- **Access is the key-card list for the building.** It says who may open which room.

Putting the key-card list inside the handbook breaks three ways:

1. **People could give themselves keys.** Anyone who may suggest a change to a space could suggest one that lets them in, and an Editor could accept it. Who opens a space has to be changed somewhere the space's own people can't reach: the server's team file, by the owner (Part 8).
2. **It would travel with the space.** A space is exported, copied as a starting point and pushed to git. The list of who sees which client, with the clients' names, would go with it.
3. **A guardrail is checked when an AI asks for a check.** Access has to hold on every read, before anything is answered, whether the AI asks or not (Part 13).

So the rule is: **what's in a space may only make things stricter, never let anybody in.**
- `policy:` asking for two approvers, `--require-review` and a guardrail that blocks an action all make things stricter, and they stay where they are.
- Who opens a space, and in what role, is kept beside the sign-in files (Part 9), never in a space's YAML.

---

## Part 1 · One workspace, several spaces

**A workspace is the folder a server starts on.** It is one company. Its spaces are its sub-folders. Its people, tokens and connections are one list for the whole folder (`.lorefile/team.json`, `tokens.json`, `oauth.json`), which is already true.

**A folder that is one space stays valid.** It is a workspace with one space. Nothing changes for it or its people. To hold a second space it is moved into a workspace folder once (Part 11).

**The workspace's owner** is whoever signs in with the login token, as today. The owner is Owner of every space, always. In an app that embeds Lorefile, the app says who that is (Part 9).

---

## Part 2 · A role per space

A person has one of four roles in each space they may open, or no access to it. The four words are ones an app that embeds Lorefile already uses for a whole workspace (the hosted one at www.lorefile.dev does).

| In one space | Reader | Suggester | Editor | Owner |
|---|---|---|---|---|
| Open it, read, search, run checks, export | yes | yes | yes | yes |
| Flag "this answer is wrong" | yes | yes | yes | yes |
| Edit on their own branch; their AI saves to it | no | yes | yes | yes |
| Ask for review of their branch | no | yes | yes | yes |
| Publish their own branch | no | no | yes, unless `--require-review` | the same |
| Accept or "Not now" on what others suggest | no | no | yes | yes |
| Grades, Undo, moves to `private/`, Pull, Push, Sync | no | no | yes | yes |
| Say who opens this space, and as what | no | no | no | yes |

**This is not new machinery.** Reader, Suggester and Editor are the three levels core already has for a person an app signs in (`read`, `propose`, `direct`), with their refusals and their tests (`host_refusal`; `tests/page_identify.rs` refuses 14 kinds of write for a reader). The build makes that gate ask "what is this person's role **in this space**?" and uses it for Lorefile's own people too. Owner is Editor plus Part 8.

**Before / after.** Before: Priya, added to help with Globex, can accept a suggestion in `acme-base`. After: in `acme-base` every write of hers is refused with a sentence ("You can read acme-base. Dana or an Owner of it can let you suggest or edit."), and the page shows that space read-only.

---

## Part 3 · Settings › Team: who opens what

**The owner's list.**

```
Settings › Team                                                       acme-co · 4 spaces

 Person   Opens                                                    Last here
 Dana     every space · Owner          (you: the login token)      now
 Lee      acme-base · Reader, client-globex · Owner,               2 h ago     [Change] [Remove]
          client-northwind · Owner
 Sam      acme-dev · Editor                                        10 min ago  [Change] [Remove]
 Priya    acme-base · Reader, client-globex · Suggester            yesterday   [Change] [Remove]

 [ Add a person ]                                        What changed, and who changed it ›
```

**Adding a person** (and Change, which is the same form without the name). Most invites are one line. The spaces are in a section that stays closed until it is needed.

```
Add a person                                   most invites: one line
 Name  [ Sam               ]
 Role  [ Editor ▾ ]      opens every space, and new ones
 ▸ Choose spaces and roles

 [ Add and show the sign-in link ]
```

```
Add a person                                   "Choose spaces and roles" opened
 Name  [ Priya             ]
 ▾ Choose spaces and roles
    ( ) Every space, and new ones          as [ Editor ▾ ]
    (•) Only these
         ☑ acme-base           [ Reader    ▾ ]
         ☐ acme-dev            [ Editor    ▾ ]
         ☑ client-globex       [ Suggester ▾ ]
         ☐ client-northwind    [ Editor    ▾ ]

 Priya will open 2 of 4 spaces. Her AI apps will see the same 2, and no others.

  Reader reads · Suggester also edits on their own branch and asks for review ·
  Editor also publishes and accepts · Owner also says who opens the space

 [ Add and show the sign-in link ]
```

- While nobody on the team is limited, the section starts closed: name, role, "opens every space". From the first time anybody is limited, it starts open, on "Only these" with nothing ticked (decision 3).
- The closed line always says what the person will open ("opens every space, and new ones"), so a closed section never hides a choice.
- An app's own members screen does the same: email, role, and the same closed section. Each member is still one seat.
- With one space on the server, the form shows no section: just the role.
- "Every space, and new ones" is today's meaning. It is one role everywhere.
- "Only these" needs at least one tick. A space made later is not added to it.
- Which option starts selected is decision 3.

**A space's own people**, for an Owner of that space (Settings, inside the space):

```
client-globex › Who opens this space

 Dana     Owner       the workspace's owner, always
 Lee      Owner       [ Reader | Suggester | Editor | Owner ]      [Take away]
 Priya    Suggester   [ Reader | Suggester | Editor | Owner ]      [Take away]

 Add someone from the team   [ Sam ▾ ]  as  [ Reader ▾ ]   [Add]

 ⓘ "Priya" is the reviewer of the area Sales here. She can suggest, not accept.
 ⓘ This space's policy asks for 2 approvers. 2 people can accept here: Dana, Lee.
```

**What a person sees.**

```
┌──────────────────────────────────────────────────────────────────────────┐
│ client-globex ▾    Search…                                       Priya ▾ │
│   Your spaces                                                             │
│     acme-base        you read                                             │
│     client-globex    you suggest                                          │
└──────────────────────────────────────────────────────────────────────────┘
 In acme-base:      a line under the header, "You can read this space", and no edit buttons.
 In client-globex:  Your branch · 2 saves not published · Ask for review      (never Publish)
```

Settings › Team shows a person their own row only. The names of the others on the team stay visible, as today; which spaces they open is shown to the owner, and to an Owner for their own space.

---

## Part 4 · A space you can't open isn't there

**One sentence, everywhere.** A space outside a person's list answers exactly what a space that doesn't exist answers: 404, `no space named 'client-globex'`. It is checked before the space is looked up or loaded, so the answer takes the same time either way.

It is left out of every list: the page's picker, the MCP `spaces` tool, the `space` argument's choices, the server instructions an AI reads, `resources/list`, the Allow page's checkboxes, the "copy of…" list on New space, and the other places in Part 13.

**Before / after.** Before: Sam opens `/s/client-globex/` and reads Globex's metrics. After: he gets the page's "no space" screen: "No space named 'client-globex'. Your spaces: acme-dev." The same screen as for `/s/typo/`.

**The shipped examples** (`@supply-chain` and the others) follow #78: a person limited to some spaces doesn't see them. A person with every space does, as today.

---

## Part 5 · A person's AI apps follow the person

**The rule.** In each space, a person's AI connection may do the lesser of two things: what the connection was given, and what the person may do there.

| Priya is | Her ChatGPT (set to suggest) | Her Claude (set to read) |
|---|---|---|
| Suggester in `client-globex` | suggests: saves go to Priya's branch | reads |
| Reader in `acme-base` | reads | reads |
| nothing in `client-northwind` | no space named… | no space named… |

- **It is worked out on every call**, from the team list as it is now. Dana takes `client-globex` away from Priya: her ChatGPT's next call there gets "no space named". Nothing is kept in the chat's session.
- **A list only narrows.** "Connect my AI" and the Allow page offer the person's own spaces and no others. A connection limited to some of them (#78) stays limited. No token or grant ever opens a space its person can't.
- **A new space for the person** reaches a connection that has no list ("every box ticked") at once, and never one that has a list. That is #78's rule, said on the Allow page today.
- **The AI is told.** `spaces` adds each space's role (`"role": "reader"`), and the instructions say "You may read acme-base and suggest in client-globex." The propose tools are offered when the person may suggest in at least one space; a suggestion aimed at a read-only space is refused with the sentence in Acme's case above.
- **Unchanged:** the agent token is the owner's key for every space (#78 decision 1). A token made on the command line (`lorefile token add nightly --space acme-dev`) has no person and keeps its own list. A person's AI never writes directly and never reads private definitions (#108).

---

## Part 6 · Spaces that build on another

`client-globex` builds on `acme-base`, and Lee and Priya open both. Sam opens `acme-dev`, which builds on `acme-base` too, and not `acme-base` itself.

**What Sam sees of `acme-base`, through `acme-dev`:**

| Shows | Doesn't show |
|---|---|
| Every definition `acme-dev` gets from the base, as published on the base's `main`: entities, fields, words, metrics, guardrails, actions, with their descriptions and decided facts | The space `acme-base` in any list; `/s/acme-base/` is a 404 |
| The "from acme-base" chip on each, and `describe`'s "from" line | The base's History, its Needs you, its drafts and waiting suggestions, its People page |
| Checks that run the base's guardrails | The base's private definitions (today's rule, unchanged) |
| | Which other spaces build on the base |

- **Read only.** Sam can't change the base. He can write his own version of a base definition in `acme-dev` (an override, as today: W147 says so), because that is a change to `acme-dev`.
- **The base's name shows.** `acme-dev`'s own `ontology.yaml` says `uses: [{ space: acme-base }]`, and Sam can read that file. Only the space itself is held back.
- **The other way round is already quiet.** A person who edits `acme-base` is told a change "may make a blocking guardrail stop less in a space beside this one that is built on it" (`src/edit.rs:1939`), with no name. That sentence stays as it is.
- **Only who opens a space adds it** (the 0.4.27 security review, B1). `uses: { space: X }` and a reference (`defined("X:…")`, `accepted("X:…")`) read the space X. So they follow access:
  - **Saving.** A save whose files name a space X that the same file on `main` doesn't, and that this space's `uses:` on `main` doesn't name, is refused unless whoever saves opens X. It says "no space named 'X'", exactly as for a space that isn't there. This is one check, in `edit::compile_save_raised`, which every save passes through: the page, an AI's save or suggestion, an Accept and a Publish. So the person who accepts or publishes must open X too.
  - **Reading.** What the space's saved files on `main` say reads the same for everybody who opens the space; its bases' count too, since their guardrails are checked here.
    - A `uses:` entry opens the whole base for reading through it, as above.
    - A literal reference counts only as itself: the same function (`defined`, `accepted`) and the same words. So a guardrail on `main` gives everybody the same answer, and who is on the team never decides what a guardrail says. Another reference to that space, on somebody's branch, does not count.
    - Anything else, such as an entry or a reference only on somebody's branch, is read only by those who open X. To everybody else it reads as a space that isn't there.
    - A warning (W150) about a reference that isn't on `main` is the same words for everybody, the space there or not: "…isn't saved on main yet: it is read once it is". No view is kept for anybody else.
    - The names on `main` are worked out once for each state of the space's files (`rules::saved_names`, keyed by the fingerprint every read already takes), so a reference reads no file again.
    - References are found as the rule engine reads them: from the YAML's values, unquoted, each compiled as a rule. So YAML's quoting (`'defined(''x:…'')'`) or CEL's escapes hide none. A file under a `uses/` folder in the space's own files counts only as it is on `main`, like any other file.
  - **A reference built from a check's input** (`accepted(engagement.client_space + ":metric:…")`), or from a base's `params:`, names its space only when it is checked. It reads that space as the person checking opens it, so it can't be used to probe a hidden space.
  - **An archived space** is never read through `uses:` or a reference, by anybody.
  - The check lives in two functions: `rules::may_read_beside` for reading and `rules::names_unopened` for saving. The command line, `lorefile mcp` and the library read the folder as its owner, as before.

---

## Part 7 · Approving, stewards and promote

**Approving.** In a space, an Owner or an Editor of that space accepts, says "Not now", and publishes. With `--require-review` it is still never their own change, and what their own AI suggested counts as theirs (#108). Ask for review goes to the Needs you of that space's Owners and Editors, not to everybody.

**A policy's approvers** (`approvers: 2`) are still counted by different people's Accepts. Only an Owner or an Editor of the space can press Accept, so both come from them.

**An area's owner and reviewer** stay names in the ontology. Lorefile doesn't refuse a name. When a name is a person on the team who can't accept in that space, the space's people card says so (the two ⓘ lines in Part 3), and the event that says who a suggestion waits for (`waits_for`) leaves them out, so nobody is emailed about something they can't open.

**Promote** moves a definition up into the space this one builds on. The person needs Suggester or better in **both** spaces. For an AI, its person does. Sam, in `acme-dev` only:

```
Glossary › deploy window          from: acme-dev
  Promote to acme-base            (greyed) You can't suggest in acme-base. Ask Dana.

propose_patch promote { kind: term, name: "deploy window", to: acme-base }
  → refused: Sam can't suggest in acme-base, so this can't be promoted there. (nothing was written)
```

The sentence names `acme-base` because `acme-dev`'s own files already do. A `to:` that isn't a base of this space gets the 404 sentence.

---

## Part 8 · Who changes access, and the log

- **The workspace's owner** adds and removes people, and changes anybody's spaces and roles.
- **An Owner of a space** changes who opens that space and as what, for people already on the team. Lee lets Priya into `client-northwind`; he can't add a new person to the team, can't touch `acme-dev`, and can't change somebody set to "every space".
- **Nobody else.** An Editor can't raise their own role.
- **Every change is one line in a log**, with who and when: `.lorefile/team-log.jsonl`, kept where `team.json` is kept, and never in git.

```
What changed                                                                    acme-co
 18 Dec 10:02  Lee    gave Priya client-northwind as Reader
 17 Dec 16:40  Dana   changed Priya in client-globex: Reader → Suggester
 17 Dec 16:38  Dana   added Priya: acme-base (Reader), client-globex (Reader)
 12 Dec 09:15  Dana   removed Kit  (was: every space, Editor)
```

The owner sees all of it. An Owner of a space sees that space's lines. Each change is also an event, `access_changed`, for `--events-log`, a webhook and the library's `on_event`.

---

## Part 9 · Where it is kept, and how an app passes it

**`team.json`, version 2.** Each person may carry `access`:

```json
{ "version": 2, "people": [
  { "id": "u3f…", "name": "Sam",   "hash": "sha256:…", "created": "…",
    "access": { "spaces": { "acme-dev": { "role": "editor" } } } },
  { "id": "u9a…", "name": "Priya", "hash": "sha256:…", "created": "…",
    "access": { "spaces": { "acme-base":     { "role": "reader" },
                            "client-globex": { "role": "suggester" } } } } ] }
```

- "Every space, and new ones" is `"access": { "every": { "role": "reader" } }`: one role everywhere.
- **Each space's entry is an object, not a bare word, so it has room to grow.** A later release can add who approves in which area (see "Later: finer than a space") as a second key, `{ "role": "editor", "areas": { … } }`, without a new layout. A key this Lorefile doesn't know inside an entry makes the file unreadable, like a role word it doesn't know. So an older Lorefile never drops an area limit and gives a person more than they were given.
- A person with no `access` at all opens every space as Editor: what every person is today, and what everybody added before this release stays.
- **The file is written as version 2 once any person carries `access`**, and as version 1 otherwise. An older Lorefile refuses a version it doesn't know and signs nobody but the owner in (`read_at`, `src/team.rs:96`), and a person's tokens and connections hang on that list. So after a downgrade a limited person opens nothing, never everything. `Stored` has no `deny_unknown_fields`, so without the new number an older Lorefile would read the file, drop `access`, and give Sam every space: the failure #78 decision 5 and #108 decision 3 closed the same way.
- A role word this Lorefile doesn't write makes the file unreadable, like any entry it doesn't write today.

**The command line.**

```
lorefile team add Sam --space acme-dev=editor
lorefile team add Kit --every-space reader
lorefile team access Priya --space client-globex=suggester      # add or change one
lorefile team access Priya --remove-space client-globex
lorefile team list
  Sam     acme-dev (editor)                               last here 10 min ago
  Priya   acme-base (reader), client-globex (suggester)   last here yesterday
```

A space id the folder doesn't hold is refused, as `token add --space nope` is. `team add` with neither flag is every space as Editor, as today, and says so in its answer.

**The library**, beside `Team` (all experimental):

```rust
use lorefile::{Access, Role, Team};
let team = Team::open("acme-co/")?;
team.add_with("Sam", &Access::only([("acme-dev", Role::Editor)]))?;
team.set_access("Priya", &Access::only([("acme-base", Role::Reader), ("client-globex", Role::Suggester)]))?;
team.set_access("Kit", &Access::every(Role::Reader))?;
let row = &team.list()?[0];                     // TeamRow gains `access`
```

**An app that embeds Lorefile** signs people in itself (#113), so its people are not in `team.json`. It keeps its own members list and shows its own members screen. It passes each person's access with the identity it already passes:

```rust
let options = ServeOptions::new().identify(|req| {
    let (name, spaces) = acme_member(req.header("Cookie"))?;          // your app's own sign-in and members
    let access = Access::only(spaces.iter().map(|(id, role)| (id.as_str(), *role)));
    Some(HostCaller::new(Verified::new(&name, "acme-sign-in").ok()?, TokenLevel::Direct).access(access))
});
```

- **Core applies the same rules to it**: the role table of Part 2, the 404 of Part 4, the AI rule of Part 5, promote and approving. The app holds no rule, only the list.
- **For that person's AI connection** the app passes the same `access`, and as the level what the connection was set to (`Read` or `Propose`). Core takes the lesser in each space.
- `HostCaller::spaces(ids)` with one level keeps working: it is the same role in each of those spaces.
- For an app's person, an Owner does what an Editor does inside Lorefile. Who may change the members list is the app's own rule, and Lorefile's Team screens are never shown to an app's people (#113). `Access::every(…)` as Editor or Owner lets them make a space (Part 10).
- The app is asked on every request, so a change on its members screen holds from the next one. It keeps its own log of those changes: Lorefile's log covers what Lorefile stores.

---

## Part 10 · Making a space

```
New space
 Name        [ client-northwind      ]
 Start from  ( ) Blank   (•) A template: [ D2C brand ▾ ]             ← specs/2026-12-18-starting-templates.md
 Who opens it
   Dana    Owner       you made it
   + Add someone from the team   [ Lee ▾ ] as [ Owner ▾ ]   [Add]
   (Anybody set to "every space" is listed here too, with their role.)

 [ Create the space ]
```

- The templates, and what "D2C brand" holds, are the other spec's. This screen adds one step: who opens it. The agency case is one space per client brand, each made this way from the D2C brand template (the agency space's "Add a client space").
- **Who can make one:** the workspace's owner, and a person set to "every space" as Editor or Owner. A person limited to some spaces can't, which is the rule #113 already has for an app's people (`HOST_NO_NEW_SPACE`). With `--require-review`, nobody makes one from the page, as today.
- **A new space is opened by:** whoever made it, the workspace's owner, the people set to "every space", and whoever is added on this screen. Nobody limited to some spaces gets it by itself.
- **In an app that signs people in itself**, the "who opens it" step isn't shown: core has no list of the app's people to offer. The new space is opened by whoever the app says, from its next answer; until its members screen adds somebody, that is the people it passes as "every space".
- **An id that is still on somebody's list is not reused quietly.** If `client-globex` was deleted by hand and three people and one token still list it, making a space with that id says so first: "3 people and 1 token still list client-globex. Clear them, or keep them?"

---

## Part 11 · A workspace's folder, and a bucket

**From one space to a workspace.** A server started on one space folder can't hold a second (`single`). Today the page tells the owner to start the server on a parent folder; done by hand, that loses the login token, the team, every token and every connection, because those files belong to the served folder. A command does it properly, once:

```
BEFORE                                    AFTER    lorefile workspace make ./acme-co --from ./acme
./acme/                                   ./acme-co/
  ontology.yaml  types/  …                  .lorefile/  team.json  tokens.json  oauth.json  auth.toml  oauth.key
  .git                                      acme/       ontology.yaml  types/  …  .git  (history, branches, suggestions)
  .lorefile/  team.json  tokens.json …    ./acme/      left as it was: delete it when you are happy

lorefile serve --dir ./acme               lorefile serve --dir ./acme-co
```

- It copies and checks; it deletes nothing. The server on the old folder is stopped first.
- The space keeps its id, so `/s/acme/…`, every token's list and every connection still match. Everybody's sign-in link, AI tokens and connections work as before. With one space, `/mcp` still means that space.
- The five sign-in files are read and written through `signin`, never by path (a folder whose `.lorefile/` git holds keeps them in its git folder).
- The library has the same call, for an app.
- A workspace that never needs a second space never runs it.

**A bucket keeps one space today.** `lorefile serve --dir ./acme-co --bucket gs://restaurant/acme` on a folder of several spaces is refused, and a space in a bucket can't build on a space beside it. So on a bucket, and in any app that keeps each workspace in one, there is no second space to give or withhold, and no company base to build on. Decision 13 proposes to lift that in the same release, as its own slice with its own short spec. What this spec asks of it:

1. Each space still saves by itself, with one swap of its own `current.json`: #110's rule is untouched.
2. The workspace's people, tokens and connections are saved once for the workspace.
3. A bucket that holds one space today opens as a workspace of one space, with no copy step, and gains spaces later.
4. Spaces of one workspace may build on each other. Nothing outside the workspace is read (`rules::alone` moves up from the space to the workspace).

**An app's `Host`.** `Host::answer(name, dir, bucket, ask)` takes a folder; read in the code, not run: a folder of spaces with no bucket goes through the same `Registry::discover` a server uses, and only the folder itself is marked as standing alone (`src/host.rs:199`), so spaces inside it may build on each other. The first build step pins that with a test. `name` is then the workspace, and `/s/<id>/…` in the request's path picks the space.

---

## Part 12 · Decisions

Each was a recommended default for Vinay to confirm; all were accepted on 2026-12-18. 1 to 12 are the ones asked for; 13 and 14 are added because the code needs them; 15 and 16 answer Vinay's follow-up (should access be guardrails, and what about finer access later). Decision 3 is the one where this spec weighs the options and proposes a mix.

1. **What is a workspace?** Chosen: the folder a server starts on is one company's workspace; its spaces are sub-folders; a folder that is one space is a workspace with one space and keeps working unchanged, and `lorefile workspace make` moves it into a workspace folder when a second space is wanted. Alternative: let a one-space folder hold more spaces inside itself (`<space>/.lorefile/spaces/…`). Reason: every space equal in one folder is the layout core already has and tests; spaces nested inside the first one would make the first space special in every path, in `uses:`, and in its git history.

2. **One role per space, or one role and a list of spaces?** Chosen: a role per space: Owner, Editor, Suggester, Reader, or no access. "Every space" is one role in all of them. Alternative: one role for the person plus a list of spaces. Reason: the analyst's case needs it: Priya reads the company base and suggests in her client's space. With one role she would either suggest in the base or only read her client.

3. **What does the invite start with?** Chosen: one line, name and role, with "Choose spaces and roles" closed and "Every space" as Editor, while nobody on the team is limited (today's meaning, and one click for a small team). From the first time anybody is limited to some spaces, the section starts open on "Only these" with nothing ticked, and the owner ticks at least one. The form always says in a sentence how many spaces the person will open. Alternatives: always all ticked; always none ticked. Reason: all ticked is right for a team that shares everything and wrong at an agency, where one hurried invite shows a contractor every client. None ticked is safe at the agency and a needless step for everyone else. Whether anybody is limited tells the two apart without a setting.

4. **A space you can't open.** Chosen: invisible: the same 404 sentence as an unknown space, checked before the space is looked up, and left out of every list (`spaces`, the picker, search, summaries, the rest of Part 13). Alternative: listed but locked ("ask for access"). Reason: at an agency a client's name is itself private; and one sentence that already exists is easier to check everywhere than a second kind of answer.

5. **A person's AI apps.** Chosen: they follow the person's spaces and role by themselves, worked out on every call; a token's or a grant's own list (#78) only narrows. Alternative: the person ticks spaces again for each AI app, and that list is what counts. Reason: an AI app must never see more than its person, and a second list would have to be kept in step by hand; taking a space away from Priya has to cut her ChatGPT off in the same moment.

6. **A space that builds on another.** Chosen: you read what your space gets from its base, as published, read only, even without access to the base; the base itself, its History, its Needs you, its drafts, its private definitions and its other dependents stay hidden (the table in Part 6). Alternative: no access to the base means the space can't be opened. Reason: the dev team must use the company's shared words and guardrails without opening the company base's inbox; and the definitions are already part of their own space's compiled view.

7. **Who approves.** Chosen: an Owner or an Editor of the space accepts and publishes; `--require-review` still means never your own. A policy's approvers come from them. An area's owner or reviewer who can't accept there is shown as a hint and left out of `waits_for`, never refused. Alternative: refuse a steward's name that isn't an Editor of the space. Reason: stewards are words in the ontology ("Sales lead" is allowed), and the same files must check the same on any server; the team list isn't part of the ontology.

8. **Promote.** Chosen: Suggester or better in both spaces, the one it leaves and the one it goes up to. Alternative: only in the space it goes up to. Reason: a promote copies a definition out of the lower space, so the person must be allowed to work there, and it queues a suggestion in the upper one, so they must be allowed to suggest there.

9. **Who changes access.** Chosen: the workspace's owner for everything; an Owner of a space for that space, among people already on the team. Every change is a line in `team-log.jsonl` with who and when, and an `access_changed` event. Alternative: the workspace's owner only, and Owner is not a role that can be given. Reason: an account lead should let an analyst into their own client's space without waiting for the owner; they can't reach any other space or add anybody to the team. The alternative is smaller to build (no people card inside a space) and is a fair first cut if this release must shrink.

10. **Private definitions.** Chosen: unchanged, inside a space: `set_private` hides a definition from agents and exports; the page shows it to everybody who opens the space, a Reader too. Alternative: hide private definitions from Readers. Reason: private is about agents and exports, and changing whom it hides from would change what people see in every space today. Worth knowing when giving a client's person Reader.

11. **Where it is kept.** Chosen: `team.json` gains `access` per person and is written as version 2 once anybody has it, so an older Lorefile fails closed; the command line and `Team` set it; an app that signs people in itself passes the same `Access` on `HostCaller` and keeps its own list. Alternative: a new file, `access.json`; or app members kept in `team.json` too. Reason: a second file can be read without the first, or lost alone; and an app already keeps its members, so a second copy in Lorefile would drift. The app is asked on every request, so its answer is always current.

12. **Making a space.** Chosen: New space offers the starting templates (the other spec) and then "who opens it"; the agency case is one space per client brand. Alternative: a client-brand space made some other way, or access set afterwards on Team. Reason: a client space that exists for even a minute with the wrong people is the mistake this release is for.

13. **A workspace in a bucket** (added). Chosen: this release has two slices. Slice A is everything above, built and tested on plain folders. Slice B lets a bucket keep a workspace, to the four requirements in Part 11, after its own short spec and a trial on the stand-in bucket, as #110 had. Alternative: ship slice A alone. Reason: without B, a server on a bucket, and an app that keeps each workspace in one, has one space per workspace: roles work there, and nothing else in this spec can be used. B changes how saves reach the bucket, the part #110 had to try on three servers before it held, so it should not be designed in a paragraph here.

14. **Who makes a space** (added). Chosen: the workspace's owner, and a person set to "every space" as Editor or Owner; nobody limited to some spaces. Alternative: the owner only. Reason: it keeps today's meaning for today's teams (every person can), and it is the rule an app's people already have.

15. **Access is never in a space's files** (added). Chosen: who opens which space, and in what role, is kept in the team file (or passed by an app), never written as a guardrail, a policy or any key in a space's YAML; what is in a space may only make things stricter. Alternative: access as guardrails or policy rules inside the ontology, which would make it finer straight away. Reason: the three in "Why who-opens-what is not a guardrail". The people of a space could let themselves in, the list would leave with every export, and a guardrail holds only when an AI asks for a check.

16. **Room for finer access** (added). Chosen: each space's entry in `access` is an object (`{ "role": "editor" }`), so area approvers can be added later without a new layout, and an unknown key fails closed. Alternative: a bare role word now, and a new version of the file when areas come. Reason: changing the layout of the file that decides who sees what is the riskiest kind of change, and doing it once now costs nothing.

---

## Part 13 · The whole path: every place that must filter

One function answers "may this caller open this space, and as what?", for all four kinds of caller (the owner, one of the people, a person's token or connection, an app's caller). Every row below asks it. Line numbers are `main` at `5ec7129`.

| Place | Today | Must |
|---|---|---|
| `serve::caller` and `reach_of` (`src/serve.rs:4443`, `:4396`) | A person's token or connection reaches every space unless it has its own list | Reach is the person's spaces, narrowed by its own list; read from the team list on every request |
| `Me::reaches` (`:440`), `reached_spaces` (`:549`) | Only an app's person is limited | Lorefile's own people too; `can_create` follows decision 14 |
| The page's space route (`:5627`) | 404 with the caller's own ids | The same, for people; checked before `r.slot()` loads the space |
| The page's write gate (`host_refusal`, `:503`) | One level for the whole server | The role in the space the request names |
| `Hub::pick`, `reach`, `may_reach`, `spaces_text` (`src/mcp.rs:4622-4686`) | Follow the caller's list | Unchanged in shape; `spaces_text` adds `role` |
| The `space` argument's choices and `tools_for` (`:4694`) | Propose tools offered by one flag for the whole call | Offered when the caller may suggest somewhere; refused per space with the sentence of Part 5 |
| `instructions` (`:4784`), the "other spaces:" hint (`:5229`), `resources/list` (`:5251`) | Count and name the spaces of the caller's list (`may_reach`) | Unchanged, once the reach is the person's: each gets a line in the canary test |
| The Allow page (`src/serve.rs:5418`, `src/oauth.rs:1497`) | Every space of the server, for any signed-in browser | The person's spaces only; a grant's list is cut to them again on every call |
| "Connect my AI" (`add_theirs`, `src/tokens.rs:372`) | `spaces: None` | Still no list of its own; the person's access is applied at the call |
| New space's "copy of…" (`plan_space`, `src/spaces.rs:1047-1059`) | Copies any space by id | "nothing to copy: no space named" for one the person can't open |
| People, "names from other spaces" (`other_names`, `src/spaces.rs:1177`; `/api/people`, `src/serve.rs:5870`) | Owners' names from every space of the server | Only from the person's spaces (#113's open question 3) |
| "Acts as" suggestions (`caller_names`, `src/serve.rs:4611`) | Caller names from every space | Only from the caller's spaces |
| Search | Runs in one space | Nothing to change; a search across spaces, if one is ever added, reads only the caller's |
| History, Needs you, the activity log, usage counts, flags, releases | Each is one space's, under `/s/<id>/` | Covered by the route; Needs you's "asked of you" lists only what the person can accept |
| Exports (`/api/export`, `src/serve.rs:6311`) | One space's, for anybody signed in | Reader or better in that space, by the route. The command line's exports read the folder and are not limited (watch 2 below) |
| Events (`--events-log`, a webhook, `on_event`) | Every space's, to whoever runs the server | Not filtered: they are the operator's. `waits_for` names only people who can act in that space |
| The MCP notification stream (`mcp_stream`, `src/serve.rs:7123`) | Wakes when a space it covers changes, or one comes or goes | Never for a space the caller can't open, its coming or going included |
| MCP sessions (#61) | Hold who opened them | Never hold the reach: a session opened with two spaces loses one at the next call |
| Chat cards, `review_at` links | Link into a space | Open through the page's route, so the 404 holds |
| `team add`'s "drafts by this name" (`src/serve.rs:4578`) | Lists drafts in every space | The owner's only, as today; fine |

**Also watch:**

1. **`--no-auth`**: everyone is the owner, so access means nothing there, as named tokens mean nothing. The start-up lines say so when `team.json` holds `access`.
2. **Access is the server's.** Whoever holds the folder, `lorefile mcp` over stdio, or a git host a space is pushed to, reads all of it. The README says so in one sentence.
3. **A lowered role and a branch.** Priya goes from Suggester to Reader with two saves not published: her branch stays, as a removed person's draft stays; she can't ask or publish; an Owner sees it in History.
4. **A person with no space left** signs in to a screen that says so: "You have no space here yet. Ask Dana."
5. **Two approvers and one Editor.** A space whose policy needs more people than can accept there never lands a suggestion: the people card says it (Part 3).
6. **The agent token** stays the owner's key for every space. With a team, it opens `/mcp` only, as today.
7. **An app's read-only host** (a workspace whose plan ended) stays read-only for everybody: a role never widens what the server allows.

---

## Part 14 · Rename, archive and delete a space

Added 2026-12-18, after the owner said yes to all three for this release. Structure changes go through people's branches; archive, restore and delete are safety actions, done at once by the workspace's owner. Moving, merging and splitting spaces are built by a later lane on top of this.

**Rename changes the space's name only, as an edit like any other.** Its id and address (`/s/<id>/`) stay: links, tokens' lists of spaces, OAuth grants and connected AIs keep working. The name is the manifest's `name:`, so a rename is an edit of `ontology.yaml`, saved where that person's edits go: their branch, then Publish, and a review where one is required. Everybody else reads the old name until it is published. Who may rename: whoever edits or suggests in that space, as for any edit. An Editor's and an Owner's goes through Publish; a Suggester's waits on their branch for Ask for review, and an Editor or an Owner of the space takes it in. A Reader is refused with the Reader's sentence. On the command line and from an app, which have no branch of a person, a rename is queued as one suggestion a person accepts on the page. Never a direct write past a review. Format 5 is unchanged.

```
client-globex › Settings › This space's name
  Name  [ Globex (EU)           ]   [Rename]      its address stays /s/client-globex/
  → saved on your branch: Publish to rename it for everybody
```

**Archive hides a space from everybody but the workspace's owner, at once.**
- It is read-only, and it is left out of the picker, `spaces`, search, `/mcp` (the owner's own agent token too) and every other list, as a space you can't open is. For everybody but the owner it answers as a space that isn't there.
- The owner sees it under Settings › Workspace › Spaces › Archived, opens it read-only, and presses Restore.
- Nothing is deleted: its files, history, drafts and suggestions stay where they are.
- Who may archive and restore: the workspace's owner only.

**Delete for good**, the workspace's owner only, and only from Archived. The page asks the owner to type the space's name; the command line takes `lorefile space delete <id> --confirm <id>`. Its folder, and the history in it, leave the workspace; its id may be used again (a new space with it asks first, while a token's or a person's list still names it, as Part 10 says). A token's or a grant's list that named it shows it as gone (#78, decision 3). A line in `team-log.jsonl` and an event (`space_deleted`). A space that others build on can't be deleted, archived ones included. **Production storage may keep a deleted copy for 30 days: that is the operator's storage setting, not Lorefile's.** In a bucket, the bucket lane takes the entry off its list (`workspace::delete` is the one function).

```
Settings › Workspace › Spaces                                          acme-co
  acme-base         Acme base       built on by acme-dev, client-globex: can't be archived
  acme-dev          Acme dev                                            [Archive]
  client-globex     Globex (EU)                                         [Archive]
 Archived
  client-initech    archived 18 Dec by Dana       [Open] [Restore] [Delete for good]
```

**A space another space builds on can't be archived:** "acme-base can't be archived: acme-dev and client-globex build on it. Archive them first, or take `uses:` and references to acme-base out of them." A space builds on another when its saved files name it in `uses:` or in a guardrail's reference (`defined("acme-base:…")`, `accepted(…)`); the same holds for delete.

**Where "archived" is kept:** beside the sign-in files, in the workspace's `.lorefile/spaces.json` (`{"version": 1, "archived": [{"id": …, "at": …, "by": …}]}`), never in a space's YAML. Each archive, restore and delete is a line in `team-log.jsonl` and an event (`space_archived`, `space_restored`, `space_deleted`). A key this Lorefile doesn't know makes the file unreadable, and then everybody but the owner is refused every space until it is fixed (fail closed).

**A new space with an id an archived space holds** asks first: "client-old is archived: restore it, or give the new space another name." Its folder is still there, so the id is free only once the space is deleted.

**The command line and the library:** `lorefile space list`, `rename <id> "<name>"`, `archive <id>`, `restore <id>`, `delete <id> --confirm <id>`; `Workspace::open(dir)` with `rename`, `archive`, `restore`, `delete` and `archived`. **The page:** Settings › This space's name, for everybody who edits or suggests in the space; Settings › Workspace › Spaces, with Archive, Restore and Delete for good, for the owner.

**One name everywhere:** a space is shown by its manifest's `name:`, else its id, in the picker (`/api/spaces`, its `name` and `title`), `spaces` over MCP, Settings › Workspace › Spaces and its Archived, and `lorefile space list` (`spaces::manifest_name`, which `workspace::space_name` calls).

**One function each, for the bucket lane:** `workspace::space_name(dir)`, `workspace::is_archived(root, id)` and `workspace::archived(root)`, `workspace::archive`, `restore` and `delete`. A workspace kept in a bucket carries the name and the mark in its own list of spaces, and takes a deleted space off it.

**Watch out:**
1. **`name:` is also where the default IRI namespace comes from** (`https://lorefile.dev/ns/<slug of name>#`). A rename that changed it would change every IRI the space exports. So a rename of a space that declares no `namespace:` writes `namespace:` with the one it had, in the same edit: its IRIs stay as they were.
2. **Another space may name this one in `uses:` by its `name:`** rather than its folder. A rename that would break that is refused, naming the spaces that use the old name.
3. **An older Lorefile doesn't know `spaces.json`** and would show an archived space to everybody who opens every space. So while any space is archived, `team.json` is written as version 2, as for access per space: a Lorefile before this release then signs nobody in but the owner, and a person's tokens and connections with them. What stays open to an older Lorefile is the owner's own: the login token, the agent token, and tokens and connections the owner made, which reach every space there. Restore every space before going back, or accept that.
4. **The command line and `lorefile mcp` over stdio read the folder:** an archived space is hidden by the server, not on disk (as access is, Part 13, watch 2).
5. **Delete takes the folder.** A space whose history is a repository above the workspace (not its own) loses its folder, and that repository keeps its commits.

---

## Tests

- **`tests/team_access.rs` (new), the canary.** Four spaces; `client-northwind` holds a word found nowhere else (`zebracorn`). Sam, limited to `acme-dev`, calls every page route and every MCP tool, with and without `space`, over `/mcp` and `/s/<id>/mcp`. Neither `client-northwind` nor `zebracorn` is in any byte of any answer, header or error. The same for Sam's token, Sam's OAuth connection, and an app's caller with the same `Access`.
- **Roles.** For each of Reader, Suggester, Editor and Owner in one space: every kind of write `tests/page_identify.rs` lists is allowed or refused as Part 2 says, with a sentence, and nothing changes on a refusal. A person who is Editor in one space and Reader in another gets each in its own.
- **AI follows the person** (`tests/tokens.rs`, `tests/oauth_http.rs`, `tests/mcp_http.rs`): a Reader's token set to suggest reads only; the Allow page shows the person's spaces and no others; a grant can't be made for a space outside them; taking a space away cuts the next call off, inside an open session too; a new space reaches a connection with no list and not one with a list.
- **`team.json`.** Version 1 with nobody limited; version 2 once one is; back to 1 when the last `access` goes; a version this Lorefile doesn't know (3) still signs nobody in but the owner, and today's own test shows 0.4.26 does that with version 2 (`src/team.rs:452`); an unknown role word makes the file unreadable; a space id the folder doesn't hold is refused at `team add` and marked gone later.
- **Room to grow (decision 16).** A space's entry with a key this Lorefile doesn't know (`{ "role": "editor", "areas": {} }`) makes the file unreadable: nobody but the owner signs in, and the start-up lines say why. A bare role word instead of an object is refused the same way.
- **Nothing in a space lets anybody in (decision 15).** A space whose YAML carries any key naming people, roles or spaces to open (in `extra:`, a guardrail, a policy) opens for exactly the people the team file says, before and after the change is accepted.
- **Layers** (`tests/promote.rs` and a new case): Sam reads `acme-base`'s definitions through `acme-dev` with the "from" chip, gets 404 on the base itself, sees none of its drafts or suggestions; promote needs Suggester in both and is refused with its sentence otherwise.
- **Approving.** A Suggester's Ask for review reaches Editors and Owners of that space only; under `--require-review` an Editor can't accept their own; `approvers: 2` is met by two Editors; `waits_for` leaves out a steward who can't accept.
- **Who changes access.** An Owner of one space changes roles there and nowhere else; an Editor can't raise themselves; each change writes one log line and one `access_changed` event.
- **Making a space.** Decision 14's three cases; a reused id asks first.
- **`lorefile workspace make`**: after it, the login token, a person's link, a named token with `--space`, and an OAuth connection all still work, the space's id and history are the same, and the old folder is untouched.
- **The library and a host** (`tests/serve_inprocess.rs`, `tests/host.rs`): `Team::set_access`, `HostCaller::access`, `HostCaller::spaces` unchanged; a `Host` on a folder of spaces with no bucket, with one space building on another.
- `stability/api.txt` gains its lines; `stability/mcp.txt` loses none.

---

## Docs

- **README:** "A small team" (roles, the invite, the log); "Spaces: one server, many ontologies" (a workspace, `workspace make`, a space you can't open isn't there); "One token per tool" (a person's AI follows the person); the library's server section (`Access`, `Role`, `Team::set_access`, `HostCaller::access`); one sentence that access is the server's and not the folder's.
- **CHANGELOG:** Added; and under Upgrading: `team.json` is written as version 2 once a person is limited, and a Lorefile before this release then signs nobody in but the owner.
- **STABILITY.md:** the experimental lines for `team access`, `team add --space`, `workspace make`, `Access`, `Role`, `Team::add_with`, `Team::set_access`, `HostCaller::access`, the `access_changed` event, and `role` in the `spaces` answer.
- **ARCHITECTURE and the crate docs:** who opens what, in one place; the MCP server instructions' sentence about spaces.

---

## Build steps

**Slice A** (about 15 days; an estimate):

1. The one function ("may this caller open this space, and as what?"), `Role`, `Access`, `team.json` version 2, `lorefile team access`, the library calls. The canary test, failing.
2. The page: `Me::reaches` for people, the write gate per space, the picker, the read-only line. Roles' tests.
3. `/mcp`: reach from the person on every call, the level per space, `role` in `spaces`, the refusal sentences; the Allow page and "Connect my AI". The canary passes for tokens and connections.
4. The other rows of Part 13, one by one, each with its line in the canary.
5. Approving, Needs you, `waits_for`, promote.
6. Settings › Team, the space's people card, the log and its event, New space's "who opens it" (after the templates spec's screen is settled).
7. `lorefile workspace make` and its library call; `HostCaller::access`; a `Host` on a folder of spaces.
8. Docs, and the three reviews.

**Slice B** (about 9 days, after its own spec and trial): a bucket keeps a workspace.

Everything is stacked on one release branch and tested once on the release pull request.

---

## Later: finer than a space

The space is the wall in this release. What comes after, and what we would not build:

| Level | What it would mean | Our view |
|---|---|---|
| **Space** | Who may open it, and their role there | This spec |
| **Area** (a group of entities in a space, like Billing) | Who approves changes in that area. A change that touches Billing waits for Billing's reviewer, not just any Editor. Areas already carry an `owner` and a `reviewer`; today they are names shown as hints, and this would make them count | The next step, after this release. Its entry goes in the same `access` object (decision 16) |
| **Area, hidden** | Somebody can't see an area at all | Only if a real case needs it. Areas link to each other, so hiding one leaks through the links, the same as one entity (below). A separate space is usually the answer |
| **One entity or one link** | Somebody can't see or change one definition | Not as a lock. Definitions point at each other: an `Order` names its `Customer`, and a revenue metric reads `Order`. Hide `Customer` and it still shows through every link and metric that names it, and the space's picture breaks for everybody else. A definition that needs a wall goes in its own space, which can still build on the company base. One that only AI apps shouldn't read is `set_private`, which exists. One whose changes need its owner is the area rule above, by putting it in its own area |

Groups ("the dev team" as one entry) are the other natural next step once the lists get long.

## Not in this spec

- Groups ("the dev team" as one entry): each person is set by name. A natural next step once the lists get long.
- Rights per area or per entity inside a space ("Later: finer than a space" says what we would and wouldn't build; decision 16 leaves room for areas).
- A different role for "every space" people in one space (Kit reads everywhere but edits one): set "Only these" for that person instead.
- `--require-review` per space: it stays one flag for the server.
- Guests from outside the company, and a client's own people signing in to their space.
- Company sign-in (SSO) for a self-hosted server: an app's own sign-in covers it (#73, #113).
- Encrypting a space on disk: access is the server's (Part 13, watch 2).
- The bucket's layout for a workspace: slice B's own spec.
