# CRM ontology pack

A CRM's MCP server gives an agent deals, contacts and companies as they are right now. It does not tell the agent that a deal's stage today is not its history, that stage history exists only from the day the CRM started keeping it, that open pipeline is quoted money and never revenue, that a won deal is booked but not billed, that a stage probability is a setting someone typed, or that a contact is not someone marketing may write to until there is consent you can show. This pack does, for any CRM: HubSpot, Salesforce, Pipedrive, Attio or your own.

## What it adds on top of the data MCP

- **Meaning for every record.** CrmDeal (current state only), CrmPipelineStage (reference rows, an example to replace with yours), CrmStageChange (the history the deal doesn't keep, and also the change an agent describes before moving one), CrmContact, CrmCompany, CrmConsent (per channel and purpose, with how and when it was given).
- **A stage change as a gated write.** `crm_move_deal_stage` blocks a move written for another deal, a move from a stage the deal has already left (someone else moved it), a stage from another pipeline, a win with no amount and a loss with no reason, and warns before reopening a closed deal. Its `does:` names the function `crm_update_deal_stage` and fills its inputs from the deal, the change and the target stage, so `describe` gives the gate and the call together.
- **Consent before contact.** `crm_check_marketing_consent` blocks anything but granted, unwithdrawn consent (a pending double opt-in is not consent), warns on imported lists, and notes that an ad platform's customer list is its own purpose.
- **14 rules and three actions** in all, with `crm_count_won_deal` as the read-out guard before counting bookings.
- **Four metrics, each with its basis said.** `crm_open_pipeline` (`basis: quoted`, weighted or not); `crm_bookings` (booked on `closed_at`), `crm_stage_conversion` (from stage history, a cohort by the date a deal entered the first stage) and `crm_marketable_contacts`, all three transactional. Money metrics say their unit: each deal's own currency, never converted.
- **A glossary**: pipeline, deal stage, closed won and lost, bookings, weighted pipeline, stage history, win rate, lifecycle stage, MQL, SQL, opt-in, double opt-in, unsubscribe, lawful basis. "Bookings", "win rate" and "weighted pipeline" lead straight to their metrics.
- **Personal fields marked.** A contact's email and name, and whose consent a consent row is and when it was given or withdrawn, carry `sensitivity: personal`.
- **Loads beside other packs.** Every entity starts with `Crm` and every action, metric and function with `crm_`.

The pack holds no data and never calls the CRM. Tool names (`search_deals`, `get_deal_history`, `update_deal` and so on) are placeholders in the common shape: change `tool:` in each `types/*.yaml` and in `logic/crm.yaml` to your server's, and `server:` in `sources/crm.yaml`. Replace the example rows of CrmPipelineStage with your pipeline's stages and their ids.

## Load both in Claude Desktop

```json
{
  "mcpServers": {
    "crm": { "command": "...", "args": ["..."] },
    "crm-ontology": {
      "command": "/absolute/path/to/lorefile",
      "args": ["mcp", "--dir", "/absolute/path/to/packs/crm"]
    }
  }
}
```

Use your CRM's own MCP server under the name `crm`, or set `server:` in `sources/crm.yaml` to the name you gave it.

## Three questions, and what the agent does

**"Mark the Northwind deal lost, they went with a competitor."**

```
crm              get_deal("d-1042")              → stage negotiation, pipeline default
crm-ontology     validate("crm_move_deal_stage", {deal: {...}, change: {from_stage: negotiation, to_stage: closed_lost,
                 lost_reason: "Chose a competitor"}, to_stage: "closed_lost"})
                 → ok CRM-010 … CRM-015; approval: the deal's owner
crm-ontology     describe("crm_update_deal_stage")    → update_deal(deal_id, properties: {stage, lost_reason})
```

**"What's our win rate from proposal this quarter?"**

```
crm-ontology     describe("crm_stage_conversion")     → from stage changes, cohort by the month a deal entered proposal
crm              get_deal_history(property=stage) for deals that entered proposal
```

The agent reports the rate per monthly cohort, leaves out deals with no history (imported or moved before history was on), and says the latest cohort is still converting. It does not use the stage's default probability, which is a setting.

**"Add everyone who downloaded the guide to the newsletter."**

```
crm              search_contacts(...)                 → 214 contacts
crm-ontology     validate("crm_check_marketing_consent", {contact: {...}, consent: {...}}) for each
                 → FAIL CRM-031 on 61 pending double opt-ins; warn CRM-032 on 40 imported from an event list
```

## Validate

```bash
lorefile validate --dir packs/crm
```

It validates with zero errors and zero warnings.
