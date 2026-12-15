#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Run a CI build in its own memory group, so the build is held back when it
# runs short of memory instead of starving the runner.
#
# The Linux test archive build peaks with one rustc near 8 GB and two more
# near 4 GB on a 16 GB runner (scripts/ci-vitals.sh samples). When the whole
# machine runs out, the GitHub runner process starves too, stops answering,
# and the job dies about 50 minutes later with "The hosted runner lost
# communication with the server" and no log; its 20-minute step limit never
# fires. Inside a group capped below the machine's memory the kernel slows and
# swaps the build first, and the runner keeps the rest.
#
#   ci-capped-build.sh <command> [args...]
#
# Without cgroup v2 or sudo it runs the command uncapped and says so.
set -euo pipefail

reserve_mb="${CI_RUNNER_RESERVE_MB:-2560}"
group="/sys/fs/cgroup/ci-build-$$"
total_kb="$(awk '/MemTotal/ {print $2}' /proc/meminfo)"
high=$(( total_kb * 1024 - reserve_mb * 1024 * 1024 ))

if [ -f /sys/fs/cgroup/cgroup.subtree_control ] \
  && grep -qw memory /sys/fs/cgroup/cgroup.subtree_control \
  && sudo -n mkdir "$group" 2>/dev/null \
  && echo "$high" | sudo -n tee "$group/memory.high" >/dev/null \
  && echo "$$" | sudo -n tee "$group/cgroup.procs" >/dev/null; then
  echo "ci-capped-build: memory.high=$(( high / 1024 / 1024 )) MB, ${reserve_mb} MB kept for the runner"
else
  echo "ci-capped-build: no memory group available; running uncapped"
  exec "$@"
fi

# sccache runs rustc from its server: restart the server inside the group,
# or the compilers would run outside it.
sccache --stop-server >/dev/null 2>&1 || true
status=0
"$@" || status=$?
# How often the cap held the build back, and its peak, for the next reader.
echo "ci-capped-build: $(tr '\n' ' ' < "$group/memory.events" 2>/dev/null)peak_mb=$(( $(cat "$group/memory.peak" 2>/dev/null || echo 0) / 1024 / 1024 ))"
exit "$status"
