"""The package's API: each call answers as the Rust library does (the same code), values go in as
Python's own, answers come out as the generated dataclasses, and errors as LorefileError's six cases."""

import collections.abc
import dataclasses
import json
import os
import threading
import time

import lorefile
import pytest
from conftest import CARD, SHOP, write
from lorefile import (
    Check,
    Decider,
    InvalidError,
    LorefileError,
    NotFoundError,
    Proposal,
    RefusedError,
    Report,
    Space,
    Verdict,
    Waiting,
)


def test_refund_order_fails_for_a_customer_who_did_not_place_the_order(clock):
    # the README's before/after: CUS-0103 did not place ORD-1007, so RT-005 blocks the refund
    space = Space.load(SHOP)
    c = space.check("refund_order", order="ORD-1007", rma="RET-501", payment_method=CARD, customer="CUS-0103")
    assert isinstance(c, Check)
    assert c.verdict == "fail" and c.verdict is Verdict.FAIL and str(c.verdict) == "fail"
    assert [r.id for r in c.results if not r.passed] == ["RT-005"]
    assert "RT-005" in c.summary
    assert c.requires_approval_from == ""
    # the customer who placed it: the same check passes
    ok = space.check("refund_order", {"order": "ORD-1007", "rma": "RET-501"}, payment_method=CARD, customer="CUS-0107")
    assert ok.verdict == Verdict.PASS, ok.summary
    # a dataclass, frozen, whose to_dict() is plain JSON
    with pytest.raises(dataclasses.FrozenInstanceError):
        c.verdict = Verdict.PASS  # type: ignore[misc]
    assert json.loads(json.dumps(c.to_dict()))["verdict"] == "fail"
    assert Check.from_dict(c.to_dict()) == c


def test_inputs_come_as_a_dict_as_keywords_or_both_but_not_twice(clock):
    space = Space.load(SHOP)
    both = space.check("refund_order", {"order": "ORD-1007"}, rma="RET-501", payment_method=CARD, customer="CUS-0103")
    one = space.check("refund_order", {"order": "ORD-1007", "rma": "RET-501", "payment_method": CARD, "customer": "CUS-0103"})
    assert both == one
    with pytest.raises(TypeError, match="given twice"):
        space.check("refund_order", {"order": "ORD-1007"}, order="ORD-1008")
    with pytest.raises(TypeError, match="JSON-like"):
        space.check("refund_order", order=object())
    # `inputs=` would be one input called `inputs`, which a check ignores: refused
    with pytest.raises(TypeError, match="by position"):
        space.check("refund_order", inputs={"order": "ORD-1007"})
    with pytest.raises(TypeError, match="by position"):
        space.check("refund_order", {"rma": "RET-501"}, inputs={"order": "ORD-1007"})
    # JSON has no NaN or infinity: refused rather than read as null
    for bad in (float("nan"), float("inf"), {"total_usd": float("-inf")}, [1.0, float("nan")]):
        with pytest.raises(TypeError, match="JSON can't say"):
            space.check("refund_order", order=bad)


def test_an_unknown_action_is_refused_in_the_programs_words():
    space = Space.load(SHOP)
    with pytest.raises(RefusedError) as e:
        space.check("no_such_action", order="ORD-1007")
    assert isinstance(e.value, LorefileError)
    assert "no_such_action" in e.value.message and str(e.value) == e.value.message
    assert e.value.code is None and e.value.diagnostics == [] and e.value.dir is None


def test_a_folder_with_no_space_is_not_found(tmp_path):
    with pytest.raises(NotFoundError) as e:
        Space.load(tmp_path)
    assert e.value.dir == str(tmp_path) and "ontology.yaml" in e.value.message


def test_summary_where_is_and_validate_answer_as_mcp_does():
    space = Space.load(SHOP)
    text = space.summary(task="refund an order", max_words=60)
    assert isinstance(text, str) and "refund" in text.lower()
    assert text == space.tool("summary", task="refund an order", max_words=60)
    w = space.where_is("Order")
    assert w.entity == "Order" and w.to_dict()["entity"] == "Order"
    report = space.validate()
    assert isinstance(report, Report) and report.ok and report.errors() == []
    assert report.to_dict() == {"diagnostics": [d.to_dict() for d in report.diagnostics]}
    with pytest.raises(RefusedError):
        space.where_is("NoSuchEntity")


