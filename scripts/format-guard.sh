#!/bin/sh
# The format guard's second part (specs/2026-12-02-format-freeze.md, step 4b). `cargo test` checks
# that stability/format-N.txt equals what the code generates, which regenerating the file would
# beat. So each released format's list is compared with the last release's copy:
#
#   - the last release is the newest tag vX.Y.Z (no pre-release suffix) that is not on this commit,
#     so the run on a release's own tag compares it with the release before it;
#   - a list that release has must still be here, and unchanged;
#   - a list for a format that hasn't shipped yet (format-5.txt while 0.4.0 is built) may change.
#
# Run by CI (ci.yml, job format-guard) and by release.yml's plan job, before anything publishes.
set -eu

# --force: actions/checkout leaves a pushed tag as a plain tag on its commit, and fetching the
# annotated tag over it is refused without it ("would clobber existing tag"). --depth=1 only where
# the clone is shallow already (CI's): on a full clone it would make the tags' commits shallow.
# FORMAT_GUARD_NO_FETCH=1 compares with the tags already here (tests/format_guard.rs runs it so).
if [ -n "${FORMAT_GUARD_NO_FETCH:-}" ]; then
  :
elif [ "$(git rev-parse --is-shallow-repository)" = true ]; then
  git fetch --quiet --force --depth=1 origin 'refs/tags/v*:refs/tags/v*'
else
  git fetch --quiet --force origin 'refs/tags/v*:refs/tags/v*'
fi

here=$(git tag --points-at HEAD | grep -E '^v[0-9]+\.[0-9]+\.[0-9]+$' || true)
tag=$(git tag --list 'v*' --sort=-v:refname | grep -E '^v[0-9]+\.[0-9]+\.[0-9]+$' | grep -vxF "${here:-.}" | head -n 1 || true)
echo "this commit: ${here:-no release tag}; the last release before it: ${tag:-none}"
if [ -z "$tag" ]; then
  exit 0
fi

failed=0
# every list the release has: still here, and the same
for f in $(git ls-tree --name-only "$tag" stability/ | grep -E '^stability/format-[0-9]+\.txt$' || true); do
  if [ ! -e "$f" ]; then
    echo "::error file=$f::$f was released in $tag and is gone. A released format's list is never removed."
    failed=1
  elif ! git diff --quiet "$tag" -- "$f"; then
    echo "::error file=$f::$f differs from the one released in $tag. A released format's list is never edited."
    git diff "$tag" -- "$f"
    failed=1
  fi
done
# a list the release hasn't got yet may change until it ships
for f in stability/format-*.txt; do
  [ -e "$f" ] || continue
  if ! git cat-file -e "$tag:$f" 2>/dev/null; then
    echo "$f is not in $tag yet: it may change until it ships"
  fi
done
exit $failed
