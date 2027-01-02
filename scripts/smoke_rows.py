#!/usr/bin/env python3
"""Does a built `lorefile` read rows from csv files on this computer? A tiny space with one entity on a file by
name and one on a pattern, and `query` asked to count each (0.4.39). A path is written in another way on every
system, and Windows' own (`\\\\?\\C:\\…`) has a letter in it that DuckDB takes for a pattern, so the release asks
this of every build on its own runner.

    python3 scripts/smoke_rows.py target/debug/lorefile

release.yml runs it on each program it builds; smoke-wheel.py and smoke-npm.py run it on what they installed. The
program must be built with DuckDB, as the default features have it.
"""

import json
import pathlib
import subprocess
import sys
import tempfile

ENTITY = """entity: {name}
description: {words}
properties:
  id: {{ type: string, key: true, description: The id. }}
source: {{ connection: files, table: "{table}", key: id }}
"""
FILES = {
    "ontology.yaml": "name: smoke\nformat: 5\nversion: 0.1.0\n",
    "sources/files.yaml": "connection: files\nkind: csv\npath: data\ndescription: A few rows.\n",
    "types/one.yaml": ENTITY.format(name="One", words="A file by its name.", table="one"),
    "types/day.yaml": ENTITY.format(name="Day", words="Files by a pattern.", table="2026/day_*.csv"),
    # a name with the signs of a pattern in it is still a name
    "types/odd.yaml": ENTITY.format(name="Odd", words="A name with brackets.", table="odd [1].csv"),
    "data/one.csv": "id\nA-1\nA-2\n",
    "data/odd [1].csv": "id\nC-1\n",
    "data/2026/day_1.csv": "id\nB-1\n",
    "data/2026/day_2.csv": "id\nB-2\nB-3\n",
}


def rows_are_read(program, **kw):
    """`program`: how the program is started, as a list. Exits with what was said when a count is another."""
    with tempfile.TemporaryDirectory() as tmp:
        space = pathlib.Path(tmp) / "smoke"
        for name, text in FILES.items():
            at = space / name
            at.parent.mkdir(parents=True, exist_ok=True)
            at.write_text(text, encoding="utf-8")
        # asked over MCP: the statement goes in by stdin, so no shell between here and the program reads its `*`
        counts = {"One": 2, "Day": 3, "Odd": 1}
        asked = [{"jsonrpc": "2.0", "id": n, "method": "tools/call", "params": {"name": "query", "arguments": {"sql": f"select count(*) as n from {entity}"}}} for n, entity in enumerate(counts)]
        # UTF-8 on every runner: Windows would read the program's output as cp1252
        cmd = [str(c) for c in program] + ["mcp", "--no-examples", "--dir", str(space)]
        out = subprocess.run(cmd, input="".join(json.dumps(a) + "\n" for a in asked), capture_output=True, text=True, encoding="utf-8", timeout=120, **kw)
        said = [json.loads(line)["result"]["content"][0]["text"] for line in out.stdout.splitlines()]
        if out.returncode != 0 or len(said) != len(counts):
            sys.exit(f"query did not answer ({out.returncode}):\n{out.stdout}\n{out.stderr}")
        for (entity, rows), text in zip(counts.items(), said):
            if not text.startswith("{") or json.loads(text)["rows"] != [{"n": rows}]:
                sys.exit(f"{entity}: not its {rows} rows:\n{text}")
    print("query: rows by name and by pattern")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    rows_are_read([str(pathlib.Path(sys.argv[1]).resolve())])
