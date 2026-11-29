#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
#
# Dev channel: live on the latest `main` on your own Mac, with your real
# library, and try an unmerged PR on a copy of it.
#
#   scripts/dev-channel.sh install      one time: save how stable is set up,
#                                       add the watcher, run the first update
#   scripts/dev-channel.sh update       build main if it moved, back up, swap
#                                       in, health check, roll back on failure
#   scripts/dev-channel.sh status       which build is live, and what changed
#   scripts/dev-channel.sh stable       go back to the installed app's build
#                                       and remove the watcher
#   scripts/dev-channel.sh try <PR>     run that PR on a copy of your library,
#                                       on its own port, and open it
#   scripts/dev-channel.sh try-stop <PR>
#
# What changes on `update`: the background service (launchd) and the entries
# in ~/.wenlan/bin point at the newest main build. The web screens
# (`wenlan open`), the CLI, and every AI tool's Wenlan connection then run
# main. The desktop app itself stays on its own release.
#
# Why the app leaves the dev build alone: a source build reports
# `<release>+g<sha8>`. The app compares only the release part, so it sees the
# same version and neither restarts the daemon nor relinks ~/.wenlan/bin. When
# the app updates to a newer release before main's next build, the app wins
# for a few minutes and the next `update` takes the service back.
#
# Data safety: before every swap the service is stopped and the data root and
# ~/.wenlan are copied as APFS clones (instant, no extra space until files
# change). The last $KEEP_BACKUPS copies are kept. A build that does not come
# up healthy is replaced by the previous build; if that one also fails on the
# current data, the newest backup is put back (the broken data is kept aside,
# never deleted).
#
# A tried PR never touches the real library or tool files: it runs with its
# own HOME and WENLAN_DATA_DIR under ~/.wenlan-dev/pr/<N>, on its own port,
# with autostart off.
#
# macOS only.
set -euo pipefail

DEV_ROOT="${WENLAN_DEV_ROOT:-$HOME/.wenlan-dev}"
REPO_URL="${WENLAN_DEV_REPO:-https://github.com/wenlan-app/wenlan.git}"
KEEP_BACKUPS="${WENLAN_DEV_KEEP_BACKUPS:-7}"
PORT=7878
LABEL=com.wenlan.server
WATCH_LABEL=com.wenlan.dev-channel
DATA_ROOT="$HOME/Library/Application Support/wenlan"
HOME_STATE="$HOME/.wenlan"
SRC="$DEV_ROOT/src"
BUILDS="$DEV_ROOT/builds"
BACKUPS="$DEV_ROOT/backups"
STABLE="$DEV_ROOT/stable"
LOG="$DEV_ROOT/dev-channel.log"
LOCK="$DEV_ROOT/.lock"
BINS=(wenlan wenlan-server wenlan-mcp)

say() { printf '%s %s\n' "$(date '+%Y-%m-%d %H:%M:%S')" "$*" | tee -a "$LOG" >&2; }
die() { say "error: $*"; notify "Wenlan dev: $*"; exit 1; }

