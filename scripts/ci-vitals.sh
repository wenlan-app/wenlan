#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Report a CI machine's memory, disk and load while a step runs, somewhere
# that survives the machine.
#
# A hosted runner that dies ("lost communication with the server") takes its
# log with it, so the job shows nothing. This writes a sample every 30 seconds
# into a check run on the commit, named "<job> vitals". After a dead run, the
# last sample there is the last thing the machine said.
#
#   ci-vitals.sh start <name>   start sampling in the background
#   ci-vitals.sh stop           finish the check run (call on success or failure)
#
# Needs GH_TOKEN with `checks: write`, GITHUB_REPOSITORY and GITHUB_SHA. It is
# evidence only: every failure here is swallowed, and it never changes the
# result of the step it watches.
set -u

state="${RUNNER_TEMP:-/tmp}/ci-vitals"
api="repos/${GITHUB_REPOSITORY:-}/check-runs"

sample() {
  local mem swap disk load top
  mem="$(awk '/MemAvailable/ {printf "%d", $2/1024}' /proc/meminfo 2>/dev/null)"
  swap="$(awk '/SwapFree/ {printf "%d", $2/1024}' /proc/meminfo 2>/dev/null)"
  disk="$(df -Pm / 2>/dev/null | awk 'NR==2 {print $4}')"
  load="$(cut -d' ' -f1 /proc/loadavg 2>/dev/null)"
  top="$(ps -eo rss=,comm= --sort=-rss 2>/dev/null \
    | awk 'NR<=3 {printf "%s%s %dMB", (NR>1 ? ", " : ""), $2, $1/1024}')"
  printf '%s  mem free %s MB  swap free %s MB  disk free %s MB  load %s  top: %s\n' \
    "$(date -u +%H:%M:%S)" "${mem:-?}" "${swap:-?}" "${disk:-?}" "${load:-?}" "${top:-?}"
}

publish() {
  # $1 = check run id, $2 = status fields as JSON, e.g. {"status":"in_progress"}
  local text body
  text="$(tail -n 120 "$state/samples" 2>/dev/null)"
  body="$(jq -n --arg text "$text" --argjson fields "$2" \
    '$fields + {output: {title: "machine vitals", summary: "One line every 30 seconds; the last line is the newest.", text: ("```\n" + $text + "\n```")}}')" || return 0
  gh api -X PATCH "$api/$1" --input - <<<"$body" >/dev/null 2>&1 || true
}

case "${1:-}" in
  start)
    mkdir -p "$state" || exit 0
    : >"$state/samples"
    id="$(gh api -X POST "$api" -f name="${2:-ci} vitals" -f head_sha="${GITHUB_SHA:-}" \
      -f status=in_progress --jq .id 2>/dev/null)" || exit 0
    [ -n "$id" ] || exit 0
    echo "$id" >"$state/id"
    (
      while true; do
        sample >>"$state/samples"
        publish "$id" '{"status":"in_progress"}'
        sleep 30
      done
    ) >/dev/null 2>&1 &
    echo "$!" >"$state/pid"
    ;;
  stop)
    [ -f "$state/id" ] || exit 0
    kill "$(cat "$state/pid" 2>/dev/null)" 2>/dev/null || true
    sample >>"$state/samples"
    publish "$(cat "$state/id")" '{"status":"completed","conclusion":"neutral"}'
    ;;
  *)
    echo "usage: ci-vitals.sh start <name> | stop" >&2
    exit 2
    ;;
esac
exit 0
