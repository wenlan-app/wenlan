#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
#
# Nightly product check: try each line of Qi-Xuan's product intent the way a
# person would, on throwaway setups, and write one dated page that says which
# lines are true, partly true, not yet true, or could not be checked.
#
#   scripts/product-check.sh [--fresh] [--your-setup] --bin DIR
#                            [--embed-cache DIR] [--publish]
#
#   --fresh        a new setup: two AI tools with the same two rules and one
#                  skill in one tool, then `wenlan setup --basic --yes`; plus a
#                  scratch teammate (port 17983) that the memory check joins to
#                  a loopback scratch team on port 18281,
#                  and an install without a search model (port 17985)
#   --your-setup   a private copy of this person's database, pages, AI tools'
#                  rules, skills and Codex agents, and rules sync
#                  (scripts/real-data-copy.sh); never writes the real folders
#   --data DIR     with --your-setup: read the library from this data folder (a backup)
#                  instead of the one in use
#   --bin DIR      folder holding wenlan, wenlan-server and wenlan-mcp
#   --embed-cache  a fastembed_cache folder to copy into the fresh setup, so
#                  the daemon starts without downloading a model
#   --publish      after the page is written: replace the Wenlan page
#                  "Nightly product check" in the wenlan-app Space (the real
#                  daemon, the person's own library) and post the counts as a
#                  `product-check/nightly` commit status on the commit given by
#                  --sha (the build that was checked; default: this checkout's HEAD),
#                  which the daily alarm (.github/workflows/product-check.yml)
#                  looks for. What it found is a second status, product-check/found:
#                  a failure while any line is broken or worse than last time
#   --since VERSION DIR TIME
#                  for a release (scripts/dev-channel.sh release-check): DIR holds this
#                  check's results on the build of VERSION, the last release, made at
#                  TIME (YYYYmmdd-HHMMSS). With --publish, a third status says whether
#                  a promise got worse since: product-check/release
#   --same-library OLD NEW
#                  with --since, when that release cannot open today's library: the
#                  results of --your-setup --data on one older library, by the last
#                  release's build and by this one, to compare with each other
#   --web-from DIR a checkout whose node_modules holds Playwright: each
#                  setup's web screens (served by its own daemon from --bin) are
#                  then walked. Without it, the web_* journeys are unchecked
#   --judge        after the page: a model (PRODUCT_CHECK_JUDGE_MODEL, else
#                  Codex's default) adds look-and-wording notes from the
#                  screenshots. Notes only; they never change a result
#
# --your-setup also asks real questions with known answers, from a private file:
# PRODUCT_CHECK_QUESTIONS, else ~/.wenlan-dev/product-check/questions.json. Never
# commit it. Without it that line is unchecked.
#
# Each run makes a new folder for the setups, the results and scorecard.md,
# ~/wenlan-real-copy/product-check/<time>-<number>, and prints "results: <folder>".
# Every setup this makes is a scratch copy with its own port, data root and
# fake home, in a new folder under it, and its daemon is stopped and the setup
# removed at the end (PRODUCT_CHECK_KEEP=1 keeps the fresh ones); the results
# stay, so remove old folders yourself. --your-setup's copy of your data is also
# removed when the run is interrupted. A setup that could not be made or started
# is listed on the page as not run: never a pass.
#
# Every catch the maintainer makes becomes a journey here, or a line in
# scripts/product_check_catches.json, the same day.
#
# Runs under the macOS system bash 3.2.
set -euo pipefail
umask 077 # the results and copies are for this user only

REPO="$(cd "$(dirname "$0")/.." && pwd -P)"
FRESH=0; YOURS=0; BIN=""; EMBED=""; PUBLISH=0; SHA=""; WEB_FROM=""; JUDGE=0; SINCE=(); COPY_FROM=()
while (($#)); do
  case "$1" in
    --fresh) FRESH=1; shift ;;
    --your-setup) YOURS=1; shift ;;
    --bin) BIN="$2"; shift 2 ;;
    --embed-cache) EMBED="$2"; shift 2 ;;
    --publish) PUBLISH=1; shift ;;
    --sha) SHA="$2"; shift 2 ;;
    --web-from) WEB_FROM="$2"; shift 2 ;;
    --judge) JUDGE=1; shift ;;
    --since) SINCE+=(--since "$2" --before "$3" --since-time "$4"); shift 4 ;;
    --same-library) SINCE+=(--same-library "$2" "$3"); shift 3 ;;
    --data) COPY_FROM=(--data "$2"); shift 2 ;;
    -h|--help) sed -n '4,64p' "$0"; exit 0 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
