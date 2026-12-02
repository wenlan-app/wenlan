#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Record a CI machine's memory, disk and load while a step runs.
#
# The Linux test archive build sometimes takes its hosted runner down with it
# ("lost communication with the server", or a shutdown signal mid-build), and
# no later step runs on a dead machine. So this prints a sample every 15
# seconds into the log of the step it watches, where the lines survive the
# machine, and a later step sums up the lowest free memory and disk.
#
#   ci-vitals.sh watch     print a sample every 15 seconds until killed
#   ci-vitals.sh report    print the lowest points of the samples so far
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
  watch)
    mkdir -p "$state" 2>/dev/null && : >"$state/samples"
    trap 'kill "$nap" 2>/dev/null; exit 0' TERM INT
    while true; do
      line="$(sample)"
      echo "ci-vitals: $line"
      echo "$line" >>"$state/samples" 2>/dev/null
      sleep 15 &
      nap=$!
      wait "$nap"
    done
    ;;
  report)
    [ -s "$state/samples" ] || { echo "ci-vitals: no samples were recorded"; exit 0; }
    sample >>"$state/samples"
    echo "lowest free memory: $(lowest mem_free_mb)"
    echo "lowest free swap:   $(lowest swap_free_mb)"
    echo "lowest free disk:   $(lowest disk_free_mb)"
    ;;
  *)
    echo "usage: ci-vitals.sh watch | report" >&2
    exit 2
    ;;
esac
exit 0
