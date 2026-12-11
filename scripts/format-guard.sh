#!/bin/sh
# The format guard's second part (specs/2026-12-02-format-freeze.md, step 4b). `cargo test` checks
# that stability/format-N.txt equals what the code generates, which regenerating the file would
# beat. So each released format's list is compared with copies a commit can't rewrite:
#
#   - its first frozen copy (FROZEN below): a commit on main named here once, for good. Format 4's
#     is the commit main released 0.3.5 from, format 5's the commit main released 0.4.0 from. The
#     list must equal it, whatever the tags say, so a
#     release tag that is missing, deleted or moved can't let an edit through;
#   - the last release: the newest tag vX.Y.Z (no pre-release suffix) that is not on this commit,
#     so the run on a release's own tag compares it with the release before it. A list that
#     release has must still be here, and unchanged;
#   - a tag is trusted only when it names a commit on main: a tag moved off main, made on another
#     branch or pointing at a commit main never had fails the guard instead of becoming the
#     baseline, and so does a release tag on this commit when this commit is not on main;
#   - a list for a format that hasn't shipped yet (format-6.txt, until the release that ships it)
#     may change.
#
# Run by CI (ci.yml, job format-guard) and by release.yml's plan job, before anything publishes.
# Both check out the whole history (fetch-depth: 0): whether a commit is on main needs it.
set -eu

# Each frozen format's first copy, as "N:commit" pairs: format 4's from 0.3.5, format 5's from 0.4.0.
# tests/format_guard.rs pins this line: changing it means changing that test too.
FROZEN=${FORMAT_GUARD_FROZEN-"4:d52dbf4c24c6eaf737f077254886d35480395c05 5:f02fedcec0fca6bee1d8c0f5156e4cdee598d018"}
# The one line a frozen list may gain (#114). The maintainer decided that `app(…)`, a rule function
# the app running Lorefile gives, is a normal part of format 5 from 0.4.11, not a preview: STABILITY.md
# rule 1 names it as the one rule function a 0.4.x release adds. So stability/format-5.txt may differ
# from its first frozen copy, and from a release before 0.4.11, by this line alone, there once. Any
# other change to it, or to another list, still fails. tests/app_functions.rs pins this line.
ALLOWED_5='rule fn app                                  a function the app running Lorefile gives, by name (format 5, from 0.4.11)'

# The branch releases are made from, named in full: git reads a bare `origin/main` as a tag of that
# name first, and such a tag would stand in for main. FORMAT_GUARD_MAIN names another ref
# (tests/format_guard.rs).
main=${FORMAT_GUARD_MAIN:-refs/remotes/origin/main}

# --force: actions/checkout leaves a pushed tag as a plain tag on its commit, and fetching the
# annotated tag over it is refused without it ("would clobber existing tag"). Never --depth: on a
# full clone it would mark the tags' commits shallow. A shallow clone is made whole (--unshallow).
# FORMAT_GUARD_NO_FETCH=1 compares with the tags and main already here (tests/format_guard.rs).
if [ -n "${FORMAT_GUARD_NO_FETCH:-}" ]; then
  :
elif [ "$(git rev-parse --is-shallow-repository)" = true ]; then
  git fetch --quiet --force --unshallow origin 'refs/tags/v*:refs/tags/v*' '+refs/heads/main:refs/remotes/origin/main'
else
  git fetch --quiet --force origin 'refs/tags/v*:refs/tags/v*' '+refs/heads/main:refs/remotes/origin/main'
fi

failed=0
fail() {
  echo "::error${2:+ file=$2}::$1"
  failed=1
}

if ! git rev-parse --verify --quiet "$main^{commit}" >/dev/null; then
  echo "::error::There is no $main here, so no release tag can be checked against it. The guard needs the main branch and the whole history (actions/checkout with fetch-depth: 0)."
  exit 1
fi
# is commit $1 on main's history?
on_main() {
  git merge-base --is-ancestor "$1" "$main" 2>/dev/null
}
# is list $2 the one in commit $1 plus ALLOWED_5, there once? Only format-5.txt may be (#114)
adds_only_app() {
  [ "$2" = stability/format-5.txt ] && [ "$(grep -cxF "$ALLOWED_5" "$2")" = 1 ] &&
    [ "$(git show "$1:$2" | git hash-object --stdin)" = "$(grep -vxF "$ALLOWED_5" "$2" | git hash-object --stdin)" ]
}