done
[[ -n $BIN ]] || { echo "usage: $0 [--fresh] [--your-setup] --bin DIR" >&2; exit 2; }
((FRESH || YOURS)) || { echo "pick --fresh, --your-setup, or both" >&2; exit 2; }
for b in wenlan wenlan-server wenlan-mcp; do
  [[ -x $BIN/$b ]] || { echo "missing $BIN/$b" >&2; exit 1; }
done
BIN="$(cd "$BIN" && pwd -P)"
# Only into real folders: a link could lead the results anywhere. All are checked
# before anything is made.
for d in "$HOME" "$HOME/wenlan-real-copy" "$HOME/wenlan-real-copy/product-check"; do
  [[ -e $d || -L $d ]] || continue
  [[ -d $d && ! -L $d && "$(cd "$d" && pwd -P)" == "$d" ]] \
    || { echo "refusing: $d must be a real folder, with no link in its path" >&2; exit 1; }
done
# Nor when the real data or pages sit under the folder this writes and cleans up in.
case "$(uname -s)" in
  Darwin) REAL_DATA="$HOME/Library/Application Support/wenlan" ;;
  *) REAL_DATA="${XDG_DATA_HOME:-$HOME/.local/share}/wenlan" ;;
esac
python3 "$REPO/scripts/real-data-copy-seal.py" apart "$REAL_DATA" "$HOME/wenlan-real-copy"
mkdir -p "$HOME/wenlan-real-copy/product-check"
# One run at a time: they share ports, and each copies the whole library.
RUNNING="$HOME/wenlan-real-copy/product-check/running"
if ! (set -C; echo $$ >"$RUNNING") 2>/dev/null; then
  if kill -0 "$(cat "$RUNNING")" 2>/dev/null; then
    echo "refusing: another product check is running (process $(cat "$RUNNING")); if it is not, remove $RUNNING" >&2; exit 1
  fi
  echo $$ >"$RUNNING"
fi
trap 'rm -f "$RUNNING"' EXIT
# A new folder each run, so nothing already on disk is read as tonight's or
# written over: mkdir without -p fails on one that exists.
OUT="$HOME/wenlan-real-copy/product-check/$(date +%Y%m%d-%H%M%S)-$RANDOM"
mkdir "$OUT"
OUT="$(cd "$OUT" && pwd -P)"
echo "results: $OUT"
SCRATCH="$OUT/setups"
mkdir "$SCRATCH"
EXPECT=""
LOGF="$OUT/run.log"
log() { printf '%s %s\n' "$(date -u +%H:%M:%S)" "$*" | tee -a "$LOGF" >&2; }

# The folders of a setup, inside the new folder made for it.
new_setup() { mkdir -p "$1/data" "$1/ai-tools/home" "$1/ai-tools/config"; }

