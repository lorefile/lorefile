# agency-onboarding: a real agent's suggestion, with every name made up

`before/` is the shape a chat agent suggested on 2026-12-12 from a client's onboarding thread,
with every client detail replaced by made-up names (Acme Agency, Acme Shop, Jordan Lee, Pat
Morgan, Sam Rivera). Lorefile 0.4.13 passed it with no warning. It has four weak spots:

1. `MarketingTableMapping` keeps `table_name`, `warehouse` and `schema_name` as text, so `where_is`
   never finds the tables (W173).
2. `MediaSpendDaily` and `BusinessRevenueDaily` have fields and no key (W171).
3. Each `defined_by_contract` link joins two entities that no field connects (W172).
4. Open questions are text columns ("Open: confirm …") instead of decisions with `status: open`.

`after/` is what the thread said, in the shape Lorefile can use, and nothing it didn't say: the
warehouse as a source with `status: proposed`, the two table shapes as templates with keys, and
every open question (which tables, which brands and levels, the client's role, the platforms,
what revenue includes, currency and time zone, which warehouse project) as a decision with
`status: open`, which lands in To settle. No table, brand or level is made up. It leaves out the
contract's version number and the overlap rules, which live in the templates' descriptions.

`later/` is the same space once the client has named a brand (Acme Shop) and its tables: each
table is a kind of its template (`extends`) with its own source. There is no `rows: kinds` on the
templates: one brand's state and DMA tables are the same spend twice.

`tests/modelling.rs` sends them with `propose_bundle` and checks what comes back.