def test_plan_writes_nothing_and_propose_queues_one_proposal(shop):
    space = Space.load(shop)
    ops = [{"op": "add_term", "term": "purchase", "means": "Order", "description": "What Support calls an order."}]
    before = sorted(p.relative_to(shop) for p in shop.rglob("*"))
    plan = space.plan(ops)
    assert plan.ok and plan.files and "purchase" in plan.files[0].after
    assert sorted(p.relative_to(shop) for p in shop.rglob("*")) == before, "plan wrote something"
    q = space.propose(ops, reason="Support says purchase", agent="support-agent")
    assert q.id and os.path.isfile(q.path)
    waiting = space.proposals()
    assert [p.id for p in waiting] == [q.id]
    p = waiting[0]
    assert isinstance(p, Proposal) and p.acceptable and "support-agent" in p.via and p.reason == "Support says purchase"
    assert p.to_dict()["id"] == q.id and Waiting.from_dict(p.to_dict()).id == q.id
    assert {"id", "summary", "files", "acceptable", "to_dict"} <= set(dir(p))
    with pytest.raises(TypeError, match="Proposal"):
        space.accept(p.to_dict(), Decider.person("Sam"))
    with pytest.raises(RefusedError):
        space.accept(p, Decider.person("Claude"))  # an agent's name never decides
    done = space.accept(p, Decider.person("Sam").app("support desk"))
    assert done.written and done.id == q.id and "Sam" in done.by
    assert "purchase" in (shop / "glossary.yaml").read_text()
    assert space.proposals() == []


def test_an_accept_is_refused_when_the_space_changed_since_it_was_listed(shop):
    space = Space.load(shop)
    space.propose([{"op": "add_term", "term": "purchase", "means": "Order", "description": "What Support calls an order."}], reason="Support says purchase")
    (p,) = space.proposals()
    # someone else changes the file the proposal writes, after the person was shown it
    glossary = shop / "glossary.yaml"
    glossary.write_text(glossary.read_text() + "\n# edited on the side\n")
    with pytest.raises(LorefileError):
        space.accept(p, Decider.person("Sam"))
    assert "purchase" not in glossary.read_text()


def test_a_change_that_leaves_an_error_is_invalid_with_its_diagnostics(shop):
    space = Space.load(shop)
    broken = [{"op": "add_relationship", "type": "Order", "name": "shipped_from", "to": "Nowhere", "cardinality": "many-to-one", "description": "Where it left."}]
    with pytest.raises((InvalidError, RefusedError)) as e:
        space.propose(broken, reason="r")
    if isinstance(e.value, InvalidError):
        assert e.value.diagnostics and all(d.level in ("error", "warning") for d in e.value.diagnostics)
        assert e.value.code and e.value.code.startswith("E")
    assert not (shop / ".lorefile" / "proposals").exists() or not list((shop / ".lorefile" / "proposals").iterdir())


SHOP_WITH_A_MODEL = {
    "ontology.yaml": "name: shop\nformat: 5\n",
    "types/order.yaml": "entity: Order\ndescription: One checkout.\nproperties:\n  order_id: { type: string, key: true, description: The order number. }\ninstances:\n  - { order_id: O-1 }\n  - { order_id: O-2 }\n",
    "actions/refund.yaml": "action: refund\ndescription: Refund an order.\ninputs:\n  order: Order\n",
    "constraints/refunds.yaml": "constraints:\n  - id: RF-010\n    name: No refund on a risky order\n    applies_to: refund\n    rule: 'app(\"fraud_score\", order.order_id) <= 80'\n    severity: block\n    rationale: The fraud model says this order is likely fraud.\n",
}


def test_a_guardrail_calls_a_python_function_the_app_gives(tmp_path):
    space = Space.load(write(tmp_path, SHOP_WITH_A_MODEL))
    asked = []

    def fraud_score(order_id):
        asked.append(order_id)
        return 95 if order_id == "O-1" else 10

    scored = space.function("fraud_score", fraud_score)
    assert scored.check("refund", order="O-1").verdict == "fail"
    assert scored.check("refund", order="O-2").verdict == "pass"
    assert asked == ["O-1", "O-2"]
    # the space it was called on is unchanged: without the function the guardrail can't be worked out
    assert space.check("refund", order="O-1").verdict == "unknown"
    # a function that raises makes the guardrail unknown, never a pass; the rule's error names the
    # exception's class only, never its words (they may carry what it was reading)
    def leaky(order_id):
        raise ConnectionError("https://risk.globex.example/score?api_key=sk_live_GLOBEX123")

    c = space.function("fraud_score", leaky).check("refund", order="O-2")
    assert c.verdict == "unknown" and "ConnectionError" in (c.results[0].error or "")
    assert "sk_live" not in json.dumps(c.to_dict())
    # nor what reading its value raised (a Mapping of its own), 0.4.26

    class Lazy(collections.abc.Mapping):
        def __getitem__(self, key):
            raise ConnectionError("https://risk.globex.example/score?api_key=sk_live_GLOBEX123")

        def __iter__(self):
            return iter(["score"])

        def __len__(self):
            return 1

    c = space.function("fraud_score", lambda order_id: Lazy()).check("refund", order="O-2")
    assert c.verdict == "unknown" and "sk_live" not in json.dumps(c.to_dict()), c.results[0].error
    with pytest.raises(TypeError, match="callable"):
        space.function("fraud_score", 12)


