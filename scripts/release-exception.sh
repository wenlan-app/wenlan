#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# The maintainer's own yes to a release that the release stop holds
# (docs/RELEASING.md, "The release stop"). Only on the maintainer's Mac: the system
# asks for Touch ID or the Mac's password, which an agent cannot answer.
#
#   scripts/release-exception.sh --setup    makes the key once, writes the public half
#                                           to .github/release-exception.pem
#   scripts/release-exception.sh VERSION    signs for VERSION and posts the signature
set -euo pipefail
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
KEY="$HOME/.wenlan-dev/release-exception.key"
PEM="$REPO/.github/release-exception.pem"
SIGN="$REPO/scripts/release_exception.swift"
[[ $# -eq 1 ]] || { sed -n '3,10p' "$0"; exit 2; }
if [[ $1 == --setup ]]; then
  mkdir -p "$(dirname "$KEY")"
  pem="$(swift "$SIGN" key "$KEY")"
  printf '%s\n' "$pem" >"$PEM"
  echo "public half written to $PEM; it counts once it is in main"
  exit 0
fi
[[ -f $KEY ]] || { echo "no key on this Mac yet: scripts/release-exception.sh --setup" >&2; exit 1; }
git -C "$REPO" fetch --quiet origin main
ask="$(cd "$REPO" && python3 scripts/release_stop.py --base origin/main --version "$1" --ask)"
field() { python3 -c 'import json,sys; sys.stdout.write(json.loads(sys.argv[1])[sys.argv[2]])' "$ask" "$1"; }
field text
signature="$(field text | swift "$SIGN" sign "$KEY" "release Wenlan $1 although: $(field result)")"
gh api -X POST "repos/wenlan-app/wenlan/statuses/$(field commit)" -f state=success \
  -f context=product-check/release-exception -f description="$signature" >/dev/null
echo "signed and posted for $1"
