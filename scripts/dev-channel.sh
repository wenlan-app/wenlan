#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
#
# Dev channel: live on the latest `main` on your own Mac, with your real
# library, and try an unmerged PR on a copy of it.
#
#   scripts/dev-channel.sh install      one time: save how stable is set up,
#                                       add the watcher, run the first update
#   scripts/dev-channel.sh update       once a day: build main if it moved, back
#                                       up, swap in, health check, roll back
#                                       on failure
#   scripts/dev-channel.sh swap         don't wait for tomorrow: put main in on
#                                       the watcher's next round (minutes)
#   scripts/dev-channel.sh status       which build is live, and what changed
#   scripts/dev-channel.sh stable       go back to the installed app's build
#                                       and remove the watcher
#   scripts/dev-channel.sh try <PR>     run that PR on a copy of your library,
#                                       on its own port, and open it
#   scripts/dev-channel.sh try-stop <PR>
#   scripts/dev-channel.sh try-open <PR>  connect your browser to that copy
#   scripts/dev-channel.sh previews     keep one such copy running per open
#                                       PR, and remove those of closed PRs
#   scripts/dev-channel.sh cleanup      remove old backups and leftover PR
#                                       build folders now
#   scripts/dev-channel.sh nightly      once a night (2-5 AM): run the product
#                                       check on the last release and on main's
#                                       build, in the background; at any other hour
#                                       once merges are held for a release and its
#                                       last change is live
#   scripts/dev-channel.sh release-check  before a release: compare main's build
#                                       with the last release (about an hour and a half;
#                                       not from midnight until the nightly one ends);
#                                       `release-check release` compares that branch's
#                                       build. Run it in the background: a time limit
#                                       that stops it mid-build frees the lock too early.
#                                       Not from an AI tool: its team checks are refused
#
# Live testing happens in the browser at http://localhost:7878/, not in the
# desktop app.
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
# Once a day: every swap restarts Wenlan and drops its on-device model, which only
# loads again once the Mac is quiet, so swapping on every merge kept page writing
# from ever running. The first round after midnight swaps; later merges wait for
# the next day or for `swap`. `touch ~/.wenlan-dev/swap-every-merge` brings back a
# swap per merge.
#
# Healthy means: /api/health answers AND the process listening on the port is
# this build's own wenlan-server. The version string alone cannot tell a
# release-tag build from the app's daemon.
#
# Data safety: before every swap the service is unloaded, the script measures
# that no wenlan-server is left running on the real data, and the data root,
# ~/.wenlan and an outside pages folder are copied as APFS clones (instant, no
# extra space until files change). The last $KEEP_BACKUPS copies are kept, and
# the copy taken before the first dev build is kept forever in stable/. A
# build that does not come up healthy is replaced by the previous build; if
# that one also fails on the current data, the backup taken just before the
# swap is put back (the broken data is kept aside, never deleted). A build
# that failed is not retried until main moves (or `update --force`).
#
# A tried PR runs with its own HOME and WENLAN_DATA_DIR under
# ~/.wenlan-dev/pr/<N>, on its own port, with autostart off, sources and
# watched folders cleared, and the daemon must report the copy as its data
# root. Building a PR runs its build scripts as you, so only try PRs you trust.
#
# Previews: after each `update` the watcher also runs `previews`. Every open
# PR whose branch lives in this repository (so only people who may push here;
# never a fork), is not a draft or the release PR, and changed in the last
# $PREVIEW_DAYS days gets a tried copy at http://127.0.0.1:<7900 + N % 90>/,
# rebuilt when the PR gets a new commit and started again after a restart.
# A PR that changes only scripts, tests, docs or CI gets none: it would look like main
# (it still counts as one of the newest $MAX_PREVIEWS). A PR tried by hand comes
# before the newest ones and keeps its copy until it closes or `try-stop`. It is
# rebuilt on new commits like the others: a draft, a fork's PR or one left alone
# for $PREVIEW_DAYS days keeps the copy it has.
# One PR is built per round, so main's own update never waits long; the
# newest $MAX_PREVIEWS PRs get one. `status` lists them without building. A
# PR that merged or closed, or that no longer gets a preview, has its server
# stopped and its copy, worktree and build removed. When GitHub cannot be
# asked, nothing is built or removed.
# All tried PRs share one person key of their own (never the real one), so a
# browser connected to one preview with `try-open` stays connected to the
# others. `touch ~/.wenlan-dev/previews.off` turns previews off.
#
# Nightly product check: after each `update` the watcher also runs `nightly`.
# Once a day, between 2 and 5 AM local time, and at any other hour while merges are
# held for a release that has no result yet, it starts
# scripts/product-check.sh from main's own copy (so a PR can't change its own
# checks) on main's live build: once on a fresh setup and once on a copy of
# your setup that never writes the real folders. The result goes to the Wenlan
# page "Nightly product check" and to a status on main's commit; a daily cloud
# workflow says so when a night was missed. Each night's results are in
# ~/wenlan-real-copy/product-check/<time>-<number>/, its log in
# ~/.wenlan-dev/product-check/<date>/. `touch ~/.wenlan-dev/product-check.off`
# turns it off.
#
# Disk: main and every preview build into ONE cargo target folder,
# $DEV_ROOT/cargo-target (or WENLAN_DEV_CARGO_TARGET when set), so N previews do not
# each hold a full build. Wenlan's own crates are dropped from it before each
# build (a PR never links another PR's compiled code) and cargo's incremental
# data after it. No build of main or of a PR starts while less than
# $MIN_FREE_GB GB is free. Before skipping, the script frees space itself, in
# this fixed order, each step tried once, stopping as soon as enough is free:
# main's old build folder, incremental data, Wenlan's own crates in the build
# folder, old builds of main (all but the live and the
# previous one). If still low the build is skipped, the log says so with a warning, one
# notification is shown until space is back, and `status` prints the reason.
# It never asks the person to delete anything. Every round also removes backups
# past the newest $KEEP_BACKUPS and leftover per-PR build folders (`cleanup`
# runs that by hand).
#
# macOS only. Runs under the system bash 3.2.
set -euo pipefail

