# Fivetran ontology pack

Fivetran copies Shopify, ad platforms and databases into your warehouse, and an agent with a warehouse connector can query the copies. It does not tell the agent that a row deleted in Shopify is still in the copy with `_fivetran_deleted` set, that Shopify's order tags are not on the order but in a table of their own (so leaving out wholesale orders is an anti-join, and a JOIN repeats orders), that the copy is up to one sync behind, or that MAR counts each primary key once per UTC month, initial syncs free, read from the Platform Connector by connection name. This pack does.

## What it adds

- **Meaning for the copies and the bill.** FivetranConnection and FivetranDestination (the pipelines, from the Platform Connector, with the REST API's sync state), FivetranIncrementalMar (MAR per table per day, with `free_type` and `sync_type`), FivetranShopifyOrder and FivetranShopifyOrderTag (Shopify's `order` and `order_tag` tables as Fivetran lands them), FivetranShopifyTagRule (which tags this business leaves out, who decided, where).
- **Counting orders from the copy.** Deleted, test and cancelled orders are never counted (block). An order with a left-out tag is not counted (block). The copy's order row has no tags, so the check reads the order's linked `order_tag` rows, passed with it under `tagged`; without them it says it can't answer instead of passing (before format 4 the agent copied the tags into a field and a separate rule warned when it hadn't).
- **Counting MAR.** Only PAID rows are billed (block); paid rows from a re-sync are called out (info). MAR is rows, never money: each connection is priced on its own volume tiers with a minimum, so cost comes from Fivetran's invoice.
- **Freshness.** A paused or broken connection, or one more than two syncs behind, warns before a recent number is quoted from its copy. The rule reads the REST API's `succeeded_at` against `now()`, so the agent no longer works out an hours-since field.
- **9 rules, three read-out guards** (`fivetran_count_shopify_order`, `fivetran_count_paid_mar`, `fivetran_check_freshness`), **two metrics** (`fivetran_paid_mar` with `unit: MAR`, booked on the UTC `measured_date`; `fivetran_shopify_revenue` with the anti-join, in each order's `currency`, by the shop's time zone), **one function** (`fivetran_get_connection_state`, a REST read), and a glossary.

## "Leave out orders tagged X": Fivetran against Airbyte

The same business rule, two shapes. Here the tags are rows:

```sql
-- Fivetran: one row per tag in <schema>.order_tag
WHERE NOT o._fivetran_deleted
  AND NOT EXISTS (SELECT 1 FROM <schema>.order_tag t
                  WHERE t.order_id = o.id AND LOWER(TRIM(t.value)) IN ('wholesale'))
```

In the Airbyte pack the tags are one string on the order (`"VIP, Wholesale"`), split on commas and matched as whole tags. `LIKE '%wholesale%'` there would also drop a `wholesale-sample` order. Each pack writes the rule against its own shape (FT-010, AB-010), reading the tags from its own `…ShopifyTagRule` row. Fill `excluded_tags` and `decided_by` in `types/fivetran.yaml`; an empty list leaves nothing out.

## Load it in Claude Desktop

Next to whatever warehouse MCP server your agent already uses:

```json
{
  "mcpServers": {
    "fivetran-ontology": {
      "command": "/absolute/path/to/lorefile",
      "args": ["mcp", "--dir", "/absolute/path/to/packs/fivetran"]
    }
  }
}
```

Set the two `params:` in `ontology.yaml`: `shopify_schema` (your Shopify connection's schema; it fills the bindings and the revenue SQL) and `shop_time_zone`. Then set `WAREHOUSE_PROJECT`, or edit `sources/`.

## Three questions, and what the agent does

**"What was Shopify revenue last week, from the warehouse?"**

```
fivetran-ontology  describe("fivetran_shopify_revenue")   → not deleted, not test, not cancelled, NOT EXISTS a left-out tag
warehouse          SELECT ... FROM shopify.`order` o WHERE ... AND NOT EXISTS (SELECT 1 FROM shopify.order_tag t ...)
fivetran-ontology  validate("fivetran_count_shopify_order", {order: {..., tagged: [{value: "VIP"}, {value: "Wholesale"}]}, tag_rule: "default"})
                   → FAIL FT-010 on a wholesale order
fivetran-ontology  validate("fivetran_check_freshness", {connection: {..., succeeded_at: "<3 hours ago>", sync_frequency: 360}})  → ok
```

**"Which connection costs us the most?"**

```
fivetran-ontology  describe("fivetran_paid_mar")          → PAID rows only, by connection_name and UTC month; rows, not money
warehouse          SELECT connection_name, SUM(incremental_rows) FROM fivetran_metadata.incremental_mar WHERE free_type = 'PAID' ...
```

The agent ranks connections by paid MAR, notes a re-sync's paid rows (FT-021), and says the money is on the invoice, priced per connection.

**"Why is yesterday's revenue lower in the warehouse than in Shopify?"** `fivetran_check_freshness` warns FT-032: the last successful sync was nine hours ago on a six-hour schedule, so yesterday's late orders are not in the copy yet.

## Validate

```bash
lorefile validate --dir packs/fivetran
```

It validates with zero errors and zero warnings.
