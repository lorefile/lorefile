# Running Lorefile in production

The questions this answers: how several brands share one server, where the files live (a disk, git, or an S3/GCS bucket), whether DuckDB is "installed per brand", what a production deployment still needs, what SOC2 asks of it, and which open-source licence to use. Plain English first, commands second, honest status at the end of each part.


> A server an app starts inside itself (`lorefile::Server`, the `serve` feature, 0.4.2) is this same server: everything here applies to it, with its tokens kept in that folder's `.lorefile/auth.toml` and never read from the environment.

---

## 1. One server, many spaces

A **space** is one ontology: one brand, one business unit, one client. The server holds many of them.

**Before** (one folder per brand):

```
lorefile serve --dir brand-one --port 7070
lorefile serve --dir brand-two --port 7071      # two servers, two ports, two MCP entries
```

**After** (one folder of spaces):

```
spaces/
  brand-one/        ← a space: ontology.yaml, types/, constraints/, actions/, data/ …
  brand-two/
  .lorefile/          ← the server's own state; it writes a .gitignore that hides itself
    examples/       ← the examples and packs that ship inside the binary, rewritten at start

lorefile serve --dir ./spaces --allow-edit    # one server, one port
lorefile mcp   --dir ./spaces                 # one MCP server for every space
```

The page shows one space at a time and has a picker at the top:

```
┌──────────────────────────────────────────────────────────────────┐
│ [brand-one · 12 entities ▾]  brand-one v0.1.0   12 entities · 13 links │
│   Your spaces                                                      │
│     brand-one · 12 entities                                          │
│     brand-two · 4 entities                                           │
│   Examples that ship with it                                       │
│     ecommerce · 12 entities        ← read-only, to see how it is done │
│     supply-chain · 10 entities                                        │
│   Packs for common MCPs                                             │
│     meta-ads · 12 entities                                            │
│   ＋ New space…                 ← blank, starter, or a copy of any   │
└──────────────────────────────────────────────────────────────────┘
```

Each space has its own URL (`/s/brand-two/`), its own API (`/s/brand-two/api/…`), its own DuckDB catalog, its own proposals inbox and activity log. Shipped examples have ids that start with `@` (`@ecommerce`, `@meta-ads`), are always read-only, and can be copied into a space of yours with one click. Leave them out with `--no-examples`.

Over MCP, agents say which space they mean. With one space of yours it is implied; with several, every tool takes `space:` and the tool list names them:

```
describe(space: "brand-two", name: "Campaign")
validate(space: "brand-one", action: "cancel_order", inputs: {…})
spaces()                                     → what each space holds
```

A server dedicated to one space is one flag away: `lorefile mcp --dir ./spaces --space brand-two`.

**What is shared and what is not.** Folders, catalogs, logs and proposals are per space. The process, its flags and its credentials are shared: `--allow-edit` applies to every space, and there is one login token (and one agent token) for the whole server, not one per space. The people you add in Settings › Team (0.4.10) have sign-ins of their own, for every space on the server too. That is the right shape for brands inside one company. For separate customers, run one container per customer (part 4): a process boundary is what an auditor wants to see, and it is what a hosted version would do.

Status: built. `validate --dir ./spaces` checks every space, for CI.

---

## 2. Where the files live: disk, git, or a bucket

An ontology is a folder of small text files. The binary reads and writes a folder, so the question is how that folder gets onto the machine and how it survives a restart. Three answers for the program, and a fourth for an app that embeds the library.

| | How it works | Good for | Watch out for |
|---|---|---|---|
| **A. A persistent disk** | Docker volume, EBS, a GCE persistent disk, mounted at `/spaces`. | The simplest start. One container, one disk. | One replica only (two servers on one folder would race). Back the disk up yourself. |
| **B. Git is the home** (recommended for teams; the default inside the app) | Every accepted change is already a commit: a new space starts its own repository, and a `/spaces` that is one repository (cloned at boot) gets one commit per change, no flag. Push from Settings, or a small loop. The disk becomes disposable. | Review, history, rollback, and the change-management evidence SOC2 wants, for free. | Pushing from a container needs a deploy key in its secret store. Pushing by itself on every commit is a backlog flag (`--push-edits`), not built. |
| **C. A bucket is the home** (GCS; S3 only as a mount) | `lorefile serve --bucket gs://restaurant/hr` keeps a space in a Google Cloud Storage bucket, drafts, suggestions and `private/` included, and the folder is a working copy (0.4.10, experimental; C1 below); since 0.4.27 a whole workspace of spaces, each saving by itself. For S3, mount the bucket (AWS `mountpoint-s3`, `s3fs`) at `/spaces`, or sync a disk to it (`rclone sync` on a timer). | A host with no disk that lasts; several servers for one space. A mount suits backups, and the data files (Parquet) that sit next to the ontology. | `--bucket`: one workspace for each server, and nothing is saved while the bucket can't be reached. A mount: git can't safely run on one, so use it as a backup, never as the live folder. |
| **D. Your app's own store** (the library, 0.4.8, experimental) | An app that embeds Lorefile implements `lorefile::Store` over its database or object store and opens each space with `Space::open`: the same YAML files, one commit per accepted change (compare and swap on the store's version), proposals and locks in the store too. No folder, no copy per request. | A host app that keeps many spaces in a database. | The program (`lorefile serve`, the CLI) still reads folders; branches, drafts, Push and Pull are a folder's; `uses: {space: ..}` needs a folder beside the space. |

### C1. `--bucket`: Google Cloud Storage (0.4.10, experimental)