DEV_ROOT="${WENLAN_DEV_ROOT:-$HOME/.wenlan-dev}"
REPO_URL="${WENLAN_DEV_REPO:-https://github.com/wenlan-app/wenlan.git}"
KEEP_BACKUPS="${WENLAN_DEV_KEEP_BACKUPS:-7}"
MAX_PREVIEWS="${WENLAN_DEV_MAX_PREVIEWS:-6}"
PREVIEW_DAYS="${WENLAN_DEV_PREVIEW_DAYS:-14}"
# Free space a build needs. A GUESS to be measured on the Mac: one cold build of
# the four binaries leaves about 20 GB in the target folder (measured on the
# Linux build container, debug profile), builds run one at a time in the shared
# folder, and the built copy plus a few kept builds of main need room too, so
# 40 GB is that figure with a wide margin. Override with WENLAN_DEV_MIN_FREE_GB.
MIN_FREE_GB="${WENLAN_DEV_MIN_FREE_GB:-40}"
[[ $MIN_FREE_GB =~ ^(0|[1-9][0-9]*)$ ]] || MIN_FREE_GB=40
APP_CLI="${WENLAN_DEV_APP_CLI:-/Applications/Wenlan.app/Contents/MacOS/wenlan}"
# One build folder for main and every preview (see "Disk" above). An ambient
# CARGO_TARGET_DIR is ignored on purpose: this folder is trimmed, so it must be
# one this script owns.
SHARED_TARGET="${WENLAN_DEV_CARGO_TARGET:-$DEV_ROOT/cargo-target}"
# A relative override would resolve against whatever folder cargo runs in.
[[ $SHARED_TARGET == /* ]] || SHARED_TARGET="$DEV_ROOT/cargo-target"
export CARGO_TARGET_DIR="$SHARED_TARGET"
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
PREVIEW_KEY="$DEV_ROOT/preview-person.key"
BINS="wenlan wenlan-server wenlan-mcp wenlan-tray"

say() {
  mkdir -p "$DEV_ROOT"
  printf '%s %s\n' "$(date '+%Y-%m-%d %H:%M:%S')" "$*" | tee -a "$LOG" >&2
}
notify() {
  # One macOS notification per outcome. Never fails the run.
  local text=${1//\"/\'}
  "${WENLAN_DEV_OSASCRIPT:-/usr/bin/osascript}" -e "display notification \"$text\" with title \"Wenlan dev\"" \
    >/dev/null 2>&1 || true
}
die() { say "error: $*"; notify "$*"; exit 1; }

# Removes $1, which must lie inside the dev root, also when every link on
# the way is followed. Copies of the library can hold read-only folders (a
# session's artifacts) that plain `rm -rf` cannot empty, so those are made
# writable first. A link is removed, never followed.
remove_tree() {
  local dir=${1%/} parent root
  case "$dir" in
    */../* | */..) say "refusing to remove $dir: not a plain path"; return 1 ;;
    "$DEV_ROOT"/?*) ;;
    *) say "refusing to remove $dir: not inside $DEV_ROOT"; return 1 ;;
  esac
  [[ -e $dir || -L $dir ]] || return 0
  # A folder on the way may be a link to somewhere else (pr/<n> made by
  # hand); compare where the parent really is.
  parent=$(cd "${dir%/*}" 2>/dev/null && pwd -P) || parent=""
  root=$(cd "$DEV_ROOT" 2>/dev/null && pwd -P) || root=""
  case "$parent/" in
    "$root"/*) [[ -n $root ]] || parent="" ;;
    *) parent="" ;;
  esac
  if [[ -z $parent ]]; then
    say "refusing to remove $dir: a link on the way leads out of $DEV_ROOT"
    return 1
  fi
  if [[ -L $dir ]]; then rm -f "$dir"; return; fi
  # One chmod per folder, before find reads it, so a folder it could not
  # list is opened first.
  find "$dir" -type d ! -perm -u+rwx -exec chmod u+rwx {} \; 2>/dev/null || true
  rm -rf "$dir" 2>>"$LOG" || true
  [[ ! -e $dir && ! -L $dir ]]
}

# Free space under the dev root in KB; prints nothing when it cannot be measured.
free_kb() {
  local kb
  kb=$(df -Pk "$DEV_ROOT" 2>/dev/null | awk 'NR == 2 { print $4 }') || kb=""
  [[ $kb =~ ^[0-9]+$ ]] && echo "$kb"
  return 0
}

# Whether $1 is a folder this script may trim: inside DEV_ROOT (never DEV_ROOT
# or $HOME itself) or exactly the WENLAN_DEV_CARGO_TARGET override, and shaped
# like a cargo target folder (release/ or debug/ inside, or CACHEDIR.TAG).
trim_target_ok() {
  local t=${1%/}
  [[ -n $t && $t != / && $t != "$DEV_ROOT" && $t != "$HOME" ]] || return 1
  case "$t" in
    "$DEV_ROOT"/*) ;;
    *) [[ -n ${WENLAN_DEV_CARGO_TARGET:-} && $t == "${WENLAN_DEV_CARGO_TARGET%/}" ]] || return 1 ;;
  esac
  [[ $t != *..* ]] || return 1
  [[ -d $t/release || -d $t/debug || -f $t/CACHEDIR.TAG ]]
}

# Removes cargo's incremental data from the shared build folder ("incremental")
# and, with "own", Wenlan's own crates too, which are rebuilt every time anyway.
# Third-party crates stay: they are the part worth sharing. Refuses (and says
# so) any folder trim_target_ok does not accept.
trim_target() {
  local mode=$1 t=${CARGO_TARGET_DIR%/} p
  [[ -n $t && -d $t ]] || return 0
  trim_target_ok "$t" || { say "refusing to trim $t: not a build folder of the dev channel"; return 0; }
  for p in "$t"/*/ "$t"/*/*/; do
    [[ -d $p ]] || continue
    rm -rf "${p}incremental" 2>>"$LOG" || true
    [[ $mode == own ]] || continue
    rm -rf "${p}".fingerprint/wenlan* "${p}"build/wenlan* "${p}"deps/*wenlan* 2>>"$LOG" || true
  done
}

# Removes main's own build folder from before the shared one. Never moved into
# the shared folder: CMake refuses a build folder that changed place, so a moved
# llama-cpp-sys-2 fails every build that has to rebuild it. A failure here is
# logged and never stops an update or a preview round.
drop_legacy_target() {
  [[ -d $SRC/target && ! -L $SRC/target ]] || return 0
  # Only cargo output in this script's own clone, and never the folder in use.
  [[ -d $SRC/.git ]] && trim_target_ok "$SRC/target" || return 0
  case "${CARGO_TARGET_DIR%/}/" in "$SRC/target"/*) return 0 ;; esac
  [[ ! $CARGO_TARGET_DIR -ef $SRC/target ]] || return 0
  { remove_tree "$SRC/target" && say "removed main's old build folder $SRC/target"; } \
    || say "could not remove $SRC/target; left it there"
  return 0
}

# Frees space in a fixed list of steps, each tried once and none repeated, until
# MIN_FREE_GB is free; returns 0 when it is. The old build folder of main goes
# first: it can be the largest thing.
free_space() {
  local kb
  enough() { kb=$(free_kb); [[ $kb =~ ^[0-9]+$ ]] && ((kb / 1048576 >= MIN_FREE_GB)); }
  say "warning: low disk; freeing space before a build"
  drop_legacy_target; enough && return 0
  trim_target incremental; enough && return 0
  trim_target own; enough && return 0
  prune_builds "$(link_name current)" "$(link_name previous)" 0; enough && return 0
  return 1
}

# Whether a build may start: 0 = enough free disk, 1 = too little, 2 = could
# not measure (treated as too little). $1 names what is skipped otherwise.
# Too little first frees space (free_space); only if that is not enough is the
# build skipped, with a warning in the log, the reason in `status`, and one
# notification until space is back.
disk_ok() {
  local what=$1 kb msg
  kb=$(free_kb)
  if [[ $kb =~ ^[0-9]+$ ]] && ((kb / 1048576 < MIN_FREE_GB)); then
    free_space || true
    kb=$(free_kb)
  fi
  if [[ ! $kb =~ ^[0-9]+$ ]]; then
    msg="could not measure free disk for $DEV_ROOT; skipping $what"
  elif ((kb / 1048576 < MIN_FREE_GB)); then
    msg="only $((kb / 1048576)) GB free, under the $MIN_FREE_GB GB a build needs; skipping $what"
  else
    rm -f "$DEV_ROOT/low-disk"
    return 0
  fi
  say "warning: $msg"
  if [[ ! -f $DEV_ROOT/low-disk ]]; then
    notify "Dev builds are paused: $msg"
  fi
  echo "$msg" >"$DEV_ROOT/low-disk"
  [[ $kb =~ ^[0-9]+$ ]] && return 1
  return 2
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

health_data_root() {
  local port=${1:-$PORT}
  curl -fsS -m 3 "http://127.0.0.1:$port/api/health" 2>/dev/null \
    | sed -n 's/.*"data_root"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' || true
}

# Tri-state listener probe. Prints the executable path of the process
# listening on the port. Returns 0 = found, 1 = nothing listens, 2 = could not
# measure. lsof's status 1 means both "no match" and "error", so stderr is
# merged and only silence-with-1 counts as nothing listening.
listener_exe() {
  local port=${1:-$PORT} out rc=0 pid exe found=""
  out=$(lsof -w -nP -iTCP:"$port" -sTCP:LISTEN -t 2>&1) || rc=$?
  if [[ $rc -eq 1 && -z $out ]]; then return 1; fi
  [[ $rc -eq 0 && -n $out ]] || return 2
  # Several pids (IPv4 and IPv6, or an inherited socket) are fine when they
  # are all the same program; anything else is "could not measure".
  for pid in $out; do
    [[ $pid =~ ^[0-9]+$ ]] || return 2
    exe=$(ps -p "$pid" -o comm= 2>/dev/null) || return 2
    [[ -n $exe ]] || return 2
    if [[ -z $found ]]; then
      found=$exe
    elif [[ $exe != "$found" ]]; then
      echo "several programs listen on port $port: $(printf '%s ' $out)" >&2
      return 2
    fi
  done
  printf '%s\n' "$found"
}

# Tri-state: 0 = a wenlan-server has a file under the real data root open,
# 1 = none does, 2 = could not measure. Isolated dev and test daemons on
# their own data folders do not count.
real_server_running() {
  local out rc=0 pid files frc
  out=$(pgrep -x wenlan-server 2>&1) || rc=$?
  if [[ $rc -eq 1 && -z $out ]]; then return 1; fi
  [[ $rc -eq 0 ]] || return 2
  for pid in $out; do [[ $pid =~ ^[0-9]+$ ]] || return 2; done
  # One lsof call for all of them (there can be dozens of test daemons).
  frc=0; files=$(lsof -w -a -p "$(printf '%s\n' $out | paste -sd, -)" -Fn 2>/dev/null) || frc=$?
  if printf '%s\n' "$files" | grep -qF "n$DATA_ROOT/"; then return 0; fi
  if [[ $frc -ne 0 ]]; then
    # A non-zero status is fine only when some listed process has exited
    # since pgrep; a live one we could not read is "could not measure".
    for pid in $out; do
      if ps -p "$pid" >/dev/null 2>&1 && ! printf '%s\n' "$files" | grep -qx "p$pid"; then
        return 2
      fi
    done
  fi
  return 1
}

# Waits until the port answers health and is served by executable $1.
wait_served_by() {
  local exe=$1 port=${2:-$PORT} got rc
  for _ in $(seq 1 90); do
    if [[ -n $(health_version "$port") ]]; then
      rc=0; got=$(listener_exe "$port") || rc=$?
      if [[ $rc -eq 0 && $got == "$exe" ]]; then return 0; fi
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
    if [[ -z $pid ]]; then
      # The owner may be between mkdir and writing its pid.
      sleep 2
      pid=$(cat "$LOCK/pid" 2>/dev/null || true)
    fi
    if [[ -n $pid ]] && ps -p "$pid" >/dev/null 2>&1; then
      say "another dev-channel run ($pid) is busy; skipping"
      exit 0
    fi
    [[ -n $pid ]] || die "a dev-channel lock with no owner is in $LOCK; remove it if no run is busy"
    rm -rf "$LOCK"
    mkdir "$LOCK" || { say "another run took the lock; skipping"; exit 0; }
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

require_tools() {
  local tool
  for tool in git pnpm node cargo curl lsof pgrep; do
    command -v "$tool" >/dev/null || die "$tool is not on the watcher's PATH; run 'install' again"
  done
  require_ps
}

# Without ps no server can be told from another, and a running one looks gone.
require_ps() {
  ps -p $$ >/dev/null 2>&1 || die "ps cannot run here (an AI tool's sandbox?); run this outside it"
}

# Builds the checked-out tree in $1 and copies the three binaries to $2.
build_tree() {
  local tree=$1 out=$2 b dir
  # A cold build of the on-device model code needs cmake, which the
  # watcher's PATH (fixed at install) may not hold.
  if ! command -v cmake >/dev/null 2>&1; then
    for dir in /opt/homebrew/bin /usr/local/bin; do
      if [[ -x $dir/cmake ]]; then PATH="$PATH:$dir"; break; fi
    done
  fi
  (
    # Joined: callers test the result, and bash ignores `set -e` there.
    export WENLAN_NO_AUTOSTART=1 CI=1
    cd "$tree" \
      && pnpm install --frozen-lockfile --silent >>"$LOG" 2>&1 \
      && pnpm build:web >>"$LOG" 2>&1 \
      && cargo build --release -p wenlan-server -p wenlan-mcp -p wenlan -p wenlan-tray >>"$LOG" 2>&1
  ) || return 1
  rm -rf "$out.partial"
  mkdir -p "$out.partial"
  local target="${CARGO_TARGET_DIR:-$tree/target}/release"
  for b in $BINS; do
    cp -f "$target/$b" "$out.partial/$b" || return 1
  done
  rm -rf "$out"
  mv "$out.partial" "$out"
}

link_name() { local t; t=$(readlink "$BUILDS/$1" 2>/dev/null) || return 0; basename "$t"; }

# The pages folder from the real config, when it lives outside ~/.wenlan.
external_pages() {
  local pages
  pages=$(sed -n 's/.*"knowledge_path"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' \
    "$DATA_ROOT/config.json" 2>/dev/null | sed -n 1p)
  case "$pages" in
    "" | "$HOME_STATE" | "$HOME_STATE"/*) ;;
    *) printf '%s\n' "$pages" ;;
  esac
}

# Unloads the service and proves nothing still runs on the real data.
# 0 = stopped, 1 = still running after 30 s, 2 = could not measure.
stop_service() {
  local cli=$1 rc
  if [[ -x $cli ]]; then "$cli" background off >>"$LOG" 2>&1 || true; fi
  # `background off` keeps the job loaded (KeepAlive on failure); unload it so
  # a crash-looping build is not relaunched while the data is copied.
  launchctl bootout "gui/$(uid)/$LABEL" >>"$LOG" 2>&1 || true
  for _ in $(seq 1 30); do
    rc=0; nothing_running || rc=$?
    [[ $rc -eq 1 ]] || return "$rc"
    sleep 1
  done
  return 1
}

# 0 = nothing listens on the port or runs on the real data, 1 = something
# does, 2 = could not measure.
nothing_running() {
  local rc=0
  listener_exe >/dev/null || rc=$?
  [[ $rc -eq 0 ]] && return 1
  [[ $rc -eq 1 ]] || return 2
  rc=0; real_server_running || rc=$?
  [[ $rc -eq 0 ]] && return 1
  [[ $rc -eq 1 ]] || return 2
  return 0
}

# Copies directory $1 to $2 (which must not exist): an APFS clone when the
# volume supports it, else a full copy. Symlinks to directories are followed
# at the top. A failed clone is removed before the full copy so nothing nests.
clone_dir() {
  local from=$1 to=$2
  [[ -d $from ]] || return 0
  if ! cp -cRH "$from" "$to" 2>/dev/null; then
    rm -rf "$to"
    cp -RH "$from" "$to" || return 1
  fi
  [[ -d $to ]]
}

# Prints the new backup's folder; a copy that failed is removed again.
backup_data() {
  local dest
  dest="$BACKUPS/$(date '+%Y%m%d-%H%M%S')-$$"
  if ! copy_data_to "$dest"; then
    remove_tree "$dest" || say "could not remove the unfinished backup $dest"
    return 1
  fi
  echo "$dest"
}

# The person's sign-in to GitHub and to their Wenlan account.
SIGN_IN_FILES=(github-sign-in.json account.json)

forget_sign_in() {
  local file
  for file in "${SIGN_IN_FILES[@]}"; do
    rm -f "$1/$file" "$1/.$file".*.tmp || return 1
  done
}

copy_data_to() {
  local dest=$1 pages
  mkdir -p "$dest" || return 1
  clone_dir "$DATA_ROOT" "$dest/data" || return 1
  # A copied sign-in outlives signing out, and an old one put back does not
  # work any more.
  forget_sign_in "$dest/data" || return 1
  clone_dir "$HOME_STATE" "$dest/home-wenlan" || return 1
  pages=$(external_pages)
  if [[ -n $pages && -d $pages ]]; then
    clone_dir "$pages" "$dest/pages" || return 1
    printf '%s\n' "$pages" >"$dest/pages.path"
  fi
  [[ ! -d $DATA_ROOT || -d $dest/data ]]
}

# Keeps the newest $KEEP_BACKUPS backups (names sort by time) and the one
# written last (a clock that was wrong can name old backups as newer);
# removes the rest. Slow, so never while Wenlan is stopped: `tidy` calls it. Only names this script gives a
# backup count; anything else in the folder is left alone. macOS `head` has
# no negative counts.
prune_backups() {
  local keep="" old removed=0 keep_n=$KEEP_BACKUPS
  [[ $keep_n =~ ^[0-9]+$ && $keep_n -ge 1 ]] || keep_n=1
  [[ -d $BACKUPS ]] || return 0
  old=$(ls -1t "$BACKUPS" | { grep -E '^[0-9]{8}-[0-9]{6}-[0-9]+$' || true; } | sed -n 1p) || old=""
  [[ -z $old ]] || keep="$BACKUPS/$old"
  for old in $(ls -1 "$BACKUPS" | { grep -E '^[0-9]{8}-[0-9]{6}-[0-9]+$' || true; } \
    | sort -r | tail -n "+$((keep_n + 1))"); do
    [[ (-d $BACKUPS/$old || -L $BACKUPS/$old) && $BACKUPS/$old != "$keep" ]] || continue
    if remove_tree "$BACKUPS/$old"; then
      removed=$((removed + 1))
    else
      say "could not remove the old backup $BACKUPS/$old"
    fi
  done
  [[ $removed -eq 0 ]] || say "removed $removed backup(s) past the newest $keep_n"
}

# Puts the backup back. Every folder is first copied next to its target;
# only when all copies succeeded are the current folders moved aside and the
# copies moved in, so a failed copy changes nothing. Writes that CLI and MCP
# queued in the outbox while the daemon was down are carried over.
restore_backup() {
  local src=$1 aside i from to
  local froms=() tos=() names=()
  if [[ -d $src/data ]]; then froms+=("$src/data"); tos+=("$DATA_ROOT"); names+=(data); fi
  if [[ -d $src/home-wenlan ]]; then froms+=("$src/home-wenlan"); tos+=("$HOME_STATE"); names+=(home-wenlan); fi
  if [[ -f $src/pages.path && -d $src/pages ]]; then froms+=("$src/pages"); tos+=("$(cat "$src/pages.path")"); names+=(pages); fi
  [[ ${#froms[@]} -gt 0 ]] || return 1
  for i in "${!froms[@]}"; do
    rm -rf "${tos[$i]}.restoring"
    if ! clone_dir "${froms[$i]}" "${tos[$i]}.restoring"; then
      for i in "${!tos[@]}"; do rm -rf "${tos[$i]}.restoring"; done
      return 1
    fi
  done
  aside="$DEV_ROOT/broken-$(date '+%Y%m%d-%H%M%S')"
  mkdir -p "$aside"
  for i in "${!tos[@]}"; do
    to=${tos[$i]}
    if [[ -d $to ]]; then mv "$to" "$aside/${names[$i]}"; fi
    mv "$to.restoring" "$to"
  done
  # Backups leave the sign-in out, so the one of now stays.
  for file in "${SIGN_IN_FILES[@]}"; do
    if [[ -f $aside/data/$file && -d $src/data ]]; then
      mv "$aside/data/$file" "$DATA_ROOT/" || say "could not keep the sign-in; sign in again"
    fi
  done
  # Carry over queued writes newer than the backup.
  if [[ -d $aside/data/outbox && -d $src/data ]]; then
    mkdir -p "$DATA_ROOT/outbox"
    # Only queued requests at the top level: not rejected ones (failed/),
    # receipts, or half-written temp files.
    find "$aside/data/outbox" -maxdepth 1 -type f -name '*.json' ! -name '.tmp-*' \
      ! -name '*.receipt.json' -newer "$src/data" -exec cp -p {} "$DATA_ROOT/outbox/" \; 2>/dev/null \
      || say "could not carry over queued writes; they are in $aside"
  fi
  say "restored data from $src; anything the failed build wrote is only in $aside"
}

# Points ~/.wenlan/bin at build dir $1 and registers the service from it.
# Whether it came up is decided by wait_served_by, not by this exit status.
start_from() {
  local dir=$1 b
  mkdir -p "$HOME_STATE/bin"
  for b in $BINS; do
    # A build made before a binary joined BINS (a rollback target) has no
    # copy of it: keep the one in place rather than link to nothing.
    if [[ -e $dir/$b ]]; then
      ln -sfn "$dir/$b" "$HOME_STATE/bin/$b"
    fi
  done
  "$dir/wenlan" background on >>"$LOG" 2>&1 || say "background on reported a failure for $dir"
}

# Starts whatever ran before this run, after a refusal that changed nothing.
start_live_again() {
  local live=$1
  if [[ -n $live && -d $BUILDS/$live ]]; then start_from "$BUILDS/$live"; else stable_restore_files; fi
}

# Today's swap was already made (or tried and rolled back) and nobody asked for another.
swapped_today() {
  [[ ! -e $DEV_ROOT/swap-every-merge && ! -e $DEV_ROOT/swap-now && ! -e $DEV_ROOT/swap-taken ]] \
    && [[ $(tail -1 "$DEV_ROOT/changes.log" 2>/dev/null) == "$(date +%Y-%m-%d) "* ]]
}

# Leaves a note for the watcher instead of swapping here: its rounds take minutes, and
# a caller may run where ps or launchctl cannot.
cmd_swap() {
  [[ -d $STABLE ]] || die "run 'install' first"
  [[ -f $HOME/Library/LaunchAgents/$WATCH_LABEL.plist ]] || die "the watcher is off; run 'install' first"
  touch "$DEV_ROOT/swap-now"
  say "main goes live on the watcher's next round (every 5 minutes, plus the build); see 'status'"
}

cmd_update() {
  require_macos
  require_tools
  lock
  [[ -d $STABLE ]] || die "run 'install' first"
  ensure_src
  # Claimed before main is read: one asked for during this run waits for the next round.
  [[ ! -e $DEV_ROOT/swap-now ]] || mv -f "$DEV_ROOT/swap-now" "$DEV_ROOT/swap-taken"
  git -C "$SRC" fetch --quiet origin main
  local sha short live previous force=${1:-} rc=0
  sha=$(git -C "$SRC" rev-parse origin/main)
  short=${sha:0:8}
  live=$(link_name current)
  previous=$(link_name previous)
  if [[ -f $DEV_ROOT/failed-$short && $force != --force ]]; then
    # Main's head failed before: do not try it again, but keep the live build
    # serving (the app or a reboot may have replaced it).
    rm -f "$DEV_ROOT/swap-taken"
    [[ -n $live ]] || exit 0
    short=$live
    sha=$live
  elif [[ -n $live && $live != "$short" && $force != --force ]] && swapped_today; then
    short=$live
    sha=$live
  fi
  if [[ $live == "$short" && $force != --force ]]; then
    rm -f "$DEV_ROOT/swap-taken"
    # Main has not moved. Take the service back if something replaced it.
    local got
    got=$(listener_exe) || rc=$?
    if [[ $rc -eq 0 && $got == "$BUILDS/$short/wenlan-server" ]]; then exit 0; fi
    [[ $rc -eq 2 ]] && die "could not tell what serves port $PORT; nothing changed"
    say "service is not on $short; taking it back"
  else
    drop_legacy_target
    disk_ok "the build of main $short" || exit 0
    say "building main $short"
    git -C "$SRC" checkout --quiet --force "$sha"
    git -C "$SRC" clean -fdq -e target -e node_modules
    trim_target own
    if ! build_tree "$SRC" "$BUILDS/$short"; then
      touch "$DEV_ROOT/failed-$short"
      trim_target incremental
      die "main $short did not build; staying on ${live:-stable} (log: $LOG)"
    fi
    trim_target incremental
  fi

  local backup try
  for try in 1 2 3; do
    rc=0; stop_service "$HOME_STATE/bin/wenlan" || rc=$?
    if [[ $rc -ne 0 ]]; then
      start_live_again "$live"
      die "a Wenlan daemon is still running on your data (or it could not be checked); nothing changed"
    fi
    backup=$(backup_data) || backup=""
    # An AI tool, the app or `wenlan open` can start the old build again while
    # the copy runs. That copy is not safe to go back to (or failed), and the
    # new build would find the port taken: stop it and copy again.
    rc=0; nothing_running || rc=$?
    if [[ $rc -eq 0 ]]; then
      [[ -z $backup ]] || break
      start_live_again "$live"
      die "the backup failed (disk full?); nothing changed"
    fi
    if [[ -n $backup ]]; then
      remove_tree "$backup" || say "could not remove the unfinished backup $backup"
    fi
    if [[ $try -eq 3 ]]; then
      start_live_again "$live"
      die "Wenlan was started again during the backup (or it could not be checked) three times; nothing changed, will retry"
    fi
    say "Wenlan was started again during the backup; stopping it and copying again"
  done
  say "backup: $backup"
  if [[ ! -d $STABLE/snapshot ]]; then
    # The copy from before the first dev build is never pruned.
    clone_dir "$backup" "$STABLE/snapshot" || say "could not keep the pre-dev snapshot"
  fi

  start_from "$BUILDS/$short"
  if wait_served_by "$BUILDS/$short/wenlan-server"; then
    if [[ -n $live && $live != "$short" ]]; then ln -sfn "$BUILDS/$live" "$BUILDS/previous"; fi
    ln -sfn "$BUILDS/$short" "$BUILDS/current"
    rm -f "$DEV_ROOT/failed-$short" "$DEV_ROOT/swap-taken"
    local what
    what=$(git -C "$SRC" log -1 --format=%s "$sha")
    if [[ -n $live && $live != "$short" ]] && git -C "$SRC" cat-file -e "$live" 2>/dev/null; then
      what=$(git -C "$SRC" log --format='%s' "$live..$sha" | sed -n 1,3p | paste -sd ';' -)
    fi
    # Taking the service back is not a new build and doesn't use up today's swap.
    [[ $live == "$short" ]] || echo "$(date '+%Y-%m-%d %H:%M') $short $what" >>"$DEV_ROOT/changes.log"
    say "live on main $short"
    notify "Now on main: $what"
    prune_builds "$short" "$(link_name previous)"
    # The watcher runs an installed copy of this script; keep it on main's.
    # Only a copy that the system bash can parse replaces it; the old one is
    # kept as .prev.
    if [[ -f $SRC/scripts/dev-channel.sh && -f $DEV_ROOT/dev-channel.sh ]] \
      && ! cmp -s "$SRC/scripts/dev-channel.sh" "$DEV_ROOT/dev-channel.sh"; then
      if /bin/bash -n "$SRC/scripts/dev-channel.sh" 2>>"$LOG"; then
        cp -f "$DEV_ROOT/dev-channel.sh" "$DEV_ROOT/dev-channel.sh.prev"
        cp -f "$SRC/scripts/dev-channel.sh" "$DEV_ROOT/dev-channel.sh.new" \
          && mv -f "$DEV_ROOT/dev-channel.sh.new" "$DEV_ROOT/dev-channel.sh" \
          && say "watcher script updated from main"
      else
        notify "main's dev-channel script does not parse; the watcher keeps its current copy"
      fi
    fi
    return 0
  fi

  local other
  rc=0; other=$(listener_exe) || rc=$?
  if [[ $rc -eq 0 && $other != "$BUILDS/$short/wenlan-server" ]]; then
    # Something else took the port during the swap (the desktop app's own
    # daemon). The data is fine; try again next round.
    die "port $PORT was taken by $other during the swap; will retry"
  fi
  touch "$DEV_ROOT/failed-$short"
  rm -f "$DEV_ROOT/swap-taken"
  [[ $live == "$short" ]] || echo "$(date '+%Y-%m-%d %H:%M') $short did not start; went back" >>"$DEV_ROOT/changes.log"
  say "main $short did not come up healthy; rolling back"
  rc=0; stop_service "$BUILDS/$short/wenlan" || rc=$?
  [[ $rc -eq 0 ]] || die "main $short failed and will not stop; data left as is and Wenlan may be off. Run 'stable' or look at $LOG"
  # The build to go back to: the live one, or the previous one when the live
  # one is the build that just failed.
  local back=$live
  if [[ $back == "$short" ]]; then back=$previous; fi
  if [[ -n $back && -d $BUILDS/$back ]]; then
    start_from "$BUILDS/$back"
    if wait_served_by "$BUILDS/$back/wenlan-server"; then
      ln -sfn "$BUILDS/$back" "$BUILDS/current"
      die "main $short failed its health check; back on $back"
    fi
    rc=0; stop_service "$BUILDS/$back/wenlan" || rc=$?
    [[ $rc -eq 0 ]] || die "neither build stays up and one will not stop; data left as is and Wenlan may be off. Run 'stable'"
  fi
  if ! restore_backup "$backup"; then
    start_live_again "$back"
    die "main $short failed and the backup could not be copied back; nothing was moved and $backup is intact"
  fi
  if [[ -n $back && -d $BUILDS/$back ]]; then
    start_from "$BUILDS/$back"
    ln -sfn "$BUILDS/$back" "$BUILDS/current"
    wait_served_by "$BUILDS/$back/wenlan-server" \
      || { rm -f "$BUILDS/current"; stable_restore_files; die "main $short failed; data restored, but $back would not start either, so stable was put back"; }
  else
    rm -f "$BUILDS/current"
    stable_restore_files
  fi
  die "main $short failed its health check; data restored from the backup taken just before (see $LOG for where the failed build's writes are)"
}

# Old builds: keep $1, $2, and the three newest others. Only real
# directories: `current` and `previous` are links, and a trailing-slash rm of
# a link would empty the build it points at. Also keep the three newest
# broken-data folders.
prune_builds() {
  local keep1=$1 keep2=$2 keep_n=${3:-3} kept=0 name dir
  for name in $(ls -1t "$BUILDS"); do
    dir="$BUILDS/$name"
    [[ -d $dir && ! -L $dir ]] || continue
    case "$name" in "$keep1" | "$keep2") continue ;; esac
    kept=$((kept + 1))
    if ((kept > keep_n)); then remove_tree "$dir" || say "could not remove $dir"; fi
  done
  kept=0
  for name in $(ls -1t "$DEV_ROOT" | grep '^broken-' || true); do
    kept=$((kept + 1))
    if ((kept > 3)); then remove_tree "${DEV_ROOT:?}/$name" || say "could not remove $DEV_ROOT/$name"; fi
  done
}

# Puts back the ~/.wenlan/bin entries and service saved by `install`.
stable_restore_files() {
  local b cli
  mkdir -p "$HOME_STATE/bin"
  for b in $BINS; do
    if [[ -e $STABLE/bin/$b || -L $STABLE/bin/$b ]]; then
      rm -f "$HOME_STATE/bin/$b"
      cp -P "$STABLE/bin/$b" "$HOME_STATE/bin/$b"
    elif [[ -L $HOME_STATE/bin/$b && $(readlink "$HOME_STATE/bin/$b") == "$BUILDS"/* ]]; then
      rm -f "$HOME_STATE/bin/$b"
    fi
  done
  cli="$HOME_STATE/bin/wenlan"
  [[ -x $cli ]] || cli=$APP_CLI
  launchctl bootout "gui/$(uid)/$LABEL" >>"$LOG" 2>&1 || true
  if [[ -f $STABLE/server.plist ]]; then
    cp "$STABLE/server.plist" "$HOME/Library/LaunchAgents/$LABEL.plist"
    if ! launchctl bootstrap "gui/$(uid)" "$HOME/Library/LaunchAgents/$LABEL.plist" >>"$LOG" 2>&1; then
      if [[ -x $cli ]]; then "$cli" background on >>"$LOG" 2>&1 || true; fi
    fi
  elif [[ -x $cli ]]; then
    "$cli" background on >>"$LOG" 2>&1 || true
  fi
}

# Directories of the tools the watcher needs, resolved to their real place so
# a per-shell folder (fnm) or a moved version does not vanish later.
watcher_path() {
  local tool dir path=""
  for tool in git pnpm node cargo curl lsof pgrep; do
    dir=$(command -v "$tool") || die "cannot find $tool"
    dir=$(cd -P "$(dirname "$dir")" && pwd) || die "cannot find $tool"
    case "$dir" in *fnm_multishells*) die "$tool comes from a per-shell fnm folder; set a default node version first" ;; esac
    case ":$path:" in *":$dir:"*) ;; *) path="${path:+$path:}$dir" ;; esac
  done
  printf '%s:/usr/bin:/bin:/usr/sbin:/sbin\n' "$path"
}

xml_escape() { printf '%s\n' "$1" | sed -e 's/&/\&amp;/g' -e 's/</\&lt;/g' -e 's/>/\&gt;/g'; }

cmd_install() {
  require_macos
  require_tools
  mkdir -p "$DEV_ROOT" "$BUILDS" "$BACKUPS"
  if [[ ! -d $STABLE ]]; then
    local b part="$DEV_ROOT/stable.partial"
    rm -rf "$part"
    mkdir -p "$part/bin"
    for b in $BINS; do
      if [[ -e $HOME_STATE/bin/$b || -L $HOME_STATE/bin/$b ]]; then
        cp -P "$HOME_STATE/bin/$b" "$part/bin/$b"
      fi
    done
    if [[ -f $HOME/Library/LaunchAgents/$LABEL.plist ]]; then
      cp "$HOME/Library/LaunchAgents/$LABEL.plist" "$part/server.plist"
    fi
    mv "$part" "$STABLE"
    say "saved the stable setup ($(health_version))"
  fi
  local script_copy="$DEV_ROOT/dev-channel.sh" path plist
  cp -f "${BASH_SOURCE[0]}" "$script_copy"
  chmod +x "$script_copy"
  path=$(watcher_path)
  plist="$HOME/Library/LaunchAgents/$WATCH_LABEL.plist"
  cat >"$plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>$WATCH_LABEL</string>
  <key>ProgramArguments</key>
  <array><string>/bin/bash</string><string>$(xml_escape "$script_copy")</string><string>update</string></array>
  <key>EnvironmentVariables</key>
  <dict>
    <key>PATH</key><string>$(xml_escape "$path")</string>
    <key>WENLAN_NO_AUTOSTART</key><string>1</string>
  </dict>
  <key>StartInterval</key><integer>300</integer>
  <key>RunAtLoad</key><true/>
  <key>LowPriorityIO</key><true/>
  <key>Nice</key><integer>10</integer>
  <key>StandardOutPath</key><string>$(xml_escape "$DEV_ROOT/watcher.out")</string>
  <key>StandardErrorPath</key><string>$(xml_escape "$DEV_ROOT/watcher.out")</string>
</dict>
</plist>
PLIST
  launchctl bootout "gui/$(uid)/$WATCH_LABEL" >/dev/null 2>&1 || true
  launchctl bootstrap "gui/$(uid)" "$plist"
  say "watcher on: checks every 5 minutes, puts main in once a day"
}

cmd_stable() {
  require_macos
  lock
  [[ -d $STABLE ]] || die "dev channel was never installed"
  launchctl bootout "gui/$(uid)/$WATCH_LABEL" >/dev/null 2>&1 || true
  rm -f "$HOME/Library/LaunchAgents/$WATCH_LABEL.plist"
  local rc=0
  stop_service "$HOME_STATE/bin/wenlan" || rc=$?
  [[ $rc -eq 0 ]] || say "the dev daemon did not stop cleanly; restoring stable anyway"
  stable_restore_files
  rm -f "$BUILDS/current" "$BUILDS/previous"
  local got v
  for _ in $(seq 1 90); do
    v=$(health_version)
    rc=0; got=$(listener_exe) || rc=$?
    if [[ -n $v && $rc -eq 0 && $got != "$BUILDS"/* ]]; then
      say "back on stable $v"
      return 0
    fi
    sleep 1
  done
  say "stable did not come up on the current data."
  say "the copy from before the first dev build is in $STABLE/snapshot."
  say "restore it only if you choose to: newer work since then would be set aside."
  exit 1
}

cmd_status() {
  local v
  v=$(health_version)
  echo "service: ${v:-not answering}"
  echo "live build: $(link_name current) (previous: $(link_name previous))"
  if launchctl print "gui/$(uid)/$WATCH_LABEL" >/dev/null 2>&1; then
    echo "watcher: on"
  else
    echo "watcher: off"
  fi
  if [[ -e $DEV_ROOT/swap-now || -e $DEV_ROOT/swap-taken ]]; then
    echo "next build: asked for, on the watcher's next round"
  elif swapped_today; then
    echo "next build: after midnight, or now with 'swap'"
  fi
  ls "$DEV_ROOT" 2>/dev/null | sed -n 's/^failed-/not retried until main moves: /p'
  if [[ -s $DEV_ROOT/low-disk ]]; then echo "builds paused: $(cat "$DEV_ROOT/low-disk")"; fi
  echo "previews:"
  previews_list
  echo "recent updates:"
  tail -5 "$DEV_ROOT/changes.log" 2>/dev/null || echo "  none yet"
}

pr_port() { echo $((7900 + $1 % 90)); }

pr_data() { echo "$DEV_ROOT/pr/$1/home/Library/Application Support/wenlan"; }

# Whether PR $1's source folder is this script's to use and remove: absent,
# or a worktree of the dev channel's own clone. Another session may have
# built a folder of its own at the same place by hand.
pr_src_is_ours() {
  local src="$DEV_ROOT/pr/$1/src"
  [[ -e $src ]] || return 0
  local common ours
  common=$(git -C "$src" rev-parse --git-common-dir 2>/dev/null) || return 1
  # Compared as real paths: git may spell the same folder another way.
  common=$(cd "$src" 2>/dev/null && cd "$common" 2>/dev/null && pwd -P) || return 1
  ours=$(cd "$SRC/.git" 2>/dev/null && pwd -P) || return 1
  [[ -n $common && $common == "$ours" ]]
}

# Whether PR $1's own build answers on its port.
preview_alive() {
  local base="$DEV_ROOT/pr/$1" port got
  port=$(pr_port "$1")
  [[ -n $(health_version "$port") ]] || return 1
  got=$(listener_exe "$port") || return 1
  [[ $got == "$base/bin/wenlan-server" ]]
}

# Starts PR $1's build on the copy it already has, and checks the daemon
# reports that copy as its data root.
try_start() {
  local n=$1 base="$DEV_ROOT/pr/$1" sandbox="$DEV_ROOT/pr/$1/home" data port root
  data=$(pr_data "$n")
  port=$(pr_port "$n")
  [[ -x $base/bin/wenlan-server && -d $data ]] || die "PR #$n has no build or copy to start"
  try_stop "$n"
  (
    export HOME="$sandbox" WENLAN_DATA_DIR="$data" WENLAN_PORT="$port" WENLAN_NO_AUTOSTART=1
    # In a session of its own: launchd ends a job's whole process group
    # when the watcher's run exits, and the preview must outlive that run.
    nohup /usr/bin/python3 -c 'import os, sys
try:
    os.setsid()
except OSError:
    pass
os.execv(sys.argv[1], sys.argv[1:])' "$base/bin/wenlan-server" >"$base/server.log" 2>&1 &
    echo $! >"$base/server.pid"
  )
  if ! wait_served_by "$base/bin/wenlan-server" "$port"; then
    try_stop_quiet "$n"
    die "PR #$n did not come up (log: $base/server.log)"
  fi
  root=$(health_data_root "$port")
  if [[ $root != "$data" ]]; then
    try_stop_quiet "$n"
    die "PR #$n reported data root '$root', not its copy; stopped it"
  fi
  # The first tried PR makes the key every later one reuses.
  if [[ ! -f $PREVIEW_KEY && -f $data/person.key ]]; then
    (umask 077; cp "$data/person.key" "$PREVIEW_KEY")
  fi
}

# Builds PR $1 and starts it on a fresh copy of the real library.
try_run() {
  local n=$1
  ensure_src
  local base="$DEV_ROOT/pr/$n" port
  port=$(pr_port "$n")
  pr_src_is_ours "$n" \
    || die "$base/src was not made by the dev channel; move it away to get a copy of PR #$n"
  mkdir -p "$base"
  git -C "$SRC" fetch --quiet --force origin "pull/$n/head:refs/dev-channel/pr-$n"
  if [[ ! -d $base/src ]]; then
    # Something else may have removed the folder (a cleanup hook) and left
    # git's record of it behind.
    git -C "$SRC" worktree prune >/dev/null 2>&1 || true
    git -C "$SRC" worktree add --quiet --detach "$base/src" "refs/dev-channel/pr-$n"
  else
    git -C "$base/src" checkout --quiet --force --detach "refs/dev-channel/pr-$n"
  fi
  local sha rc
  sha=$(git -C "$base/src" rev-parse HEAD)
  say "building PR #$n (${sha:0:8})"
  # All builds share one target folder. Wenlan's own crates are dropped first,
  # so a PR never links, or runs, another PR's compiled code; outside crates
  # stay, so they are not compiled again.
  trim_target own
  rc=0; build_tree "$base/src" "$base/bin" || rc=$?
  trim_target incremental
  [[ $rc -eq 0 ]] || die "PR #$n did not build (log: $LOG)"

  try_stop "$n"
  rm -f "$base/live-sha"
  # A fresh copy of the real library each time, in a sandbox home.
  local sandbox="$base/home" data pages
  remove_tree "$sandbox" || die "could not remove the old copy of PR #$n"
  data=$(pr_data "$n")
  mkdir -p "$(dirname "$data")"
  clone_dir "$DATA_ROOT" "$data" || die "could not copy the library for PR #$n"
  # Never the real person key: with it the PR would accept the browser your
  # live Wenlan connected, and the PR's code would hold it. Tried PRs share
  # a key of their own instead, so one `try-open` connects a browser to all
  # of them.
  rm -f "$data/person.key"
  if [[ -f $PREVIEW_KEY ]]; then
    (umask 077; cp "$PREVIEW_KEY" "$data/person.key")
  fi
  # Nor the real sign-in: it reaches real repositories, and renewing it or
  # signing out in the copy would end the one your live Wenlan uses.
  forget_sign_in "$data"
  # Shared Spaces name real folders (a Google Drive folder, say) and the
  # repo wiki names a real repository it commits to; the PR's code must
  # never write into them.
  rm -f "$data/shared-spaces.json" "$data/repo-wiki.json"
  pages=$(sed -n 's/.*"knowledge_path"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' \
    "$DATA_ROOT/config.json" 2>/dev/null | sed -n 1p)
  [[ -n $pages ]] || pages="$HOME_STATE/pages"
  rm -rf "$data/pages"
  clone_dir "$pages" "$data/pages" || die "could not copy the pages for PR #$n"
  [[ ! -L $data/pages ]] || die "the copied pages folder is a link; refusing"
  # Links inside the copy would let the PR write through to real files.
  local links
  links=$(find "$data/pages" -type l | wc -l | tr -d ' ')
  if [[ $links != 0 ]]; then
    find "$data/pages" -type l -exec rm -f {} +
    say "left out $links linked item(s) from the copy so the PR cannot reach real files"
  fi
  # Point the copy at the copied pages, and stop it reading or watching any
  # real folder.
  if [[ -f $data/config.json ]]; then
    /usr/bin/python3 - "$data/config.json" "$data/pages" <<'PY' || die "could not adjust the copy's settings"
import json, sys
path, pages = sys.argv[1], sys.argv[2]
with open(path) as f:
    cfg = json.load(f)
cfg["knowledge_path"] = pages
cfg.pop("pending_knowledge_path", None)
for key in ("sources", "watch_paths"):
    if key in cfg:
        cfg[key] = []
with open(path, "w") as f:
    json.dump(cfg, f, indent=2)
PY
  fi
  try_start "$n"
  echo "$sha" >"$base/live-sha"
  say "PR #$n is running on a copy of your library at http://127.0.0.1:$port/"
}

# Opens PR $1's copy in the browser, connected as the person of that copy.
try_open() {
  local n=$1 base="$DEV_ROOT/pr/$1" port
  port=$(pr_port "$n")
  HOME="$base/home" WENLAN_DATA_DIR="$(pr_data "$n")" WENLAN_HOST="http://127.0.0.1:$port" \
    WENLAN_NO_AUTOSTART=1 "$base/bin/wenlan" open || echo "open http://127.0.0.1:$port/"
}

cmd_try() {
  require_macos
  require_tools
  local n=${1:?usage: try <PR number>}
  [[ $n =~ ^[0-9]+$ ]] || die "PR number must be a number"
  lock
  # A copy tried by hand is yours to keep: `previews` no longer removes it
  # while the PR stays open.
  disk_ok "PR #$n" || die "not enough free disk to build PR #$n; see $LOG"
  if pr_src_is_ours "$n"; then mkdir -p "$DEV_ROOT/pr/$n"; touch "$DEV_ROOT/pr/$n/by-hand"; fi
  try_run "$n"
  try_open "$n"
}

cmd_try_open() {
  require_macos
  local n=${1:?usage: try-open <PR number>}
  [[ $n =~ ^[0-9]+$ ]] || die "PR number must be a number"
  preview_alive "$n" || die "PR #$n has no running copy; run 'try $n' or 'previews' first"
  try_open "$n"
}

# This PR's own running servers: the one in server.pid, and the one that holds its port
# when that file is gone. Only by their program: the file outlives a restart of the
# Mac, and by then the number may belong to the live service or another preview.
preview_pids() {
  local base="$DEV_ROOT/pr/$1" pid
  { cat "$base/server.pid" 2>/dev/null; lsof -w -nP -iTCP:"$(pr_port "$1")" -sTCP:LISTEN -t 2>/dev/null; } | sort -u \
    | while read -r pid; do
      [[ $pid =~ ^[0-9]+$ && $(ps -p "$pid" -o comm= 2>/dev/null) == "$base/bin/wenlan-server" ]] && echo "$pid"
    done || true
}

# The pid file goes only once the server is really gone, so a later round can try again.
try_stop_quiet() {
  local pids
  require_ps
  pids=$(preview_pids "$1")
  if [[ -n $pids ]]; then
    # shellcheck disable=SC2086
    kill $pids 2>/dev/null || true
    for _ in $(seq 1 20); do [[ -n $(preview_pids "$1") ]] || break; sleep 0.5; done
  fi
  [[ -n $(preview_pids "$1") ]] || rm -f "$DEV_ROOT/pr/$1/server.pid"
}

# For what must not go on beside it: an old server would answer for a new build.
try_stop() {
  try_stop_quiet "$1"
  [[ -z $(preview_pids "$1") ]] || die "PR #$1's server did not stop"
}

cmd_try_stop() {
  local n=${1:?usage: try-stop <PR number>}
  try_stop "$n"
  # From here on it is an ordinary preview, which may go to make room.
  rm -f "$DEV_ROOT/pr/$n/by-hand"
  [[ ! -d $DEV_ROOT/pr/$n ]] || touch "$DEV_ROOT/pr/$n/auto"
  say "PR #$n stopped (while the PR is among the newest, the next round starts it again)"
}

# Runs a command for at most SECONDS: then TERM, and a minute later KILL for its
# process group. A bare `alarm` does not stop gh, which ignores that signal.
limited() {
  /usr/bin/perl -e '
    my $most = shift; my $pid = fork; defined $pid or exit 125;
    if (!$pid) { setpgrp; exec @ARGV; exit 127 }
    my $stop; $SIG{$_} = sub { $stop = shift; kill "TERM", $pid } for "INT", "TERM";
    $SIG{ALRM} = sub { kill "TERM", $pid; $SIG{ALRM} = sub { kill "KILL", -$pid }; alarm 60 };
    alarm $most;
    1 while waitpid($pid, 0) != $pid;
    if ($stop) { $SIG{$stop} = "DEFAULT"; kill $stop, $$; sleep 1 }
    exit($? & 127 ? 124 : $? >> 8)' "$@"
}

# Where gh is: the watcher's own PATH may not have it. Empty when it is nowhere.
find_gh() {
  local dir
  command -v gh 2>/dev/null && return 0
  for dir in ${WENLAN_DEV_GH_DIRS-/opt/homebrew/bin /usr/local/bin}; do
    if [[ -x $dir/gh ]]; then echo "$dir/gh"; return 0; fi
  done
}

# Whether PR $1 (its commit $2) changes only scripts, tests, docs or CI: a preview would
# look just like main, and its build takes the whole Mac for minutes. Unknown is no.
pr_shows_nothing() {
  local files
  git -C "$SRC" cat-file -e "$2^{commit}" 2>/dev/null \
    || git -C "$SRC" fetch --quiet origin "pull/$1/head" || return 1
  files=$(git -C "$SRC" diff --name-only --no-renames "origin/main...$2" 2>/dev/null) || return 1
  [[ -n $files ]] || return 1
  # Not through a pipe: grep stops at its first match, and a long list would then fail.
  ! grep -qvE '^(scripts|docs|\.github|\.githooks|\.claude|\.agents)/|^[^/]+\.md$|(^|/)(AGENTS|CLAUDE|REFERENCE)\.md$|\.test\.[a-z]+$' <<<"$files"
}

# Whether PR $1's copy was started by hand with `try`: it stays while the PR is
# open, and gets its place before the newest ones.
is_pinned() { [[ -f $DEV_ROOT/pr/$1/by-hand ]]; }

# Asks GitHub for the open PRs. Prints `open <N>` for each, `want <N> <sha>`
# for each one to preview (tried by hand first, then newest change first, at most $MAX_PREVIEWS, no two
# on the same port), and `complete` when the answer held every open PR.
open_prs() {
  local slug json
  slug=$(printf '%s\n' "$REPO_URL" | sed -e 's|.*github\.com[:/]||' -e 's|\.git$||')
  local query="repos/$slug/pulls?state=open&sort=updated&direction=desc&per_page=100" gh
  # Signed in through `gh` when it is there: unsigned calls share 60 an hour
  # with everything else on this Mac, and the watcher alone makes 12.
  gh=$(find_gh)
  json=""
  if [[ -n $gh ]]; then
    # Twenty seconds at most, like curl below: a call that hangs would hold
    # the lock and stop main's own updates.
    json=$(limited 20 "$gh" api "$query" 2>/dev/null) || json=""
  fi
  if [[ -z $json ]]; then
    json=$(curl -fsS -m 20 -H 'Accept: application/vnd.github+json' \
      "https://api.github.com/$query") || return 1
  fi
  local dir pinned=""
  for dir in "$DEV_ROOT"/pr/*/; do
    dir=$(basename "$dir")
    if is_pinned "$dir"; then pinned="$pinned $dir"; fi
  done
  printf '%s' "$json" | /usr/bin/python3 -c '
