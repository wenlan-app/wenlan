#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Record a CI machine's memory, disk and load while a step runs.
#
# The Linux test archive build sometimes takes its hosted runner down with it
# ("lost communication with the server"); the log of such a run is lost. This
# samples every 15 seconds into a file and prints it afterwards, so every run
# that survives shows how close the machine came: the lowest free memory and
# disk, and what was using them.
#
#   ci-vitals.sh start     start sampling in the background
#   ci-vitals.sh report    stop, then print the lowest points and every sample
#
# Evidence only: it needs no token, never fails, and never changes the result
# of the step it watches.
set -u

state="${RUNNER_TEMP:-/tmp}/ci-vitals"

sample() {
  local mem swap disk load top
  mem="$(awk '/MemAvailable/ {printf "%d", $2/1024}' /proc/meminfo 2>/dev/null)"
  swap="$(awk '/SwapFree/ {printf "%d", $2/1024}' /proc/meminfo 2>/dev/null)"
  disk="$(df -Pm / 2>/dev/null | awk 'NR==2 {print $4}')"
  load="$(cut -d' ' -f1 /proc/loadavg 2>/dev/null)"
  top="$(ps -eo rss=,comm= --sort=-rss 2>/dev/null \
    | awk 'NR<=3 {printf "%s%s %dMB", (NR>1 ? ", " : ""), $2, $1/1024}')"
  printf '%s mem_free_mb=%s swap_free_mb=%s disk_free_mb=%s load=%s top: %s\n' \
    "$(date -u +%H:%M:%S)" "${mem:-?}" "${swap:-?}" "${disk:-?}" "${load:-?}" "${top:-?}"
}

lowest() {
  # $1 = field name; prints the sample line where that field was lowest.
  awk -v key="$1=" '
    {
      for (i = 1; i <= NF; i++) if (index($i, key) == 1) {
        value = substr($i, length(key) + 1)
        if (value ~ /^[0-9]+$/ && (best == "" || value + 0 < best + 0)) { best = value; line = $0 }
      }
    }
    END { if (line != "") print line; else print "no samples" }
  ' "$state/samples" 2>/dev/null
}

case "${1:-}" in
  start)
    mkdir -p "$state" || exit 0
    : >"$state/samples"
    (
      while true; do
        sample >>"$state/samples"
        sleep 15
      done
    ) >/dev/null 2>&1 &
    echo "$!" >"$state/pid"
    ;;
  report)
    [ -f "$state/samples" ] || { echo "ci-vitals: no samples were recorded"; exit 0; }
    kill "$(cat "$state/pid" 2>/dev/null)" 2>/dev/null || true
    sample >>"$state/samples"
    echo "lowest free memory: $(lowest mem_free_mb)"
    echo "lowest free swap:   $(lowest swap_free_mb)"
    echo "lowest free disk:   $(lowest disk_free_mb)"
    echo "all samples:"
    cat "$state/samples"
    ;;
  *)
    echo "usage: ci-vitals.sh start | report" >&2
    exit 2
    ;;
esac
exit 0
