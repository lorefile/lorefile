# Google Cloud billing export ontology pack

A BigQuery connector lets an agent sum the Cloud Billing export. It does not tell the agent that `cost` is before credits, that credits are negative amounts in a repeated column beside it, that tax, adjustments and rounding are rows too but not usage of anything, that `invoice.month` and the month the usage happened differ at every month end, that no column is a row key and a correction arrives as a new row, that a label only covers usage after it was set, or how to split one project's BigQuery bill across the datasets whose queries ran it. This pack does, from the point of view of someone answering "what did this cost, and whose cost was it?".

## What it adds on top of a BigQuery connector

- **Meaning for every column.** GcpBillingLine is the standard export, with nested columns flattened and named (`service.description` is `service_description`); GcpResourceLine, a kind of it, is the detailed export with `resource.name` and the price applied (one table or the other in a sum, never both); GcpBigQueryJob is `INFORMATION_SCHEMA.JOBS_BY_PROJECT`; GcpCostShare is a tenant's share of a shared cost, written down by the agent before it quotes it.
- **The rules a cost report breaks.** Tax, adjustments and rounding are not usage (block). Cost is gross and credits are negative beside it; a line billed on another month's invoice (the rule reads the usage month from `usage_start_time` in Pacific time, so the agent no longer fills it in); another currency; no project; unlabelled usage; Marketplace lines (info).
- **Splitting a shared cost.** A split nobody agreed is a guess (block); the driver covers the cost's month (block); bytes billed split on-demand query cost only, slot time under a reservation (block); a share is a part of a whole (block); script parents repeat their children's bytes (warn); resource-name matches and even splits say what they are (info).
- **14 rules and two read-out guards**: `gcp_count_usage_cost` before counting a line in a service's, project's, label's or tenant's cost, and `gcp_quote_cost_share` before quoting an allocated share.
- **Five metrics, each with its basis, unit and time said.** `gcp_usage_cost` by invoice month or by usage month (two variants that never agree at month end, each with its own `time:`), `gcp_invoice_total`, `gcp_cost_by_label` with its unlabelled row, `gcp_bigquery_bytes_by_dataset` (`unit: bytes`, a driver never added to money), and `gcp_cost_share`, which is `basis: allocated`, so the format keeps it apart from the transactional costs.
- **The composite-key recipe.** There is no row key. `line_key` is `FARM_FINGERPRINT(TO_JSON_STRING(t))` over the whole row, export time included: it names a row and is never used to de-duplicate, because two identical rows can both be real charges.
- **A glossary**: invoice month, usage month, GCP credit, CUD, sustained use discount, cost type, GCP SKU, GCP label, on-demand pricing, BigQuery reservation, bytes billed, slot, allocation driver.

The pack holds no data and never queries anything. `where_is("GcpBillingLine")` names the dataset and table; the agent queries them with its own BigQuery connector and login. Fill the params `billing_account` (your billing account id, dashes as underscores) and `bigquery_region` (where your query jobs run) in `ontology.yaml`, or in the `params:` of a space that uses this pack; until then the tables read `<ACCOUNT>` and `<REGION>`. Set `BILLING_EXPORT_PROJECT` and `BILLING_EXPORT_DATASET`, or edit `sources/gcp_billing_export.yaml`. Lines marked `# TODO verify` flag details the author was not certain of.

## Load it in Claude Desktop

Next to whatever BigQuery MCP server your agent already uses:

```json
{
  "mcpServers": {
    "gcp-billing-ontology": {
      "command": "/absolute/path/to/lorefile",
      "args": ["mcp", "--dir", "/absolute/path/to/packs/gcp-billing-export"]
    }
  }
}
```

## Three questions, and what the agent does

**"What did BigQuery cost us in November?"**

```
gcp-billing-ontology  describe("gcp_usage_cost")    → regular lines only, cost + credits; by invoice month or by usage month
bigquery              SELECT service.description, SUM(cost) + SUM(IFNULL((SELECT SUM(c.amount) FROM UNNEST(credits) c), 0))
                      FROM ...gcp_billing_export_v1_<ACCOUNT> WHERE cost_type = 'regular' AND invoice.month = '202611' ...
gcp-billing-ontology  validate("gcp_count_usage_cost", {line: {...}}) on a doubtful line
                      → GCP-010 drops a tax line; GCP-002: the line is October's usage on November's invoice
```

The agent gives the net number by invoice month and says how much of it was October usage, and that the usage-month figure differs.

**"How much of the BigQuery bill is tenant A's?"**

```
gcp-billing-ontology  describe("gcp_bigquery_bytes_by_dataset") → on-demand query bytes by dataset, scripts' parents left out
bigquery              SELECT ... FROM `region-us`.INFORMATION_SCHEMA.JOBS_BY_PROJECT WHERE ...
gcp-billing-ontology  validate("gcp_quote_cost_share", {share: {driver: bytes_billed, pricing_model: on_demand,
                      driver_month: "202611", invoice_month: "202611", share_pct: 0.18, rule_agreed_by: "", ...}})
                      → FAIL GCP-020: nobody agreed how this cost is split
```

The agent shows the working, says the share is a proposal until Finance agrees the driver, and never adds it to tenant A's directly billed costs.

**"Why doesn't the November total match the invoice?"**

```
gcp-billing-ontology  describe("gcp_invoice_total")   → every cost type on invoice.month, net of credits
bigquery              ... GROUP BY cost_type           → regular, tax, adjustment, rounding_error
```

The agent explains that usage cost leaves out tax, adjustments (some correcting earlier months) and rounding, and that usage-month sums move lines across the month boundary.

## Validate

```bash
lorefile validate --dir packs/gcp-billing-export
```

It validates with zero errors and zero warnings.
