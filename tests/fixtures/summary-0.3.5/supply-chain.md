# acme-supply-chain — ontology summary

Acme Automotive buys parts from suppliers and assembles brake and steering systems at three plants. This ontology is what our AI agents read before they touch procurement data or propose a change.

10 types · 11 relationships · 20 rules · 4 actions · 3 data sources

Use `describe(name)` for full detail, `constraints_for(name)` for rules, `validate(action, inputs)` before acting, `where_is(type)` to find the data.

IRIs: each name below is `https://lorefile.dev/ns/acme-supply-chain#<Name>` unless an IRI follows it.

Owners: Quality team (6 guardrails, 1 entity), Planning team (3 guardrails), Legal team (1 guardrail, 1 entity), Procurement team (2 entities), Cfo-office team (1 guardrail), Engineering team (1 entity), Risk team (1 guardrail)

## Types

### Supply chain
- **Assembly**: A finished sub-system we build from parts, e.g. a front brake module for a vehicle program. [─built_at→ Facility]
- **Facility**: One of our assembly plants. [─located_in→ Region]
- **Part**: A purchased component with a part number. Safety-critical parts (brakes, steering) carry stricter sourcing rules under ISO 26262. [─used_in→ Assembly]
- **Region**: Reference list of sourcing regions with the Risk team's current risk level.
- **Supplier**: A company we buy parts or services from. Every supplier has a tier that reflects how critical they are and how deeply we have audited them: tier 1 is strategic… [─located_in→ Region, ─audited_by→ Auditor, ─holds→ Certification, ─supplies→ Part]

### Quality & compliance
- **Auditor**: An accredited third party that audits suppliers on our behalf.
- **Certification**: A quality or environmental certificate a supplier can hold.
- **Incident**: A quality or delivery incident raised against a supplier. [─raised_against→ Supplier]

### Commercial
- **Contract**: A supply agreement with one supplier. [─with→ Supplier]
- **PurchaseOrder**: A single order line to a supplier. Lives in the warehouse only; agents use where_is() to find the table and query it with their own connector. [─ordered_from→ Supplier, ─for_part→ Part]

## Rules

12 blocking · 7 warnings · 1 informational

- **CT-001** (approve_contract): Only draft contracts can be approved — `contract.status == "draft"`
- **CT-002** (Contract): Contract dates must make sense — `end_date > start_date`
- **CT-003** (approve_contract): Contract must belong to the named supplier — `contract.supplier_id == supplier.supplier_id`
- **CT-005** (approve_contract): Suspended suppliers get no new contracts — `supplier.status != "suspended"`
- **PO-001** (expedite_order): Only open orders can be expedited — `order.status == "open"`
- **QS-001** (qualify_supplier): Minimum delivery performance to qualify — `supplier.on_time_rate >= 0.85`
- **QS-002** (qualify_supplier): A suspended supplier is not qualified — `supplier.status != "suspended"`
- **SC-041** (supplies): Safety-critical parts need tier-1 suppliers — `part.safety_critical == true implies supplier.tier == 1`
- **SC-043** (switch_supplier): Suspended suppliers get no new business — `to.status != "suspended"`
- **SC-060** (supplies): No safety-critical parts from high-risk countries — `part.safety_critical == true implies supplier.country_risk != "high"`
- **SC-063** (supplies): Safety-critical parts need IATF 16949 — `part.safety_critical == true implies supplier.iatf_certified == true`
- **SC-080** (switch_supplier): Switching to the same supplier is a no-op — `from.supplier_id != to.supplier_id`

## Actions (what agents may do)

- **approve_contract**(contract: Contract, supplier: Supplier): Approve a draft contract with a supplier. Approval: Legal and the budget owner.
- **expedite_order**(order: PurchaseOrder): Ask the supplier to ship a purchase order early at a premium. PurchaseOrder rows live in Snowflake, so an agent passes the row it fetched a… Approval: Plant manager if premium > $5k.
- **qualify_supplier**(supplier: Supplier): Promote a supplier to approved status for new awards after an audit. Approval: Quality Lead.
- **switch_supplier**(part: Part, from: Supplier, to: Supplier): Move a Part from one approved Supplier to another. The most common change an agent is asked to make, and the one with the most rules attach… Approval: Procurement Lead (policy PR-007).

## Data sources

- **erp_files** (csv): Contract, Part, Incident, Supplier
- **parquet_files** (parquet): Parquet extracts of the same ERP tables as erp_files (one file per table, e.g. data/suppliers.parqu…
- **snowflake_prod** (snowflake): PurchaseOrder

## Glossary

- "vendor" means **Supplier**
- "SKU" means **Part**
- "component" means **Part**
- "plant" means **Facility**
- "BOM" means **Assembly**
- "PO" means **PurchaseOrder**
- "resourcing" means **switch_supplier**



History: kept by the repository at /Users/vinaykarode/Documents/code/stella-ontology/.claude/worktrees/0-3-6-agent-features-67f736, outside the ontology; accepted changes stay uncommitted unless the server runs with --commit-edits.
