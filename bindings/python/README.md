# Lorefile for Python

A team's business knowledge in plain YAML files, for AI agents: what the business's words mean, where
its rows live, and which guardrails an action must pass. This package is the Lorefile library (the
same Rust code as the `lorefile` program, called in your process) and the `lorefile` program itself.

```
pip install lorefile
```

```python
from lorefile import Space

space = Space.load("shop/")                      # the folder holding ontology.yaml
card = {"payment_method_id": "PM-88213", "customer_id": "CUS-0107", "status": "active"}
c = space.check("refund_order", order="ORD-1007", rma="RET-501",
                payment_method=card, customer="CUS-0103")
c.verdict                   # Verdict.FAIL  (a str: c.verdict == "fail")
[r.id for r in c.results if not r.passed]        # ['RT-005']
c.summary                   # names the guardrail that stops it
c.to_dict()                 # the answer as JSON, as `lorefile check --json` gives it
```

Lorefile never runs the action: your code does, after a check says it may (`pass` or `warn`, and
nobody in `c.requires_approval_from`). `unknown` means something the rules read is missing: fetch it
and ask again, never read it as a pass.

The same install gives the program:

```
lorefile --version
lorefile serve            # the page, and MCP at /mcp
python -m lorefile mcp    # MCP over stdio, for an AI app
```

Also: `space.summary(task=…)`, `space.where_is("Order")`, `space.validate().ok`, `space.plan(ops)`,
`space.propose(ops, reason=…)`, `space.proposals()` and `space.accept(p, Decider.person("Sam"))`,
`space.function("fraud_score", f)` for a rule's `app("fraud_score", …)`, and `space.tool("search",
query=…)` for MCP's other read tools. A guardrail's function only works a value out; one that
raises makes its guardrail unknown. Every name is experimental in 0.4.x.

Documentation: https://github.com/lorefile/lorefile#use-lorefile-from-python · Licence: Apache-2.0
(the wheel's THIRD-PARTY-LICENSES.txt lists what is compiled in).