def test_checks_run_on_several_threads_at_once(tmp_path, clock):
    # Rust lets go of Python's lock while it works: other threads run, and the app's function is
    # called (on the core's own thread) while a check waits for it
    space = Space.load(write(tmp_path, SHOP_WITH_A_MODEL)).function("fraud_score", lambda o: (time.sleep(0.05), 10)[1])
    results, errors = [], []

    def run(n):
        try:
            results.append(space.check("refund", order=f"O-{1 + n % 2}").verdict)
        except Exception as e:  # pragma: no cover - shown on failure
            errors.append(e)

    threads = [threading.Thread(target=run, args=(n,)) for n in range(8)]
    for t in threads:
        t.start()
    for t in threads:
        t.join(30)
    assert errors == [] and results == [Verdict.PASS] * 8


PRIVATE = {
    "ontology.yaml": "name: hr\nformat: 5\n",
    "types/shift.yaml": "entity: Shift\ndescription: Hours on one day.\nproperties:\n  shift_id: { type: string, key: true, description: Its number. }\n",
    "types/pay.yaml": "entity: Pay\nprivate: true\ndescription: What somebody earns.\nproperties:\n  pay_id: { type: string, key: true, description: Its number. }\n",
}


def test_private_definitions_are_left_out_unless_asked_for(tmp_path):
    space = Space.load(write(tmp_path, PRIVATE))
    assert not space.includes_private
    with pytest.raises(RefusedError):
        space.where_is("Pay")
    owner = space.include_private()
    assert owner.includes_private and owner.where_is("Pay").entity == "Pay"
    assert "What somebody earns." not in space.summary() and "What somebody earns." in owner.summary()


def test_a_warning_that_names_two_definitions_keeps_both_in_pair():
    # 0.4.26: the generated Diagnostic had no `pair` (W115 to W117), so to_dict() dropped it
    space = Space.from_files({
        "ontology.yaml": "name: p\nformat: 5\n",
        "types/sale.yaml": "entity: Sale\ndescription: A sale.\nproperties:\n  sale_id: { type: string, key: true, description: Its number. }\n",
        "types/customer.yaml": "entity: Customer\ndescription: A customer.\nproperties:\n  customer_id: { type: string, key: true, description: Its number. }\n",
        "glossary.yaml": "terms:\n  - term: promo\n    means: Sale\n    description: A promo sale.\n  - term: promo\n    means: Customer\n    description: A promo customer.\n",
    })
    (w117,) = [d for d in space.validate().warnings() if d.code == "W117"]
    assert w117.pair == ["term:promo=Customer", "term:promo=Sale"]
    assert w117.to_dict()["pair"] == w117.pair


def test_is_stale_and_refresh(shop):
    space = Space.load(shop)
    assert not space.is_stale() and space.refresh() is not None
    (shop / "glossary.yaml").write_text((shop / "glossary.yaml").read_text() + "\n# a note\n")
    assert space.is_stale()
    fresh = space.refresh()
    assert not fresh.is_stale() and space.is_stale()  # the old one keeps answering from what it read


def test_a_space_from_files_in_memory():
    space = Space.from_files({k: v for k, v in PRIVATE.items() if k != "types/pay.yaml"})
    assert space.validate().ok and space.where_is("Shift").entity == "Shift"
    with pytest.raises(NotFoundError):
        Space.from_files({"types/shift.yaml": PRIVATE["types/shift.yaml"]})


def test_tool_never_shows_private_definitions_because_an_argument_asked(tmp_path):
    space = Space.load(write(tmp_path, PRIVATE))
    for asked in (True, "true", 1):
        with pytest.raises(RefusedError, match="include_private"):
            space.tool("describe", name="Pay", include_private=asked)
        with pytest.raises(RefusedError, match="include_private"):
            space.tool("summary", {"include_private": asked})
    assert "What somebody earns." not in space.tool("summary", include_private=False)
    assert space.include_private().tool("describe", name="Pay")["name"] == "Pay"


def test_tool_answers_mcps_read_tools_and_refuses_the_ones_that_write():
    space = Space.load(SHOP)
    order = space.tool("describe", name="Order")
    assert order["name"] == "Order"
    assert space.tool("describe", {"name": "Order"}) == order
    for writes in ("propose_patch", "learn_file", "learn_run", "no_such_tool"):
        with pytest.raises(RefusedError, match="only reads"):
            space.tool(writes, ops=[])


def test_dir_and_repr():
    space = Space.load(SHOP)
    assert str(space.dir) == str(SHOP)
    assert "Space.load(" in repr(space) and "include_private" in repr(space.include_private())
    assert repr(Decider.person("Sam").app("desk")) == 'Decider.person("Sam").app("desk")'
    # `reason` is for a dismiss, which the package doesn't have yet: not offered, so never dropped
    assert not hasattr(Decider.person("Sam"), "reason")
