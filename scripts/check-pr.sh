#!/bin/sh
# scripts/check-pr.sh — the pull request rules release-plz depends on.
#
# The PR title becomes the squash commit, and release-plz reads that commit to
# choose the version bump and the CHANGELOG section, so it must be a
# Conventional Commit. CHANGELOG.md itself is written only by release-plz, on
# its own `release-plz-*` branch.
#
# Usage: printf '%s\n' <changed files> | sh scripts/check-pr.sh <title> <head branch>

set -eu

title=$1
head=$2
status=0

types='feat|fix|perf|docs|ci|test|chore|style|refactor|build'
if ! printf '%s\n' "$title" | grep -qE "^($types)(\([a-z0-9._/-]+\))?!?: [^ ]"; then
    echo "PR title is not a Conventional Commit: '$title'" >&2
    echo "  use <type>(<scope>)?: <summary> with type one of ${types}; add ! for a breaking change." >&2
    status=1
fi

case $head in
release-plz-*) ;;
*)
    if grep -qx 'CHANGELOG.md'; then
        echo "CHANGELOG.md changed outside a release-plz branch." >&2
        echo "  release-plz writes it from the commit messages; drop the edit and fix the PR title instead." >&2
        status=1
    fi
    ;;
esac

exit "$status"
