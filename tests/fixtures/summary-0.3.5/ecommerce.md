# lumen-ecommerce — ontology summary

Lumen Home sells lighting, kitchen and outdoor goods online from three warehouses. Some products ship as hazardous goods (lithium batteries, aerosols). This ontology is what our support, fulfilment and marketing agents read before they touch an order, a shipment or a promotion.

12 types · 13 relationships · 25 rules · 5 actions · 6 data sources

Use `describe(name)` for full detail, `constraints_for(name)` for rules, `validate(action, inputs)` before acting, `where_is(type)` to find the data.

IRIs: each name below is `https://lorefile.dev/ns/lumen-ecommerce#<Name>` unless an IRI follows it.

Owners: Fulfilment team (5 guardrails, 3 entities), Support team (4 guardrails, 4 entities), Marketing team (4 guardrails, 1 entity), Payments team (4 guardrails, 1 entity), Growth team (2 metrics, 1 function), Planning team (2 guardrails, 1 entity), Compliance team (2 guardrails), Merchandising team (2 entities), Finance team (1 guardrail), Risk team (1 guardrail), Support team (1 function)

## Types

### Customers & orders
- **Customer**: A person or business with an account on the storefront. Segment is set nightly from order history; fraud_flag is set by Risk and only Risk clears it.
- **Order**: One checkout. Status follows the parcel (placed → paid → packing → shipped → delivered); payment_status follows the money. Both matter for refunds and cancella… [─placed_by→ Customer, ─paid_with→ PaymentMethod, ─discounted_by→ Promotion]
- **OrderLine**: One variant and quantity inside an order. Final-sale lines cannot be returned. [─part_of→ Order, ─for_variant→ Variant]
- **PaymentMethod**: A card or wallet a customer has saved. Lives in the payments warehouse (PCI scope), so it is not readable here: agents call where_is(PaymentMethod), fetch the… [─belongs_to→ Customer]
- **Return**: A customer sending goods back (the warehouse calls it an RMA). A refund is only paid once the return is received and inspected. delivered_on is copied from the… [─for_order→ Order]

### Catalogue & stock
- **Product**: A sellable item as merchandising sees it (a lamp, a kettle). Customers buy Variants of it. The hazardous flag drives carrier and warehouse rules.
- **Variant**: A specific colour or size of a Product with its own SKU, price and weight. Inventory and order lines point at variants, never at products. [─variant_of→ Product]
- **Inventory**: Units of one variant in one warehouse. on_hand is physical stock, reserved is promised to unshipped orders. The hazardous flag is copied from the product so wa… [─of_variant→ Variant, ─held_at→ Warehouse]
- **Warehouse**: A distribution centre we ship from. Only licensed sites may hold hazardous goods.

### Fulfilment
- **Shipment**: One parcel for one order. Carrier and service are chosen at label time and can be changed until the carrier picks it up. contains_hazmat and oversize are compu… [─fulfils→ Order, ─shipped_from→ Warehouse, ─ships_via→ Carrier]
- **Carrier**: A delivery company we have a contract with. Regions served, parcel limits and dangerous-goods capability come from the contract and are maintained by Fulfilmen…

### Marketing
- **Promotion**: A discount code. Marketing owns the budget (max_redemptions); Finance owns the stacking cap. Codes can be combined on one order unless the total discount would…

## Rules

21 blocking · 3 warnings · 1 informational

- **EC-001** (cancel_order): Only unshipped orders can be cancelled — `order.status in ["placed", "paid", "packing"]`
- **EC-004** (refund_order): Refunds need a paid order — `order.payment_status == "paid"`
- **INV-001** (Inventory): Inventory cannot go negative — `on_hand >= 0 && reserved >= 0`
- **INV-004** (restock): Hazardous stock only in licensed warehouses — `inventory.hazardous == true implies warehouse.hazmat_licensed == true`
- **PM-001** (refund_order): Refund to the original payment method — `payment_method.payment_method_id == order.payment_method_id`
- **PM-002** (refund_order): Payment method must be active — `payment_method.status == "active"`
- **PR-001** (discounted_by): No promotion stacking above 40% off — `order.discount_pct + promotion.percent_off <= 40.0`
- **PR-002** (apply_promotion): Promotion must be live — `promotion.status == "active"`
- **PR-003** (discounted_by): Promotion valid on the order date — `promotion.starts_on <= order.placed_on && order.placed_on <= promotion.ends_on`
- **PR-005** (discounted_by): First-order codes only on first orders — `promotion.first_order_only == true implies order.is_first_order == true`
- **PR-006** (apply_promotion): Promotions apply to unpaid orders only — `order.status == "placed"`
- **RT-001** (refund_order): 30-day return window — `rma.reason == "defective" || timestamp(rma.requested_on + "T00:00:00Z") - timestamp(rma.delivered_on + "T00:00:00Z") <= duration("720h")`
- **RT-002** (refund_order): Return must be received before refunding — `rma.status == "received"`
- **RT-004** (refund_order): Return must belong to the order — `rma.order_id == order.order_id`
- **SH-001** (ships_via): Hazardous goods cannot ship by air — `shipment.contains_hazmat == true implies carrier.mode != "air"`
- **SH-002** (ships_via): Carrier must serve the destination — `shipment.destination_region in carrier.regions`
- **SH-003** (ships_via): Parcel within the carrier weight limit — `shipment.weight_kg <= carrier.max_parcel_kg`
- **SH-006** (reroute_shipment): Carrier must be active — `to.status == "active"`
- **SH-007** (reroute_shipment): Only unshipped parcels can be rerouted — `shipment.status in ["label_created", "ready_for_pickup"]`
- **SH-008** (reroute_shipment): Rerouting to the same carrier is a no-op — `from.carrier_id != to.carrier_id`
- **WH-001** (restock): Warehouse must be active — `warehouse.status == "active"`