here=$(git tag --points-at HEAD | grep -E '^v[0-9]+\.[0-9]+\.[0-9]+$' || true)
tag=$(git tag --list 'v*' --sort=-v:refname | grep -E '^v[0-9]+\.[0-9]+\.[0-9]+$' | grep -vxF "${here:-.}" | head -n 1 || true)
# shellcheck disable=SC2086 # several tags on one commit, on one line
echo "this commit: $(echo ${here:-no release tag}); the last release before it: ${tag:-none}"

# a release is tagged on main: this commit's own release tag, and the last release's
for t in $here; do
  if ! on_main HEAD; then
    fail "$t is on this commit, $(git rev-parse --short HEAD), which is not on main. A release is tagged on a commit main has: merge it first, then tag main's commit."
  fi
done
if [ -n "$tag" ]; then
  if ! sha=$(git rev-parse --verify --quiet "$tag^{commit}"); then
    fail "$tag names no commit that is here, so it can't be the baseline. Fetch the tags again, or put the tag back on the commit main released."
    tag=
  elif ! on_main "$sha"; then
    fail "$tag names $(git rev-parse --short "$sha"), which is not on main: a tag moved off main, or made on another branch, is not trusted as the last release. Put it back on the commit main released."
    tag=
  fi
fi

# every frozen list: the same as its first frozen copy, a commit on main
frozen=
for pair in $FROZEN; do
  n=${pair%%:*}
  commit=${pair#*:}
  f="stability/format-$n.txt"
  frozen="$frozen $f"
  if ! git rev-parse --verify --quiet "$commit^{commit}" >/dev/null || ! on_main "$commit"; then
    fail "The first frozen copy of $f is named as commit $commit, which is not on main. FROZEN in scripts/format-guard.sh names a commit main has, once." "$f"
  elif ! git cat-file -e "$commit:$f" 2>/dev/null; then
    fail "Commit $commit, named as the first frozen copy of $f, has no such file." "$f"
  elif [ ! -e "$f" ]; then
    fail "$f is frozen (its first copy is in $(git rev-parse --short "$commit")) and is gone. A frozen format's list is never removed." "$f"
  elif ! git diff --quiet "$commit" -- "$f" && adds_only_app "$commit" "$f"; then
    echo "$f is as first frozen, in $(git rev-parse --short "$commit"), plus the one line #114 allows (rule fn app)"
  elif ! git diff --quiet "$commit" -- "$f"; then
    fail "$f differs from its first frozen copy, in $(git rev-parse --short "$commit"). A frozen format's list is never edited." "$f"
    git diff "$commit" -- "$f"
  else
    echo "$f is as first frozen, in $(git rev-parse --short "$commit")"
  fi
done

# every list the last release has: still here, and the same
if [ -n "$tag" ]; then
  for f in $(git ls-tree --name-only "$tag" stability/ | grep -E '^stability/format-[0-9]+\.txt$' || true); do
    if [ ! -e "$f" ]; then
      fail "$f was released in $tag and is gone. A released format's list is never removed." "$f"
    elif ! git diff --quiet "$tag" -- "$f" && adds_only_app "$tag" "$f"; then
      echo "$f is as released in $tag, plus the one line #114 allows (rule fn app)"
    elif ! git diff --quiet "$tag" -- "$f"; then
      fail "$f differs from the one released in $tag. A released format's list is never edited." "$f"
      git diff "$tag" -- "$f"
    fi
  done
fi
# a list neither frozen nor released yet may change until it ships
for f in stability/format-*.txt; do
  [ -e "$f" ] || continue
  case " $frozen " in *" $f "*) continue ;; esac
  if [ -z "$tag" ] || ! git cat-file -e "$tag:$f" 2>/dev/null; then
    echo "$f is not in ${tag:-a release} yet: it may change until it ships"
  fi
done
exit $failed
