#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
#
# Nightly product check: try each line of Qi-Xuan's product intent the way a
# person would, on throwaway setups, and write one dated page that says which
# lines are true, partly true, not yet true, or could not be checked.
#
#   scripts/product-check.sh [--fresh] [--your-setup] --bin DIR --out DIR
#                            [--embed-cache DIR] [--publish]
#
#   --fresh        a new setup: two AI tools with the same two rules and one
#                  skill in one tool, then `wenlan setup --basic --yes`; plus a
#                  scratch teammate (port 17983) that the memory check joins to
#                  a loopback scratch team on port 18281
#   --your-setup   a private copy of this person's database and pages, with no
#                  AI tool files (scripts/real-data-copy.sh); never writes the
#                  real folders
#   --bin DIR      folder holding wenlan, wenlan-server and wenlan-mcp
#   --out DIR      a new folder directly under ~/wenlan-real-copy/product-check
#                  for the setups, the results and scorecard.md; any other path,
#                  and one that exists, is refused
#   --embed-cache  a fastembed_cache folder to copy into the fresh setup, so
#                  the daemon starts without downloading a model
#   --publish      after the page is written: replace the Wenlan page
#                  "Nightly product check" in the wenlan-app Space (the real
#                  daemon, the person's own library) and post the counts as a
#                  `product-check/nightly` commit status on the commit given by
#                  --sha (the build that was checked; default: this checkout's HEAD),
#                  which the daily alarm (.github/workflows/product-check.yml)
#                  looks for
#   --web-from DIR a checkout whose node_modules holds Playwright: each
#                  setup's web screens (served by its own daemon from --bin) are
#                  then walked. Without it, the web_* journeys are unchecked
#   --judge        after the page: a model (PRODUCT_CHECK_JUDGE_MODEL, else
#                  Codex's default) adds look-and-wording notes from the
#                  screenshots. Notes only; they never change a result
#
# Every setup this makes is a scratch copy with its own port, data root and
# fake home, in a new folder under --out, and its daemon is stopped at the end.
# Nothing is deleted: remove old --out folders yourself (--your-setup's holds a
# copy of your data). A setup that could not be made or started is listed on the
# page as not run: never a pass.
#
# Every catch the maintainer makes becomes a journey here, or a line in
# scripts/product_check_catches.json, the same day.
#
# Runs under the macOS system bash 3.2.
set -euo pipefail

REPO="$(cd "$(dirname "$0")/.." && pwd -P)"
FRESH=0; YOURS=0; BIN=""; OUT=""; EMBED=""; PUBLISH=0; SHA=""; WEB_FROM=""; JUDGE=0
while (($#)); do
  case "$1" in
    --fresh) FRESH=1; shift ;;
    --your-setup) YOURS=1; shift ;;
    --bin) BIN="$2"; shift 2 ;;
    --out) OUT="$2"; shift 2 ;;
    --embed-cache) EMBED="$2"; shift 2 ;;
    --publish) PUBLISH=1; shift ;;
    --sha) SHA="$2"; shift 2 ;;
    --web-from) WEB_FROM="$2"; shift 2 ;;
    --judge) JUDGE=1; shift ;;
    -h|--help) sed -n '4,42p' "$0"; exit 0 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
done
[[ -n $BIN && -n $OUT ]] || { echo "usage: $0 [--fresh] [--your-setup] --bin DIR --out DIR" >&2; exit 2; }
((FRESH || YOURS)) || { echo "pick --fresh, --your-setup, or both" >&2; exit 2; }
for b in wenlan wenlan-server wenlan-mcp; do
  [[ -x $BIN/$b ]] || { echo "missing $BIN/$b" >&2; exit 1; }
done
BIN="$(cd "$BIN" && pwd -P)"
# Made here, so nothing already on disk is read as tonight's or written over, and
# only directly under one root. Checked before anything is written, on real paths:
# a link on the way cannot lead anywhere else.
python3 -c 'import os, sys
home, out = sys.argv[1:]
parent, name = os.path.split(out)
root = os.path.join(os.path.realpath(home), "wenlan-real-copy", "product-check")
sys.exit(name in ("", ".", "..") or os.path.realpath(parent or ".") != root)' "$HOME" "$OUT" \
  || { echo "refusing: --out must be a new folder directly under $HOME/wenlan-real-copy/product-check: $OUT" >&2; exit 1; }
mkdir -p "$(dirname "$OUT")"
mkdir "$OUT" || { echo "refusing: --out must be a path that does not exist yet: $OUT" >&2; exit 1; }
OUT="$(cd "$OUT" && pwd -P)"
SCRATCH="$OUT/setups"
mkdir "$SCRATCH"
EXPECT=""
LOGF="$OUT/run.log"
log() { printf '%s %s\n' "$(date -u +%H:%M:%S)" "$*" | tee -a "$LOGF" >&2; }

