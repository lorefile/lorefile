# Spec: Lorefile hosted, the kept copy on Google Cloud

Written 2026-12-01 for Vinay to decide on. **Decided the same day: the hosted version is release 0.4.0**; the page work and these specs went out as 0.3.3. Companion to [2026-12-01-landscape-comparison.md](2026-12-01-landscape-comparison.md), which found that accounts and single sign-on are the one thing every competing product has and Lorefile does not, and that they only come with hosting. This file answers the questions as asked: where the files live in the cloud (we are on Google Cloud Storage, is it all just files?), how version control works there, containers, whether a database is now needed for user data, what SOC 2 asks, and whether about $50 a space holds up. Options first, a recommendation, then the build order and the decisions. Prices are list prices seen on 2026-12-01 from Google's documentation pages and 2026 third-party trackers that agree with each other; Google's own pricing pages did not render for the research pass, so check each in the pricing calculator before it goes on a website. The research notes with every link are in [research/2026-12-01-landscape/gcp_hosting_soc2.md](research/2026-12-01-landscape/gcp_hosting_soc2.md).

**The rules do not change.** The hosted version runs the same open-source binary. It never executes an action and never holds rows or a credential to a data system. The service itself holds credentials to the git home and to notification channels (a deploy key per space, the GitHub App's key and the tokens it mints for a customer's repository, a Slack webhook), in its own secret manager and never in a space; the binary holds none. What it adds is the one safe copy of each space that agents read, people who sign in, keys per agent, an audit trail that is already there, and backups. It is a service around the binary, not a fork of it ([BACKLOG.md](../BACKLOG.md), "Hosted version, later", decided 2026-11-26 and unchanged).

---

## Before and after, in one Monday

**Before (today).** Vinay runs `lorefile serve` on a laptop behind an ngrok tunnel. ChatGPT connects to it with OAuth and the whole team shares one login token. The page asks each person to type a name, and anyone with the token can type any name. When the laptop sleeps, the agents lose the ontology. Priya at a client cannot be given a space of her own without a second laptop or a VM someone patches.

**After.** `stella.lorefile.app` opens the same page. Vinay signs in with Google, invites Priya by email, and makes her the reviewer of Baggage. ChatGPT and Claude connect at `https://stella.lorefile.app/mcp` with the OAuth sign-in that exists today; Claude Code connects with a key named "vinay's laptop". Every accept is a commit in a repository the team can clone at any time. The header says "Needs you · 3". When Priya accepts an area, the grade says "accepted by Priya Shah" because she signed in, not because she typed it. Nothing of Stella's data went anywhere: the rows stayed in BigQuery, the agents fetched them with their own logins, and `data/` never left the laptop.

```
 people ──sign in──► Identity Platform ─┐
                                        ▼
 acme.lorefile.app ──► load balancer ──► Cloud Run service "acme" ──► the lorefile binary
 agents  ──OAuth or key──┘  (one per customer)        │  works on a clone on its own disk
                                                      │  every change: commit, then push
                                                      ▼
                                           git repository "acme" (GitHub, our org,
                                           or the customer's own)  ◄── the one copy
                                                      │
                                           nightly bundle ──► Cloud Storage (versioned,
                                                             another region) ◄── backup only
 control plane (ours, small): tenants · people · roles · agent keys · billing · audit index
   on Cloud SQL Postgres · provisions repos, services and DNS · holds its own secrets only
```

---

## Part 1 · Where the files live

The binary reads and writes a folder on a local disk and expects to be the only process doing so. So the question is how that folder gets onto the machine, how it survives a restart, and what the one copy is. Four options, with the verdict on each.

