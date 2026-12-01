# Agency client starter

A starting space for one client of a marketing-measurement agency. The platform packs say what each system's rows mean; this space says what *this client's* numbers mean, as agreed with the client, and who agreed each part. It is what the next analyst opens first: which number the business is run on, which orders are not revenue and who said so, which channels the model uses and who agreed them, and which profit numbers may be quoted.

## What it holds

- **Settings, one row** (`ClientSettings`): business model (D2C, retail and omnichannel, lead generation, B2B subscription), connector tool, reporting currency and time zone, the contribution margin the client signed off (by whom, when, where), the order tags left out of revenue (by whom, when, where), the promotion calendar's arrival. A space has no parameters yet, so this row stands in for them.
- **Success by business model** (`client_success`): paid online orders, online plus store sales, qualified leads from the CRM, or new paid subscriptions from billing. Delete the variants that don't apply.
- **Revenue by connector copy** (`client_revenue`): one variant for Airbyte's copy (tags in one string, matched whole) and one for Fivetran's (tags as rows, an anti-join), both leaving out the settings row's tags.
- **Spend** (`client_paid_media_spend`) from the copies, one variant per platform.
- **A channel taxonomy and control variables** (`ClientChannel`, `ClientControlVariable`) whose rows say who agreed them, when and where; example rows to replace. `ClientModellingDay` is the daily rows a model is fitted on.
- **Incremental profit, two ways** (`client_incremental_profit`): from a holdout (experimental) and from a forward-tested model (modelled), shown side by side and never added.
- **Two read-out guards.** `client_report_incremental_profit` blocks profit without a margin the client signed off, profit from anything but a holdout or a forward-tested model, a read whose basis doesn't match its source, and a margin other than the signed-off one, and warns on a holdout the client never approved. `client_prepare_model_input` blocks a channel nobody agreed with the client and warns when the promotion calendar is missing. Both refuse to work from an unfilled settings row (no currency, no time zone).
- **12 rules, four metrics, a glossary**, and four sources: the client's warehouse, CRM and billing servers, and the agency's measurement platform (tool names to set).

## Making a client's space

1. Copy this folder to the client's name and change `name:` in `ontology.yaml`.
2. Fill in the `ClientSettings` row in `types/settings.yaml`: every null, with who decided each decided fact.
3. Delete the metric variants in `logic/client.yaml` that don't match the settings, and replace each `<ClientSettings.field>` with its value.
4. Replace the example channels and controls with the client's, each with who agreed it and where.
5. Set the sources' projects, datasets and server names.
6. Load it beside the packs for the client's systems: `shopify`, `meta-ads`, `google-ads`, `fivetran` or `airbyte`, `crm`, `stripe`. Every name here starts with `Client` or `client_`, so nothing clashes with them.

## Three questions, and what the agent does

**"What incremental profit did paid social drive this quarter?"**

```
client-space  validate("client_report_incremental_profit", {settings: "this-client", read: {source_kind: mta, ...}})
              → FAIL ACS-010: no signed-off margin; FAIL ACS-011: multi-touch credit is not proof
```

The agent says the profit can't be quoted yet, offers incremental revenue from the holdout, and asks for the margin sign-off.

**"Build the model input for the new fit."**

```
client-space  validate("client_prepare_model_input", {settings: "this-client", channel: "Paid search - brand"})
              → FAIL ACS-020: nobody agreed this channel; warn ACS-021: no promotion calendar
```

**"Is the holdout's profit and the model's profit the same number?"** No: `client_incremental_profit` has a holdout variant (experimental) and a model variant (modelled). The agent shows both, side by side, and never adds them (ACS-012).

## Validate

```bash
lorefile validate --dir packs/agency-client-starter
```

It validates with zero errors and zero warnings.
