# Agency client starter

A starting space for one client of a marketing-measurement agency. The platform packs say what each system's rows mean; this space says what *this client's* numbers mean, as agreed with the client, and who agreed each part. It is what the next analyst opens first: which number the business is run on, which orders are not revenue and who said so, which channels the model uses and who agreed them, and which profit numbers may be quoted.

## What it holds

- **Settings, as params** (`params:` in `ontology.yaml`): business model (D2C, retail and omnichannel, lead generation, B2B subscription), store platform, connector tool, the store copy's dataset, reporting currency and time zone, week start, the model KPI, the contribution margin the client signed off, the order tags left out of revenue, the CRM stage that counts as a qualified lead. A client space fills them; `{{name}}` in the metrics and rules reads them.
- **Who signed off, one row** (`ClientSettings`): who signed the margin off and who decided the left-out tags (by whom, when, where), and when the promotion calendar arrived.
- **Success by business model** (`client_success`): paid online orders, online plus store sales, qualified leads from the CRM, or new paid subscriptions from billing. The `business_model` param keeps one variant.
- **Revenue by connector copy** (`client_revenue`): one variant for Airbyte's copy (tags in one string, matched whole) and one for Fivetran's (tags as rows, an anti-join), both leaving out the `excluded_order_tags` param's tags. The `connector_tool` param keeps one.
- **Spend** (`client_paid_media_spend`) from the copies, one variant per platform, and **MER** (`client_mer`), derived: revenue divided by spend.
- **A channel taxonomy and control variables** (`ClientChannel`, `ClientControlVariable`) whose rows say who agreed them, when and where; example rows to replace. `ClientModellingDay` is the daily rows a model is fitted on.
- **Incremental profit, two ways** (`client_incremental_profit`): from a holdout (experimental) and from a forward-tested model (modelled), shown side by side and never added.
- **Two read-out guards.** `client_report_incremental_profit` blocks profit without a margin the client signed off, profit from anything but a holdout or a forward-tested model, a read whose basis doesn't match its source, and a margin other than the signed-off one, and warns on a holdout the client never approved. `client_prepare_model_input` blocks a channel nobody agreed with the client and warns when the promotion calendar is missing. Both refuse to work while the currency or the time zone param is empty.
- **12 rules, five metrics, a glossary**, and two sources: the client's warehouse and the agency's measurement platform (tool names to set). It loads the packs for the client's systems: `shopify`, `meta-ads` (as `Meta`), `google-ads` (as `Google`), `crm` and `stripe`, whose sources the lead-gen and subscription variants read.

## Making a client's space

```bash
lorefile new acme --from pack:agency-client-starter --dir clients \
  --param business_model=d2c --param connector_tool=fivetran \
  --param store_dataset=acme_shopify \
  --param reporting_currency=USD --param reporting_time_zone=America/New_York \
  --param contribution_margin_pct=0.38 \
  --param "excluded_order_tags='wholesale', 'staff'"
```

1. That writes `clients/acme/ontology.yaml`, which `uses:` this pack and fills its params. Nothing is copied, so an update to the pack reaches the client. The variants that don't match `business_model` and `connector_tool` are left out (`describe` lists them as not here). A param you leave out keeps its default: the currency and the time zone stay empty and the margin null, and the guards refuse until you fill them.
2. Add the connector's pack to the client's `uses:`: `- { pack: fivetran }` or `- { pack: airbyte }`, not both (their tag-rule entities share every field, W116).
3. Write `ClientSettings`, `ClientChannel` and `ClientControlVariable` again in the client's space with its own rows: who signed the margin off and decided the left-out tags, when the calendar arrived, and the channels and controls agreed with the client, each with who agreed it and where. Each replaces this pack's template rows, and `validate` says so (W147): those three warnings are expected.
4. To set the measurement platform's server and tool names once for every client, copy this folder beside the client spaces as your agency's base and make each client from it instead: `lorefile new acme --from client-base --param …`. The client's warehouse is `CLIENT_WAREHOUSE_PROJECT` and `CLIENT_WAREHOUSE_DATASET`.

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

It validates with zero errors and zero warnings. A client space made from it has the three W147 of step 3.