import json, sys, datetime
slug, most, days = sys.argv[1], int(sys.argv[2]), int(sys.argv[3])
pinned = sys.argv[4].split()
prs = json.load(sys.stdin)
if not isinstance(prs, list):
    sys.exit(1)
now = datetime.datetime.now(datetime.timezone.utc).replace(tzinfo=None)
ports = set()
prs.sort(key=lambda pr: str(pr["number"]) not in pinned)
for pr in prs:
    n, head = int(pr["number"]), pr["head"]
    print("open", n)
    sha = str(head["sha"])
    if pr.get("draft") or not sha.isalnum():
        continue
    if ((head.get("repo") or {}).get("full_name") or "").lower() != slug.lower():
        continue
    if str(head.get("ref", "")).startswith("release-please--"):
        continue
    changed = datetime.datetime.strptime(pr["updated_at"], "%Y-%m-%dT%H:%M:%SZ")
    if (now - changed).days >= days:
        continue
    port = 7900 + n % 90
    if port in ports or len(ports) >= most:
        continue
    ports.add(port)
    print("want", n, sha)
if len(prs) < 100:
    print("complete")
' "$slug" "$MAX_PREVIEWS" "$PREVIEW_DAYS" "$pinned"
}

# Stops PR $1's server and removes its copy, worktree and build.
preview_remove() {
  local n=$1 why=${2:-is closed} base="$DEV_ROOT/pr/$1"
  [[ $n =~ ^[0-9]+$ && -d $base ]] || return 0
  if ! pr_src_is_ours "$n"; then
    say "PR #$n $why, but $base/src was not made by the dev channel; left it in place"
    return 0
  fi
  try_stop_quiet "$n"
  if [[ -n $(preview_pids "$n") ]]; then
    say "PR #$n $why but its server would not stop; left its copy in place"
    return 0
  fi
  git -C "$SRC" worktree remove --force "$base/src" >/dev/null 2>&1 || true
  git -C "$SRC" update-ref -d "refs/dev-channel/pr-$n" >/dev/null 2>&1 || true
  if ! remove_tree "$base"; then
    say "PR #$n $why; its preview was stopped, but $base could not be removed fully"
    return 0
  fi
  say "PR #$n $why; its preview was stopped and removed"
}