# The folders of a setup, inside the new folder made for it.
new_setup() { mkdir -p "$1/data" "$1/ai-tools/home" "$1/ai-tools/config"; }

# Stops a setup's daemon. The folder stays.
stop_setup() {
  WENLAN_BIN_DIR="$BIN" bash "$REPO/scripts/real-data-daemon.sh" "$1" --stop >>"$LOGF" 2>&1 || true
}

# Runs the journeys against one prepared setup directory.
# Runs in a subshell: settings that send AI tools' folders somewhere other than
# HOME are dropped for the scratch setup only (left set, it would read and write
# the real folders they name), while the copy step and the publish step still
# see them and so find the person's real library.
check_setup() (
  unset XDG_CONFIG_HOME XDG_DATA_HOME XDG_STATE_HOME XDG_CACHE_HOME COPILOT_HOME \
    CLAUDE_CONFIG_DIR CODEX_HOME GEMINI_HOME CURSOR_HOME
  local name="$1" dir="$2" port="$3" member="${4:-}"
  if ! WENLAN_BIN_DIR="$BIN" bash "$REPO/scripts/real-data-daemon.sh" "$dir" --port "$port" >>"$LOGF" 2>&1; then
    log "$name: the scratch daemon did not start; see $LOGF"
    return 1
  fi
  if [[ $name == fresh ]]; then
    # shellcheck disable=SC1091
    ( source "$dir/scratch.env" && cd "$HOME" && "$BIN/wenlan" setup --basic --yes --format table ) >>"$LOGF" 2>&1 \
      || { log "fresh: wenlan setup failed; see $LOGF"; return 1; }
  fi
  local web=()
  # The web walk uses Playwright from a checkout's node_modules, on the setup's
  # own daemon, which serves the built web screens.
  [[ -n $WEB_FROM ]] && web=(--web-from "$WEB_FROM")
  # A teammate: a second fresh setup, joined to a scratch team this one starts.
  if [[ -n $member ]]; then
    if WENLAN_BIN_DIR="$BIN" bash "$REPO/scripts/real-data-daemon.sh" "$member" --port $((port + 2)) >>"$LOGF" 2>&1 \
      && ( source "$member/scratch.env" && cd "$HOME" && "$BIN/wenlan" setup --basic --yes --format table ) >>"$LOGF" 2>&1; then
      web+=(--member-env "$member/scratch.env")
    else
      log "$name: the scratch teammate did not start; see $LOGF"
      web+=(--member-env "$member/missing.env")
    fi
  fi
  python3 "$REPO/scripts/product_check.py" run --env "$dir/scratch.env" --setup "$name" --out "$OUT" ${web[@]+"${web[@]}"} 2>&1 | tee -a "$LOGF" >&2
)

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
  check_setup fresh "$dir" 17981 "$mate" || true
  stop_setup "$mate"
  stop_setup "$dir"
fi

if ((YOURS)); then
  EXPECT="${EXPECT:+$EXPECT,}your-setup"
  dest="$SCRATCH/your-setup"
  mkdir -p "$dest"
  if copied="$(bash "$REPO/scripts/real-data-copy.sh" --dest "$dest" 2>>"$LOGF" | tee -a "$LOGF")"; then
    # Its last line is the copy it just made: never the folder's "last" one.
    dir="${copied##*$'\n'}"
    check_setup your-setup "$dir" 17982 || true
    stop_setup "$dir"
  else
    log "your-setup: the copy could not be made; see $LOGF"
  fi
fi

python3 "$REPO/scripts/product_check.py" page --out "$OUT" --expect "$EXPECT" \
  --catches "$REPO/scripts/product_check_catches.json" >/dev/null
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
  # A night that missed a setup or checked nothing is a failure, never a green mark.
  state=success
  case "$desc" in *"not run:"*|*"nothing was checked"*) state=failure ;; esac
  # The watcher's PATH may not hold gh: look where Homebrew puts it too.
  GH="$(command -v gh 2>/dev/null || true)"
  for g in /opt/homebrew/bin/gh /usr/local/bin/gh; do
    [[ -z $GH && -x $g ]] && GH=$g
  done
  if [[ -n $sha && -n $GH ]]; then
    "$GH" api -X POST "repos/wenlan-app/wenlan/statuses/$sha" -f state="$state" \
      -f context=product-check/nightly -f description="$desc" >>"$LOGF" 2>&1 \
      && log "published: commit status on $sha" || log "could not post the commit status (the daily alarm will say so)"
  else
    log "no gh or no commit: the daily alarm will say the check did not run"
  fi
fi
