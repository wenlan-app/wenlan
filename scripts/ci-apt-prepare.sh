#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
# Readies apt on a GitHub-hosted Ubuntu runner before CI installs packages.
#
# - A timed-out install attempt can leave its apt-get running (a slow Ubuntu
#   mirror) and holding the dpkg lock; apt then waits for it instead of
#   failing the next attempt at once.
# - The runner image ships a packages.microsoft.com source that nothing here
#   installs from. When Microsoft's repo answers 403 ("no longer signed",
#   2026-12-16), `apt-get update` fails and takes every install with it, so CI
#   turns that source off.
# Only on GitHub Actions: a developer's own machine is left alone.
set -euo pipefail

if [[ "${GITHUB_ACTIONS:-}" != "true" ]]; then
  exit 0
fi

sudo_cmd=()
if [[ "$(id -u)" -ne 0 ]]; then
  sudo_cmd=(sudo)
fi

echo 'DPkg::Lock::Timeout "300";' | "${sudo_cmd[@]}" tee /etc/apt/apt.conf.d/99wenlan-lock-timeout >/dev/null

shopt -s nullglob
for source in /etc/apt/sources.list.d/*.list /etc/apt/sources.list.d/*.sources; do
  # Moves the whole file aside; on the runner image it holds only that source.
  if grep -q 'packages\.microsoft\.com' "$source"; then
    "${sudo_cmd[@]}" mv "$source" "$source.wenlan-off"
    echo "turned off apt source $source (packages.microsoft.com is not needed here)"
  fi
done
