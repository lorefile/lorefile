#!/usr/bin/env python3
"""Which test files one part of the CI test job runs (ci.yml, `test (<toolchain>, <part>/4)`).

    python3 .github/test-parts.py 2 4     # `--test rdf --test scale ...`: part 2's files, for `cargo test`
    python3 .github/test-parts.py --check 4

The test files are the `test` targets `cargo metadata` lists, so a new file in tests/ is in a part as soon as
it is there. The slow ones are pinned below, by what they took on CI (run 48821112075, PR #120); every
other one goes, in name order, to part 1, 2, 3, 4, 1, 2, ... Part 1 also runs the library's, the program's
and the doc tests (ci.yml), so it gets no slow file. `--check` fails when a pinned name is no test file any
more, or a test file is in no part or in two.
"""
import json
import subprocess
import sys

# file -> part. The seconds are the slower of the two toolchains; the comment says what else the part runs.
PINNED = {
    # part 2 also builds and tests the library alone
    "rdf": 2,            # 155 s
    "scale": 2,          # 76 s
    # part 3 also builds and tests the library with `serve`
    "bucket": 3,         # 86 s
    "bucket_starts": 3,  # 55 s
    "bucket_team": 3,    # 49 s
    "review_unseen": 3,  # 74 s
    # part 4 also runs clippy on stable
    "private": 4,        # 72 s
    "ossie": 4,          # 56 s
    "store": 4,          # 47 s
}


def test_targets():
    out = subprocess.run(["cargo", "metadata", "--locked", "--no-deps", "--format-version", "1"], check=True, capture_output=True, text=True).stdout
    names = set()
    for package in json.loads(out)["packages"]:
        for target in package["targets"]:
            if "test" in target["kind"]:
                names.add(target["name"])
    return sorted(names)


def parts(names, count):
    out = {p: [] for p in range(1, count + 1)}
    rest = [n for n in names if n not in PINNED]
    for i, name in enumerate(rest):
        out[i % count + 1].append(name)
    for name, part in PINNED.items():
        if name in names:
            out[part].append(name)
    return {p: sorted(v) for p, v in out.items()}


def main(argv):
    if len(argv) == 3 and argv[1] == "--check":
        count = int(argv[2])
        names = test_targets()
        wrong = []
        gone = sorted(n for n in PINNED if n not in names)
        if gone:
            wrong.append("pinned in .github/test-parts.py, and no test file any more: " + ", ".join(gone))
        if any(not 1 <= p <= count for p in PINNED.values()):
            wrong.append("a file is pinned to a part that isn't there")
        split = parts(names, count)
        seen = [n for p in split.values() for n in p]
        missing = sorted(set(names) - set(seen))
        twice = sorted({n for n in seen if seen.count(n) > 1})
        if missing:
            wrong.append("in no part: " + ", ".join(missing))
        if twice:
            wrong.append("in two parts: " + ", ".join(twice))
        if any(not v for v in split.values()):
            wrong.append("a part has no test file, so `cargo test` would run them all there")
        for p, v in split.items():
            print(f"part {p}/{count}: {len(v)} test files: {' '.join(v)}")
        if wrong:
            for w in wrong:
                print(f"::error::{w}")
            return 1
        print(f"every one of the {len(names)} test files is in exactly one part")
        return 0
    if len(argv) == 3:
        part, count = int(argv[1]), int(argv[2])
        chosen = parts(test_targets(), count)[part]
        if not chosen:
            print(f"part {part}/{count} has no test file", file=sys.stderr)
            return 1
        print(" ".join(f"--test {n}" for n in chosen))
        return 0
    print(__doc__, file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv))
