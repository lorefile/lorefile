#!/usr/bin/env python3
"""Write THIRD-PARTY-LICENSES.txt: the licences of the crates compiled into a Lorefile download, and
DuckDB's, libgit2's and OpenSSL's, which those crates compile in. release.yml's plan job runs it once
for the binaries (the crate's own `cargo metadata`), once for the Python wheels (bindings/python's,
which add PyO3 and pythonize) and once for the Node package's native files (bindings/node's, which add
napi-rs).

    python3 scripts/third-party-licenses.py <cargo metadata JSON> <file to write> [--python | --node]

Lorefile's own crates (path packages: the crate, and the Python and Node adapters) are not
third-party and are left out.
"""

import hashlib, json, pathlib, sys

args = [a for a in sys.argv[1:] if not a.startswith("--")]
python = "--python" in sys.argv[1:]
for_node = "--node" in sys.argv[1:]
if len(args) != 2:
    sys.exit(__doc__)

meta = json.load(open(args[0]))
root = meta["resolve"]["root"]
used = {node["id"] for node in meta["resolve"]["nodes"]} - {root}
# a path package is one of Lorefile's own (the crate, the Python and Node adapters), not third-party
crates = sorted((p for p in meta["packages"] if p["id"] in used and p.get("source") is not None), key=lambda p: (p["name"], p["version"]))
out = [
    "Third-party software in the Lorefile Python package" if python else "Third-party software in the Lorefile Node package" if for_node else "Third-party software in the Lorefile binaries",
    "",
    "Lorefile itself is Apache-2.0: see LICENSE and NOTICE. It is built from the Rust",
    "crates below (a few are build-time tools that do not end up in the binary); each",
    "licence text is copied from the crate's own source package.",
    "A text that repeats one already shown is named instead of copied again.",
    "",
    "The binaries also contain DuckDB, compiled from source by the libduckdb-sys",
    "crate. https://github.com/duckdb/duckdb",
    "",
    "MIT License. Copyright Stichting DuckDB Foundation.",
    "",
    "Permission is hereby granted, free of charge, to any person obtaining a copy of",
    "this software and associated documentation files (the \"Software\"), to deal in",
    "the Software without restriction, including without limitation the rights to",
    "use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of",
    "the Software, and to permit persons to whom the Software is furnished to do so,",
    "subject to the following conditions:",
    "",
    "The above copyright notice and this permission notice shall be included in all",
    "copies or substantial portions of the Software.",
    "",
    "THE SOFTWARE IS PROVIDED \"AS IS\", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR",
    "IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS",
    "FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR",
    "COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER",
    "IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN",
    "CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.",
    "",
    "The binaries also contain libgit2 (the built-in git), compiled from source by",
    "the libgit2-sys crate, under the GNU GPL version 2 with a linking exception that",
    "allows linking it into any program; its COPYING, under libgit2-sys below, also",
    "covers the code libgit2 bundles. https://github.com/libgit2/libgit2",
    "On macOS and Linux it contains OpenSSL too, compiled from source by the",
    "openssl-src crate, under the Apache License 2.0; its LICENSE.txt is under",
    "openssl-src below. https://www.openssl.org",
    "",
]
# Crates that compile C code in, with that code's licence one folder down: copied too.
bundled = {"libgit2-sys": ["libgit2/COPYING"], "openssl-src": ["openssl/LICENSE.txt"]}
seen = {}
for p in crates:
    out += ["=" * 78, f"{p['name']} {p['version']}: {p.get('license') or 'licence not declared, see its files'}"]
    if p.get("repository"):
        out.append(p["repository"])
    folder = pathlib.Path(p["manifest_path"]).parent
    files = [f for f in sorted(folder.iterdir()) if f.is_file() and f.name.upper().startswith(("LICENSE", "LICENCE", "COPYING", "NOTICE", "UNLICENSE"))]
    for rel in bundled.get(p["name"], []):
        if not (folder / rel).is_file():
            sys.exit(f"{p['name']} {p['version']} has no {rel}: the archives would lack its bundled code's licence")
        files.append(folder / rel)
    for f in files:
        text = f.read_text(encoding="utf-8", errors="replace").strip()
        key = hashlib.sha256(text.encode()).hexdigest()
        if key in seen:
            out += ["", f"{f.name}: the same text as {seen[key]}."]
        else:
            seen[key] = f"{f.name} of {p['name']} {p['version']}"
            out += ["", f"--- {f.name}", text]
    out.append("")
if for_node:
    # what the Node package holds is a native file per computer, not a binary
    out = [line.replace("The binaries also contain", "The native files also contain") for line in out]
pathlib.Path(args[1]).write_text("\n".join(out) + "\n", encoding="utf-8")
print(f"{len(crates)} crates listed")
