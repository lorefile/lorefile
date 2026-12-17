#!/usr/bin/env python3
"""Set one version on every npm package Lorefile publishes (#64): `lorefile` (npm/package.json), the
versions of its optional dependencies, and the five platform packages (npm/platforms/*/package.json),
which must all be the same for npm to install the native file that goes with the package.

    python3 scripts/npm-stamp.py 0.4.26              # write it into all six package.json files
    python3 scripts/npm-stamp.py --check 0.4.26      # fail unless all six say it

release.yml stamps the version it publishes (a dry run's is 0.4.26-dev.<commit>); RELEASING.md stamps
a release's; npm/test/package.test.js checks they agree with Cargo.toml.
"""

import json
import pathlib
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
MAIN = ROOT / "npm" / "package.json"
PLATFORMS = sorted((ROOT / "npm" / "platforms").glob("*/package.json"))


def read(p):
    return json.loads(p.read_text(encoding="utf-8"))


def write(p, pkg):
    p.write_text(json.dumps(pkg, indent=2) + "\n", encoding="utf-8")


def main():
    args = [a for a in sys.argv[1:] if not a.startswith("--")]
    check = "--check" in sys.argv[1:]
    if len(args) != 1:
        sys.exit(__doc__)
    version = args[0]
    main_pkg = read(MAIN)
    names = {read(p)["name"] for p in PLATFORMS}
    if set(main_pkg.get("optionalDependencies", {})) != names or len(names) != 5:
        sys.exit(f"npm/package.json's optionalDependencies {sorted(main_pkg.get('optionalDependencies', {}))} are not the five platform packages {sorted(names)}")
    wrong = []
    if main_pkg["version"] != version:
        wrong.append(f"npm/package.json is {main_pkg['version']}")
    for name, v in main_pkg["optionalDependencies"].items():
        if v != version:
            wrong.append(f"npm/package.json wants {name}@{v}")
    for p in PLATFORMS:
        pkg = read(p)
        if pkg["version"] != version:
            wrong.append(f"{p.relative_to(ROOT)} is {pkg['version']}")
    if check:
        if wrong:
            sys.exit(f"not every npm package is {version}: " + "; ".join(wrong) + f". Run python3 scripts/npm-stamp.py {version}")
        print(f"all six npm packages are {version}")
        return
    main_pkg["version"] = version
    main_pkg["optionalDependencies"] = {name: version for name in main_pkg["optionalDependencies"]}
    write(MAIN, main_pkg)
    for p in PLATFORMS:
        pkg = read(p)
        pkg["version"] = version
        write(p, pkg)
    print(f"stamped {version} on npm/package.json and {len(PLATFORMS)} platform packages")


if __name__ == "__main__":
    main()