# Frees what no round needs: backups past the newest $KEEP_BACKUPS, and PR
# build folders a build left behind (an older version of this script, or a
# run cut short). Runs under the lock, so no build is using them; a running
# preview needs only its bin/ and its copy, never the build folder.
tidy() {
  local dir n t
  prune_backups
  drop_legacy_target
  for dir in "$DEV_ROOT"/pr/*/; do
    n=$(basename "$dir")
    [[ $n =~ ^[0-9]+$ && ! -L ${dir%/} ]] || continue
    pr_src_is_ours "$n" || continue
    for t in target target.seed; do
      [[ -e $dir$t || -L $dir$t ]] || continue
      if remove_tree "$dir$t"; then
        say "PR #$n: removed its build folder $t"
      else
        say "PR #$n: could not remove $dir$t"
      fi
    done
  done
}

cmd_cleanup() {
  require_macos
  lock
  tidy
}

previews_list() {
  local dir n state
  for dir in "$DEV_ROOT"/pr/*/; do
    n=$(basename "$dir")
    [[ $n =~ ^[0-9]+$ && -f $dir/live-sha ]] || continue
    state=stopped
    if preview_alive "$n"; then state=running; fi
    echo "PR #$n  http://127.0.0.1:$(pr_port "$n")/  $(cut -c1-8 "$dir/live-sha")  $state"
  done
}