```
lorefile serve --dir ./hr --bucket gs://restaurant/hr --allow-edit
```

The folder is a working copy, where git runs as it always has. For each request the server brings in what is new in the bucket, lets Lorefile answer, saves what that changed, and only then sends the answer. So the page never says "saved" for something the bucket doesn't have.

```
gs://restaurant/hr/
  current.json                 what counts now: each branch, each card, the other files
  main/<name>.pack             git objects, never changed once written
  drafts/sam/<name>.pack
  proposals/<id>/<name>.json   a suggestion's card
  state/<name>                 private/, the activity log, people's access
```

A save uploads its new files first, under names nobody reads yet, then swaps `current.json`, only if it is still the version it read. That one step saves everything or nothing. If somebody else was first, the server brings in their change and answers the request again on top of it, a few times, and then says that others are saving.

| | |
|---|---|
| **Set it up** | Make a bucket, and give the server's account the role **Storage Object User** on it. One folder of the bucket holds one workspace: its first space where a bucket of one space keeps it, each other space under `spaces/<number>/`, and the list of them (`spaces.json`) beside the team. Start a server on a folder of spaces, or on an empty folder, which it fills with all of them. A folder that is one space keeps that space alone, as before 0.4.27. |
| **The key** | The file `GOOGLE_APPLICATION_CREDENTIALS` names (a service account's key, or what `gcloud auth application-default login` makes); with none, the account a Google Cloud server has of its own, which needs no key at all. It is read when it is needed and never copied, logged, shown or saved, and it goes to Google's own addresses only. Keep the file outside the folder you serve: the server doesn't start when it is inside, as it would go into the history. `--bucket` uses no proxy, and doesn't read `HTTPS_PROXY`: the server needs a direct way to `storage.googleapis.com` and `oauth2.googleapis.com`. |
| **Kept in the bucket** | `main` with its whole history, every draft and branch, the suggestions, the drafts that wait for a review, the activity log, `private/`, the people of the team, the named tokens and the apps that signed in (hashes of their tokens, never the tokens), and with `--team-tools` the other MCPs with their keys locked, and the log of the calls (the lock's key never: give it with `LOREFILE_LOCK_KEY_FILE`). Whoever can read the bucket can read the private definitions. |
| **Who can write to it** | Whoever can write to the bucket is the owner, in effect: they can put a person on the team's list, and that person signs in within seconds and can accept. Each server's log names a person the bucket brings (`Team    Sam can sign in to the page now …`). Give the role to the servers' account and to nobody who isn't an owner anyway. |
| **Not kept** | The login token and the agent token. The rows in `data/`, unless you took `data/` into the history yourself. The address Share pushes to. Git tags. |
| **The login token** | Set `LOREFILE_TOKEN` and `LOREFILE_AGENT_TOKEN` to the same two values on every server of a bucket, the same way on each. The page's sign-in is made from the login token, so a browser that signed in on one server is then signed in on all of them, whatever port each listens on. With different ones, the owner has to sign in again on each, and the apps that signed in with OAuth are disconnected. |
| **Removing somebody** | Dana removes Sam on one server. From that moment no server saves anything of Sam's or of Sam's AI apps, and none signs Sam in: the bucket is asked before anybody gets a cookie. What is open on another server can still read there until it has asked the bucket again, which takes a few seconds. That is so too on a server that can't take the definitions' news, because somebody changed a file there by hand: who may come in comes first. **While a server can't reach the bucket,** whoever is signed in there goes on reading, Sam and Sam's AI apps too, until it can (it tries every ten seconds). It signs in nobody new but the owner, and says why. An old folder that is started then is such a server too: whoever was removed since it last ran reads there with an old cookie or AI token until the bucket answers. Nobody who was removed, and no token that was revoked, comes back with another server's save. `lorefile team remove` and `lorefile token revoke` in a terminal wait for a save that is going on, and say "Removed" when it holds, or that nothing was changed. The other servers learn of it with that server's next look at the bucket. A server that can't save can't remove anybody on its page either, and says why: use another server's page, or the terminal, which holds on that server at once. Only when the page says that the folder can't be put back does the terminal refuse too: start that server again, which puts it right. Deleting `team.json` or `tokens.json` in a server's folder removes everybody on it, on every server. |
| **The first start** | An empty bucket is filled from the folder, an empty folder from the bucket, and a folder that has the same history goes on. So does a copy of the folder on a second computer, and it may be ahead or behind. When two servers fill a bucket at the same moment, the second one goes on with the first one's space if it is the same, and stops if it isn't. Who may come in is the bucket's to say: somebody who is only on the folder's own list stops the start, with the command that takes them off. A start that stops says why and what to do, and has changed nothing. |
| **What can't be kept** | Whatever the bucket takes, a new server can read back. So a server refuses what one couldn't, at the first start and at each save, and names the file: a link (`AGENTS.md` that points to `README.md`: put a plain file there), a submodule, a clone made with `--depth` or `--filter`, a definition that a `.gitignore` leaves out or that is in a folder with a `.git` of its own, a file that goes through a git filter (Git LFS), a file committed under `.lorefile/`, two files or branches that some computers take for one (`Rules.yaml` and `rules.yaml`), a name with a backslash, or with an accent written as a sign of its own, a history over 512 MB in one piece, and a link or an unusable name under `private/`. What was taken out again in a later commit is no trouble. A space that `uses:` another one beside it is refused too: the bucket wouldn't have it. |
| **Several servers** | Give each a folder of its own, with the same last name (it is the space's id), and the same bucket. A server asks for news before each save, and at most every 2 seconds for reading, so a change made on one shows on the others within seconds. A browser may land on any of them. An AI app's MCP session, and the steps of its sign-in with OAuth, live in one server's memory: behind one address for several servers, use a balancer that keeps each client on its server, or give AI apps the address of one. |
| **The bucket is silent** | Reading goes on with what the server has, with a line on the page. Saves are refused with the reason. Sign-ins: see "Removing somebody". If it stops answering in the very moment of a save, the page says that it can't tell, and the next look shows which it was. |
| **A busy space** | Google takes about one change a second to one file, and every save changes `current.json`. Many quick saves wait for each other; past ten seconds of a busy bucket they are refused, not lost. |
| **Waiting** | A server makes one save at a time, and nobody reads there while it does. An ordinary save takes a fraction of a second. If the bucket stops answering in the middle of one, or says it is busy, people on that server wait five to ten seconds to read. Then the save is refused, and reading goes on at once until the bucket answers again. A bucket that does answer, but slowly, takes longer, as a save is five calls or so, one after another: with two seconds for each call people wait ten seconds, with nearly five seconds 24, and over a line of 14 KB a second 46 (measured). A save of large files gets a second more for each 100 KB. With a bucket 100 ms away, ten suggestions sent at once by one AI app make each page take three to four seconds until they are in. A long query over rows holds up the saves behind it the same way. |
| **A new server's start** | It fetches everything, and each suggestion ever made has a small file of its own: with 600 of them and 60 ms a call, a start in an empty folder took 24 seconds (a debug build). A server that keeps its folder starts at once. |
| **Other hands in the folder** | A file changed there and not committed is never overwritten: nothing is saved or brought in until you commit it or undo it, and the page names the file. A commit made there with git is saved like any other change. `lorefile token` and `lorefile team` work. `lorefile mcp`, `sync`, `pull`, `push`, `migrate` and the other commands that write stop and say why: use the page, or the server's `/mcp`. An app's own `Space` and `McpSession` on the folder read it and refuse to change it, for the same reason. An app that writes into the folder some other way, such as a store of its own wrapped around it or `FolderStore` called directly, gets past that refusal and loses its writes the same way: send them to the server's page or `/mcp`. To make it an ordinary folder again, stop the server and delete `.lorefile/bucket`. That is a one-way step once you work there: start it with `--bucket` again after somebody accepted or turned down a suggestion in it, and Lorefile finds two different spaces and stops. **To copy the folder while its server works,** leave `.lorefile/bucket` out of the copy (or delete it there): the copy then works out what it has when it starts. |
| **"The folder can't be put back"** | A save was refused, and something kept the server from taking it out of its folder again, most often a lock file of a git that was stopped. Reading goes on. Start the server again: that takes such a lock away and puts the folder right. If it doesn't, start with an empty folder. Everything that was saved is in the bucket. |
| **Old files** | Lorefile deletes nothing in the bucket in this version. The files no version uses any more are small, and `current.json` names the ones in use. Don't add a rule that deletes files by age. Turning on the bucket's own versioning gives you a way back to any earlier `current.json`. An earlier one also brings back the people and the AI tokens you have removed since: remove them again at once. |

AWS S3 is not there yet.

**Recommendation.** For a team on a server of their own: git for the ontology, with a disk for the working copy, or `--bucket` where no disk lasts. A bucket also suits data files and backups. With git:

```bash
# one-off: the repository that holds the spaces
git init spaces && cd spaces && git commit --allow-empty -m "start" && git remote add origin git@github.com:you/ontology.git

# the container: clone at boot; each accepted change is a commit by itself; push from Settings or every minute
docker run -d -p 7070:7070 -v lorefile-spaces:/spaces -e GIT_SSH_COMMAND="ssh -i /run/secrets/deploy_key" \
  lorefile serve --dir /spaces --host 0.0.0.0 --allow-edit
# entrypoint sketch:  git clone "$REPO" /spaces 2>/dev/null || git -C /spaces pull;  (while sleep 60; do git -C /spaces push -q; done) &
```

**Data on S3 or GCS.** The rows a space points at can stay in a bucket: a `source:` of kind `s3` (or `httpfs`) with `path: s3://bucket/prefix` makes DuckDB read Parquet straight from there, with credentials from the environment (`AWS_ACCESS_KEY_ID`/`AWS_SECRET_ACCESS_KEY`, the AWS credential chain, or an HMAC key for GCS through its S3-compatible endpoint). The first use downloads DuckDB's `httpfs` extension, so the container needs outbound network once, or bake the extension into the image. Snowflake and BigQuery are never read by the binary: agents use their own connector and the user's own permissions.

Status: A works today. B is the default inside the app since 2026-11-26: a space whose repository is its own folder or the folder of spaces commits every accepted change with the summary in words as the message and `agent via MCP` or `person via page` as the author, the History page shows and undoes them, and Settings › Share takes any git address with Push and Pull. The per-minute push loop above is now optional, since the Push button does the same with the person's own git login; an automatic push on every commit when a remote is set is a one-line follow-up (`--push-edits`, in [BACKLOG.md](BACKLOG.md)). Clone-at-boot is still the entrypoint's job. Since 0.4.8 history needs no git program (the built-in, `git-builtin`); the Docker image keeps `git` all the same, since Push and Pull over ssh, and with the person's own sign-in, use it. A space nested inside some other project's repository stays uncommitted unless `--commit-edits`. C is `--bucket` since 0.4.10 for Google Cloud Storage (experimental); for S3 it is a mount or your cron job.

**Hosted, later.** A hosted version may come later and would add one safe copy of each space, SSO, an audit log and GitHub sync, with any sync token held by the hosted service, never in a space and never in the open-source binary. It is not being built now; its earlier notes are in [BACKLOG.md](BACKLOG.md) under "Hosted version, later".

Which host gives you answer A (Fly.io with a volume at `/spaces`, Railway, Render or a VM), and why the app does not go on Vercel, is in [DEPLOY.md §3, "Vercel, Fly.io and friends"](DEPLOY.md#3-vercel-flyio-and-friends).

---

## 3. DuckDB: a library, not a service

Nothing is installed per brand, or at all. DuckDB is compiled into the `lorefile` binary the way SQLite is compiled into an app. There is no daemon, no port, no file unless a source is a `.duckdb` file you point at.

What happens at runtime:

- The first time a space is opened, the server builds an **in-memory catalog** for it: six small tables holding the ontology itself (`nodes`, `edges`, `constraints`, …) and one **view per data-bound type** that reads the rows where they live (a CSV or Parquet file, a `.duckdb` file, Postgres, S3). So "one DuckDB per space", all inside one process, each a few megabytes.
- It is **read-only**: sources are attached `READ_ONLY`, a query is one `SELECT`/`WITH`, at most 500 rows.
- It is **fenced, always**. After the views are built, the catalog is told the only files it may touch (those its file sources read, each by where it really is, none whose name, or a folder's it is in, starts with a dot, and no `.yaml` or `.yml` file), external access is switched off, and the configuration is locked. From then on `select * from read_csv('/etc/passwd')` and `install httpfs` fail, and a space whose fence cannot be set gets no SQL door. This is why the door reads local files only: Postgres, S3 and HTTP sources are declared for `where_is` and read by agents with their own connectors, never through DuckDB here. (An earlier build left the fence open for such spaces; the security review showed that gave any agent a read of the whole filesystem. It no longer does.)
- Memory and CPU are shared by every space in the process. For brands in one company that is fine. For separate customers, one container each (part 4) is also the resource boundary.

If you compile with `--no-default-features --features cli` there is no DuckDB at all: CSV and inline rows still work, `query` does not. (`--no-default-features` alone builds only the library, since 0.4.1.)

---

## 4. What production needs

The binary is ready to be put behind the things every internal web app sits behind. What it does not do itself is listed plainly.

| Area | Today | For production | Status |
|---|---|---|---|
| **Login** | Two tokens since 0.3.6, the way Jupyter and code-server do one: the **login token** signs a person in to the page, and the **agent token** is what agents send to `/mcp`. `serve` makes both on the first run, saves them to `<dir>/.lorefile/auth.toml` (readable by this user only) and prints the page's link, then how agents connect; `--token` / `LOREFILE_TOKEN` and `--agent-token` / `LOREFILE_AGENT_TOKEN` set them instead (they must differ). The page keeps a cookie made from the login token (a keyed hash, `HttpOnly; SameSite=Strict`), never the token itself. `/mcp` takes the agent token and OAuth access tokens, and refuses the login token with a 401 that says what to do; the page's sign-in takes the login token, and the sign-in links of the people on the team. Page writes take only the cookie, so an agent that reaches the server over MCP or HTTP can propose and never accept (an agent with a shell in the server's folder can read `.lorefile/auth.toml` or run `lorefile trust … accept`, as always: keep such an agent out of that folder). Only a person signed in on the page approves an OAuth connection (below). Without a sign-in the API answers 401 and the page shows a login screen. Reads carry no CORS header and SQL is POST-only, as before. `--no-auth` turns the login off, and is refused on an address other machines can reach unless `--i-know` is added. | Set `LOREFILE_TOKEN` and `LOREFILE_AGENT_TOKEN` from your secret manager; give the login token to the people who accept changes and the agent token to agents, never the login token to an agent; change either and restart to rotate. For a small team, the owner keeps the login token and adds each person in Settings › Team (0.4.10, experimental): they get a sign-in link of their own and make tokens for their own AI apps. To sign in with the company's accounts, put an identity-aware proxy in front (Google IAP, Cloudflare Access, oauth2-proxy, Tailscale) and keep the token as a second lock, or run `--no-auth --i-know` behind it. | Built: the owner's login token, an agent token, and a sign-in for each person of a small team. SSO is backlog. |
| **MCP for remote agents** | stdio (`lorefile mcp`) for an agent on the same machine, and MCP's Streamable HTTP transport at `POST /mcp` behind the agent token: one JSON-RPC message or a batch per request, plain JSON replies, no sessions, the same tools and answers as stdio. `/s/<space>/mcp` serves one space only. | HTTPS in front. Claude Code connects with `claude mcp add --transport http …` (below). ChatGPT's and Claude's connectors (claude.ai, Desktop, mobile) connect from their vendor's cloud and sign in with OAuth, which Lorefile now has built in: it answers on any HTTPS address that reaches the server (below, "Connectors with OAuth"). | Built for Claude Code and any client that can send a header. OAuth built and tested with a scripted flow; not yet tried with real ChatGPT and Claude accounts. |
| **TLS** | Plain HTTP. The token travels in a header or a cookie, so beyond `127.0.0.1` it must go over HTTPS. The cookie gets `Secure` when the proxy marks the request as HTTPS (`X-Forwarded-Proto: https`, `Forwarded: proto=https` or Cloudflare's `CF-Visitor`). | Terminate TLS at the proxy or load balancer (Caddy, or the platform's own). | Standard. |
| **Edit mode** | Off by default. A write needs the page's sign-in (its cookie; never a bearer token, since 0.3.6), and still carries the page's `X-Lorefile: write` header (a custom header, so a cross-site browser request never gets past the preflight) and, when the browser sends one, an `Origin` that matches the `Host`; it must be JSON and under 4 MB. Scripts can send the header on purpose. Shipped examples never take writes. Over MCP, `--allow-edit` decides whether a proposal is written or queued, as over stdio. | Turn it on behind the token or the proxy. Add `--commit-edits` so each change is a commit with who and why. | Built. |
| **Secrets** | By convention, YAML holds no credentials: a `source:` names an environment variable (`env: PG_URL`). By default the server holds no key of another system either; with `--team-tools` it keeps those its owner gives it, locked (below). This is not enforced; `add_source` refuses values that look like a password or token, nothing scans a full-file `propose_change`. | Mount from your secret manager as environment variables. Use read-only database roles. Review proposals before accepting. | Convention. |
| **Audit** | `.lorefile/activity.jsonl` per space (every edit, proposal, accept, dismiss, with who and when); git history when committing. Since 0.4.5 (experimental), the same facts typed, plus every check and each named token or OAuth connection in use: `lorefile serve --events-log /var/log/lorefile/events.jsonl` appends one JSON line per event (`proposal_created`, `proposal_accepted`, `check_blocked`, `space_changed`, `token_used`, …), written after each answer is sent; a build with the `webhook` feature can also POST each one (`--events-webhook-file <file> --events-secret-file <file>`, signed with HMAC-SHA256 over the timestamp, a delivery id and the body, no retries, at most 1,000 waiting). Events leave private definitions out unless `--events-private` is given. The file is the record; the webhook is best effort. A Push, Push anyway included, a token made or revoked, and a check refused before it ran stay in `activity.jsonl` only. | Ship `events.jsonl` (or point the webhook at your collector) and the proxy's access log to your SIEM; alert on `check_blocked` and on `space_changed` with `outside: true`. Retain per your policy. | Built (local files, and a webhook behind a Cargo feature); shipping is yours. |
| **Other systems through this server** (0.4.39, experimental) | Off. With `--team-tools` the owner adds other MCPs, each with a key, and gives their tools one by one to people, groups and app keys ([README](README.md#team-tools-your-other-systems-through-lorefile)). Keys are locked (AES-256-GCM) in `.lorefile/team-tools.json`; each call is checked and written to `.lorefile/team-tools-log/` (a file for each day, kept for 90) before it goes out; private addresses are refused unless `--team-tools-allow` names them. The limits are counted in each server's memory, so two servers on one bucket each count their own; 4 calls run at once to one MCP, over everybody, and 16 in all. | Give the lock's key from your secret manager (`LOREFILE_LOCK_KEY_FILE`), outside the volume and its backups, or give each MCP's key itself (`LOREFILE_MCP_<NAME>_FILE` with `LOREFILE_MCP_<NAME>_ADDRESS`). Use logins that can only read, one for each place. Don't run it on a computer where an AI has a shell. Ship the log (`--events-log` sends the same lines). | Built, for reading; tested with stand-ins, and tried by hand with MongoDB's own MCP server on one computer. |
| **Backups** | Files on disk, or a bucket (part 2, C1). | Git remote (part 2B) plus disk snapshots, or the bucket's own versioning. | Yours. |
| **Health** | `GET /healthz` returns `{"ok":true}` without the token. Every other route, `/api/spaces` included, needs it. | Point the load balancer's health check at `/healthz`. | Built. |
| **Resource limits** | Request bodies are capped at 4 MB and each request runs on its own thread, so a stalled client holds a thread, not the server; writes still serialise on one lock. DuckDB caps rows at 500 and one statement; no memory cap or query timeout. | Container memory limit; a `--duckdb-memory` flag is roadmap. Rate-limit at the proxy. | Partly. |
| **Container hardening** | Non-root user, no shell needed, one static binary. | Add `--read-only` root filesystem with `/spaces` and `/tmp` writable. | Built in the Dockerfile; image untested here (no Docker on the build machine). |
| **Replicas** | One process owns one spaces folder. | Run one replica per spaces folder: two on one shared disk would race on writes. Several servers can share one space through a bucket, each with a folder of its own (part 2, C1). | By design. |
| **Releases** | Built locally. | CI that builds, runs `cargo test`, validates every example and pack, publishes signed binaries and an image, runs `cargo audit`, produces an SBOM. | Not built. |

**The three things an auditor will ask.** Who can change the ontology (whoever holds the login token and the people in Settings › Team, or the proxy's group, plus edit mode; with `--require-review`, a second person accepts each change, Undo and grades aside). Who changed what (the activity log and git). What can an agent reach (read-only, fenced DuckDB, the rows it can see are the rows its own warehouse login allows; with `--team-tools`, also what the owner gave its person or its key, each call on a log).

### Signing in, and MCP over HTTP

The first start prints everything needed to get in:

```
$ lorefile serve --dir spaces --allow-edit
Lorefile 0.3.6 · 2 spaces of yours in spaces, plus 8 shipped examples · edit mode on
Open    http://127.0.0.1:7070/?token=k3f9…   (first run: login token saved to spaces/.lorefile/auth.toml)
        the login token is the page's password, where Accept is: never give it to an agent
Agents  http://127.0.0.1:7070/mcp   Authorization: Bearer q7Lm…   (agent token made and saved to spaces/.lorefile/auth.toml)
        claude mcp add --transport http lorefile http://127.0.0.1:7070/mcp --header "Authorization: Bearer q7Lm…"
        or over stdio on this machine: lorefile mcp --dir spaces
Edit    on: …
```

- **The tokens.** The login token is looked for in this order: `--token`, `LOREFILE_TOKEN`, `token` in `<dir>/.lorefile/auth.toml`; the agent token: `--agent-token`, `LOREFILE_AGENT_TOKEN`, `agent_token` in the same file. A file that git holds, could commit because the `.gitignore` in `.lorefile/` is not Lorefile's own, or may hold because Lorefile can't open the repository, is not used (0.4.8): the tokens are then kept in the repository's git folder, `.git/lorefile/`, under the served folder's path from the top, and the first lines say so. Each one missing is made from 32 random bytes (base64url, 43 characters), saved to that file with mode 0600 and printed; a token given by flag or environment is never written there. A later start reads the same file and prints the same lines. A token from a flag or the environment is not echoed back: the lines say where it came from. The two must differ, or the server will not start. Letters, digits and `- . _ ~ + / =` only, so it fits a header and a cookie; `openssl rand -base64 32` makes a good one. An agent token under 16 characters is refused (it is new in 0.3.6, so no setup has one); a login token under 16 characters starts the server with a warning, because setups made before 0.3.6 may use one.
- **The page.** Open the printed link once: the server sets its cookie (`lorefile-<port>`, `HttpOnly`, `SameSite=Strict`, 400 days) and takes the token out of the address bar. Or paste the login token into the login screen. The cookie holds an HMAC of the login token, never the token itself: it is neither token and works as no bearer, and a token sent as the cookie is not the cookie. The link and the box refuse the agent token. Settings shows the MCP commands with the agent token masked, a **Show the agent token** button that puts the real one in (the page asks the server for it only then, with `POST /api/auth/reveal`; the login token is never handed out), a Copy button, and a Sign out link. The owner's Sign out changes the cookie of every browser that signed in with the login token: a copy of the old cookie stops working, and each signs in again. A person of the team signs out their own browsers and nobody else's. Only a browser that is signed in, on the page's own origin, can do it: a sign-out from another origin (another port on the machine, a sibling subdomain) is refused and changes nothing. What it changed to is kept in `.lorefile/sign-out` (a random value that is useless without the login token), so a restart keeps it; delete that file and cookies from before the first Sign out work again. A file that is there but can't be read, or is damaged, is replaced with a new value at start, with a warning: every browser signs in again. So keep `.lorefile/` on the persistent disk with the spaces (a container that loses it at each redeploy keeps Sign out only until the next one), and change the login token to end a stolen cookie for good.
- **Scripts.** Reads take `Authorization: Bearer` with either token; with a team or `--require-review`, with the login token only. Writes take the page's cookie only: `POST /api/login {"token": <login token>}` sets it, `POST /api/logout` clears it (and, from a signed-in browser or script, signs every browser out: see the page, above), and a write also needs the `X-Lorefile: write` header, as before. A bearer header on a write is refused.
- **Agents over HTTP.** `POST /mcp` with the agent token in the bearer header (the login token gets a 401 that says to use the agent token, echoing neither), `Content-Type: application/json`, one JSON-RPC message or a batch. A request gets a JSON reply; notifications get 202 with no body; `GET /mcp` answers 405 (no event stream) and `DELETE /mcp` 204 (no sessions). The page's cookie does not open `/mcp`, and a browser `Origin` that does not match the `Host` is refused. Claude Code:

  ```bash
  claude mcp add --transport http lorefile https://lorefile.example.com/mcp --header "Authorization: Bearer $LOREFILE_AGENT_TOKEN"
  ```

- **Claude Desktop, claude.ai and ChatGPT.** Their connectors are reached from the vendor's cloud, not from the laptop, so they need a public HTTPS address and sign in with OAuth (next section). On a laptop without a tunnel, Desktop uses stdio (`claude_desktop_config.json`, or `.mcp.json` for Claude Code in a project folder).
- **Turning it off.** `--no-auth` prints one warning line and serves without a login, as before this change: fine on `127.0.0.1`, or behind a proxy that already signs people in (`--no-auth --i-know` with `--host 0.0.0.0`). Without a token the server answers only to `localhost`, `127.0.0.1`, `[::1]`, `*.localhost` and its `--host` address as the `Host`, so a web page the user visits cannot reach it through DNS rebinding; behind a proxy, add `--allow-host <name>` for the name the proxy sends. Keep `--no-auth` to trials and to proxies that sign people in.

### Connectors with OAuth

ChatGPT's custom connectors and Claude's (claude.ai, Desktop, mobile) offer only OAuth or no sign-in, and have no field for a bearer token. So Lorefile runs a small OAuth authorization server of its own, built to `specs/2026-11-27-oauth-connectors.md`. Status: built and tested end to end with a scripted client and tunnel-style headers; not yet tried with real ChatGPT and Claude accounts, or behind each tunnel and proxy (DEPLOY.md §8 keeps that list).

- **When it answers.** While the login token is on, for requests marked HTTPS (`Forwarded: proto=https`, `X-Forwarded-Proto: https` or `CF-Visitor`). The public address is read from each request: `Forwarded: host=`, then `X-Forwarded-Host`, then `Host`, first valid value wins, and `:443` is dropped. So any tunnel or proxy works without telling Lorefile its address. Plain `http://127.0.0.1` requests see no change: no new routes, the same `WWW-Authenticate: Bearer`.
- **The start-up lines** add `OAuth   on for any HTTPS address that reaches this server … · N connections`, or the reason it is off: `--no-oauth`, `--no-auth`, or a login token under 32 characters (the server still starts). An address read from requests is printed only after someone holding the login token approved a connection on it (a `Seen` line with its connector URL, never the token), because anyone can send a request with a made-up name. With `--public-url`, the first request on that address prints its connector URL and a sign-in link there, following the same rule as the `Open` line. If the login token changed since the last start, a line says how many connections that disconnected.
- **`--public-url https://name`** (or `LOREFILE_PUBLIC_URL`) pins sign-ins to that one address: other names get today's plain 401. Use it for a team server, or behind a proxy that cannot pass the name. It must be `https://` and a host, with no path. `--no-oauth` turns OAuth off everywhere.
- **A proxy that hides the name.** nginx sends `Host: 127.0.0.1:7070` unless told otherwise. A request marked HTTPS with a loopback name cannot be a public address, so OAuth stays off for it and one line says what to add: `proxy_set_header Host $host; proxy_set_header X-Forwarded-Proto $scheme;`. Lorefile must sit at the root of its address (a subdomain, not a path prefix).
- **The addresses it adds**, open without the login like `/healthz`, and only on an OAuth address: `/.well-known/oauth-protected-resource` (and `…/mcp`, `…/s/<id>/mcp`), `/.well-known/oauth-authorization-server`, `POST /oauth/register` (DCR), `GET`/`POST /oauth/authorize` (the approval page), `POST /oauth/token`, `POST /oauth/revoke`. The two metadata documents carry `Access-Control-Allow-Origin: *`; nothing else gets a CORS header. Every OAuth reply carries `Cache-Control: no-store` and `Vary` on the address headers. `/api/oauth/connections` (list, and `POST …/<id>/revoke`) needs the login, like every `/api/` route.
- **Who may connect.** Anyone may register a client (kept in memory until its first connection, so a registration writes nothing to disk; at most 200 waiting, and one still inside its 10-minute sign-in window is never pushed out), but its return address must be ChatGPT's (`https://chatgpt.com/connector_platform_oauth_redirect`, or `https://chatgpt.com/connector/oauth/<id>`), Claude's (`https://claude.ai/api/mcp/auth_callback`, and the same on `claude.com`), or loopback on any port, matched exactly; `--oauth-redirect <url>` adds others. PKCE S256 is required, and every reply from the approval step carries `iss` (RFC 9207).
- **Who approves.** Only a person signed in on the page (0.3.6): they press Allow in a browser signed in to Lorefile on that address, which the server knows from the page's cookie, an `Origin` that is that address, and no bearer header. A token typed into the approval page or sent with the request never approves, so no agent token or OAuth token can; a browser that isn't signed in sees a link to the page to sign in first. Approval is never automatic. The page shows the client's name (its own claim), what it asks for, and the host it returns to; requests expire after 10 minutes (at most 20 waiting per client, so a flood under one client cannot push out another's); the form needs a one-time request ID and a POST from the page's own address (another `Origin`, or `Origin: null`, is refused; with no `Origin` it can't approve), and cannot be framed. The approval form is a plain HTML form, which can't send the page's `X-Lorefile` header: the `SameSite=Strict` cookie, the `Origin` check and the one-time request ID do that job here. With no token typed on the page there is nothing to guess there; the 32-character minimum still guards the page's own sign-in.
- **Tokens.** `lfa_…` access tokens last an hour; `lfr_…` refresh tokens are replaced on every use and expire after 30 days without use. An old refresh token still works for 60 seconds after it was replaced (a client retrying after a dropped reply); after that, presenting it revokes the connection. Codes last 60 seconds and are single use; a second use by the same client with the right verifier revokes what the first issued, while anyone else replaying a code just gets `invalid_grant`. Each token opens only the MCP address (`/mcp` or `/s/<id>/mcp`) and the public address it was approved on. `<dir>/.lorefile/oauth.json` (mode 0600, written atomically) keeps SHA-256 hashes, never the tokens; codes and approval requests live in memory only. To notice a changed login token it keeps an HMAC of it keyed by a random secret in `<dir>/.lorefile/oauth.key` (also 0600), so a leaked `oauth.json` alone gives nothing to test guesses against. Tokens survive a restart; a changed login token, or a missing `oauth.key`, drops every connection.
- **What a connection may do.** `lorefile:read` gives every read tool. `lorefile:propose` adds `propose_patch` and `propose_change`; without it they are left out of `tools/list` and refused. `--allow-edit` still decides whether a suggestion is written or queued. A one-space connection reads that space only (`resources/read` refuses another space's `ontology://` address, and `spaces` lists just that one), and no connection is told the folders the spaces live in. The activity log and proposals name the connection: `agent via MCP (connection "ChatGPT", approved 27 Nov)`. The login token, Claude Code's header, keeps working on `/mcp` as before; it is checked first.
- **Seeing and removing.** Settings › Connections: who, which address, which scopes, when approved, when last used, Disconnect, Disconnect all. A client's own `POST /oauth/revoke` works too.
- **Honest limits.** Behind an approval is a browser that is signed in, as the owner with the login token or as one of the people on the team (0.4.10); a connection a person of the team allowed is theirs, and ends when they are removed. No company account is behind either. The vendors hold the tokens and see the answers. A client's name is its own claim; the return-address list is what limits where codes can go. No IP allowlist in Lorefile (a proxy can limit `/mcp` and `/oauth/token` to the vendors' published ranges; the approval page must stay reachable from the person's browser). DCR is deprecated in the MCP spec (2026-07-28, kept for at least 12 months); client ID metadata documents (CIMD) are the next step. One replica, as before. Rate limits are coarse, global rather than per caller.


---

## 5. SOC2: what the tool gives you, what you still do

SOC2 audits your controls, not a product. The product can make the evidence cheap. Mapped to the trust criteria you will be asked about:

| Criterion | What the product provides | What the deployment adds |
|---|---|---|
| **Logical access** (CC6.1–6.3) | A sign-in on every route but the health check: the owner's login token, and one for each person on the team, who can be removed alone (0.4.10); a separate agent token for `/mcp` that can't accept; `--require-review`, so a second person accepts each change of a definition, Undo aside; read-only by default; edit mode is a flag; writes refused from other origins; shipped examples immutable; credentials never in a space's files. With `--team-tools`, keys of other systems are kept locked beside the sign-in, and only the server's owner says who may use which of their tools. | The login token in a secret manager and rotated, or SSO in front to sign in with company accounts; group membership for edit mode, read-only warehouse roles, quarterly access reviews. |
| **Change management** (CC8.1) | Every write is compiled and validated first; an agent's proposal waits for a person; each accepted change is a commit in the space's own history; `owner:` fields name reviewers. | Protected branch, pull-request review, CI running `lorefile validate` on every space. |
| **Monitoring and logging** (CC7.2–7.3) | Per-space activity log with who/what/when; git history; typed events for a collector (`--events-log`, 0.4.5). | Central log collection, retention, alerting on unexpected edits. |
| **Confidentiality** (C1) | The ontology holds meaning and locations, not customer rows. Example data is synthetic. DuckDB is fenced to the declared files. | Encrypted disks (cloud default), bucket policies, data classification of any `data/` files you add. |
| **Availability** (A1) | Stateless process, restarts in a second, state is files. | Health checks, backups, a restore test. |
| **Vendor and dependency risk** (CC9) | Open source, Apache-2.0, one binary, pinned `Cargo.lock`. | `cargo audit` in CI, pinned base images, a rebuild cadence. |
| **Tenant isolation** | Spaces are separate folders and catalogs in one process, and the SQL door is fenced to each space's own files. That is not a security boundary between customers. | One container per customer is required, not optional; per-tenant secrets. (What a hosted version would run.) |

---

## 6. Licence

Use **Apache-2.0** for the open-source core (the format, CLI, MCP server, web page, examples and packs). The `LICENSE` file is in the repository and `Cargo.toml` says `license = "Apache-2.0"`.

Why that one:

| Option | What it means | Why not / why |
|---|---|---|
| MIT | Do anything, keep the notice. | Fine, but no patent grant, which enterprise legal teams notice. |
| **Apache-2.0** | Do anything, keep the notice, contributors grant patents. | The standard for infrastructure (Kubernetes, DuckDB, Airflow). Maximises adoption, which is the point of an open format. |
| AGPL-3.0 | Anyone who hosts a modified version must publish their changes. | Stops a cloud vendor from hosting it quietly, but makes companies hesitate to run it at all, and the ontology format should spread freely. |
| BSL / Elastic | Source-available, not open source; converts later. | Conflicts with "open source" in the pitch and with contributors' expectations. |

What Apache-2.0 does not give away: the name. The [NOTICE](NOTICE) file carries the attribution, and anyone who redistributes the binary or the source keeps it (Apache-2.0 §4d). Whether "Lorefile" can be registered as a trademark is still being checked, so the README makes no trademark claim yet. A hosted control plane, if one is built, would be a separate service around the same binary. Ask for a Developer Certificate of Origin (`Signed-off-by`) on contributions.

---

## 7. Docker with S3 or GCS: would people run it that way?

Yes, and in three shapes, from simplest to most durable:

```bash
# 1. A disk. One container, a named volume, the two tokens from your secret manager.
docker run -d -p 7070:7070 -v lorefile-spaces:/spaces -e LOREFILE_TOKEN="$LOREFILE_TOKEN" -e LOREFILE_AGENT_TOKEN="$LOREFILE_AGENT_TOKEN" lorefile serve --dir /spaces --host 0.0.0.0 --allow-edit

# 2. A bucket mounted as the folder (GCS shown; S3 is the same with mountpoint-s3 or s3fs).
gcsfuse --implicit-dirs your-bucket /mnt/spaces
docker run -d -p 7070:7070 -v /mnt/spaces:/spaces -e LOREFILE_TOKEN="$LOREFILE_TOKEN" -e LOREFILE_AGENT_TOKEN="$LOREFILE_AGENT_TOKEN" lorefile serve --dir /spaces --host 0.0.0.0 --allow-edit

# 3. Git as the home, a bucket as the backup (the recommendation from part 2).
docker run -d -p 7070:7070 -v lorefile-spaces:/spaces -e LOREFILE_TOKEN="$LOREFILE_TOKEN" -e LOREFILE_AGENT_TOKEN="$LOREFILE_AGENT_TOKEN" lorefile serve --dir /spaces --host 0.0.0.0 --allow-edit
# cron on the host or a sidecar:  git -C /var/lib/docker/volumes/lorefile-spaces/_data push  &&  rclone sync /var/lib/docker/volumes/lorefile-spaces/_data gcs:your-bucket/spaces
```

On Cloud Run, mount the bucket as a volume (Cloud Run supports GCS volumes) and run one instance. On Kubernetes, a `PersistentVolumeClaim` at `/spaces` and one replica. On a VM, a disk and `systemd`.
