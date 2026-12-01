# Amplitude ontology pack

Amplitude's MCP server gives an agent charts and query results about product events. It does not tell the agent that an event has five or six timestamps and charts use `event_time`, a corrected client time; that charts cut days in the project's time zone while exports are UTC and keyed by ingestion time; that a user property belongs to a person and a group property to an account only when the app sent the account as a group, so `workspace_id` on an event is not an account; that anonymous events count devices; or that staff and QA traffic is in every number nobody filtered. This pack does, for anyone counting active users, active accounts, funnels and retention.

## What it adds on top of the data MCP

- **Meaning for every object.** AmplitudeProject (its time zone, its environment, whether group analytics is on), AmplitudeEvent (the timestamps and which one charts use, user_id against device_id, user and group properties, `groups`), AmplitudeGroup (an account, with the Accounts add-on), AmplitudeQuery (how a number was asked, made by the agent).
- **Rules on an event.** Anonymous events count devices; a corrected device clock; staff and QA events are not usage (`amplitude_count_event`).
- **Rules on a number.** An event property is not a group; internal traffic was left out; charts count on event_time; the counted events are named (warn); days cut in another zone than the project's (info) (`amplitude_quote_count`).
- **8 rules, two read-out guards, three metrics** (`amplitude_active_units` by user or by account, never added; `amplitude_funnel_conversion`; `amplitude_retention`; all transactional), and a glossary: event_time, server_upload_time, user and event property, insert_id, DAU, WAU, project time zone, Accounts add-on, group property, internal traffic, block and drop filters.
- **Said as structure, not only in words** (format 4). Each metric is booked on `event_time` in the project's own zone (`time:` reads `AmplitudeProject.time_zone`); the active-units variants carry their units (`users`, `accounts`) and leave Amplitude's own autocapture and session events out (`events:`); "active user", "DAU" and "WAU" lead to `amplitude_active_units`; `ip_address` and `user_properties` are marked personal.

The pack holds no data and never calls Amplitude. Metrics name `query_amplitude_data` on Amplitude's MCP server; raw events are bound to a warehouse export, `EVENTS_` plus your project id: set `amplitude_project_id` under `params:` in `ontology.yaml` (and check your table's name).

## Load both in Claude Desktop

```json
{
  "mcpServers": {
    "amplitude": { "command": "...", "args": ["..."] },
    "amplitude-ontology": {
      "command": "/absolute/path/to/lorefile",
      "args": ["mcp", "--dir", "/absolute/path/to/packs/amplitude"]
    }
  }
}
```

Use Amplitude's MCP server under the name `amplitude`, or set `server:` in `sources/amplitude.yaml`.

## Three questions, and what the agent does

**"How many workspaces were active last week?"**

```
amplitude-ontology  describe("amplitude_active_units")   → uniques of the named events, by user or by group, internal traffic out
amplitude           get_group_types()                     → none: no Accounts add-on
amplitude-ontology  validate("amplitude_quote_count", {query: {unit_kind: event_property, unit_name: workspace_id, ...}})
                    → warn AMP-010: an event property is not a group
```

The agent counts distinct workspace ids in the warehouse export instead, says how many events had none, and cuts weeks in the project's time zone.

**"Why does the export say 1,240 and the chart 1,180?"** `amplitude_quote_count` on the export's query: AMP-012 (it used server_upload_time, so late offline events land on later days) and AMP-013 (UTC days against the project's New York days).

**"Did the new onboarding raise activation?"**

```
amplitude-ontology  describe("amplitude_funnel_conversion")   → window, order and unit decide the number
amplitude           query_amplitude_data(funnel=[signed_up, project_created], conversion_window=7, ...)
amplitude-ontology  validate("amplitude_quote_count", {query: {..., excludes_internal: false}})  → warn AMP-011
```

The agent re-runs it without the team's own test sign-ups, which were most of the new flow's first week.

## Validate

```bash
lorefile validate --dir packs/amplitude
```

It validates with zero errors and zero warnings.
