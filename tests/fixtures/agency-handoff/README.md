# agency-handoff: a real agent's suggestion, with every name made up (0.4.18)

`before/` is a space like one a chat agent wrote to on 2026-12-14: an agency (Harbor & Pine) that
onboards a brand's data, a reusable data contract, a daily spend table shape, a proposed warehouse
source, and an open question from 12 Dec about the agency's role. Every name is made up (Harbor &
Pine, Fennel Outdoor, Priya Shah, Sam Lee, Robin Park).

`tests/self_check.rs` sends the suggestion the agent sent, in this shape, and checks what Lorefile
answers. Lorefile 0.4.17 answered it with no warning. It had six weak spots, each now a warning
with its fix in the agent's answer:

1. Open questions kept as text in a new row ("Open: pick the first budget decision") (W175).
2. Optional delivery columns written as text in the contract ("reach as INT64") instead of fields of
   the daily spend entity, which a field may be without being required (W176).
3. A new decision on the agency's row that answers its open question from 12 Dec, without saying
   so, so the question stays in To settle (W177).
4. A new decision on the warehouse source while its description still says "suggested, not
   confirmed" and its status stays `proposed` (W178).
5. One merged pull request cited as the proof for five facts, some of which came from an email
   thread (W179).
6. A new entity named like one already there (W180).
