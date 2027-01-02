#!/usr/bin/env python3
"""Install a built `lorefile` wheel into a fresh virtual environment and use it as a person would
(#65): the `lorefile` command on the PATH, `python -m lorefile`, a check from Python, and MCP over
stdio. release.yml runs it on each wheel's own runner; RELEASING.md runs it on a dry run's wheel.

    python3 scripts/smoke-wheel.py dist/lorefile-0.4.25-cp310-abi3-macosx_11_0_arm64.whl [--release]

`--release`: also the release's own promises, a wheel built with the program's default features
(DuckDB, the built-in git) that carries THIRD-PARTY-LICENSES.txt. Run from the repository's root: it
reads examples/. Installs nothing from the network: the wheel has no dependency.
"""

import json
import os
import pathlib
import re
import subprocess
import sys
import tempfile
import venv

from smoke_rows import rows_are_read

ROOT = pathlib.Path(__file__).resolve().parent.parent
CHECK = """
import json, lorefile
card = {"payment_method_id": "PM-88213", "customer_id": "CUS-0107", "status": "active"}
c = lorefile.Space.load("examples/ecommerce").check("refund_order", order="ORD-1007", rma="RET-501", payment_method=card, customer="CUS-0103")
print(json.dumps({"verdict": c.verdict.value, "failed": [r.id for r in c.results if not r.passed], "version": lorefile.__version__, "features": lorefile.FEATURES}))
"""
LICENCES = """
import importlib.resources
text = importlib.resources.files("lorefile").joinpath("THIRD-PARTY-LICENSES.txt").read_text(encoding="utf-8")
assert "pyo3" in text and "duckdb" in text.lower(), "THIRD-PARTY-LICENSES.txt lacks pyo3 or DuckDB"
print(len(text.splitlines()), "lines")
"""


def run(cmd, **kw):
    print("$", " ".join(str(c) for c in cmd), flush=True)
    # UTF-8 on every runner: Windows would read the program's output as cp1252
    out = subprocess.run(cmd, capture_output=True, text=True, encoding="utf-8", cwd=ROOT, **kw)
    if out.returncode != 0:
        sys.exit(f"failed ({out.returncode}):\n{out.stdout}\n{out.stderr}")
    print(out.stdout.strip())
    return out.stdout


def main():
    args = [a for a in sys.argv[1:] if not a.startswith("--")]
    release = "--release" in sys.argv[1:]
    if len(args) != 1:
        sys.exit(__doc__)
    wheel = pathlib.Path(args[0]).resolve()
    version = re.match(r"lorefile-([^-]+)-", wheel.name).group(1)
    with tempfile.TemporaryDirectory() as tmp:
        env_dir = pathlib.Path(tmp) / "venv"
        venv.create(env_dir, with_pip=True)
        bin_dir = env_dir / ("Scripts" if os.name == "nt" else "bin")
        python = bin_dir / ("python.exe" if os.name == "nt" else "python")
        run([python, "-m", "pip", "install", "--no-index", "--quiet", str(wheel)])
        # the command pip put on the PATH, and `python -m lorefile`
        said = run([bin_dir / ("lorefile.exe" if os.name == "nt" else "lorefile"), "--version"])
        assert said.startswith(f"lorefile {version} "), said
        run([python, "-m", "lorefile", "validate", "--no-examples", "--dir", "examples/supply-chain"])
        # a check from Python, on the pins' clock
        got = json.loads(run([python, "-c", CHECK], env=dict(os.environ, LOREFILE_NOW="2026-12-02T12:00:00Z")).splitlines()[-1])
        assert got["verdict"] == "fail" and got["failed"] == ["RT-005"] and got["version"] == version, got
        # MCP over stdio: it starts, answers, and stops when its client hangs up
        hello = json.dumps({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "smoke", "version": "1"}}})
        mcp = subprocess.run([python, "-m", "lorefile", "mcp", "--no-examples", "--dir", "examples/ecommerce"], input=hello + "\n", capture_output=True, text=True, encoding="utf-8", cwd=ROOT, timeout=60)
        assert mcp.returncode == 0 and json.loads(mcp.stdout.splitlines()[0])["result"]["serverInfo"], mcp.stdout + mcp.stderr
        print("mcp: answered initialize")
        if release:
            assert {"duckdb", "git-builtin"} <= set(got["features"]), got["features"]
            rows_are_read([python, "-m", "lorefile"])
            run([python, "-c", LICENCES])
    print(f"{wheel.name}: installed and used")


if __name__ == "__main__":
    main()