## Actions (what agents may do)

- **apply_promotion**(order: Order, promotion: Promotion): Apply a discount code to an open order. The most common thing Support is asked to do, and the one Finance watches most closely. Approval: Nobody; Marketing is notified when a code passes 90% of its budget.
- **cancel_order**(order: Order): Cancel an order before it ships and release its reserved stock. No refund is needed if payment is still pending. Approval: Nobody below $1,000; Support Lead above.
- **refund_order**(order: Order, rma: Return, payment_method: PaymentMethod): Refund a delivered order to the original payment method after its return has been received. PaymentMethod rows live in the payments warehou… Approval: Support Lead above $500; Risk if the customer is fraud-flagged.
- **reroute_shipment**(shipment: Shipment, from: Carrier, to: Carrier): Move a parcel that has not been picked up yet to a different carrier, for example after a carrier outage or a service downgrade request. Approval: Fulfilment Lead if the new carrier costs more than 25% extra.
- **restock**(inventory: Inventory, warehouse: Warehouse): Book received units into an inventory record at a warehouse, from a supplier delivery or an inspected return. Approval: Nobody; Planning is notified when a record crosses its reorder point.

## Data sources

- **meta_ads** (mcp): metric paid_performance
- **google_ads** (mcp): metric paid_performance
- **payments_bigquery** (bigquery): PaymentMethod
- **shop_bigquery** (bigquery): metric success
- **shop_files** (csv): Product, Variant, Inventory, Customer, Shipment, Order, OrderLine, Promotion, Return
- **stella** (mcp): function forecast_success

## Metrics (what counts, and where it comes from)

- **success** (per day) [transactional]: The one number the business is run on: paid orders. Not sessions, not add-to-carts, not the conversions the ad platform… — shop_bigquery.orders · where payment_status = 'paid' and status not in ('cancelled', 'returned') · count distinct order_id, by date(placed_on, 'Europe/London') · owner growth@lumenhome
- **paid_performance** (per day): Paid media spend next to success, by day and channel. channel is which platform the spend row came from (meta, google);… — when channel == "meta" → meta_ads tool get_insights {"level":"campaign","fields":["campaign_name","spend"],"time_increment":1,"time_range":"{{date_range}}"}; when channel == "google" → google_ads tool campaign_report {"fields":["campaign.name"],"metrics":["cost_micros"],"segments":["date"],"date_range":"{{date_range}}"} · owner growth@lumenhome

## Functions (what agents can run, and where)

- **forecast_success**(study_id: string, total_budget: number, weeks: integer) → forecast: json: Projects revenue and the orders behind it for a total weekly budget over the next N weeks, from Stella's mark… — call tool `mmm_run_budget_optimizer` on the `stella` MCP server with {"studyId":"{{study_id}}","totalBudget":"{{total_budget}}","timePeriodWeeks":"{{weeks}}"}
- **cancel_in_store_admin**(order: Order, reason: string) → refund_reference: string: Cancels an unshipped order in the store admin and triggers the refund. The cancel_order action is the gate: i… — a person does it; record the request

## Glossary

- "basket" means **Order**
- "SKU" means **Variant**
- "RMA" means **Return**
- "coupon" means **Promotion**
- "discount code" means **Promotion**
- "DC" means **Warehouse**
- "hazmat" means **Product**
- "card on file" means **PaymentMethod**
- "parcel" means **Shipment**
- "chargeback refund" means **refund_order**



History: kept by the repository at /Users/vinaykarode/Documents/code/stella-ontology/.claude/worktrees/0-3-6-agent-features-67f736, outside the ontology; accepted changes stay uncommitted unless the server runs with --commit-edits.
