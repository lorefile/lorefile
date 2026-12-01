# Airbyte ontology pack

Airbyte copies Shopify, ad platforms and databases into your warehouse, and an agent with a warehouse connector can query the copies. It does not tell the agent that every table name carries the connection's stream prefix (`raw_orders`), that a Shopify order deleted at the source arrives as an empty record with `deleted_at`, that Shopify's order tags are one comma-separated string (so `LIKE '%wholesale%'` also drops `wholesale-sample` orders), that a copy is up to one sync behind, or that the bill is rows for API sources and gigabytes for database sources, with every row billed again on each full refresh and the first sync billed too. This pack does.

## What it adds

- **Meaning for the copies and the bill.** AirbyteWorkspace, AirbyteSource (with its billing unit), AirbyteDestination, AirbyteConnection (schedule, namespace, stream prefix, sync modes), AirbyteJob (rows and bytes per run), AirbyteShopifyOrder (Shopify's orders stream as Airbyte lands it) and AirbyteShopifyTagRule (which tags this business leaves out, who decided, where).
- **Counting orders from the copy.** Deleted records, test and cancelled orders are never counted (block). An order with a left-out tag is not counted, matched as a whole tag in the string (block), and an order a substring filter would have dropped is called out (info): that is why a `LIKE` report and this one differ.
- **Counting volume.** The job, connection and source belong together (block); resets move no rows, GB-billed sources are not rows, and failed jobs are counted apart (info).
- **Freshness and cost.** An inactive connection, or one more than two syncs behind, warns; a full-refresh stream copies and bills every row on every sync (info). "Behind" is read from the connection's own sync jobs, passed with it under `ran`, against `now()`: the agent no longer works out an hours-since field, and without the jobs the check says it can't answer instead of passing.
- **12 rules, three read-out guards** (`airbyte_count_shopify_order`, `airbyte_count_sync_volume`, `airbyte_check_freshness`), **two metrics** (`airbyte_sync_volume`, a `rows` variant and a `gb` variant whose `unit:` says which, chosen by the source's billing unit; `airbyte_shopify_revenue` with the whole-tag split, in each order's `currency`, by the shop's time zone), **one function** (`airbyte_list_sync_jobs` on Airbyte's MCP server), and a glossary.

## "Leave out orders tagged X": Airbyte against Fivetran

The same business rule, two shapes. Here the tags are one string:

```sql
-- Airbyte: one comma-separated string on the order ("VIP, Wholesale")
WHERE o.deleted_at IS NULL
  AND NOT EXISTS (SELECT 1 FROM UNNEST(SPLIT(COALESCE(o.tags, ''), ',')) tag
                  WHERE LOWER(TRIM(tag)) IN ('wholesale'))
```

In the Fivetran pack the tags are rows of `order_tag`, filtered with `NOT EXISTS` on that table. Each pack writes the rule against its own shape (AB-010, FT-010), reading the tags from its own `…ShopifyTagRule` row. Fill `excluded_tags` and `decided_by` in `types/airbyte.yaml`; an empty list leaves nothing out.

## Load it in Claude Desktop

```json
{
  "mcpServers": {
    "airbyte": {
      "command": "npx",
      "args": ["-y", "mcp-remote", "https://mcp.airbyte.com/mcp"]
    },
    "airbyte-ontology": {
      "command": "/absolute/path/to/lorefile",
      "args": ["mcp", "--dir", "/absolute/path/to/packs/airbyte"]
    }
  }
}
```

Next to your warehouse MCP server for the copies. Set the `params:` in `ontology.yaml` (your Shopify connection's `shopify_dataset` and `stream_prefix`, which fill the binding and the revenue metric, and `shop_time_zone`), and set `WAREHOUSE_PROJECT`.

## Three questions, and what the agent does

**"What was Shopify revenue last week, from the warehouse?"**

```
airbyte-ontology  describe("airbyte_shopify_revenue")  → latest record per id, not deleted, not test, not cancelled, whole-tag split
warehouse         SELECT ... FROM shop.raw_orders o WHERE deleted_at IS NULL ... AND NOT EXISTS (SELECT 1 FROM UNNEST(SPLIT(...)))
airbyte-ontology  validate("airbyte_count_shopify_order", {order: {..., tags: "wholesale-sample, vip"}, tag_rule: "default"})
                  → ok AB-010; info AB-011: a LIKE filter would have dropped it
```

**"Why did our Airbyte bill double?"**

```
airbyte           list_connection_sync_jobs(connection_id)      → rows_synced per run
airbyte-ontology  validate("airbyte_check_freshness", {connection: {..., has_full_refresh_streams: true, ran: [<latest succeeded sync>]}})
                  → info AB-032: full refresh re-copies every row each sync
```

The agent finds the schedule went from daily to every six hours on a full-refresh stream, so its volume went up fourfold.

**"Is yesterday in the warehouse yet?"** `airbyte_check_freshness` warns AB-031 when no sync job passed under `ran` succeeded within two scheduled intervals of now.

## Validate

```bash
lorefile validate --dir packs/airbyte
```

It validates with zero errors and zero warnings.