| | How it works | Verdict | Why |
|---|---|---|---|
| **A. A Cloud Storage bucket mounted as the folder** (Cloud Run volume mount, GCS FUSE) | The container sees the bucket as `/spaces` | **No, not for the working folder** | Google's own Cloud Run page: no file locking ("the last write wins and all previous writes are lost"), not POSIX, a write reaches the bucket only on close and re-uploads the whole object, about 64 MiB of container memory per file open for writing, a mount that takes over 30 s stops the instance starting. Git needs `O_EXCL` lock files and atomic renames; on a flat bucket neither is guaranteed. One retry or one revision rollout overlapping two instances can corrupt a repository. Nobody has published a benchmark of `git commit` on a mount; the one field report is a 2023 bug cloning into one. |
| **B. A local disk, git push as the record** | Clone at boot onto the instance's disk, commit locally (as today), push after every commit | **Yes, the working copy** | Cloud Run has no persistent disk for services as of Nov 2026; what shipped is the ephemeral disk (GA 4 Nov 2026, 1 to 100 GiB, lost on shutdown with a 10 s warning). That is enough: a space is a few megabytes, a clone is seconds, and the remote is the copy that matters. The disk is disposable. |
| **C. A hosted git repository as the home** | One private repository per space; the container clones it; push on every commit | **Yes, the one copy** | A GitHub organisation on the Free plan costs $0 for unlimited private repositories (cap 100,000 per organisation since 28 Apr 2025), and GitHub's SOC 2 report becomes a vendor report we file instead of a server we patch. "Bring your own repository" is the same mechanism through a GitHub App with the `Contents` permission. Self-hosted Forgejo on an e2-small costs about $12 a month plus a disk, but puts an SSH server, OS patching and backup-restore tests inside the SOC 2 boundary. |
| **D. Object versioning in a bucket as the history** | No git; each save writes objects; versioning keeps generations | **No** | Each object version is billed at the full rate and has its own history; there is no atomic save across files, no message, no author, no diff. Google now recommends soft delete over versioning for loss protection. It would be a weaker git rebuilt by hand. A versioned bucket is the right **backup** target for nightly `git bundle` files, written as whole new objects, which is the pattern Google recommends for FUSE anyway. |

**Recommendation: B plus C, with the bucket as backup.** Concretely: a GitHub organisation of ours holds one private repository per hosted space; the Cloud Run service for that customer clones it at boot onto an ephemeral disk, serves and commits exactly as the open-source binary does today, and pushes synchronously after every commit (`--push-edits`, a backlog item since 2026-11-26, one small flag). A nightly job writes `git bundle` of every repository to a versioned, soft-delete bucket in another region: 1,000 spaces × 10 MB × 30 kept versions is about 300 GB, about $6 a month. Export for a customer is `git clone`; there is nothing else to export.

**The straight answer to "we are mostly on GCS".** Yes for backups and for nothing else. Google Cloud Storage is not a file system, and Google says so; the ontology's home has to be a git repository, which is what the product already assumes on a laptop.

**What the hosted copy holds no rows of, by default.** Since 0.3.1 a history Lorefile starts leaves `data/` out of git, so a space it set up has no CSV, no Parquet, no DuckDB file in its repository. A history made before 0.3.1, a repository made by hand, or one brought along (Part 3) can carry `data/`, so the hosted service refuses to serve a clone that holds rows, or says so in the header (Part 9, piece 12), rather than trusting the rule. That is the confidentiality story in one sentence. It also means three things do not work on a hosted space unless a team opts a file in with `git add -f`: Query these rows, the Data & SQL page, and Try it against the sample. The page should say so ("no rows are kept here; agents read them where they live") rather than show an empty table. Reference files a team wants everywhere (a list of stands, a currency table) are small and can be committed on purpose.

---

## Part 2 · Containers: one per customer

| | One Cloud Run service per customer | One service, many folders |
|---|---|---|
| What it is | The same image, one service named for the tenant, `max-instances 1` so one process owns one folder, its own service identity and environment | One service whose instances each host many tenant processes, with a router of ours in front |
| Cost per tenant, from Google's unit prices | about $2.90 a month active two hours a day at 0.5 vCPU / 512 MiB; plus $6.57 a month to keep it warm (`min-instances 1`); $0 idle at `min-instances 0` | about $2.90 a month warm (one 1 vCPU / 2 GiB instance at about $58 hosts twenty) |
| Isolation | A process, an identity, an environment and a kill switch per customer: what an auditor asks to see | Argued from code, not from resource boundaries; one bad process has nineteen neighbours |
| Limits | 1,000 services and 100 running instances per project and region by default, both increasable; 180 admin writes a minute, so onboarding bursts of a few hundred an hour are fine | None of those, but Cloud Run cannot pin a tenant to an instance, so the router is ours to build and keep |
| Verdict | **Yes** | Not unless the first is too dear at a thousand tenants, and it is not |