cmd_previews() {
  require_macos
  require_tools
  lock
  ensure_src
  local list kind n sha base rc dir
  tidy
  if ! list=$(open_prs); then
    say "could not ask GitHub for the open PRs; nothing built or removed"
    # A preview that stopped (a restart of the Mac) still comes back.
    for dir in "$DEV_ROOT"/pr/*/; do
      n=$(basename "$dir")
      [[ $n =~ ^[0-9]+$ && -f $dir/live-sha ]] || continue
      [[ -f $dir/auto ]] || is_pinned "$n" || continue
      if preview_alive "$n"; then continue; fi
      set +e; ( set -e; try_start "$n" ) </dev/null; rc=$?; set -e
      [[ $rc -ne 0 ]] || say "PR #$n preview started again"
    done
    exit 0
  fi
  # Removals first, so a port a closed PR held is free for the build below.
  if printf '%s\n' "$list" | grep -qx complete; then
    for dir in "$DEV_ROOT"/pr/*/; do
      n=$(basename "$dir")
      [[ $n =~ ^[0-9]+$ ]] || continue
      if ! printf '%s\n' "$list" | grep -qx "open $n"; then
        preview_remove "$n" "is closed"
      elif [[ -f $dir/auto ]] && ! is_pinned "$n" && ! printf '%s\n' "$list" | grep -q "^want $n "; then
        # Still open but no longer previewed (a draft now, untouched for
        # weeks, or past the newest ones): its server and build folder
        # must not pile up. A hand-run `try` is left alone.
        preview_remove "$n" "no longer gets a preview"
      fi
    done
  fi
  local built=0
  while read -r kind n sha; do
    [[ $kind == want && $n =~ ^[0-9]+$ ]] || continue
    base="$DEV_ROOT/pr/$n"
    if [[ $(cat "$base/live-sha" 2>/dev/null) == "$sha" ]]; then
      if preview_alive "$n"; then continue; fi
      # Same commit, server gone (a restart): start it on the copy it has.
      # Errors must stop the subshell, which `if ( … )` would not allow; and
      # the subshell must not read the list this loop reads.
      set +e; ( set -e; try_start "$n" ) </dev/null; rc=$?; set -e
      if [[ $rc -eq 0 ]]; then say "PR #$n preview started again"; continue; fi
    fi
    # A commit that failed is left for an hour (the cause may have been the
    # network, not the commit), and one build per round keeps main's own
    # updates from waiting behind a row of PR builds.
    if [[ $(cat "$base/failed-sha" 2>/dev/null) == "$sha" \
      && -n $(find "$base/failed-sha" -mmin -60 2>/dev/null) ]]; then
      continue
    fi
    if ! pr_src_is_ours "$n"; then
      # Said once per commit in the log; no build slot, no notification.
      if [[ $(cat "$base/refused-sha" 2>/dev/null) != "$sha" ]]; then
        say "PR #$n gets no preview: $base/src was not made by the dev channel"
        echo "$sha" >"$base/refused-sha"
      fi
      continue
    fi
    [[ $built -eq 0 ]] || continue
    # The build slot stays free for the next PR.
    if pr_shows_nothing "$n" "$sha" </dev/null; then
      # One built from an earlier commit would show something else.
      is_pinned "$n" || [[ ! -f $base/auto ]] || preview_remove "$n" "changes nothing to see"
      continue
    fi
    # Not counted as a failure: the PR is built once space is back. Later
    # PRs still get their stopped previews started again.
    if ! disk_ok "the preview build of PR #$n"; then built=1; continue; fi
    built=1
    set +e; ( set -e; try_run "$n" ) </dev/null; rc=$?; set -e
    if [[ $rc -eq 0 ]]; then
      rm -f "$base/failed-sha"
      # Marks a copy this command made, as opposed to a hand-run `try`.
      touch "$base/auto"
      notify "PR #$n preview is ready on port $(pr_port "$n")"
    else
      say "PR #$n has no preview for ${sha:0:8}; trying again in an hour or on its next commit"
      mkdir -p "$base"
      echo "$sha" >"$base/failed-sha"
    fi
  done <<<"$list"
  previews_list
}

