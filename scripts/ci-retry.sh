#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
# Run a download or install command up to ATTEMPTS times, each bounded by
# TIMEOUT seconds. Used only for network setup steps (browser and tool
# downloads), never for tests: a hung mirror must cost minutes, not the whole
# job's time budget, and a transient failure must not fail a merge-queue run.
# The last attempt's failure is still a failure.
#
#   bash scripts/ci-retry.sh ATTEMPTS TIMEOUT_SECONDS command [args...]
set -uo pipefail

if [[ $# -lt 3 || ! "$1" =~ ^[1-9][0-9]*$ || ! "$2" =~ ^[1-9][0-9]*$ ]]; then
  echo "usage: ci-retry.sh ATTEMPTS TIMEOUT_SECONDS command [args...]" >&2
  exit 2
fi
attempts="$1"
limit="$2"
shift 2

bounded=()
if command -v timeout >/dev/null 2>&1; then
  bounded=(timeout --kill-after=30 "$limit")
elif command -v gtimeout >/dev/null 2>&1; then
  bounded=(gtimeout --kill-after=30 "$limit")
fi

# `timeout` stops the command it started, but an `apt-get` that command ran
# through sudo (Playwright's --with-deps) is outside its reach and keeps going.
# The next attempt then fails at once on the apt lock, so one stuck apt-get
# used to spend every attempt (2026-12-02, run 46893388000: 16 minutes and a
# dropped merge-queue entry). Before a retry, give a leftover apt-get or dpkg a
# short grace to finish. When the attempt was stopped by its time limit and an
# apt-get is still running after 30 seconds in a row with no dpkg at work,
# print what it is doing, then stop it so the lock is free. A running dpkg is
# never stopped, since that could leave packages half installed; it gets the
# full limit instead. Without pgrep there is nothing to measure, and the retry
# goes ahead as before.
APT_GRACE_SECONDS=30

wait_for_leftover_apt() {
  # $1 = exit status of the attempt that just ended.
  command -v pgrep >/dev/null 2>&1 || return 0
  [[ -d /var/lib/dpkg ]] || return 0
  local timed_out=0 waited=0 idle=0
  # 124 and 137 are what `timeout` returns when it had to stop the command.
  if [[ "$1" -eq 124 || "$1" -eq 137 ]]; then
    timed_out=1
  fi
  while pgrep -x apt-get >/dev/null 2>&1 || pgrep -x dpkg >/dev/null 2>&1; do
    if [[ $waited -ge $limit ]]; then
      echo "::warning title=Setup retried::apt-get or dpkg still running after ${limit}s" >&2
      return 0
    fi
    if pgrep -x dpkg >/dev/null 2>&1; then
      # dpkg is installing: apt-get is making progress, start the grace over.
      idle=0
    elif [[ $timed_out -eq 1 && $idle -ge $APT_GRACE_SECONDS ]]; then
      echo "::warning title=Setup retried::stopping an apt-get still running ${waited}s after its attempt timed out" >&2
      ps -eo pid,etimes,args 2>/dev/null | grep -E 'apt-get|/usr/lib/apt/methods/' | grep -v grep >&2 || true
      if command -v sudo >/dev/null 2>&1; then
        sudo -n pkill -x apt-get >/dev/null 2>&1 || true
      else
        pkill -x apt-get >/dev/null 2>&1 || true
      fi
      # Keep waiting: a dpkg it started in the meantime still gets the limit.
      idle=0
      timed_out=0
    fi
    sleep 5
    waited=$((waited + 5))
    idle=$((idle + 5))
  done
}

status=1
for ((attempt = 1; attempt <= attempts; attempt++)); do
  ${bounded[@]+"${bounded[@]}"} "$@"
  status=$?
  if [[ $status -eq 0 ]]; then
    exit 0
  fi
  echo "::warning title=Setup retried::attempt $attempt/$attempts of '$*' exited $status" >&2
  if [[ $attempt -lt $attempts ]]; then
    sleep $((attempt * 10))
    wait_for_leftover_apt "$status"
  fi
done
exit "$status"