The cold start of a static Rust binary is dominated by the clone, a few seconds; Google's startup CPU boost helps little for a binary that is ready in milliseconds. The Team tier can run at `min-instances 0` and take a cold start after an idle quarter hour; the Business tier stays warm. ChatGPT's and Claude's connectors tolerate a few seconds; Claude Code does too.

Routing: a global external Application Load Balancer with a Google-managed wildcard certificate for `*.lorefile.app` and one host rule per tenant pointing at that tenant's serverless network endpoint group, written by the control plane when a tenant is created. The binary already reads its public address from the `Forwarded` and `X-Forwarded-*` headers the balancer sends, and `--public-url https://acme.lorefile.app` pins it, so OAuth works as it does behind ngrok today. Revisit the host-rule approach at a few hundred tenants; a small router service of ours is the fallback.

The image is the one on GHCR with two additions: an entrypoint that clones (or fetches) the repository before `serve` starts, and a git credential for the push (Part 4).

---

## Part 3 · Version control in the cloud

Nothing changes in the mechanics, which is the point of having built them locally first. Every accepted change is a commit on `main` with the summary in words as the message; a person's page edits wait on `drafts/<name>` until Publish; each agent proposal is `proposals/<id>` and Accept merges it; History shows and undoes; Share, Push and Pull exist. Hosted adds:

- **Push after every commit** (`--push-edits`). The remote is the system of record; the disk is not. If the push fails, the binary keeps serving, retries, and the page's footer says "3 changes not yet pushed" rather than hiding it; a tenant whose pushes fail for an hour appears in the control plane's own Needs-you.
- **Who made the commit.** The git author is the signed-in person (Part 5), the committer is the service. That is what Thoughtworks and Netlify ended up doing for content in git, and it is what a reviewer wants to read.
- **Releases** are tags (the comparison's item 3) and are pushed with everything else.
- **Bring your own repository.** A customer installs the Lorefile GitHub App on one repository (permissions: `Contents`, and `Repository creation` only if we create it for them); the control plane holds the App's private key in Secret Manager and mints short-lived installation tokens; the space's repository is theirs from day one. This is the "Business" tier mechanism, not the default, because it adds their branch protection and review rules to our push path.
- **Export at any time** is `git clone`, and the Ossie and RDF exports as today.

A customer who leaves takes the repository; deleting a tenant is deleting one service, one repository and its backups, which is also what an auditor asks about offboarding.

---

## Part 4 · The control plane: yes, one small database, and what it holds

The question "do we need additional databases now because we want to store user data" has a short answer: yes, one, and only for the service's own records. The spaces stay files in git. No customer rows, ever.

What the control plane keeps:

| Table | What is in it | Why it cannot live in the space |
|---|---|---|
| tenants | name, subdomain, repository, Cloud Run service, tier, region, created | provisioning |
| people | identity-provider subject, email, display name | the sign-in |
| memberships | person × tenant × role (owner, editor, reviewer, viewer) | who may accept, who may read |
| agent keys | a name ("vinay's laptop", "the reporting agent"), a hash of the key, scopes (read, propose), created, last used, revoked | the key's name is what `may_be_called_by` matches |
| audit index | tenant, who, what, when, the commit or the API call | one searchable, exportable place across tenants (each space keeps its own `.lorefile/activity.jsonl` and git history too) |
| billing | the Stripe customer and subscription ids | invoices |

Which database: **Cloud SQL for PostgreSQL, the smallest instance** (`db-f1-micro`, about $8 a month, no SLA; about double for high availability) now, moving up when there are hundreds of tenants. Firestore would be $0 a month inside its free daily quota and needs no instance to patch, but the audit index wants relational questions ("every accept in October by anyone outside the tenant's owners") and Postgres is what the team already runs elsewhere. AlloyDB's smallest paid node is about $227 a month and Spanner's smallest about $66; both are for later, if ever. SQLite on the disk is fine for a per-tenant file but not for a table every tenant writes.

The control plane is a separate small service of ours, not part of the open-source binary. It provisions (create the repository and deploy key, create the Cloud Run service with its environment, add the host rule), manages people and keys, and answers the binary's one question: "is this token a person or a key, which tenant, which role?" The binary learns five small things, each a backlog item already or a one-line addition:

1. `--push-edits`: push after every commit, with the words-for-errors handling the Push button has.
2. `--oauth-issuer https://…`: accept the identity provider's signed tokens as the "person" grant on the page and on `/mcp`, so a change names a signed-in person. The `/mcp` check is already one function (`caller` in `serve.rs`).
3. Keys per agent with a name, on top of the HTTP transport (BACKLOG's first hosted row, "1 to 2 weeks").
4. A `/readyz` that answers only after the clone, so the balancer never routes to an empty folder.
5. The security headers the 0.3.0 review left as a decision (CSP, `X-Frame-Options`, `nosniff`).

Git credentials: one SSH deploy key per repository, written to Secret Manager by the control plane and mounted into that tenant's service as a file. Secret Manager charges $0.06 per secret version a month, so a thousand tenants cost about $60 a month in keys; the alternative, one GitHub App installation token refreshed every hour by a helper in the container, saves that $60 and adds refresh logic to the image. Take the deploy keys: one key per tenant is also one blast radius per tenant.

---

## Part 5 · Identity: people sign in with Google Cloud; agents keep the OAuth we built

| Provider | Email, password, Google sign-in | SAML or OIDC single sign-on | At 100 tenants with 30 on SAML averaging 8 people |
|---|---|---|---|
| **Google Cloud Identity Platform** (Firebase Auth) | 50,000 monthly active people free | $0.015 per monthly active person after the first 50; unlimited tenants and identity providers once billing is on | about **$3 a month** |
| WorkOS | AuthKit free to 1M | $125 per connection a month (1–15), $100 (16–30) | about $3,000 a month |
| Clerk | 50,000 free | one connection included, $75 each after | about $2,175 a month |
| Stytch | 10,000 free | five free, then $125 each | about $3,125 a month |
| Auth0 | 25,000 free, one enterprise connection | $100 each on paid tiers, capped at 30 | about $2,850 a month |

Every vendor but Google prices SSO per connection, which is a $100-a-month surcharge per customer who wants SAML and kills a $49 price. Identity Platform prices per person and is already inside Google's SOC 2 scope. Its weakness is product, not price: there is no hosted admin page where a customer sets up their own SAML; we build that small page on the Admin SDK, one tenant per customer.

**Two tokens, on purpose.** People sign in through Identity Platform; the binary accepts its signed tokens (`--oauth-issuer`) and sets the session cookie it already sets. Agents keep what is built and tried live: ChatGPT and Claude connect with the binary's own OAuth 2.1 sign-in, approved by a signed-in person instead of a pasted token; Claude Code and scripts use a named key. "A name is a label, not a login" (a decision the 0.3.0 review left open) is closed by hosting: on a hosted space, every person's name on a grade, a commit and the activity log is the signed-in one.

---

## Part 6 · Audit, and what SOC 2 asks

What the design gives for free: every change to a space is a commit with author and time; every agent proposal and every accept is a line in that space's activity log; every deploy is a Cloud Run revision with the deployer's identity; every tenant is its own service and repository, so "who can reach customer X" is a question about two resources. Google's Admin Activity logs are kept 400 days at no charge; application logs cost $0.50 per GiB after 50 GiB a month per project, so platform logs at a gigabyte per tenant a month are about $25 at 100 tenants and about $475 at 1,000; keeping the per-space audit inside git and the activity log keeps that bill to platform noise. A customer's audit export is a page in the control plane: their tenant's rows, as CSV.

What SOC 2 costs a two-person company in 2026, from the research pass (Q3 2026 quotes, medians): a Type 1 with the Security criteria only, controls ready, $5,000 to $7,000; a Type 2, $9,000 median for one to fifty staff (middle half $7,000 to $15,000); a compliance platform $7,500 to $20,000 a year (Secureframe's entry tier is quoted from $7,500; Sprinto's median contract about $15,000; Vanta and Secureframe about $20,000; Drata about $25,000); a penetration test $2,500 to $25,000 (a small web app and API sits near the bottom); background checks and laptop management for two people under $1,500. Timelines: three to six months to a Type 1, six to twelve to a first Type 2 (three months' observation minimum, six is usual). First year all in: about $20,000 to $45,000; second year about $20,000 to $35,000.

What stays ours whatever the design: written policies (fifteen to twenty for the Security criteria), a risk assessment, vendor management (Google, GitHub, the identity provider, the compliance platform, Stripe), onboarding and offboarding with background checks, disk encryption and management on both laptops, vulnerability management and the yearly pen test, an incident-response runbook that has been rehearsed, security training, quarterly access reviews, and business continuity with a tested restore of a bundle from the backup bucket.

Recommendation: start the compliance platform when the first paying customer asks for a report, not before; Security criteria only for the first Type 2; GitHub rather than self-hosted git, so there is no server of ours in scope; the per-tenant service, so tenant isolation is a resource boundary and not an argument.

---

## Part 7 · Where the data sits (residency)

Cloud Run, Cloud SQL and the buckets can be pinned to EU regions, and Google's "EU Data Boundary" control package is in Assured Workloads' free tier (EU-based support staff is a paid package with an unpublished uplift). The catch is the git home: GitHub.com keeps repositories in the United States, and GitHub's EU data residency is an Enterprise-plan feature ($21 per user a month) not confirmed for this use. An EU-resident tier would need either that or a Forgejo instance of ours on a GCE VM in an EU region (about $15 to $20 a month, in SOC 2 scope). Decide when the first EU customer asks; the design does not change, only the remote's address.

---

## Part 8 · Costs, and whether $49 holds

Per-tenant infrastructure, from the unit prices above (0.5 vCPU, 512 MiB, active two hours a day, a 10 MB repository, a gigabyte of logs a month, one deploy key):

| Tenants | Cold (`min-instances 0`) | Warm (`min-instances 1`) |
|---|---|---|
| 100 | about $360 a month, **$3.60 a tenant** | about $1,020 a month, **$10.20 a tenant** |
| 1,000 | about $3,550 a month, **$3.60 a tenant** | about $10,200 a month, **$10.20 a tenant** |

The control plane (Postgres, logging, backups, identity, the balancer's forwarding rule at about $18) is inside those totals and is tens of dollars at 100 tenants. The fixed cost is the compliance programme: about $22,000 to $45,000 a year, which is $18 to $37 a tenant a month at 100 tenants and under $4 at 1,000. So:

- at 100 tenants, all in, a tenant costs $22 to $45 a month before salaries: **$49 is thin and $199 carries it**;
- at 1,000 tenants, $5.50 to $14: **$49 carries 70 to 90 percent gross margin**.

The tiers the backlog sketched on 2026-11-26 still fit, with one change: the Business tier pays for the warm instance and the compliance, and is where the first ten customers should be.

| Tier | Price | What it includes |
|---|---|---|
| Self-hosted | free, Apache-2.0 | everything; it is the same binary |
| Team | $49 per space a month | the hosted copy in our organisation's repository, Google and email sign-in, five people, ChatGPT and Claude connectors, two named keys, nightly backups, a cold start after idle |
| Business | $199 per space a month | SAML or OIDC single sign-on, roles (who may accept, who may review an area), bring your own repository, audit export, always warm, Slack or email to the owner named on a rule (the webhook lives in our Secret Manager, never in a space), the SOC 2 report |
| Enterprise | custom | a dedicated Google Cloud project, EU residency, procurement |

What is sold is the kept copy and the accountability around it: the URL, the sign-in, the keys, the audit, the backups. Not compute, and not any number computed from the customer's rows, which the product cannot see.

---

## Part 9 · Build order

Each row is one piece a session can take. "Done" is written so it can be checked.

| # | Piece | Size | Done looks like |
|---|---|---|---|
| 1 | `--push-edits` and the "not yet pushed" footer line | S | A commit on a space with a remote is pushed within seconds; a dead remote shows the count in the footer and in the start-up lines; tests with a bare local remote |
| 2 | Keys per agent with a name, on `/mcp` (BACKLOG hosted row 1) | M | `lorefile keys add "vinay's laptop" --scopes read,propose` prints a key once; the activity log names the key; revoke works; `may_be_called_by` matches the name |
| 3 | `--oauth-issuer`: accept an identity provider's tokens as the person | M | A Firebase ID token opens the page and `/mcp` as that person; the grade and the commit author carry the signed-in name; existing login token still works |
| 4 | The image's entrypoint: clone or fetch before `serve`, `/readyz` after, deploy key from a file, security headers | S | A container started with a repository URL and a key serves the space in under ten seconds and answers `/readyz` only when the folder is there |
| 5 | The control plane v0: tenants, people, memberships, keys, audit index on Cloud SQL; provisioning a tenant end to end (repository, deploy key, Cloud Run service, host rule) | L | `lorefile-admin tenant create stella` ends with `https://stella.lorefile.app` serving an empty space, signed in with Google |
| 6 | Tenant zero: Stella's own spaces moved from the laptop to the hosted copy; ChatGPT and Claude reconnected | S | The connectors work against the hosted URL; the laptop's `lorefile` is a client with a key |
| 7 | Billing (Stripe Checkout and the customer portal), the Team tier | M | A card signs up and gets a tenant without us touching anything |
| 8 | Backups: nightly bundles to a versioned bucket, and a restore drill written down | S | A restore from a bundle to a fresh tenant is rehearsed once and recorded |
| 9 | SAML per tenant on Identity Platform, roles enforced (accept needs the reviewer role) | M | Priya signs in through a test Okta and can accept only her area |
| 10 | Bring your own repository through the GitHub App | M | A customer's repository receives the commits; their branch protection is respected and a refused push is shown in words |
| 11 | Audit export, notifications to owners, the compliance platform | M | A tenant downloads its audit CSV; a rule's owner gets a Slack message when a proposal touching it waits; the platform's monitors are green |
| 12 | No rows on hosted: a clone that holds `data/` is refused, or the header says rows are here and the page says so | S | A tenant repository with a committed `data/orders.csv` serves no rows; a test asserts it |

Pieces 1 to 4 are open-source binary work and land in a 0.4.x release; pieces 5 onward are the service. Tenant zero (piece 6) is the first real test and should come before billing.

---

## Part 10 · Decisions only you can make

1. **GitHub as the git home** (our organisation, one private repository per space), with Forgejo on a VM only for an EU tier later. Yes, or self-host from the start?
2. **One Cloud Run service per customer**, `min-instances 0` for Team and 1 for Business. Yes, or one multi-tenant service and a router of ours?
3. **Cloud SQL Postgres** for the control plane, not Firestore. Yes?
4. **Identity Platform** for people, keeping the binary's own OAuth for agents. Yes, or WorkOS for its admin pages despite the per-connection price?
5. **Deploy keys per tenant** at about $0.06 a month each, over one GitHub App token with refresh logic. Yes?
6. **Tiers and prices**: Team $49, Business $199, Enterprise custom, with the first customers steered to Business. Yes, or a single price?
7. **When to start SOC 2**: at the first customer who asks, Security criteria only. Yes, or start the platform now so the observation window is running?
8. **No rows on hosted, by construction** (`data/` stays out), with the page saying so. Yes, or allow an opt-in upload of reference files from the page?
9. **The subdomain**: `<tenant>.lorefile.app` or another domain. The trademark check on the name is still open.

What this spec could not check: Google's pricing pages did not render, so every Google figure is from documentation pages, localised copies and 2026 trackers that agree; the per-GiB price of the ephemeral disk and the Assured Workloads premium uplift are unpublished; no one has measured the cold start of this binary on Cloud Run; GitHub does not say whether git push counts against any rate limit; and whether a customer's own repository can carry the end user as author when a GitHub App pushes is answered differently by GitHub support in a 2020 thread and by what Netlify and Thoughtworks shipped, so piece 10 should test it first.