# The product check's scripts as commit $1 has them, into folder $2, so the watcher's
# next checkout can't change them halfway. Not from the working tree. Names the file
# the commit lacks in `missing`.
check_scripts() {
  local f
  mkdir -p "$2"
  for f in product-check.sh product_check.py product_check_catches.json real-data-copy.sh real-data-copy-seal.py real-data-daemon.sh; do
    missing="scripts/$f"
    git -C "$SRC" show "$1:scripts/$f" >"$2/$f" 2>/dev/null || return 1
  done
  # The web walk is optional: a build from before it existed is still checked, and an
  # older check script would refuse --web-from.
  git -C "$SRC" show "$1:scripts/product_check_web.cjs" >"$2/product_check_web.cjs" 2>/dev/null \
    || rm -f "$2/product_check_web.cjs"
}

# The last release's published build, into folder $1. The last one is the version that
# branch $2 holds (main when not given). Sets `last` (its version) and
# `made` (when, in local time, as the results folders are named).
last_release() {
  local gh
  last="v$(git -C "$SRC" show "origin/${2:-main}:version.txt")" && mkdir -p "$1" || return 1
  gh=$(find_gh)
  # Ten minutes at most: a download can hang.
  limited 600 "${gh:-gh}" release download "$last" --repo wenlan-app/wenlan --pattern wenlan-darwin-arm64.tar.gz --output - \
    | tar -xzf - -C "$1" || return 1
  made=$(git -C "$SRC" log -1 --date=format-local:%Y%m%d-%H%M%S --format=%cd "$last")
}

