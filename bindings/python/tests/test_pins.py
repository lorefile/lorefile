"""Every pinned verdict in tests/fixtures/verdicts/ (STABILITY.md, rule 2), checked through the Python
package on the pin's own clock, as tests/library_pins.rs checks it through the Rust library: one list
both read. The verdict and the rules it ran, failed, could not work out, skipped and found waived equal
the pin; and the whole answer, `to_dict()`, equals `lorefile check --json` from the program the same
package carries."""

import json
import os
import subprocess

import lorefile
import pytest
import yaml
from conftest import REPO, program

PINS = sorted((REPO / "tests" / "fixtures" / "verdicts").glob("*.yaml"))


def value(v: str):
    """`name=value` as the command line reads it: JSON when it starts with `{` or `[`, else text."""
    v = v.strip()
    return json.loads(v) if v.startswith(("{", "[")) else v


def ask(items):
    """A pin's command-line inputs as the package's keywords: `--kind a=B`, `--metric m=7`, `--caller=x`."""
    inputs, kinds, metrics, caller = {}, {}, {}, None
    it = iter(items)
    for arg in it:
        if arg.startswith("--caller="):
            caller = arg[len("--caller="):]
            continue
        flag = arg if arg in ("--kind", "--metric", "--caller") else None
        pair = next(it) if flag else arg
        if flag == "--caller":
            caller = pair
            continue
        k, v = pair.split("=", 1)
        if flag == "--kind":
            kinds[k.strip()] = v.strip()
        elif flag == "--metric":
            metrics[k.strip()] = value(v)
        else:
            inputs[k.strip()] = value(v)
    return inputs, {"caller": caller, "kinds": kinds or None, "metrics": metrics or None}


def summary(check):
    ids = lambda keep: sorted({r.id for r in check.results if keep(r)})
    return {
        "verdict": check.verdict.value,
        "ran": ids(lambda r: True),
        "failed": ids(lambda r: not r.passed and r.error is None),
        "unknown": ids(lambda r: r.error is not None),
        "skipped": sorted({s.id for s in check.skipped}),
        "waived": ids(lambda r: r.waived is not None),
    }


def only_more_unknown(got, want):
    """Built without DuckDB, a rule that needs it answers unknown, and only that (tests/library_pins.rs)."""
    gu, wu, gf, wf = set(got["unknown"]), set(want["unknown"]), set(got["failed"]), set(want["failed"])
    return (
        all(got[k] == want[k] for k in ("ran", "skipped", "waived"))
        and wu <= gu
        and gf <= wf
        and (wf - gf) <= gu
        and got["verdict"] in (want["verdict"], "unknown")
    )


def cases():
    for path in PINS:
        pinned = yaml.safe_load(path.read_text())
        for p in pinned["checks"]:
            yield pytest.param(pinned, p, id=p["pin"])


@pytest.mark.parametrize("pinned,pin", list(cases()))
def test_every_pinned_verdict_holds_through_the_python_package(pinned, pin, monkeypatch):
    monkeypatch.setenv("LOREFILE_NOW", pinned["now"])
    space = lorefile.Space.load(REPO / pinned["space"])
    inputs, more = ask([str(i) for i in pin["inputs"]])
    check = space.check(pin["action"], inputs, **more)
    got = summary(check)
    want = {k: sorted(pin.get(k) or []) for k in ("ran", "failed", "unknown", "skipped", "waived")}
    want["verdict"] = pin["verdict"]
    if got != want:
        needs_duckdb = "duckdb" not in lorefile.FEATURES and only_more_unknown(got, want) and all(
            r.error is None or "without DuckDB" in r.error or "without the `duckdb` feature" in r.error
            for r in check.results
            if r.id not in want["unknown"]
        )
        assert needs_duckdb, f"{pin['pin']}: pinned {want}, the package answers {got}"
    # the whole answer, every field, is the program's `--json` (the program in this same package),
    # compared as JSON text: in Python True == 1 == 1.0, in JSON they differ
    out = subprocess.run(
        program("check", pin["action"], *[str(i) for i in pin["inputs"]], "--json", "--no-examples", "--dir", str(REPO / pinned["space"])),
        capture_output=True,
        text=True,
        encoding="utf-8",
        env=dict(os.environ, LOREFILE_NOW=pinned["now"]),
    )
    assert out.stdout.strip(), f"{pin['pin']}: the program printed nothing: {out.stderr}"
    assert strict(check.to_dict()) == strict(json.loads(out.stdout)), f"{pin['pin']}: {out.stderr}"
    # an input the command line reads as `true`/`false` gives the same answer given as a Python bool
    if any(isinstance(v, str) and v in ("true", "false") for v in inputs.values()):
        native = {k: (v == "true") if v in ("true", "false") else v for k, v in inputs.items()}
        assert summary(space.check(pin["action"], native, **more)) == got, f"{pin['pin']}: True/False read differently from true/false"


def strict(answer) -> str:
    return json.dumps(answer, sort_keys=True)


def test_the_pins_are_all_there():
    assert sum(1 for _ in cases()) > 90