notify() {
  # One macOS notification per outcome. Never fails the run.
  local text=${1//\"/\'}
  /usr/bin/osascript -e "display notification \"$text\" with title \"Wenlan dev\"" \
    >/dev/null 2>&1 || true
}

require_macos() {
  [[ $(uname -s) == Darwin ]] || { echo "dev channel is macOS only" >&2; exit 1; }
}

uid() { /usr/bin/id -u; }

# Prints the version /api/health reports, or nothing when no daemon answers.
health_version() {
  local port=${1:-$PORT}
  curl -fsS -m 3 "http://127.0.0.1:$port/api/health" 2>/dev/null \
    | sed -n 's/.*"version"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' || true
}

# Waits until the daemon reports a version ending in +g<sha8> (or exactly
# `want` when it has no +g). Returns 1 on timeout.
wait_healthy() {
  local want=$1 port=${2:-$PORT} v
  for _ in $(seq 1 90); do
    v=$(health_version "$port")
    if [[ -n $v ]] && [[ $v == "$want" || $v == *"+g$want" ]]; then
      return 0
    fi
    sleep 1
  done
  return 1
}

lock() {
  mkdir -p "$DEV_ROOT"
  if ! mkdir "$LOCK" 2>/dev/null; then
    local pid
    pid=$(cat "$LOCK/pid" 2>/dev/null || true)
    if [[ -n $pid ]] && kill -0 "$pid" 2>/dev/null; then
      say "another dev-channel run ($pid) is busy; skipping"
      exit 0
    fi
    rm -rf "$LOCK"
    mkdir "$LOCK"
  fi
  echo $$ >"$LOCK/pid"
  trap 'rm -rf "$LOCK"' EXIT
}

ensure_src() {
  mkdir -p "$DEV_ROOT"
  if [[ ! -d $SRC/.git ]]; then
    say "cloning $REPO_URL"
    git clone --quiet "$REPO_URL" "$SRC"
  fi
}

# Builds the checked-out tree in $1 and copies the three binaries to $2.
build_tree() {
  local tree=$1 out=$2
  (
    cd "$tree"
    export WENLAN_NO_AUTOSTART=1 CI=1
    pnpm install --frozen-lockfile --silent >>"$LOG" 2>&1
    pnpm build:web >>"$LOG" 2>&1
    cargo build --release -p wenlan-server -p wenlan-mcp -p wenlan >>"$LOG" 2>&1
  ) || return 1
  mkdir -p "$out.partial"
  local target="${CARGO_TARGET_DIR:-$tree/target}/release"
  for b in "${BINS[@]}"; do
    cp -f "$target/$b" "$out.partial/$b"
  done
  rm -rf "$out"
  mv "$out.partial" "$out"
}

current_build() { readlink "$BUILDS/current" 2>/dev/null | xargs -I{} basename {} || true; }
previous_build() { readlink "$BUILDS/previous" 2>/dev/null | xargs -I{} basename {} || true; }

# Stops the service with the CLI that matches the running build, then waits
# until :7878 is free.
stop_service() {
  local cli=$1
  "$cli" background off >>"$LOG" 2>&1 || true
  for _ in $(seq 1 30); do
    [[ -z $(health_version) ]] && return 0
    sleep 1
  done
  return 1
}

# Points ~/.wenlan/bin at build dir $1 and registers the service from it.
start_from() {
  local dir=$1
  mkdir -p "$HOME_STATE/bin"
  for b in "${BINS[@]}"; do
    ln -sfn "$dir/$b" "$HOME_STATE/bin/$b"
  done
  "$dir/wenlan" background on >>"$LOG" 2>&1
}

# Copies directory $1 to $2 (which must not exist): an APFS clone when the
# volume supports it (instant, no extra space until files change), else a full
# copy. A failed clone is removed before the full copy so nothing nests.
clone_dir() {
  local from=$1 to=$2
  [[ -d $from ]] || return 0
  if ! cp -cR "$from" "$to" 2>/dev/null; then
    rm -rf "$to"
    cp -R "$from" "$to"
  fi
}

backup_data() {
  local stamp dest
  stamp=$(date '+%Y%m%d-%H%M%S')
  dest="$BACKUPS/$stamp-$$"
  mkdir -p "$dest"
  clone_dir "$DATA_ROOT" "$dest/data"
  clone_dir "$HOME_STATE" "$dest/home-wenlan"
  # Keep the newest $KEEP_BACKUPS. Anything older is removed; the stable
  # snapshot taken by `install` lives elsewhere and is never pruned.
  # (macOS `head` has no negative counts, so count from the newest end.)
  ls -1d "$BACKUPS"/*/ 2>/dev/null | sort -r | tail -n "+$((KEEP_BACKUPS + 1))" | while read -r old; do
    rm -rf "$old"
  done
  echo "$dest"
}

restore_backup() {
  local src=$1 aside
  aside="$DEV_ROOT/broken-$(date '+%Y%m%d-%H%M%S')"
  mkdir -p "$aside"
  if [[ -d $src/data ]]; then
    if [[ -d $DATA_ROOT ]]; then mv "$DATA_ROOT" "$aside/data"; fi
    clone_dir "$src/data" "$DATA_ROOT"
  fi
  if [[ -d $src/home-wenlan ]]; then
    if [[ -d $HOME_STATE ]]; then mv "$HOME_STATE" "$aside/home-wenlan"; fi
    clone_dir "$src/home-wenlan" "$HOME_STATE"
  fi
  say "restored data from $src (broken data kept in $aside)"
}

cmd_update() {
  require_macos
  lock
  [[ -d $STABLE ]] || die "run 'install' first"
  ensure_src
  git -C "$SRC" fetch --quiet origin main
  local sha short live
  sha=$(git -C "$SRC" rev-parse origin/main)
  short=${sha:0:8}
  live=$(current_build)
  if [[ $live == "$short" && ${1:-} != --force ]]; then
    # Main has not moved. Take the service back if the app replaced it.
    local v
    v=$(health_version)
    if [[ $v == *"+g$short" ]]; then exit 0; fi
    say "service is on ${v:-nothing}, not $short; taking it back"
  else
    say "building main $short"
    git -C "$SRC" checkout --quiet --force "$sha"
    git -C "$SRC" clean -fdq -e target -e node_modules
    if ! build_tree "$SRC" "$BUILDS/$short"; then
      die "main $short did not build; staying on ${live:-stable} (log: $LOG)"
    fi
  fi

  local old_cli="$HOME_STATE/bin/wenlan"
  [[ -x $old_cli ]] || old_cli="$BUILDS/$short/wenlan"
  stop_service "$old_cli" || die "the running service would not stop; nothing changed"
  local backup
  backup=$(backup_data)
  say "backup: $backup"

  start_from "$BUILDS/$short"
  if wait_healthy "$short"; then
    if [[ -n $live && $live != "$short" ]]; then ln -sfn "$BUILDS/$live" "$BUILDS/previous"; fi
    ln -sfn "$BUILDS/$short" "$BUILDS/current"
    local what
    what=$(git -C "$SRC" log -1 --format=%s "$sha")
    if [[ -n $live && $live != "$short" ]] && git -C "$SRC" cat-file -e "$live" 2>/dev/null; then
      what=$(git -C "$SRC" log --format='%s' "$live..$sha" | head -3 | paste -sd ';' -)
    fi
    echo "$(date '+%Y-%m-%d %H:%M') $short $what" >>"$DEV_ROOT/changes.log"
    say "live on main $short"
    notify "Now on main: $what"
    # Old builds: keep current, previous, and the three newest.
    # Only real directories: `current` and `previous` are links, and a
    # trailing-slash rm of a link would empty the build it points at.
    local kept=0 dir name
    for dir in $(ls -1t "$BUILDS"); do
      name=$dir
      dir="$BUILDS/$name"
      [[ -d $dir && ! -L $dir ]] || continue
      case "$name" in "$short" | "$live") continue ;; esac
      kept=$((kept + 1))
      if ((kept > 3)); then rm -rf "$dir"; fi
    done
    return 0
  fi

  local other
  other=$(health_version)
  if [[ -n $other ]]; then
    # Something else answers on the port (the desktop app started its own
    # daemon during the swap). The data is fine; try again next round.
    die "port $PORT is held by Wenlan $other; will retry main $short in 5 minutes"
  fi
  say "main $short did not come up healthy; rolling back"
  stop_service "$BUILDS/$short/wenlan" || true
  local back
  if [[ -n $live && -d $BUILDS/$live ]]; then back="$BUILDS/$live"; else back=""; fi
  if [[ -n $back ]]; then
    start_from "$back"
    if wait_healthy "$live"; then
      die "main $short failed its health check; back on $live"
    fi
    stop_service "$back/wenlan" || true
  fi
  restore_backup "$backup"
  if [[ -n $back ]]; then start_from "$back"; else cmd_stable_restore; fi
  die "main $short failed its health check; data restored from backup, back on ${live:-stable}"
}

# Puts back the ~/.wenlan/bin entries and service saved by `install`.
cmd_stable_restore() {
  local cli
  for b in "${BINS[@]}"; do
    rm -f "$HOME_STATE/bin/$b"
    if [[ -e $STABLE/bin/$b || -L $STABLE/bin/$b ]]; then
      cp -P "$STABLE/bin/$b" "$HOME_STATE/bin/$b"
    fi
  done
  cli="$HOME_STATE/bin/wenlan"
  if [[ -f $STABLE/server.plist ]]; then
    cp "$STABLE/server.plist" "$HOME/Library/LaunchAgents/$LABEL.plist"
    launchctl bootstrap "gui/$(uid)" "$HOME/Library/LaunchAgents/$LABEL.plist" >>"$LOG" 2>&1 || true
  fi
  "$cli" background on >>"$LOG" 2>&1 || true
}

cmd_install() {
  require_macos
  mkdir -p "$DEV_ROOT" "$BUILDS" "$BACKUPS"
  for tool in git pnpm cargo curl; do
    command -v "$tool" >/dev/null || die "$tool is not installed"
  done
  if [[ ! -d $STABLE ]]; then
    mkdir -p "$STABLE/bin"
    for b in "${BINS[@]}"; do
      if [[ -e $HOME_STATE/bin/$b || -L $HOME_STATE/bin/$b ]]; then
        cp -P "$HOME_STATE/bin/$b" "$STABLE/bin/$b"
      fi
    done
    if [[ -f $HOME/Library/LaunchAgents/$LABEL.plist ]]; then
      cp "$HOME/Library/LaunchAgents/$LABEL.plist" "$STABLE/server.plist"
    fi
    health_version >"$STABLE/version"
    say "saved stable setup ($(cat "$STABLE/version"))"
  fi
  local script_copy="$DEV_ROOT/dev-channel.sh"
  cp -f "${BASH_SOURCE[0]}" "$script_copy"
  chmod +x "$script_copy"
  local plist="$HOME/Library/LaunchAgents/$WATCH_LABEL.plist"
  cat >"$plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>$WATCH_LABEL</string>
  <key>ProgramArguments</key>
  <array><string>/bin/bash</string><string>$script_copy</string><string>update</string></array>
  <key>EnvironmentVariables</key>
  <dict><key>PATH</key><string>$PATH</string><key>WENLAN_NO_AUTOSTART</key><string>1</string></dict>
  <key>StartInterval</key><integer>300</integer>
  <key>RunAtLoad</key><true/>
  <key>LowPriorityIO</key><true/>
  <key>Nice</key><integer>10</integer>
  <key>StandardOutPath</key><string>$DEV_ROOT/watcher.out</string>
  <key>StandardErrorPath</key><string>$DEV_ROOT/watcher.out</string>
</dict>
</plist>
PLIST
  launchctl bootout "gui/$(uid)/$WATCH_LABEL" >/dev/null 2>&1 || true
  launchctl bootstrap "gui/$(uid)" "$plist"
  say "watcher on: checks main every 5 minutes"
}

cmd_stable() {
  require_macos
  lock
  [[ -d $STABLE ]] || die "dev channel was never installed"
  launchctl bootout "gui/$(uid)/$WATCH_LABEL" >/dev/null 2>&1 || true
  rm -f "$HOME/Library/LaunchAgents/$WATCH_LABEL.plist"
  local cli="$HOME_STATE/bin/wenlan"
  [[ -x $cli ]] && stop_service "$cli" || true
  cmd_stable_restore
  local want
  want=$(cat "$STABLE/version" 2>/dev/null || true)
  if [[ -n $want ]] && wait_healthy "${want%%+*}"; then
    say "back on stable $(health_version)"
  else
    say "stable did not come up healthy on the current data."
    say "newest backups: $(ls -1 "$BACKUPS" | tail -3 | paste -sd ' ' -)"
    say "the oldest one predates main's newest changes; restore it only if you choose to."
    exit 1
  fi
}

cmd_status() {
  local v
  v=$(health_version)
  echo "service: ${v:-not answering}"
  echo "live build: $(current_build) (previous: $(previous_build))"
  if launchctl print "gui/$(uid)/$WATCH_LABEL" >/dev/null 2>&1; then
    echo "watcher: on"
  else
    echo "watcher: off"
  fi
  echo "recent updates:"
  tail -5 "$DEV_ROOT/changes.log" 2>/dev/null || echo "  none yet"
}

pr_port() { echo $((7900 + $1 % 90)); }

cmd_try() {
  require_macos
  local n=${1:?usage: try <PR number>}
  [[ $n =~ ^[0-9]+$ ]] || die "PR number must be a number"
  ensure_src
  local base="$DEV_ROOT/pr/$n" port
  port=$(pr_port "$n")
  mkdir -p "$base"
  git -C "$SRC" fetch --quiet origin "pull/$n/head:refs/dev-channel/pr-$n" --force
  if [[ ! -d $base/src ]]; then
    git -C "$SRC" worktree add --quiet --detach "$base/src" "refs/dev-channel/pr-$n"
  else
    git -C "$base/src" checkout --quiet --force --detach "refs/dev-channel/pr-$n"
  fi
  local sha
  sha=$(git -C "$base/src" rev-parse HEAD)
  say "building PR #$n (${sha:0:8})"
  CARGO_TARGET_DIR="$DEV_ROOT/target-pr" build_tree "$base/src" "$base/bin" \
    || die "PR #$n did not build (log: $LOG)"

  try_stop_quiet "$n"
  # A fresh copy of the real library each time, in a sandbox home.
  local sandbox="$base/home" data
  rm -rf "$sandbox"
  data="$sandbox/Library/Application Support/wenlan"
  mkdir -p "$(dirname "$data")"
  clone_dir "$DATA_ROOT" "$data"
  local pages
  pages=$(sed -n 's/.*"knowledge_path"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' "$DATA_ROOT/config.json" 2>/dev/null | head -1)
  [[ -n $pages ]] || pages="$HOME_STATE/pages"
  rm -rf "$data/pages"
  clone_dir "$pages" "$data/pages"
  # Point the copy's config at the copied pages, never the real folder.
  if [[ -f $data/config.json ]]; then
    /usr/bin/python3 - "$data/config.json" "$data/pages" <<'PY'
import json, sys
path, pages = sys.argv[1], sys.argv[2]
with open(path) as f:
    cfg = json.load(f)
cfg["knowledge_path"] = pages
cfg.pop("pending_knowledge_path", None)
with open(path, "w") as f:
    json.dump(cfg, f, indent=2)
PY
  fi
  (
    export HOME="$sandbox" WENLAN_DATA_DIR="$data" WENLAN_PORT="$port" WENLAN_NO_AUTOSTART=1
    nohup "$base/bin/wenlan-server" >"$base/server.log" 2>&1 &
    echo $! >"$base/server.pid"
  )
  wait_healthy "${sha:0:8}" "$port" || die "PR #$n did not come up (log: $base/server.log)"
  say "PR #$n is running on a copy of your library at port $port"
  HOME="$sandbox" WENLAN_DATA_DIR="$data" WENLAN_HOST="http://127.0.0.1:$port" WENLAN_NO_AUTOSTART=1 \
    "$base/bin/wenlan" open || echo "open http://127.0.0.1:$port/"
}

try_stop_quiet() {
  local base="$DEV_ROOT/pr/$1" pid
  pid=$(cat "$base/server.pid" 2>/dev/null || true)
  if [[ -n $pid ]] && ps -p "$pid" -o comm= 2>/dev/null | grep -q wenlan-server; then
    kill "$pid" 2>/dev/null || true
    for _ in $(seq 1 20); do ps -p "$pid" >/dev/null 2>&1 || break; sleep 0.5; done
  fi
  rm -f "$base/server.pid"
}

cmd_try_stop() {
  local n=${1:?usage: try-stop <PR number>}
  try_stop_quiet "$n"
  say "PR #$n stopped (its copy stays in $DEV_ROOT/pr/$n until the next try)"
}

case "${1:-}" in
  install) cmd_install; cmd_update --force ;;
  update) shift; cmd_update "$@" ;;
  status) cmd_status ;;
  stable) cmd_stable ;;
  try) shift; cmd_try "$@" ;;
  try-stop) shift; cmd_try_stop "$@" ;;
  *) sed -n '4,17p' "$0"; exit 2 ;;
esac