# The newest backup whose library has an older format than today's; nothing when none has.
older_library() {
  python3 - "$DATA_ROOT" "$BACKUPS" <<'PY'
import glob, os, re, sys


def version(data):
    # PRAGMA user_version from the file's header, so that no library is opened. A change
    # still in the log is missed: then there is no comparison, never a wrong one.
    db = os.path.join(data, "memorydb", "origin_memory.db")
    with open(db, "rb") as f:
        return int.from_bytes(f.read(64)[60:64], "big")


now = version(sys.argv[1])
for folder in sorted(glob.glob(os.path.join(sys.argv[2], "*")), reverse=True):
    if re.fullmatch(r"\d{8}-\d{6}-\d+", os.path.basename(folder)):
        try:
            if version(os.path.join(folder, "data")) < now:
                print(os.path.join(folder, "data"))
                break
        except OSError:
            continue
PY
}

# When the last release's build ($1/last) could not open today's library (its results: $2),
# both it and main's build ($3) are tried on the newest backup in an older format: a change in the
# library is then not taken for a worse build. Sets `same` for the check of main.
same_library() {
  local out=$1 before=$2 bin=$3 check="$1/check/scripts/product-check.sh" data which results found=()
  same=()
  [[ -d $before && ! -f $before/your-setup.json ]] || return 0
  data=$(older_library 2>/dev/null) || data=""
  [[ -n $data ]] || { say "no backup from before the library's new format; comparing with earlier nights"; return 0; }
  for which in "$out/last" "$bin"; do
    # As long as cmd_nightly_check gives the last release.
    limited 5400 /bin/bash "$check" --your-setup --data "$data" --bin "$which" >"$out/same-${#found[@]}.log" 2>&1 || true
    results=$(sed -n 's/^results: //p' "$out/same-${#found[@]}.log")
    if [[ -z $results || ! -f $results/your-setup.json ]]; then
      say "${which##*/}: no result on the older library; see $out/same-${#found[@]}.log"
      # Main's build giving none there is passed on: it stops a release.
      [[ ${#found[@]} -eq 1 ]] || { say "comparing with earlier nights"; return 0; }
      results="$out/no-result"
    fi
    found+=("$results")
  done
  same=(--same-library "${found[@]}")
}

# The release stop's check (docs/RELEASING.md): the same check, today, on the last
# release's published build and then on main's build, which gets the result. With
# `release` it is that branch's build, made here for the check only: main stays live.
cmd_release_check() {
  local line=${1:-main} bin sha last out before embed made missing name same=()
  [[ $line == main || $line == release ]] || die "a release is made from main or release, not from $line"
  # The check makes practice teams, and Wenlan refuses that from an AI tool's shell
  # (AI_TOOL_SHELLS in wenlan-cli), so say so now, not after 45 minutes.
  for name in CLAUDECODE CODEX_SANDBOX CODEX_CI CURSOR_AGENT GEMINI_CLI; do
    [[ -n ${!name:-} ]] || continue
    [[ $line == main ]] || die "an AI tool runs this ($name is set), so its team checks would all be refused; start this from a terminal window you opened yourself (the nightly check compares main only)"
    die "an AI tool runs this ($name is set), so its team checks would all be refused; the nightly check at 2 AM makes the same comparison, or start this from a terminal window you opened yourself"
  done
  [[ $line == main ]] || { require_macos; require_tools; }
  # The build itself, not the link: main may be updated during the hour.
  bin="$BUILDS/$(link_name current)"
  sha=$(git -C "$SRC" rev-parse --verify --quiet "$(link_name current)^{commit}" 2>/dev/null) \
    || die "cannot tell which commit main's build is; run update first"
  git -C "$SRC" fetch --quiet --tags origin main
  [[ $line == main ]] || git -C "$SRC" fetch --quiet origin release:refs/remotes/origin/release --force \
    || die "there is no release branch; nothing to check"
  mkdir -p "$DEV_ROOT/product-check"
  out=$(mktemp -d "$DEV_ROOT/product-check/release.XXXXXX")
  if ! (cd "$SRC" && git show "origin/$line:scripts/release_stop.py" | python3 - --base "origin/$line" --is-current "$sha"); then
    [[ $line == release ]] \
      || die "this Mac's build (${sha:0:8}) is behind main; run 'swap' and wait until 'status' shows main live"
    sha=$(git -C "$SRC" rev-parse origin/release)
    bin="$out/build"
    # In a subshell, so that the watcher waits only for the build, not for the check.
    # The checkout goes back to main's: `update` copies its own script from there.
    (
      lock
      was=$(git -C "$SRC" rev-parse HEAD) \
        && disk_ok "the build of release ${sha:0:8}" \
        && git -C "$SRC" checkout --quiet --force "$sha" \
        && git -C "$SRC" clean -fdq -e target -e node_modules \
        && trim_target own \
        && build_tree "$SRC" "$bin"
      trim_target incremental
      [[ -z $was ]] || git -C "$SRC" checkout --quiet --force "$was"
    ) || true
    [[ -x $bin/wenlan-server ]] || die "release ${sha:0:8} was not built; run it again later (log: $LOG)"
  fi
  check_scripts "$sha" "$out/check/scripts" || die "$line's build has no $missing"
  last_release "$out/last" "$line" || die "could not get the published build of $last"
  embed="$DATA_ROOT/memorydb/fastembed_cache"
  say "release check: first $last, then $line's build ${sha:0:8} ($out)"
  /bin/bash "$out/check/scripts/product-check.sh" --fresh --your-setup --bin "$out/last" --embed-cache "$embed" 2>&1 \
    | tee "$out/last.log"
  before=$(sed -n 's/^results: //p' "$out/last.log")
  [[ -d $before ]] || die "the check of $last did not run; see $out/last.log"
  same_library "$out" "$before" "$bin"
  /bin/bash "$out/check/scripts/product-check.sh" --fresh --your-setup --bin "$bin" --embed-cache "$embed" \
    --web-from "$SRC" --publish --sha "$sha" --since "$last" "$before" "$made" ${same[@]+"${same[@]}"} 2>&1 | tee "$out/main.log"
  before=$(sed -n 's/^results: //p' "$out/main.log")
  [[ -f $before/release ]] || die "the result was not posted; see $out/main.log"
  [[ $bin != "$out/build" ]] || rm -rf "$out/build"
  say "release check: $(cat "$before/release")"
}

# Tonight's check, as cmd_nightly starts it in a session of its own: OUT is the night's
# folder, BIN main's build of commit SHA. The last release's build goes first, so that
# the result also says whether a promise got worse since (the release stop,
# docs/RELEASING.md) and a release of this commit needs no check of its own. When that
# comparison can't be made, main's build is checked without it.
cmd_nightly_check() {
  local out=$1 bin=$2 sha=$3 check embed last="" made="" before="" web=() since=() same=()
  check="$out/check/scripts/product-check.sh"
  embed="$DATA_ROOT/memorydb/fastembed_cache"
  [[ ! -f $out/check/scripts/product_check_web.cjs ]] || web=(--web-from "$SRC")
  # Look-and-wording notes by Astra through Codex, when this build's check has them.
  grep -q -- '--judge)' "$check" && web+=(--judge)
  limited 60 git -C "$SRC" fetch --quiet --tags origin main || true
  if last_release "$out/last"; then
    # An hour and a half at most (it takes about 45 minutes), so that a hang can't cost main its
    # check. A check that did not finish is no comparison: its missing lines would
    # hide the ones that got worse.
    if limited 5400 /bin/bash "$check" --fresh --your-setup --bin "$out/last" --embed-cache "$embed" >"$out/last.log" 2>&1; then
      before=$(sed -n 's/^results: //p' "$out/last.log")
    fi
  fi
  if [[ -n $before && -d $before ]]; then
    same_library "$out" "$before" "$bin"
    since=(--since "$last" "$before" "$made" ${same[@]+"${same[@]}"})
  else
    say "nightly: no result for the last release; not comparing tonight"
  fi
  rm -rf "$out/last"
  /bin/bash "$check" --fresh --your-setup --bin "$bin" --embed-cache "$embed" --publish --sha "$sha" \
    ${web[@]+"${web[@]}"} ${since[@]+"${since[@]}"}
}

# GitHub's answer about this repository's $1, through `gh` when it is there. Fails without one.
github_says() {
  local query gh text=""
  query="repos/$(printf '%s\n' "$REPO_URL" | sed -e 's|.*github\.com[:/]||' -e 's|\.git$||')/$1"
  gh=$(find_gh)
  [[ -z $gh ]] || text=$(limited 20 "$gh" api "$query" 2>/dev/null) || text=""
  [[ -n $text ]] || text=$(curl -fsS -m 20 "https://api.github.com/$query" 2>/dev/null) || return 1
  printf '%s' "$text"
}

# Whether merges are held for a release now (the `merge-hold` label says "Held until
# <UTC time> for v<version>", docs/RELEASING.md) and commit $1 has no comparison with the
# last release yet: a second one could only turn a good result bad. No answer is no.
release_waits_for() {
  local label marks
  label=$(github_says labels/merge-hold) && marks=$(github_says "commits/$1/statuses?per_page=100") || return 1
  /usr/bin/python3 -c '
import datetime, json, re, sys
found = re.fullmatch(r"Held until (\d{4}-\d\d-\d\dT\d\d:\d\d)Z for v\d+\.\d+\.\d+", json.loads(sys.argv[1])["description"])
now = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M")
done = any(s["context"] == "product-check/release" and " since v" in (s["description"] or "") for s in json.loads(sys.argv[2]))
sys.exit(not (found and now < found[1] and not done))' "$label" "$marks" 2>/dev/null
}

# Whether a product check runs now, or may: they share ports, and between its two halves
# a check holds no lock. Four hours is longer than one takes.
check_is_busy() {
  kill -0 "$(cat "$HOME/wenlan-real-copy/product-check/running" 2>/dev/null)" 2>/dev/null \
    || [[ -n $(find "$DEV_ROOT/product-check" -mindepth 1 -maxdepth 2 \( -name started -o -name 'release.*' \) -mmin -240 2>/dev/null) ]]
}

# Whether the build of commit $1 holds what main holds now.
is_main_now() {
  git -C "$SRC" fetch --quiet origin main || return 1
  (cd "$SRC" && git show "origin/main:scripts/release_stop.py" | python3 - --base origin/main --is-current "$1") 2>/dev/null
}

# Starts tonight's product check once, between 2 and 5 AM, in a session of its
# own so it outlives the watcher's run. A release does not wait for the night: while
# merges are held for one, the same check starts at any hour for main's last build, until
# there is a result. WENLAN_DEV_NIGHTLY_HOUR (for tests) replaces the clock's hour.
cmd_nightly() {
  local hour day out bin build sha tries _ missing
  [[ -f $DEV_ROOT/product-check.off ]] && return 0
  hour="${WENLAN_DEV_NIGHTLY_HOUR:-$(date +%H)}"
  hour=$((10#$hour))
  # The build itself, not the link: main may be updated while the check runs.
  build=$(link_name current)
  # Between midnight and 2 AM a release waits for the nightly check.
  ((hour >= 2)) && ! check_is_busy || return 0
  day=$(date +%Y-%m-%d)
  ((hour < 5)) || day="release-$build"
  out="$DEV_ROOT/product-check/$day"
  # Done for tonight once a check has really started (it writes `started` itself,
  # in its own session). A start that died with the watcher's run is tried
  # again on the next round, three times at most.
  [[ -e $out/started && $day != release-* ]] && return 0
  tries=$(cat "$out/tries" 2>/dev/null || echo 0)
  ((tries < 3)) || return 0
  bin="$BUILDS/$build"
  [[ -x $bin/wenlan-server && -f $SRC/scripts/product-check.sh ]] || { say "nightly: no main build or check script yet"; return 0; }
  # The commit of the build being checked: the source tree may already be on a
  # newer main that did not build.
  sha=$(git -C "$SRC" rev-parse --verify --quiet "$build^{commit}" 2>/dev/null || true)
  [[ -n $sha ]] || { say "nightly: cannot tell which commit $build is"; return 0; }
  # For a release only main's last change counts; `swap` puts it live.
  if [[ $day == release-* ]]; then
    release_waits_for "$sha" && is_main_now "$sha" || return 0
    # A check from hours ago that left no result makes room for a new one.
    [[ ! -e $out/started ]] || { chmod -R u+w "$out" && rm -rf "$out" && tries=0; }
  fi
  mkdir -p "$out/check/scripts"
  echo $((tries + 1)) >"$out/tries"
  if ! check_scripts "$sha" "$out/check/scripts"; then
    say "nightly: $build has no $missing; skipped tonight"
    return 0
  fi
  cp "${BASH_SOURCE[0]}" "$out/check/dev-channel.sh"
  say "nightly: product check started ($out)"
  # In a session of its own, so it outlives the watcher's run; launchd ends the
  # run's whole process group when it exits. The child writes `started` only
  # once it is in its new session, and the watcher waits for that before it
  # exits (it once exited first, and the check died with it).
  nohup /usr/bin/python3 -c 'import os, sys
try:
    os.setsid()
except OSError:
    pass
open(sys.argv[1], "w").close()
os.execv(sys.argv[2], sys.argv[2:])' "$out/started" /bin/bash "$out/check/dev-channel.sh" nightly-check "$out" "$bin" "$sha" \
    >"$out/nightly.log" 2>&1 &
  for _ in 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20; do
    [[ -e $out/started ]] && break
    /bin/sleep 0.5
  done
  [[ -e $out/started ]] || say "nightly: the product check did not start; trying again next round"
  # Old nights past two weeks are removed; the Wenlan page keeps the latest.
  # Copies of a real setup can hold read-only folders: make them writable first.
  find "$DEV_ROOT/product-check" -mindepth 1 -maxdepth 1 -type d -mtime +14 -exec chmod -R u+w {} + 2>/dev/null || true
  find "$DEV_ROOT/product-check" -mindepth 1 -maxdepth 1 -type d -mtime +14 -exec rm -rf {} + 2>/dev/null || true
}

case "${1:-}" in
  install) cmd_install; cmd_update --force ;;
  update)
    shift
    # The update runs in a subshell so its exits end only the update; the
    # previews then run from the script file as it is now (a good update may
    # have replaced it).
    set +e; ( set -e; cmd_update "$@" ); rc=$?; set -e
    if [[ -d $STABLE && ! -f $DEV_ROOT/previews.off ]]; then
      /bin/bash "$DEV_ROOT/dev-channel.sh" previews >/dev/null || true
    elif [[ -d $STABLE ]]; then
      /bin/bash "$DEV_ROOT/dev-channel.sh" cleanup >/dev/null 2>&1 || true
    fi
    if [[ -d $STABLE ]]; then
      /bin/bash "$DEV_ROOT/dev-channel.sh" nightly >/dev/null 2>&1 || true
    fi
    exit "$rc"
    ;;
  swap) cmd_swap ;;
  status) cmd_status ;;
  stable) cmd_stable ;;
  try) shift; cmd_try "$@" ;;
  try-stop) shift; cmd_try_stop "$@" ;;
  try-open) shift; cmd_try_open "$@" ;;
  previews) cmd_previews ;;
  cleanup) cmd_cleanup ;;
  nightly) cmd_nightly ;;
  release-check) shift; cmd_release_check "$@" ;;
  nightly-check) shift; cmd_nightly_check "$@" ;; # started by nightly
  *) sed -n '4,32p' "$0"; exit 2 ;;
esac
