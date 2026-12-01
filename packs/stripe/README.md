# Stripe ontology pack

A Stripe MCP server gives an agent customers, subscriptions, invoices, payment intents and refunds. It does not say that `amount: 1999` is 19.99 dollars but 1,999 yen, that a PaymentIntent in `processing` or `requires_capture` is not money yet, that a renewal invoice's `period_start` is the start of the *previous* month, what `past_due` means while Stripe retries, that an invoice item with no invoice id lands on next month's bill, or that your app's own copy of a subscription is a copy that drifts. This pack does, from the point of view of someone reporting revenue and acting on billing.

## What it adds on top of the data MCP

- **Meaning for every object.** StripeCustomer, StripeProduct, StripePrice, StripeCoupon, StripePromotionCode, StripeSubscription, StripeSubscriptionItem, StripeInvoice, StripeInvoiceLine, StripeInvoiceItem, StripePaymentIntent, StripeCharge, StripeRefund, StripeBalanceTransaction: amounts in minor units (and the currencies that have none), Unix-second timestamps, the money state of each status, where the billing period lives by API version, personal fields marked `sensitivity: personal`.
- **The webhook-mirror pattern.** StripeSubscriptionMirror is your app's own copy of a subscription, kept by webhooks. Four rules on its link to Stripe's subscription (status, price, renewal date, scheduled cancellation) and one on the copy itself (it keeps the last event's time, so a late event can't undo a newer one). The read-out guard `stripe_reconcile_mirror` runs them: Stripe wins every disagreement.
- **The revenue rules.** Only a succeeded PaymentIntent is money, test mode never is, and partial captures count what was received. Only finalised invoices are billed; uncollectible is billed but not collected; an invoice paid outside Stripe has no payment behind it. A renewal invoice's own period looks back one period. MRR counts active and past-due subscriptions only, never one-time prices, and explains metered prices, scheduled cancellations and discounts.
- **36 rules and seven actions.** Three writes with Stripe's own preconditions and approvers: `stripe_issue_invoice` (an invoice sent for payment needs a due date, every item names its draft, one customer and one currency), `stripe_refund_charge` (captured money only, within what is left, never on a disputed charge), `stripe_cancel_at_period_end` (never an immediate cancel). Four read-out guards: `stripe_count_payment`, `stripe_count_invoice`, `stripe_count_in_mrr`, `stripe_reconcile_mirror`.
- **Five metrics, each with its basis and unit said.** `stripe_mrr` (contracted), `stripe_revenue` billed and collected (transactional, two variants never added, each booked on its own timestamp), `stripe_ar_overdue` (transactional, as of a date), `stripe_next_bill` (scheduled: one date and one amount from Stripe's own preview), `stripe_processing_fees` (transactional, settlement currency). Contracted and scheduled are `basis:` words now (they used to be a `basis-…` tag), so the format keeps those numbers apart from transactional ones; every amount's unit is the currency in its row's `currency` column, read in minor units.
- **Four functions** behind the writes and the preview, each with where it runs, what it writes back and how it signs in. Each write action names its function with `does:`, and fills the function's inputs from its own; issuing an invoice is four calls, listed as the function's `steps`.
- **A glossary**: MRR, ARR, next bill and overdue AR (each means its metric, so `describe("MRR")` answers with `stripe_mrr`), AR, dunning, Smart Retries, past due, proration, pending invoice item, chargeback, settlement currency, minor units.
- **Loads beside other packs.** Every entity starts with `Stripe` and every action, metric and function with `stripe_`, so the Shopify pack's Customer, Product and Refund never clash with these.

The pack holds no data and never calls Stripe. `where_is("StripeInvoice")` names the tool on your Stripe MCP server: Stripe's own server has generic tools (`stripe_api_read` for any GET, `stripe_api_write` for any POST), so every binding is `stripe_api_read` with the REST path in `path`, and every write is `stripe_api_write`. A server with a tool per resource works the same once you change `tool:`. Fields that moved in the 2025 API versions (basil, clover) say where they live before and after; the one line marked `# TODO verify` is how basil marks a payment made outside Stripe.

## Load both in Claude Desktop

```json
{
  "mcpServers": {
    "stripe": {
      "command": "npx",
      "args": ["-y", "mcp-remote", "https://mcp.stripe.com"]
    },
    "stripe-ontology": {
      "command": "/absolute/path/to/lorefile",
      "args": ["mcp", "--dir", "/absolute/path/to/packs/stripe"]
    }
  }
}
```

Stripe's server signs in with OAuth; give the agent a restricted key or role: read access everywhere, write on invoices, refunds and subscriptions only if the agent may do those. Refunds made through it wait for a person to confirm them in the Dashboard. If your Stripe server has another name, set `server:` in `sources/stripe.yaml` to match.

## Three questions, and what the agent does

**"What was revenue in November?"**

```
stripe-ontology  describe("stripe_revenue")          → billed (finalised invoices at finalized_at) or collected (succeeded intents less refunds); never added
stripe           stripe_api_read(path="/v1/invoices", created={gte: 2026-11-01, lt: 2026-12-01})
stripe-ontology  validate("stripe_count_invoice", {invoice: {...}}) for the doubtful ones
                 → ST-024 drops two drafts; ST-002 on every renewal: its period is October, the service month is on the lines
stripe           stripe_api_read(path="/v1/payment_intents", ...) and stripe_api_read(path="/v1/refunds", ...)
stripe-ontology  validate("stripe_count_payment", {payment_intent: {...}})
                 → ST-021 drops one processing bank debit
```

The agent answers with two numbers, billed and collected, side by side, each per currency, and says that an invoice paid outside Stripe (ST-003) is in billed only.

**"The app says this customer is on Pro, but they say they cancelled."**

```
stripe           stripe_api_read(path="/v1/subscriptions", customer="cus_...")   → status canceled, ended yesterday
stripe-ontology  validate("stripe_reconcile_mirror", {subscription: {...}, mirror: {...the app's row...}})
                 → warn ST-007: the copy says active; warn ST-006: the copy keeps no event time
```

The agent answers that Stripe has the subscription canceled, the app's copy missed the deleted event, and the copy can't ignore out-of-order events until it records each event's time.

**"Invoice Acme Ltd 12,000 dollars for the November service month, net 30."**

```
stripe-ontology  validate("stripe_issue_invoice", {customer: {...}, invoice: {collection_method: send_invoice,
                 days_until_due: 30, status: draft, invoice_id: "new", ...}, item: {invoice_id: "new", amount: 1200000, ...}})
                 → ok ST-001, ST-050, ST-051, ST-052; approval: Finance
stripe-ontology  describe("stripe_issue_invoice")   → does stripe_create_and_send_invoice, four steps: POST /v1/invoices, /v1/invoiceitems (invoice=<id>), /finalize, /send
```

## Validate

```bash
lorefile validate --dir packs/stripe
```

It validates with zero errors and zero warnings.
