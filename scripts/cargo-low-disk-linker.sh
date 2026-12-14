#!/bin/sh
# SPDX-License-Identifier: Apache-2.0
# Optional linker for macOS and Linux Rust builds, set once per computer in
# ~/.cargo/config.toml (docs/build-folders.md). Before each link it checks the disk
# holding the output; under WENLAN_BUILD_MIN_FREE_GB (default 10) GB free it stops
# the build, otherwise it hands every argument to cc, the linker Rust uses by
# default. It only acts at links, so it slows a filling disk, it does not cap it.
# WENLAN_BUILD_MIN_FREE_GB=0 turns the check off.
min=${WENLAN_BUILD_MIN_FREE_GB:-10}
case $min in '' | *[!0-9]* | ?????????*) min=10 ;; esac
if [ "$min" -gt 0 ]; then
  out=.
  prev=
  for arg in "$@"; do
    [ "$prev" = "-o" ] && out=$arg
    prev=$arg
  done
  dir=$(dirname -- "$out")
  if report=$(LC_ALL=C df -Pk -- "$dir" 2>/dev/null); then
    kb=$(printf '%s\n' "$report" | awk 'NR == 2 { print $4 }')
  else
    kb=
  fi
  case $kb in
  '' | *[!0-9]*)
    echo "Build stopped because the linker could not measure free space in $dir." >&2
    echo "Check the output directory and df, or set WENLAN_BUILD_MIN_FREE_GB=0 to skip the check." >&2
    exit 1
    ;;
  *)
    if [ $((kb / 1048576)) -lt "$min" ]; then
      echo "Build stopped: only $((kb / 1048576)) GB free on the disk this build writes to; builds on this computer stop below $min GB (low-disk linker, set in ~/.cargo/config.toml)." >&2
      echo "Next: free space (for example delete the target folder of a worktree you no longer use), then build again. To build anyway, set WENLAN_BUILD_MIN_FREE_GB=0." >&2
      exit 1
    fi
    ;;
  esac
fi
exec cc "$@"
