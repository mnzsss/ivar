#!/bin/sh
# scripts/check-pr.test.sh — offline harness for check-pr.sh.
#
# Usage: sh scripts/check-pr.test.sh

set -eu

CHECK="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)/check-pr.sh"
PASS=0
FAIL=0

# expect LABEL WANT(0|1) TITLE HEAD FILES
expect() {
    if printf '%s\n' "$5" | sh "$CHECK" "$3" "$4" 2>/dev/null; then got=0; else got=1; fi
    if [ "$got" = "$2" ]; then PASS=$((PASS + 1)); echo "ok   $1"; else FAIL=$((FAIL + 1)); echo "FAIL $1"; fi
}

expect 'plain fix'               0 'fix: count provider sessions' 'topic' 'src/lib.rs'
expect 'scoped breaking feat'    0 'feat(plan)!: bind approval' 'topic' 'src/lib.rs'
expect 'capital after scope'     0 'fix(sync): Ignore Codex dirs' 'topic' 'README.md'
expect 'no type'                 1 'Add Codex as a session provider' 'topic' 'src/lib.rs'
expect 'unknown type'            1 'deliver: a relative --body path' 'topic' 'src/lib.rs'
expect 'missing space'           1 'fix:broken' 'topic' 'src/lib.rs'
expect 'changelog by hand'       1 'docs: tidy changelog' 'topic' 'CHANGELOG.md'
expect 'changelog by release'    0 'chore: release v0.23.0' 'release-plz-2026-12-04T10-00-00Z' 'CHANGELOG.md
Cargo.toml'
expect 'nested changelog is fine' 0 'docs: x' 'topic' 'docs/CHANGELOG.md'

echo "$PASS passed, $FAIL failed"
[ "$FAIL" -eq 0 ]
