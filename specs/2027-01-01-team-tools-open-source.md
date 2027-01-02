# Spec: Team tools: keys on your own server, and who may do what

Written 2027-01-01. **Status: step 1 (reading) is built, in 0.4.39, experimental and off by default. Steps 2 and 3 (changing) are not.** Every name in the examples is made up (Acme, Priya, Sam).

**Builds on:** [other MCPs as sources](2026-12-24-mcp-sources.md), [access per space](2026-12-18-access-per-space-in-workspace.md), [customer keys](2026-12-19-client-data-with-context.md), named tokens (#43), and the "thin runner, off by default" that [ARCHITECTURE.md §17.4](../ARCHITECTURE.md) left open.

**In one line:** you add another MCP to your own Lorefile server once, with a key that stays on that server, and say for each person and each app key which of its tools they may use.

---

## Before and after

```
BEFORE                                            AFTER

Priya's Claude ──► Lorefile                       Priya's Claude ───┐
               ──► QA database     (own key)      Sam's ChatGPT  ───┼──► Lorefile ──► QA database
               ──► production      (own key)      orders app, QA ───┘       │    └──► production
Orders app, QA ──► QA database     (a copied key)                           │
                                                                            ├ who is asking?
Nobody can say who may do what, or who did it.                              ├ may they, here?
Priya leaves: find and change every key they had.                           └ write it down, then call

                                                  Priya leaves: remove them once.
```

The same four callers, as a table. This is the whole idea:

| | `acme-mongodb-qa` | `acme-mongodb-prod` |
|---|---|---|
| **Priya**, developer | All | Read |
| **Sam**, support | nothing | `find`, `count` |
| App key **orders-app-qa** | `find`, `update-many` | nothing |
| App key **orders-app-prod** | nothing | `find` |

What happens with it:

```
Priya's Claude       "Set order 1007 to sent in QA"           goes through, logged as Priya
Priya's Claude       "Set order 1007 to sent in production"   refused: "You may read acme-mongodb-prod, not change it."
orders-app-qa        reads production                         refused: to this key, acme-mongodb-prod isn't there
orders-app-qa        runs `delete-many` in QA                 refused: "This key may use find and update-many on acme-mongodb-qa."
Sam's ChatGPT        runs `aggregate` in production           refused: "You may use find and count on acme-mongodb-prod."
```

---

## Why, and on what terms

- **The keys have a good home.** On your own server they never leave it, and nobody else holds them.
- **Lorefile knows what a plain gateway doesn't:** what "shipped" means, which table is right, which rule applies. An AI reads that and the rows through one connection.
- **Off unless you switch it on.** Lorefile's promise is "never holds a credential, never calls anything". It stays true for everyone who doesn't ask for this.
- **Tried with a real MCP server before it is published,** on one's own computer and with made-up data. What the first real call teaches changes the code.

---

## Part 1 · Switching it on

```bash
lorefile serve --dir ./spaces --team-tools
```

- Without `--team-tools`: no page, no tools, no key, no call. Everything is as today, byte for byte.
- It needs a sign-in. With `--no-auth` everybody is the owner, so the server refuses to start with both.
- Only `serve` has it. `lorefile mcp` (stdio) doesn't: that program runs as the same user as the AI that started it, so the AI could read the keys' file itself.
- The flag isn't `--tools`: that one already picks which of Lorefile's own tools an AI sees.

## Part 2 · Where the keys live

**Three ways, one rule: a key is never in the YAML, in git, in an export, in a log, or in an answer.**

| | How | Good for | What Lorefile keeps |
|---|---|---|---|
| **A. Typed on the page** | The owner types it once | Trying it, a small team | The key, locked, in `.lorefile/` on your disk |
| **B. Given from outside** | The server's environment has it; the page only names it | Docker, Kubernetes, a secret manager | Only the name |
| **C. Your app keeps it** | An app that runs Lorefile inside it gives its own lock | An app with a cloud's key service | The locked text, or nothing |

### A. Typed on the page

- The key is locked (AES-256-GCM) together with the MCP's name and address. Locked text moved to another entry, or pointed at another address, doesn't open.
- The lock's own key comes from `LOREFILE_LOCK_KEY_FILE` (a Docker secret) or `LOREFILE_LOCK_KEY`. If you give neither, Lorefile makes one on first use and keeps it in `.lorefile/lock.key`, readable by the server's user only. n8n does the same with its `~/.n8n` folder.
- **If the lock's key is lost,** the saved keys can't be opened. The server still starts, the page says so as it opens, before anybody's call fails, and asks for each key again. Nothing else breaks.

What the lock does and doesn't protect, said plainly in the docs:

| Somebody gets | Lock's key made by Lorefile | Lock's key given from outside |
|---|---|---|
| The MCP list alone (a copied file) | Safe | Safe |
| The whole disk or a backup of it | **Not safe**: the lock's key is in it | Safe |
| The running server itself | Not safe | Not safe |
| **An AI with a shell on the same computer** (Claude Code, as your own user) | **Not safe**: it can read what you can read | **Not safe** |

The last row matters most on a laptop, and no lock changes it. So the docs and the page say: **for production, or for a key that can change things, run Lorefile on another computer than the one your AI has a shell on.** While the lock's key sits beside the keys, the page also shows one line: "For a shared server, keep the lock's key outside this folder."

### B. Given from outside

```
Key   ( ) Type it here
      (•) The server already has it, named  LOREFILE_MCP_[ ACME_QA      ]
```

```bash
LOREFILE_MCP_ACME_QA=…                                   # or LOREFILE_MCP_ACME_QA_FILE, a file, as Docker secrets do
LOREFILE_MCP_ACME_QA_ADDRESS=https://mongodb.acme.example/mcp
```

- **The server names the address too, and the key goes nowhere else.** Otherwise someone on the page could add an entry with an address of their own, name this key, and receive it.
- The name always starts with `LOREFILE_MCP_`, so no other setting of the server (its login token, a cloud key) can be named.
- It is read at each use, so changing the secret needs no step in Lorefile.

### With a bucket

A server started with `--bucket` keeps its lists in the bucket. The MCP list goes there too, with its keys locked. The lock's key **never** does, so on such a server it must be given from outside. Without it, typing a key is refused with a sentence that says what to set.

### A whole Docker example

```yaml
services:
  lorefile:
    image: ghcr.io/lorefile/lorefile
    command: >
      serve --dir /spaces --port 7070 --host 0.0.0.0 --team-tools
      --team-tools-allow http://qa-read:3000 --team-tools-allow http://qa-change:3000
    ports: ["127.0.0.1:7070:7070"]
    volumes: ["spaces:/spaces"]
    environment: { LOREFILE_LOCK_KEY_FILE: /run/secrets/lorefile_lock }
    secrets: [lorefile_lock]

  qa-read:                                     # MongoDB's own open-source MCP server, with a login that only reads
    image: mongodb/mongodb-mcp-server
    environment:
      MDB_MCP_TRANSPORT: http
      MDB_MCP_HTTP_HOST: 0.0.0.0
      MDB_MCP_DANGEROUS_HOST_BINDING: "true"   # safe here: no `ports:`, and the header below
      MDB_MCP_HTTP_HEADERS: '{"x-lf-key":"${QA_READ_WORD}"}'
      MDB_MCP_READ_ONLY: "true"
      MDB_MCP_CONNECTION_STRING: "${QA_READER}"

  qa-change:                                   # the same program, with a login that may write
    image: mongodb/mongodb-mcp-server
    environment:
      MDB_MCP_TRANSPORT: http
      MDB_MCP_HTTP_HOST: 0.0.0.0
      MDB_MCP_DANGEROUS_HOST_BINDING: "true"
      MDB_MCP_HTTP_HEADERS: '{"x-lf-key":"${QA_CHANGE_WORD}"}'
      MDB_MCP_CONNECTION_STRING: "${QA_WRITER}"

volumes: { spaces: {} }
secrets: { lorefile_lock: { file: ./lorefile_lock.txt } }
```

MongoDB's server has no sign-in of its own, and its docs say so. In this setup Lorefile **is** the door: the two MongoDB servers have no `ports:`, so nothing outside this private network reaches them. They also ask for one fixed header each (`MDB_MCP_HTTP_HEADERS`), and refuse whoever comes without it: give Lorefile the same word as the key, in the header `x-lf-key`. The addresses to add are `http://qa-read:3000/mcp` and `http://qa-change:3000/mcp`; without `/mcp` nothing answers.

MongoDB's server doesn't start on `0.0.0.0` unless `MDB_MCP_DANGEROUS_HOST_BINDING` is set as well, because on most computers that would open a database to the whole network. Here it doesn't, for the two reasons above: no `ports:`, and the header. Never set it together with `ports:`.

## Part 3 · One entry for each place

An **entry** is one MCP as Lorefile knows it: a name, an address and its key. (The page never uses the word; it says the MCP's name.) QA and production are two entries, never one entry with a switch:

```
Tools                                                                          [ Add an MCP ]
┌───────────────────────────────────────────────────────────────────────────────────────────┐
│ acme-mongodb-qa                            Not production        5 tools on · 2 may change│
│ acme-mongodb-prod                          PRODUCTION            3 tools on · reading only│
└───────────────────────────────────────────────────────────────────────────────────────────┘
```

**Each entry has a door for reading, and may have a second one for changing.** A door is an address and its key.

```
acme-mongodb-prod
  Reading     http://prod-read:3000/mcp key saved 1 Jan by the owner     [ Replace ]
  Changing    none: nothing can be changed here                          [ Add ]
```

- Reading always goes through the reading door, also for somebody who may change things.
- With no changing door, nobody can be given a tool that changes things there.
- **Make the reading login one that can only read, at the service itself.** Then the database refuses a change even if our code has a mistake, or a tool says it only reads and doesn't. This is the strongest safeguard here. Lorefile can't see whether a login can only read, so the form asks you to tick that you made it so.

**Each entry is marked Production or not.** The form asks, and an entry without a mark counts as Production. The mark is checked on **every call**, not only in the form:

- An app key's mark has to be the same as the entry's (Part 5).
- Changing a mark from Production to not takes every app key off the entry and every changing tool from everybody. The owner then gives access again. So no one gets more because of one click.
- Adding an entry whose address is already in another entry with the other mark shows both and asks "Is this a different key?". Some services have one address for QA and production (MongoDB Atlas is one), so it can't simply be refused.

## Part 4 · Who may do what

**Everybody starts with nothing, the owner too.** LiteLLM starts with everything open when no list is set; we don't.

**Access is a tick for each tool.** Three quick picks fill the ticks in, so nobody ticks forty boxes:

| Quick pick | Ticks |
|---|---|
| **Read** | Every tool that only reads |
| **Write** | Every tool that changes things, and none that reads (a program that only adds rows, say) |
| **All** | Both |
| **Picked by hand** | Just the ones you tick |

```
acme-mongodb-qa  ›  Who may use what                                              [ Add ]
┌───────────────────────────────────────────────────────────────────────────────────────┐
│                                       only read               change things           │
│                                 find  count  aggregate   update-many  delete-many     │
│ Priya               [ All    ▾ ]  ✓     ✓       ✓             ✓            ✓          │
│ key · orders-app-qa [ Picked ▾ ]  ✓     ·       ·             ✓            ·          │
└───────────────────────────────────────────────────────────────────────────────────────┘
  Only the tools you switched on for this entry are shown. Everybody else: nothing.
```

- **Switching a tool on for the entry comes first.** One you never switch on (`drop-database`, say) can't be ticked for anybody, and All doesn't include it.
- **A quick pick follows along; a list picked by hand never grows.** When the owner later switches on a new reading tool, everybody with Read or All gets it, and the switch says so first: "Priya and 2 others get this tool too."
- **A tool that takes an address is in no quick pick.** It can reach other places than its own MCP, whatever it says of itself. MongoDB's `connect` is marked "only reads", and opens any database that is named to it: production, from the QA server. So Lorefile looks through a tool's arguments, at any depth, for one that takes an address (`connectionString`, `url`, `uri`, `host`, `endpoint` and the like). When the owner looks at such a tool, it says "This tool takes an address, so it can reach other places than this MCP", and which argument it is. Read, Write and All leave it out; only a tick by hand gives it. It goes by the words: an address under a name that doesn't say so isn't seen, which is one more reason that the owner reads each tool in full.
- **A tool that changed since it was approved is off for everybody,** ticked or not, until the owner has looked. Lorefile sees it within a minute: before a call it reads the list of tools again when the last look is a minute old.
- **A tick is for a tool, not for what's inside it.** `find` reads any collection that the login can see. To keep somebody out of `salaries`, use a login that can't see it, as a separate entry.

**Who it is given to:**

- **A person.** Sam.
- **The owner:** whoever holds the server's login, through the AI apps they allowed themselves. The log says "the owner". If your team shares that login, add yourselves as people instead, or the log can't say who it was.
- **A group:** "everybody who opens `acme` as Editor or above", the roles Lorefile already has.
- **An app key** (Part 5).

**When two lines apply:** the person's own line counts and the group's doesn't. Of two groups, only the tools that both tick. So "all Editors read production" with "Sam: nothing" keeps Sam out.

```
acme-mongodb-prod  ›  Who may use what                                            [ Add ]
┌───────────────────────────────────────────────────────────────────────────────────────┐
│                                                       only read                       │
│                                                 find  count  aggregate                │
│ Everybody who opens acme as Editor  [ Read   ▾ ]  ✓     ✓       ✓                     │
│ Sam                                 [ Picked ▾ ]  ✓     ✓       ·                     │
│ key · orders-app-prod               [ Picked ▾ ]  ✓     ·       ·                     │
└───────────────────────────────────────────────────────────────────────────────────────┘
  Write and All can't be picked here: this MCP was given no login that can change things.
```

Priya is an Editor, so the first line covers Priya too. The same facts show on the other side too: a person's sheet and a key's sheet list what each may reach.

**A call goes through only if every one of these says yes**, checked on each call:

1. The entry isn't stopped, and has the door this needs.
2. The tool is on, and was still the one the owner read and approved when Lorefile last looked, within a minute.
3. This tool is ticked for this person, or this app key.
4. For a person: this AI app of theirs was allowed it too (Off, Read, or Everything I may use; it starts Off).
5. For an app key: its mark is the entry's mark, and it hasn't ended.
6. The other service's own login allows it. It always has the last word.

**Only the server's owner gives access.** Lorefile today also lets an Owner of one space raise people there. While a group line names a space and a role, only the server's owner can raise somebody to that role in that space, by hand or by a merge of spaces. Otherwise raising Tom to Editor would quietly open production to Tom.

Giving Priya a tool that changes things doesn't give it to the AI apps Priya connected before: Priya turns that on for each, once.

**When the list of who may use what can't be read, nobody gets more by it.** No new space takes an old one's name, no Owner of a space changes a role and no merge is published until it can be read again. Taking somebody's access away goes on.

**One risk stays, and from step 2 on the page says it:** somebody who may read production and change QA could have their AI copy a real customer's row into QA. The log shows both calls. Nothing stops it.

## Part 5 · App keys

An app key is a program's own sign-in, such as the orders app in QA. Lorefile already has them: named tokens (`lorefile token add`). Today one says which spaces it reads. This adds which MCPs it may use.

```
New app key

  Name        [ orders-app-qa            ]
  For         [ The orders app, in QA    ]
  Used in     ( ) Not production    ( ) Production          (you have to pick)
  Holder      [ Priya ▾ ]
  Ends        [ in 90 days ▾ ]

  May use     acme-mongodb-qa      [ Picked ▾ ]
                 only read         [x] find   [ ] count   [ ] aggregate
                 change things     [x] update-many        [ ] delete-many
              acme-mongodb-prod    not for a key used outside production

  Definitions [ Read ▾ ]  in  [ acme ▾ ]

                                                          [ Make the key ]
```

Or:

```bash
lorefile token add orders-app-qa --for "The orders app, in QA" --not-production --holder Priya \
    --level read --space acme --mcp acme-mongodb-qa=only:find,update-many --ends 90d
```

`--mcp` takes `read`, `write`, `all` or `only:` and the tools' names, and can be given more than once.

**The rules for app keys:**

- **It gets only what its own lines say.** Never a group's access, never everything.
- **It is for production, or not, for good.** A key made for QA can't be given production: the form doesn't offer it, the command refuses it, and each call checks it. So the QA app can't reach production because somebody picked the wrong line.
- **A production key can't be given QA either.** A program that holds both could copy real customers' data into QA with nobody watching.
- **Keys you made before this get nothing** until you say what each is for.
- **It has a holder:** the person who looks after it. That person can't say yes to what the key asks (Part 6).
- **It ends.** 90 days unless you choose otherwise; "never" has to be picked. Needs you says so 14 days before.
- **Replace without a break.** "Replace" makes a second secret for the same key. The old one stops by itself after 7 days, or at once if it leaked. There are never more than two: replaced again within the 7 days, the one from before the last stops at once, and Lorefile says so.
- **Seen and cut off.** Last used, how often, what was refused. Revoke works from the next call.
- **Limits:** 60 calls a minute for one key, which the owner can change, and 20 refused calls a minute for anybody. For everybody together, 4 calls run at once to one MCP and 16 in all; one more is told that it is busy, and that counts toward nothing.
- **Shown once,** kept only as a hash, as today.

**An app calls it the way an AI does**, with one request:

```bash
curl https://lorefile.acme.example/mcp -H "Authorization: Bearer $LOREFILE_KEY" -H "Content-Type: application/json" \
  -d '{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"read_with_tool",
       "arguments":{"mcp":"acme-mongodb-qa","tool":"count","args":{"collection":"orders"}}}}'
```

**Who else holds a key, and what they get here:**

| Key | Team tools |
|---|---|
| App key (named token) | What its lines say |
| A person's own AI app that signs in with a key | What its **person** may do, not an app key's rules |
| The agent token | **Nothing.** Everybody may share it, so the log couldn't say who. Connect the AI by signing in, or make an app key |
| Customer key | **Never.** A customer must not reach a team's database |
| Key-making key | **Never** |

## Part 6 · Reading, and then changing

The AI, or the app, sees up to three tools, however many MCPs are behind them:

| Tool | Shown to | Marked |
|---|---|---|
| `find_tool` | Whoever may use something | only reads |
| `read_with_tool` | Whoever may read something | only reads |
| `change_with_tool` | Whoever may change something | **not** only reading, so ChatGPT and Claude can ask the person first |

**Which kind is a tool?** The service says: reads, or changes. If it says nothing, it counts as changing, until the owner ticks "I checked: it only reads". A tool that changes is never run by `read_with_tool`.

**How a change goes through:**

| | Not production | Production |
|---|---|---|
| A person's AI | Goes through. Their AI app asks them first, if it does that | **Waits for a yes** on Lorefile's page |
| An app key | Goes through | **Waits for a yes** |

**Never sent twice.** Lorefile writes "started", sends the call once, then writes how it ended. If the answer doesn't come, the AI is told "It may have happened. Look before you try again."

A connection that uses team tools only suggests changes to Lorefile's own definitions. Text from another system can carry hidden orders.

**Changing production: the picture.** It's the last step to be built, and it gets its own short spec first.

```
Needs you
┌──────────────────────────────────────────────────────────────────────────┐
│ Priya's Claude wants to change acme-mongodb-prod          2 minutes ago  │
│   Mark an order as sent     order 1007                                   │
│   It sends      update-many   orders where id = 1007  →  status: "sent"  │
│   Your rule     "Only a paid order is sent"                              │
│                 Lorefile looked: order 1007 is paid           passes     │
│                                        [ Say no ]   [ Yes, do it once ]  │
└──────────────────────────────────────────────────────────────────────────┘
```

What that spec has to hold:

- **Who may say yes:** the owner, or a person who has that same tool on that entry. Never the one who asks, and never the holder of the key that asks. An owner who is alone may say yes to their own.
- **The yes is for exactly that call,** once, within 1 hour. The page shows every value that will be sent, hidden characters included. Everything in Part 4 is checked again at the yes.
- **Lorefile looks the facts up itself,** through the reading door. An AI that says "the order is paid" proves nothing. "I can't tell" is not a pass.
- **Lorefile builds the call from the business's own action,** not from what the AI wrote. The AI says "mark order 1007 as sent"; the action in the space says what that sends. So a check on order 1007 can't become a change to all orders. In production, a changing tool that no action names stays off.

A plain gateway can't do the last two: it doesn't know the business's rules or actions.

## Part 7 · Calling your own servers safely

The rules: `https`, a public name, no redirects, the address checked as the connection is made, 45 seconds, 2 MB. On your own server there is one more need: your other MCP often sits on a private address (`http://qa-read:3000`).

- **Private addresses are allowed one by one, where the server starts:** `--team-tools-allow http://qa-read:3000`, repeatable. Never from the page: whoever signs in there isn't always the person who runs the machine, and could otherwise use Lorefile to look around inside the network.
- It allows exactly that name and port, and only **as an entry's own address**. Another server that names it ("sign in over there") is refused. Plain `http` works only for those.
- **Never, even when allowed:** the addresses where cloud machines hand out their own secrets (`169.254.…`, `fd00:ec2::254`, `100.100.100.200`), and Lorefile itself.
- **Programs started on the spot are not in this version** (`npx some-mcp`). Starting a program named on a web page lets whoever has that page run anything on the machine. Run it beside Lorefile, as in the Docker example.

## Part 8 · The log

One line for each call, in `.lorefile/team-tools-log/`, a file for each day (UTC), shown on the Tools page:

```
10:04   Priya · Claude            acme-mongodb-qa     update-many   went through    0.3 s
10:02   key · orders-app-qa       acme-mongodb-prod   –             refused: not for this key
09:58   Sam · ChatGPT             acme-mongodb-prod   count         went through    0.2 s
```

- Who, what, when, how it ended, the names of the arguments. Never their values, and nothing from the answer. The one exception: a change to production that somebody said yes to keeps what was shown to them, locked as the keys are.
- **No line, no call:** "started" is saved before the call goes out, and how it ended after. A full disk stops team tools and nothing else. A line that was cut off half way never swallows the next one.
- Every change to who may do what is a line too: "The owner gave orders-app-qa: find and update-many on acme-mongodb-qa". An auditor asks for that one first. When such a change wasn't saved after all, a second line says so, and no event is sent for it.
- 90 days, then the day's file is deleted whole. With a bucket, each call is its own small file there, so calls don't wait for anybody's save; the old ones go a few hundred at a time until none is left, and what somebody did with the command line on the server's folder is taken in.
- A key's own page looks through the newest 500 lines of the log, and says so when there may be more.
- `--events-log` sends the same lines to your own system. That copy is sent after the answer, so the log here is the one that counts.

## Part 9 · In an app that runs Lorefile inside it

```
                         Lorefile
           ┌────────────────────────────────────────────────────┐
           │   who may · approve a tool · call · log · the page  │
           └────┬───────────┬──────────────┬──────────────┬─────┘
             the lists    the lock       the log        limits

 a server    .lorefile/   .lorefile/ or  .lorefile/    its memory
 of yours:                your secret
 an app of   a database   a cloud's      a database    a database
 yours:                   key service
```

Those four places are the only things an app replaces (`ServeOptions::team_tools`, experimental). Each is asked per workspace, since one app may answer for many. The app also tells Lorefile, for each caller, who it is, how much of the team tools this connection may use, and for a key how many calls a minute; a workspace that is paused says "none".

**What only the app knows, it says.** Lorefile drops somebody's lines when they leave its own team, when its own token is revoked and when its own space goes. An app with lists of its own has people, keys and spaces that Lorefile never hears of, so it calls:

| When | The app calls |
|---|---|
| Somebody gets, or loses, an MCP on a screen of the app's | `give`, `take`: with the checks the page makes, so nothing goes in that the page would refuse |
| A person leaves, or a key is revoked | `forget` |
| A space is deleted, or another is about to take its name | `forget_space`. Otherwise everybody with a role in the new one gets what was given in the old one |
| A role is given, raised or taken, or spaces are merged | `gains`, first: which MCPs that would open to this person. When it names one, only the workspace's owner may say yes |

When one of these is an error, the app doesn't go on with what it was for. It never writes what is in a record itself. And it may name its own people and keys (`TeamToolsLists::names`), so that the page shows names and offers them, where it would otherwise show ids; `give` then gives to nobody else. To give to everybody with a role in a space, it also says which spaces there are (`TeamToolsLists::spaces`): a line for a space that isn't there would wait for whoever makes one of that name.

## Part 10 · The promises that change

Lorefile says in many places that it never holds a credential and calls nothing. For whoever switches this on, that stops being true. All of these change in the same release:

- README: the first picture's text, "Nothing on the network unless you ask" (four things call out; this is the fifth), and what connecting shares
- STABILITY.md rule 11 (what the library never does), with `src/lib.rs`'s "What the library never does"
- ARCHITECTURE.md (the keeper rule near the top, and §17), DEPLOY.md, PRODUCTION.md (Secrets, Logical access)
- BACKLOG.md's bin: "The server executing actions with a credential vault: withdrawn by design"
- `docs/`, made from the README

Draft: **"By default Lorefile holds no key and calls nothing.** Switch on team tools, and it keeps the keys you give it, locked on your own server, and calls only the addresses you added."

---

## Build order

| Step | What | Gives you |
|---|---|---|
| **1** | Parts 1–5, 7 to 9, **reading only**. People, groups and app keys, with a tick for each reading tool (Read, or picked by hand) | QA and production, each person and key with its own tools to read with |
| **2** | **Changing, outside production:** the changing tools get their ticks, with Write and All | "Read and write on QA, only read on production" |
| **3** | **Changing in production**, with a yes and the business's rules. Its own short spec first | The full picture |

Each step is a release of its own, with its own security review. After step 2 the table at the top works as written, because in it nobody changes production.

---

## Decisions

| # | Question | Answer |
|---|---|---|
| 1 | Where may keys live? | **Typed and locked on your disk**, or **given by the server's environment**. Both |
| 2 | The lock's key, when nobody gives one | **Made by Lorefile**, in the same folder, with a plain warning |
| 3 | QA and production | **Two entries**, each marked Production or not, checked on every call |
| 4 | One login for an entry, or two? | **One that only reads, and a second only where you want changes** |
| 5 | Access when nothing is set | **Nothing**, for the owner's AI too |
| 6 | Access for a whole MCP, or for each tool? | **For each tool, from the first step**, with Read, Write and All as quick picks |
| 7 | Access given to | **People, the owner, groups (space and role), app keys** |
| 8 | Two lines disagree | **The person's own counts; of two groups, only the tools both tick** |
| 9 | Who gives access? | **The server's owner only**, for now |
| 10 | May one app key reach both QA and production? | **No** |
| 11 | How long an app key lasts | **90 days**, unless you choose otherwise |
| 12 | The shared agent token | **Nothing**: sign in, or make an app key |
| 13 | Customer keys | **Never** |
| 14 | A change outside production | **Goes through** |
| 15 | A change in production | **Waits for another person's yes**, and the business's rules must pass |
| 16 | Private addresses | **Only those named when the server starts** |
| 17 | MCPs that are started as a program | **Not in this version** |

---

## For the build

**Cargo:** a feature `team-tools` (`serve`, `ureq` with `ureq/rustls`, `ring`; all in `Cargo.lock` already), in `default` so the release binaries and the Docker image have it. Off at run time without the flag. An app with `default-features = false` gets it only by asking.

**New files:**

| File | Holds |
|---|---|
| `src/team_tools/outside.rs` | Calls: checked lookup, the allowed private addresses, limits |
| `src/team_tools/client.rs` | Speaking MCP, both versions; a key, a client ID and secret, or nothing |
| `src/team_tools/keeper.rs` | The lock, `LOREFILE_LOCK_KEY`, `LOREFILE_MCP_…`; the app's own, when given |
| `src/team_tools/places.rs` | The four places an app may replace (Part 9) |
| `src/team_tools/files.rs` | The lists and the log in a folder or a bucket |
| `src/team_tools/access.rs` | Part 4's rules, as plain functions with a table of tests |
| `src/team_tools/mod.rs`, `owner.rs`, `keys.rs`, `call.rs` | Entries, approval, fingerprints; what the owner does; app keys; the two (then three) tools |
| `src/serve_team_tools.rs` | The page's API, and who is asking |
| `src/ui/…` | The Tools page, the lines on a person's and a key's sheet |

**Files it keeps,** in `.lorefile/`, mode 0600, by the same rules as `tokens.json` (`signin.rs`: one that git holds or could commit isn't used, and its successor goes in the git folder):

```
team-tools.json          version, id (random), stopped, entries [ { name, production, read: door, change: door?,
                           tools [ … each from one door ], may [ { person | owner | space+role | key, gives: read | write | all | [tool names] } ] } ]
                         door = { address, how, header, client_id, sign_in, key: sealed | env name }
team-tools-log/          2027-01-02.jsonl, one for each day: "started" and "ended" for each call; each change of access
team-tools-waiting.json  step 3: calls that wait for a yes, locked
lock.key                 only when none is given; never in a bucket, never in an export
tokens.json              + production, holder, for, ends, second hash, and for a person's own key: team_tools off|read|change
oauth.json               + the same team_tools for each connection
```

- **A quick pick is kept as its word,** not as the tools it ticked that day, so it follows along; a list picked by hand is kept as names. A name in a list that the entry no longer has gives nothing, and a tool that comes back under that name is off until the owner has looked.
- **Access lives in one place,** `may`. Nothing in `tokens.json` says which MCPs a key reaches.
- **`tokens.json` becomes version 5** once a token has one of the new fields: an older Lorefile then turns every named token off, rather than reading a key without its end.
- **`may` names a key by an id, not by its name:** a new key called `orders-app-qa` after the old one was revoked must not get the old one's access. Named tokens have no id today. It is made from the token's first hash, so every server that shares a bucket gives the same one, and a revoked token can't come back as another (`bucket/current.rs` remembers the revoked ones by id, or by hash where there is none).
- **A group line names a space by its id.** When an id is used again for a new space, the question "clear or keep who opened it?" covers these lines too. A space that is archived or gone gives nobody access.
- **Outside calls never run inside the bucket's save.** `bucket::home::write` runs a request again, up to 20 times, when somebody else saved first, and holds everybody's saves meanwhile. So: save "started" (and, in step 3, use up the yes), let go, call once, save "ended".
- **What the lock is tied to** is fixed, to the letter, as what was locked opens with that text alone: `lorefile-team-tool:v1:<workspace>:<name>:<address>`, then a space and the sign-in address when there is one. On a server of yours `<workspace>` is the random `id` in `team-tools.json`, never the folder's path, which changes with a Docker mount. A changing door's text starts `lorefile-team-tool-change:v1:`.
- **The owner** is `owner` in `may`: their connections carry no person today (`oauth.rs`). A token with a person (`tokens::add_theirs`) follows that person.

**Tests** (stand-ins only, nothing real):

- Part 4's six checks: every mix of entry, tool, line, connection and key, each refused one at a time.
- Ticks: each quick pick and a list by hand, before and after a tool is switched on, switched off, changed, renamed and gone. `find_tool` shows a caller only the tools ticked for them, and never says that others exist.
- A tool that takes an address: by its name, its format or what is said of it, at any depth; in no quick pick, before and after it is switched on, also in a record from before this; said to the owner; and a tool that starts to take one. A tool that only mentions one isn't warned of (each of MongoDB's does).
- A stand-in of MongoDB's shape: 18 tools, the longest 13 KB. What each asks for reaches the AI whole, in an answer no longer than any other of Lorefile's, and so does a refusal by the other service.
- The four callers of the table at the top, end to end, with two stand-in databases.
- An app key and an entry with different marks: on the page, by command, by API, on a call, and after the entry's mark is changed. A token from before this.
- Somebody raised to Editor by an Owner of one space, and by a merge of spaces, doesn't reach an MCP through a group line.
- Without the flag: the same answers as 0.4.38, byte for byte.
- No page, answer, error, log line, export, bucket or git commit holds a key, also when the other service repeats it.
- A key from the environment goes to its own address only. `LOREFILE_TOKEN`, and any name outside `LOREFILE_MCP_`, can't be used.
- A lost, wrong or unreadable lock key: the server starts, and the entry says what to do. A folder that moved still opens its keys.
- With a bucket: two servers saving at the same moment, and the stand-in counts one call, not two.
- Private addresses: one that is allowed, the same name on another port, a name that turns to another address, a public server that names an allowed one as its sign-in, each cloud address, Lorefile itself, a redirect.
- A new key with an old key's name gets nothing of the old one's. A replaced secret stops after 7 days.
- A changing tool through `read_with_tool`; a tool that says nothing; one that changed since it was approved; a reading call never uses the changing door.
- An app's own lists: a record it kept from an older version still opens, with a key and with a client ID and secret, and the same people reach the same MCPs. What the app gives, takes and forgets by call is what the page shows; a reused space name asks first there too.
- A list nobody can read: no space takes an old name, no role is raised, no merge is published.

## Not in this version

- Each person's own sign-in to the other service.
- Somebody other than the owner giving access.
- An app saying which of its own users it asks for.
- Programs started by Lorefile (`npx …`).
- Keeping the lock's key in the Mac's keychain.

## What was checked, and what wasn't

**Read on 1 January 2027:**

- n8n makes its own encryption key on first start, in `~/.n8n`, or takes `N8N_ENCRYPTION_KEY`: [docs](https://docs.n8n.io/deploy/host-n8n/configure-n8n/basic-configuration/configuration-examples/set-a-custom-encryption-key.md).
- LiteLLM gives MCP access by key, team, organization, user, end user and agent; the strictest wins; with no list anywhere everything is open: [docs](https://docs.litellm.ai/docs/mcp_control.md).
- MongoDB's own MCP server has an HTTP mode on `127.0.0.1:3000`, doesn't check who calls it, and has a read-only switch: [options](https://www.mongodb.com/docs/mcp-server/local-mcp/configuration/options/). Its docs also advise a read-only database user, and never a writing one: [security](https://www.mongodb.com/docs/mcp-server/local-mcp/security-best-practices.md). A changing door goes against that last line, which is why it is separate, optional, and for places like QA.
- MCP says a tool's own marks aren't to be trusted from a server you don't trust, and that a person should be able to say no to a call: [tools](https://modelcontextprotocol.io/specification/2026-07-28/server/tools).

**Checked against the code:** a second reader went through a first draft with the code and found 15 gaps, all worked into this one. The main ones: a key given by the server could have been sent to anybody's address; a bucket could have sent a change twice; an Owner of one space could have opened production to somebody; the owner had no line of their own.

**Tried with MongoDB's own MCP server** (3.6.0, its Docker image, on this computer, with made-up data; also as the Docker example of Part 2, as DEPLOY.md gives it) on 1 January 2027, after step 1 was built: two app keys, one for QA and one for production, each read its own and nothing of the other. It changed four things here: a tool that takes an address, the Docker example, how `find_tool` fits tools of 13 KB in its answer, and that rows given twice in one answer go to the AI once.

**Not checked:** no real account or data was used. Whether ChatGPT and Claude each ask the person before `change_with_tool` has to be seen live.