# Removes a setup: only this run's own, and only as a real folder inside this
# run's folder. Some folders in a copy are read-only, as the real ones are.
remove_setup() {
  if [[ -d $1 && ! -L $1 && "$(cd "$1" && pwd -P)" == "$OUT"/* ]]; then
    find "$1" -type d -exec chmod u+w {} + 2>>"$LOGF" || true
    rm -rf -- "${1:?}" 2>>"$LOGF" || log "could not remove all of $1; see $LOGF"
  else
    log "left $1 in place: it is not a real folder inside $OUT"
  fi
}

# Runs a step that starts processes in a process group of its own, so that a TERM
# or INT stops all of them, and waits until they are gone before the script ends
# and its EXIT trap removes the copy.
step=""
stop_step() {
  trap '' INT TERM
  kill -TERM -- "-$step" 2>/dev/null || true
  # Half a minute to end by itself; what ignores that is killed, so that no daemon
  # keeps its port and the EXIT trap still gets to remove the copy.
  local n=0
  while kill -0 -- "-$step" 2>/dev/null; do
    ((n += 1))
    ((n != 150)) || kill -KILL -- "-$step" 2>/dev/null || true
    sleep 0.2
  done
  wait "$step" 2>/dev/null || true
  exit "$1"
}
run_step() {
  local rc=0
  trap 'stop_step 130' INT
  trap 'stop_step 143' TERM
  set -m
  "$@" </dev/null &
  step=$!
  set +m
  wait "$step" || rc=$?
  trap - INT TERM
  return "$rc"
}

# Starts a setup's daemon script as a child of this shell; save $! right after.
# Killing it stops the daemon.
start_daemon() {
  WENLAN_BIN_DIR="$BIN" bash "$REPO/scripts/real-data-daemon.sh" "$1" --port "$2" >>"$LOGF" 2>&1 &
}

# Waits until daemon script $1 says its daemon is verified; fails if it exits first.
ready() {
  until grep -q "^ready: kill $1," "$LOGF"; do
    kill -0 "$1" 2>/dev/null || return 1
    sleep 1
  done
}

# Runs the journeys against one prepared setup directory.
# Runs in a subshell: settings that send AI tools' folders somewhere other than
# HOME are dropped for the scratch setup only (left set, it would read and write
# the real folders they name), while the copy step and the publish step still
# see them and so find the person's real library.
check_setup() (
  unset XDG_CONFIG_HOME XDG_DATA_HOME XDG_STATE_HOME XDG_CACHE_HOME COPILOT_HOME \
    CLAUDE_CONFIG_DIR CODEX_HOME GEMINI_HOME CURSOR_HOME
  local name="$1" dir="$2" port="$3" member="${4:-}" bare="${5:-}"
  # The daemons stop when this subshell does. One that has exited is only waited
  # for: its pid may be another program's by now. Not local: the trap reads them.
  daemon=""; mate_daemon=""
  trap 'for pid in $mate_daemon $daemon; do if kill -0 $pid 2>/dev/null; then kill $pid 2>/dev/null || true; fi; wait $pid 2>/dev/null || true; done' EXIT
  start_daemon "$dir" "$port"; daemon=$!
  if ! ready "$daemon"; then
    log "$name: the scratch daemon did not start; see $LOGF"
    return 1
  fi
  if [[ $name == fresh ]]; then
    # shellcheck disable=SC1091
    ( source "$dir/scratch.env" && cd "$HOME" && "$BIN/wenlan" setup --basic --yes --format table ) >>"$LOGF" 2>&1 \
      || { log "fresh: wenlan setup failed; see $LOGF"; return 1; }
  fi
  local web=(--questions "${PRODUCT_CHECK_QUESTIONS:-$HOME/.wenlan-dev/product-check/questions.json}")
  # The web walk uses Playwright from a checkout's node_modules, on the setup's
  # own daemon, which serves the built web screens.
  [[ -n $WEB_FROM ]] && web+=(--web-from "$WEB_FROM")
  [[ -n $bare ]] && web+=(--no-model "$bare")
  # A teammate: a second fresh setup, joined to a scratch team this one starts.
  if [[ -n $member ]]; then
    start_daemon "$member" $((port + 2)); mate_daemon=$!
    if ready "$mate_daemon" \
      && ( source "$member/scratch.env" && cd "$HOME" && "$BIN/wenlan" setup --basic --yes --format table ) >>"$LOGF" 2>&1; then
      web+=(--member-env "$member/scratch.env")
    else
      log "$name: the scratch teammate did not start; see $LOGF"
      web+=(--member-env "$member/missing.env")
    fi
  fi
  python3 "$REPO/scripts/product_check.py" run --env "$dir/scratch.env" --setup "$name" --out "$OUT" ${web[@]+"${web[@]}"} 2>&1 | tee -a "$LOGF" >&2
)

# The web walk needs the browser build its Playwright names, and another checkout's
# Playwright can remove that from the shared cache. Quick when it is there, 15 minutes at most; without it
# the web checks say so.
if [[ -n $WEB_FROM && -x $WEB_FROM/node_modules/.bin/playwright ]]; then
  (cd "$WEB_FROM" && PLAYWRIGHT_SKIP_BROWSER_GC=1 perl -e 'alarm shift; exec @ARGV' 900 \
    node_modules/.bin/playwright install chromium-headless-shell) \
    >>"$LOGF" 2>&1 </dev/null || log "the web walk's browser could not be installed; see $LOGF"
fi

if ((FRESH)); then
  EXPECT="fresh"
  dir="$(mktemp -d "$SCRATCH/fresh.XXXXXX")"
  new_setup "$dir"
  h="$dir/ai-tools/home"
  mkdir -p "$h/.claude/skills/explain-simply" "$h/.codex" "$h/.gemini" "$h/.cursor" "$h/.agents"
  printf '# My rules\n- Reply in English.\n- Keep answers short.\n' >"$h/.claude/CLAUDE.md"
  printf '# My rules\n- Reply in English.\n- Keep answers short.\n' >"$h/.codex/AGENTS.md"
  printf -- '---\nname: explain-simply\ndescription: Explain in plain words. Use when asked to explain simply.\n---\nExplain in plain words with one small example.\n' \
    >"$h/.claude/skills/explain-simply/SKILL.md"
  # One skill both tools already hold the same way, so "newest copy wins" can be tried.
  for d in "$h/.claude/skills/cite-sources" "$h/.agents/skills/cite-sources"; do
    mkdir -p "$d"
    printf -- '---\nname: cite-sources\ndescription: Name the source of each fact. Use when stating facts.\n---\nSay which file or page each fact came from.\n' >"$d/SKILL.md"
  done
  if [[ -n $EMBED ]]; then
    python3 "$REPO/scripts/real-data-copy-seal.py" model "$dir" "$EMBED" >>"$LOGF" 2>&1
  fi
  # Sealed after every copy, or the daemon refuses the setup.
  python3 "$REPO/scripts/real-data-copy-seal.py" seal "$dir" >>"$LOGF" 2>&1 \
    || log "fresh: the setup was not sealed; see $LOGF"
  # The teammate: the same two tools and rules, nothing else.
  mate="$(mktemp -d "$SCRATCH/teammate.XXXXXX")"
  new_setup "$mate"
  mkdir -p "$mate/ai-tools/home/.claude" "$mate/ai-tools/home/.codex"
  cp "$h/.claude/CLAUDE.md" "$mate/ai-tools/home/.claude/CLAUDE.md"
  cp "$h/.codex/AGENTS.md" "$mate/ai-tools/home/.codex/AGENTS.md"
  if [[ -n $EMBED ]]; then
    python3 "$REPO/scripts/real-data-copy-seal.py" model "$mate" "$EMBED" >>"$LOGF" 2>&1
  fi
  python3 "$REPO/scripts/real-data-copy-seal.py" seal "$mate" >>"$LOGF" 2>&1 \
    || log "fresh: the teammate was not sealed; see $LOGF"
  # An install whose search model is not there yet: nothing in it, and no model.
  bare="$(mktemp -d "$SCRATCH/no-model.XXXXXX")"
  new_setup "$bare"
  python3 "$REPO/scripts/real-data-copy-seal.py" seal "$bare" >>"$LOGF" 2>&1 \
    || log "fresh: the setup without a model was not sealed; see $LOGF"
  run_step check_setup fresh "$dir" 17981 "$mate" "$bare" || true
  if [[ ${PRODUCT_CHECK_KEEP:-0} != 1 ]]; then
    remove_setup "$mate"
    remove_setup "$bare"
    remove_setup "$dir"
  fi
fi

if ((YOURS)); then
  EXPECT="${EXPECT:+$EXPECT,}your-setup"
  copy="$SCRATCH/your-setup"
  mkdir -p "$copy"
  trap 'remove_setup "$copy"; rm -f "$RUNNING"' EXIT
  if run_step bash "$REPO/scripts/real-data-copy.sh" --dest "$copy" ${COPY_FROM[@]+"${COPY_FROM[@]}"} >"$OUT/copy.out" 2>>"$LOGF"; then
    cat "$OUT/copy.out" >>"$LOGF"
    # Its last line is the copy it just made: never the folder's "last" one.
    dir="$(tail -n 1 "$OUT/copy.out")"
    # A backup can be removed while it is copied: an empty library is no result.
    if [[ -n ${COPY_FROM[*]-} && ! -s $dir/data/memorydb/origin_memory.db ]]; then
      log "your-setup: no library in the copy of ${COPY_FROM[1]}"
    else
      run_step check_setup your-setup "$dir" 17982 || true
    fi
  else
    log "your-setup: the copy could not be made; see $LOGF"
  fi
fi

python3 "$REPO/scripts/product_check.py" page --out "$OUT" --expect "$EXPECT" \
  --catches "$REPO/scripts/product_check_catches.json" ${SINCE[@]+"${SINCE[@]}"} >/dev/null
log "page: $OUT/scorecard.md"
# Astra (through Codex) adds look-and-wording notes to the page; never a pass or fail.
if ((JUDGE)); then
  python3 "$REPO/scripts/product_check.py" judge --out "$OUT" >>"$LOGF" 2>&1 || log "the look judge did not run"
fi

if ((PUBLISH)); then
  # The person's own library, through the real daemon: no scratch env here. The page is
  # found by its exact title in the wenlan-app Space and replaced in place, so there is
  # only ever one, and no other page can be replaced by a near match.
  lookup_err="$OUT/page-lookup.err"
  lookup_rc=0
  page_id="$(cd "$HOME" && "$BIN/wenlan" pages "Nightly product check" --resolve-id 2>"$lookup_err")" || lookup_rc=$?
  if [[ $lookup_rc -ne 0 ]]; then
    set --
    log "the Wenlan page was not written: looking it up failed ($(head -c 200 "$lookup_err"))"
  elif [[ -z $page_id ]] && grep -q "no page matches" "$lookup_err"; then
    set -- --title "Nightly product check"
  elif (cd "$HOME" && "$BIN/wenlan" pages read "$page_id" 2>/dev/null) | python3 -c 'import json,sys
p=json.load(sys.stdin).get("page") or {}
sys.exit(0 if p.get("title") == "Nightly product check" and p.get("space") == "wenlan-app" else 1)'; then
    set -- "$page_id"
  else
    # Several pages match, or the one match is another page: write nothing rather
    # than add a second page or replace the wrong one.
    set --
    log "the Wenlan page was not written: \"Nightly product check\" does not name exactly one page in wenlan-app"
  fi
  if (($#)); then
    (cd "$HOME" && "$BIN/wenlan" pages write "$@" --space wenlan-app \
      --file "$OUT/scorecard.md" --summary "What the nightly product check found" -q) >>"$LOGF" 2>&1 \
      && log "published: Wenlan page Nightly product check" || log "could not write the Wenlan page"
  fi
  sha="${SHA:-$(git -C "$REPO" rev-parse HEAD 2>/dev/null || true)}"
  desc="$(python3 -c 'import json,sys; d=json.load(open(sys.argv[1])); c=d["counts"]; m=d["missing_setups"]
tried = c["true"] + c["partly"] + c["not yet"]
print(("%d true, %d partly, %d not yet, %d unchecked" % (c["true"], c["partly"], c["not yet"], c["unchecked"]))
      + ("; not run: " + ", ".join(m) if m else "") + ("" if tried else "; nothing was checked"))' "$OUT/scorecard.json")"
  # Whether it ran, and what it found, are two marks: a night that ran and found
  # promises broken is never all green.
  found="$(python3 -c 'import json,sys; d=json.load(open(sys.argv[1]))
print((("worse: " + ", ".join(d["worse"]) + "; ") if d["worse"] else "")
      + ("broken: " + ", ".join(d["broken"]) if d["broken"] else "nothing broken"))' "$OUT/scorecard.json")"
  found_state=success
  case "$found" in worse:*|broken:*) found_state=failure ;; esac
  # A night that missed a setup or checked nothing is a failure, never a green mark.
  state=success
  case "$desc" in *"not run:"*|*"nothing was checked"*) state=failure ;; esac
  # The watcher's PATH may not hold gh: look where Homebrew puts it too.
  GH="$(command -v gh 2>/dev/null || true)"
  for g in /opt/homebrew/bin/gh /usr/local/bin/gh; do
    [[ -z $GH && -x $g ]] && GH=$g
  done
  # Whether the next release may go out (scripts/release_stop.py reads it).
  post_release_mark() {
    local mark
    ((${#SINCE[@]})) || return 0
    mark="$(python3 -c 'import json,sys; r=json.load(open(sys.argv[1]))["release"]
print("success" if r["green"] else "failure", r["text"])' "$OUT/scorecard.json")" || return 1
    "$GH" api -X POST "repos/wenlan-app/wenlan/statuses/$sha" -f state="${mark%% *}" \
      -f context=product-check/release -f description="${mark#* }" >>"$LOGF" 2>&1 \
      && echo "$mark" >"$OUT/release"
  }
  if [[ -n $sha && -n $GH ]]; then
    # What it found goes first: without it the night counts as missed.
    "$GH" api -X POST "repos/wenlan-app/wenlan/statuses/$sha" -f state="$found_state" \
      -f context=product-check/found -f description="${found:0:140}" >>"$LOGF" 2>&1 \
      && "$GH" api -X POST "repos/wenlan-app/wenlan/statuses/$sha" -f state="$state" \
        -f context=product-check/nightly -f description="$desc" >>"$LOGF" 2>&1 \
      && post_release_mark && touch "$OUT/posted" && log "published: commit statuses on $sha" || log "could not post the commit status (the daily alarm will say so)"
  else
    log "no gh or no commit: the daily alarm will say the check did not run"
  fi
fi
