#!/usr/bin/env python3
"""Install the Node package from its tarballs into a fresh folder and use it as a person would (#64):
`npx lorefile` (the program from the native file, nothing downloaded), a check from Node with
`require("lorefile")` and with `import`, and MCP over stdio. release.yml runs it on each platform's own
runner; RELEASING.md runs it on a dry run's tarballs.

    python3 scripts/smoke-npm.py lorefile-0.4.26.tgz lorefile-darwin-arm64-0.4.26.tgz [--release]

Give the `lorefile` tarball and this computer's platform tarball, as `npm pack` names them. `--release`:
also the release's own promises, a native file built with the program's default features (DuckDB,
the built-in git) whose package carries THIRD-PARTY-LICENSES.txt. Run from the repository's root: it
reads examples/. npm may ask the registry about the other four platform packages; npm skips them, as
it does on any computer.
"""

import json
import os
import pathlib
import shutil
import subprocess
import sys
import tempfile

from smoke_rows import rows_are_read

ROOT = pathlib.Path(__file__).resolve().parent.parent
CHECK = """
const lorefile = require("lorefile");
(async () => {
  const card = { payment_method_id: "PM-88213", customer_id: "CUS-0107", status: "active" };
  const space = await lorefile.Space.load(%s);
  const c = await space.check("refund_order", { order: "ORD-1007", rma: "RET-501", payment_method: card, customer: "CUS-0103" });
  console.log(JSON.stringify({ verdict: c.verdict, failed: c.results.filter((r) => !r.passed).map((r) => r.id), version: lorefile.VERSION, features: lorefile.FEATURES }));
})().catch((e) => { console.error(e); process.exit(1); });
""" % json.dumps(str(ROOT / "examples" / "ecommerce"))
IMPORT = "import { Space, VERSION } from 'lorefile'; const s = await Space.load(%s); console.log(VERSION, (await s.validate()).ok);" % json.dumps(str(ROOT / "examples" / "supply-chain"))


def tool(name):
    found = shutil.which(name)
    if not found:
        sys.exit(f"{name} is not on the PATH")
    return found


def run(cmd, cwd, **kw):
    print("$", " ".join(str(c) for c in cmd), flush=True)
    # UTF-8 on every runner: Windows would read the program's output as cp1252
    out = subprocess.run([str(c) for c in cmd], capture_output=True, text=True, encoding="utf-8", cwd=cwd, **kw)
    if out.returncode != 0:
        sys.exit(f"failed ({out.returncode}):\n{out.stdout}\n{out.stderr}")
    print(out.stdout.strip())
    return out


def main():
    args = [pathlib.Path(a).resolve() for a in sys.argv[1:] if not a.startswith("--")]
    release = "--release" in sys.argv[1:]
    if len(args) != 2:
        sys.exit(__doc__)
    main_tgz, native_tgz = args
    npm, npx, node = tool("npm"), tool("npx"), tool("node")
    with tempfile.TemporaryDirectory() as tmp:
        app = pathlib.Path(tmp) / "app"
        app.mkdir()
        (app / "package.json").write_text('{ "name": "smoke", "private": true }\n')
        # --ignore-scripts: npm asks the registry about the other four platform packages, and nothing
        # it finds there may run here (no Lorefile package has a script)
        run([npm, "install", "--ignore-scripts", "--no-audit", "--no-fund", "--loglevel=error", main_tgz, native_tgz], app)
        version = json.loads((app / "node_modules" / "lorefile" / "package.json").read_text())["version"]
        # the command npm put in node_modules/.bin, as `npx lorefile` runs it: the program in the
        # native file, with no download (an address that answers nothing would fail one)
        env = dict(os.environ, LOREFILE_DOWNLOAD_URL="http://127.0.0.1:9/nothing-is-downloaded")
        said = run([npx, "--no", "--", "lorefile", "--version"], app, env=env).stdout
        crate = version.split("-")[0]
        assert said.startswith(f"lorefile {crate} "), said
        run([npx, "--no", "--", "lorefile", "validate", "--no-examples", "--dir", ROOT / "examples" / "supply-chain"], app, env=env)
        # a check from Node, on the pins' clock
        got = json.loads(run([node, "-e", CHECK], app, env=dict(os.environ, LOREFILE_NOW="2026-12-02T12:00:00Z")).stdout.splitlines()[-1])
        assert got["verdict"] == "fail" and got["failed"] == ["RT-005"] and got["version"] == crate, got
        # and from an ES module
        out = run([node, "--input-type=module", "-e", IMPORT], app).stdout.split()
        assert out == [crate, "true"], out
        # MCP over stdio: it starts, answers, and stops when its client hangs up
        hello = json.dumps({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "smoke", "version": "1"}}})
        mcp = subprocess.run([npx, "--no", "--", "lorefile", "mcp", "--no-examples", "--dir", str(ROOT / "examples" / "ecommerce")], input=hello + "\n", capture_output=True, text=True, encoding="utf-8", cwd=app, env=env, timeout=120)
        assert mcp.returncode == 0 and json.loads(mcp.stdout.splitlines()[0])["result"]["serverInfo"], mcp.stdout + mcp.stderr
        print("mcp: answered initialize")
        if release:
            assert {"duckdb", "git-builtin"} <= set(got["features"]), got["features"]
            rows_are_read([npx, "--no", "--", "lorefile"], cwd=app, env=env)
            platforms = list((app / "node_modules" / "@lorefile").iterdir())
            assert len(platforms) == 1, platforms
            text = (platforms[0] / "THIRD-PARTY-LICENSES.txt").read_text(encoding="utf-8")
            assert "napi" in text and "duckdb" in text.lower(), "THIRD-PARTY-LICENSES.txt lacks napi or DuckDB"
            print(f"{platforms[0].name}: THIRD-PARTY-LICENSES.txt, {len(text.splitlines())} lines")
    print(f"{main_tgz.name} and {native_tgz.name}: installed and used")


if __name__ == "__main__":
    main()
