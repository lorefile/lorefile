# Vercel ontology pack

Vercel's MCP server gives an agent projects, deployments, logs and billing charges. It does not tell the agent that a READY deployment may not be the one production serves, that crons run on the production deployment only, that a charge row's project is in its tags and its service name can change while its SKU id stays, that the plan and seats are not a project's usage, or, for a multi-tenant app, that Vercel's cost stops at the project: whose cost it was comes from your app's own data, by a split someone agreed. This pack does.

## What it adds on top of the data MCP

- **Meaning for every object.** VercelProject (the smallest unit Vercel reports cost for), VercelDeployment (target, state and ready substate), VercelCronJob (production only, UTC), VercelCharge (FOCUS columns: charge category, billed and effective cost, SKU, project from the tags), VercelCostShare (a tenant's share, made by the agent).
- **What is live.** A preview is not what users see; only READY deployments serve; READY is not live until promoted (`vercel_check_deployment`).
- **What a project cost.** Purchases, credits, tax and adjustments are not usage (block); team-level rows are reported apart (`vercel_count_cost`).
- **A tenant's share.** A split nobody agreed is a guess; Vercel does not know your tenants, so the driver comes from your logs, analytics, database or an observability query; the driver covers the cost's month; a share is a part of a whole (block); builds serve every tenant and even splits measure nothing (info) (`vercel_quote_tenant_share`).
- **11 rules, three read-out guards, three metrics**: `vercel_cost_by_project` and `vercel_usage_by_sku` (transactional) and `vercel_tenant_cost_share` (`basis: allocated`, so it is shown beside costs a bill names, never added to them), and a glossary. The money metrics say their unit as structure: each is in the row's `billing_currency`, never converted. Usage stays in each SKU's own unit, said in its grain.

The pack holds no data and never calls Vercel. `where_is("VercelCharge")` names `list_billing_charges` on Vercel's MCP server, with the REST path beside it.

## Load both in Claude Desktop

```json
{
  "mcpServers": {
    "vercel": {
      "command": "npx",
      "args": ["-y", "mcp-remote", "https://mcp.vercel.com"]
    },
    "vercel-ontology": {
      "command": "/absolute/path/to/lorefile",
      "args": ["mcp", "--dir", "/absolute/path/to/packs/vercel"]
    }
  }
}
```

## Three questions, and what the agent does

**"What did the app cost on Vercel last month?"**

```
vercel-ontology  describe("vercel_cost_by_project")    → Usage rows only, by Tags.ProjectId, grouped by sku_id
vercel           list_billing_charges(from="2026-11-01", to="2026-11-30")
vercel-ontology  validate("vercel_count_cost", {charge: {...}}) on the doubtful rows → VC-010 sets aside the Pro plan and seats
```

**"How much of that is customer A's?"**

```
vercel-ontology  validate("vercel_quote_tenant_share", {share: {driver: requests, driver_source: none, ...}})
                 → FAIL VC-021: Vercel does not know your tenants
```

The agent proposes a driver from the app's own request logs per tenant, shows the working, and says the share waits on someone agreeing the split (VC-020).

**"Is the fix live?"**

```
vercel           list_deployments(project_id)          → the fix's deployment: READY, production, ready_substate STAGED
vercel-ontology  validate("vercel_check_deployment", {deployment: {...}})   → info VC-003: built, not promoted yet
```

## Validate

```bash
lorefile validate --dir packs/vercel
```

It validates with zero errors and zero warnings.
