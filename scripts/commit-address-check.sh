#!/usr/bin/env bash
# Reads "<commit> <author address> <committer address>" lines and names the
# commits whose address is not a no-reply one. An address in a pushed commit
# is public for good, so the pre-push hook and CI both ask here. The address
# itself is never printed.
set -euo pipefail

private=$(awk '
    function ok(a) { return a ~ /@users\.noreply\.github\.com$/ || a == "noreply@github.com" || a == "noreply@anthropic.com" }
    !ok($2) || !ok($3) { print $1 }')
if [ -n "$private" ]; then
    echo "FAIL: these commits carry an address that is not a no-reply one:" $private >&2
    echo "Set a no-reply address (git config user.email) and recommit them." >&2
    exit 1
fi
