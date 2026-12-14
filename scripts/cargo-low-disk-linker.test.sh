#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Tests scripts/cargo-low-disk-linker.sh: it refuses below the free-space floor
# without running the linker, and otherwise passes every argument to cc.
set -euo pipefail

root=$(cd "$(dirname "$0")/.." && pwd)
linker="$root/scripts/cargo-low-disk-linker.sh"
work=$(mktemp -d "${TMPDIR:-/tmp}/low-disk-linker-test.XXXXXX")
trap 'rm -rf "$work"' EXIT

# A stand-in cc that records its arguments instead of linking.
mkdir -p "$work/bin" "$work/out"
cat >"$work/bin/cc" <<STUB
#!/bin/sh
printf '%s\n' "\$@" >"$work/cc-args"
STUB
chmod +x "$work/bin/cc"
fail() { echo "FAIL: $*" >&2; exit 1; }

# Far above any real disk: refused, with the floor and the next step named.
rm -f "$work/cc-args"
if PATH="$work/bin:$PATH" WENLAN_BUILD_MIN_FREE_GB=99999999 \
  "$linker" a.o -o "$work/out/app" 2>"$work/err"; then
  fail "linked although the floor was not met"
fi
[[ ! -e $work/cc-args ]] || fail "cc ran after the refusal"
grep -q "Build stopped: only [0-9]* GB free" "$work/err" || fail "no refusal message: $(cat "$work/err")"
grep -q "below 99999999 GB" "$work/err" || fail "message does not name the floor"
grep -q "WENLAN_BUILD_MIN_FREE_GB=0" "$work/err" || fail "message does not say how to build anyway"

# Floor 0 turns the check off; cc gets every argument unchanged and in order.
PATH="$work/bin:$PATH" WENLAN_BUILD_MIN_FREE_GB=0 \
  "$linker" a.o "-o" "$work/out/app" "-arch" "arm64" || fail "floor 0 did not link"
[[ $(cat "$work/cc-args") == "$(printf '%s\n' a.o -o "$work/out/app" -arch arm64)" ]] ||
  fail "cc got different arguments: $(cat "$work/cc-args")"

# A floor of 1 GB passes on any machine able to run CI.
rm -f "$work/cc-args"
PATH="$work/bin:$PATH" WENLAN_BUILD_MIN_FREE_GB=1 "$linker" -o "$work/out/app" ||
  fail "refused above a 1 GB floor"
[[ -e $work/cc-args ]] || fail "cc did not run above the floor"

# A value that is not a whole number falls back to the default instead of
# switching the check off.
rm -f "$work/cc-args"
PATH="$work/bin:$PATH" WENLAN_BUILD_MIN_FREE_GB=lots "$linker" -o "$work/out/app" 2>/dev/null || true
kb=$(df -Pk "$work/out" | awk 'NR == 2 { print $4 }')
if ((kb / 1048576 >= 10)); then
  [[ -e $work/cc-args ]] || fail "default floor refused with $((kb / 1048576)) GB free"
else
  [[ ! -e $work/cc-args ]] || fail "default floor linked with $((kb / 1048576)) GB free"
fi

# A floor too long to compare also falls back to the default.
rm -f "$work/cc-args"
PATH="$work/bin:$PATH" WENLAN_BUILD_MIN_FREE_GB=99999999999999999999 "$linker" -o "$work/out/app" 2>/dev/null || true
if ((kb / 1048576 >= 10)); then
  [[ -e $work/cc-args ]] || fail "an overlong floor did not fall back to the default"
else
  [[ ! -e $work/cc-args ]] || fail "an overlong floor switched the check off"
fi

# An unreadable or malformed measurement cannot silently disable the stop.
cat >"$work/bin/df" <<'STUB'
#!/bin/sh
printf 'header\ndisk 100 1 %s 1%% /\n' "$FAKE_AVAILABLE"
exit "$FAKE_STATUS"
STUB
chmod +x "$work/bin/df"
for case in "999999999 1" "unknown 0"; do
  read -r available status <<<"$case"
  rm -f "$work/cc-args"
  if PATH="$work/bin:$PATH" FAKE_AVAILABLE="$available" FAKE_STATUS="$status" WENLAN_BUILD_MIN_FREE_GB=1 \
    "$linker" -o "$work/out/app" 2>"$work/err"; then
    fail "linked without a reliable free space measurement"
  fi
  [[ ! -e $work/cc-args ]] || fail "cc ran despite a failed measurement"
  grep -q "could not measure" "$work/err" || fail "no measurement error"
done

[[ -x $linker ]] || fail "the linker script is not executable"

echo "cargo-low-disk-linker: all checks passed"
