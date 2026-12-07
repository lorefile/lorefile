# Personal

A starting space for one person's work, for the agents that help with it: your projects, the accounts you use for them, where their files live, your routines, the sites you post to, and how you like things done. It holds names only, never a password, and it asks you before anything goes out.

## What it holds

- **You and the people you work with** (`Person`): names and roles only (`me`, `client`, `collaborator`, `other`). You are the row `me`, the only row that ships. Contact details stay in your address book. A name and working hours are `sensitivity: internal`: the agents that work for you read them, and they are still in your files.
- **How you like things done** (`Preference`): one rule of thumb per row, by topic, `always` or `usually`. The text is `sensitivity: internal`, so the agent that should follow it can read it.
- **Your projects** (`Project`): active, paused or closed, and which client each is for.
- **Your logins, by name only** (`Account`): the service, the name it shows when you are signed in, what you use it for, and the project it belongs to, if one. `Account` forbids `password`, `passcode`, `token`, `secret`, `cookie`, `api_key`, `recovery_code` and `otp`: declaring one is an error, and a check refuses a row that carries one before any rule runs.
- **Where files live** (`Folder`), in words: "Drive › Clients › Acme".
- **Routines** (`Routine`): what runs on a schedule, in words, and whether you look it over first.
- **Sites** (`Site`): a name, an address, and the account that signs in to it.
- **Four actions, each needing your yes** (`requires_approval_from` is you): `send_message`, `send_invoice`, `publish_post`, `run_routine`. Lorefile never runs them; your agent's own tools do, after you say yes.
- **Six rules, each on its action:**

| Id | On | Rule | Severity |
|---|---|---|---|
| PER-001 | `send_invoice` | the project is active | block |
| PER-002 | `send_message` | when the account belongs to a project, it is this project | block |
| PER-003 | `publish_post` | the account is the one this site signs in with | block |
| PER-004 | `run_routine` | a routine that needs review has been reviewed | block |
| PER-005 | `send_message` | the project is not closed | warn |
| PER-006 | `send_invoice` | when the account belongs to a project, it is this project | block |

- **A short glossary**: "client" is a Person, "login" an Account, "recurring task" a Routine, "engagement" a Project.

## Start by copying it

For one person there is one space, and the rows are the content, so copying is the way to start.

1. In the page: **New space**, copy from `@personal`. Or on the command line:

   ```bash
   lorefile examples add @personal --copy-to me
   ```

2. Set your name in the copy's `ontology.yaml`, in place of the `owner` param's description and default:

   ```yaml
   params: { owner: Sam }
   ```

3. Tell your agent about your projects, accounts, folders, routines and sites. It adds each with `set_row`, and each waits for your Accept.

**What a row is for.** A row is reference meaning for your agents (which account is for which project, where a project's files are), not a place for private details. Rows are saved in the space's files: they go into its history, Share pushes them, and an export carries them. So keep out health details, passwords and codes (an `Account` refuses those fields), and other people's private contact details: a client's name and role belong here, their phone number and home address don't.

The files are then yours: add a field, a rule or an entity as you like.

## Or build on it

```bash
lorefile new me --from pack:personal --param owner=Sam
```

That writes one `ontology.yaml` that `uses:` this pack. Nothing is copied, so a later version of the pack reaches you. A used definition is read-only; to add your own rows and fields, turn on the `extend` preview (Lorefile 0.4.4):

```bash
lorefile preview on extend --dir me
```

Then tell your agent about your projects, accounts, folders, routines and sites, as above: each `set_row` lands in a file of your own beside the pack's entity (`types/project.yaml`, which says `extend: true`), and waits for your Accept. A field of your own goes there too:

```yaml
# me/types/project.yaml
entity: Project
extend: true                 # adds to the pack's Project; its fields, rules and updates still apply
properties:
  rate: { type: number, unit: USD }
instances:
  - { project_id: acme-site, name: Acme Shop site, status: active, rate: 90 }
  - { project_id: home, name: The house move, status: paused }
```

`validate` says what is the pack's and what is yours ("Project: 5 fields from pack personal, 1 added here · 2 rows here"), and nothing is an override. To change or remove one of the pack's fields you still write the entity again in your space, and `validate` reports it as an override (W147). Without the preview, `set_row` on a pack entity says to turn it on.

A param's value can't hold a quote, so a name like O'Neil is written without the apostrophe in `--param`, or edited into the copied file by hand.

## Two questions, and what the agent does

**"Email Acme about the new homepage from my personal address."**

```
me  validate("send_message", { account: "personal-mail", project: "acme-site" })
    → FAIL PER-002: A project's account is used for that project
      requires_approval_from: Sam
```

`personal-mail` belongs to the project `home`. The agent offers the account kept for `acme-site` instead, and asks Sam before it sends.

**"Run the Friday report."**

```
me  validate("run_routine", { routine: "friday-report", reviewed: false })
    → FAIL PER-004: A routine that needs review is reviewed first
```

The agent shows Sam what the report will do, then checks again with `reviewed: true`.

## Websites

`Site` is a plain entity, and the pack ships no website source, so it works without one. To keep a site's page map and notes for agents, add a `kind: website` source beside the pack. Keep the two saying the same thing: the account a `Site` row signs in with (PER-003) is the one the source names in `account:`, the name the site shows when you are signed in. Nothing checks that they agree.

## Beside other packs

Entity names are plain (`Account`, not `PersonalAccount`). A space that also loads an ad-platform pack, which has an `Account` of its own, loads one of them with `prefix:`, as in `- { pack: meta-ads, prefix: Meta }`.

## Validate

```bash
lorefile validate --dir packs/personal
```

It validates with zero errors and zero warnings.
