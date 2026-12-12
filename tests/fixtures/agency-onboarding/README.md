# agency-onboarding: a real agent's suggestion, with every name made up

`before/` is the shape a chat agent suggested on 2026-12-12 from a client's onboarding thread,
with every client detail replaced by made-up names (Acme Agency, Acme Shop, Jordan Lee, Pat
Morgan). Lorefile 0.4.13 passed it with no warning. It has four weak spots:

1. `MarketingTableMapping` keeps `table_name`, `warehouse` and `schema_name` as text, so `where_is`
   never finds the tables (W173).
2. `MediaSpendDaily` and `BusinessRevenueDaily` have fields and no key (W171).
3. Each `defined_by_contract` link joins two entities that no field connects (W172).
4. Open questions are text columns ("Open: confirm …") instead of decisions with `status: open`.

`after/` is the same knowledge in the shape Lorefile can use: a source with `status: proposed`,
templates with keys whose tables are their kinds (`extends`, `rows: kinds`), and the open
questions as decisions that land in To settle. `tests/modelling.rs` sends both with
`propose_bundle` and checks what comes back.
