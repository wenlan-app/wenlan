#!/usr/bin/env bash
# SessionStart hook: probe the local Wenlan daemon, register Claude Code with
# it, and surface two issues:
#   1. Daemon not running → point user at /wenlan (it auto-installs).
#   2. Daemon version mismatches the plugin manifest → point user at
#      /wenlan (it upgrades/restarts and verifies the runtime).
# It also relays, once ever, that Wenlan began sharing what the person's AI
# tools remember (the daemon gives that notice to one asker only).
# Hook never blocks (always exit 0) and never prints command soup.
set -u

# Wenlan on this computer is asked directly, never through a proxy.
# `*` already covers it, and curl takes that only alone.
if [ "${no_proxy:-${NO_PROXY:-}}" != "*" ]; then
  export no_proxy="${no_proxy:-${NO_PROXY:-}},127.0.0.1,localhost,::1"
fi

URL="${WENLAN_HEALTH_URL:-http://127.0.0.1:7878/api/health}"
W="${WENLAN_CLI:-$(PATH="$PATH:$HOME/.wenlan/bin:$HOME/.local/bin:$HOME/AppData/Local/Programs/Wenlan/bin"; command -v wenlan)}"
PLUGIN_JSON="${CLAUDE_PLUGIN_ROOT:-}/.claude-plugin/plugin.json"

# Print a one-line outbox report when queued or failed writes exist. Silent
# on any error (old CLI without the subcommand, no python3, bad JSON).
report_outbox() {
  [ -x "$W" ] || return 0
  command -v python3 >/dev/null 2>&1 || return 0
  status=$("$W" --format json outbox status 2>/dev/null) || return 0
  printf '%s' "$status" | python3 -c '
import json, sys
try:
    d = json.load(sys.stdin)
    q, f = d.get("queued", 0), d.get("failed", 0)
    if q > 0 or f > 0:
        print(f"[wenlan] {q} handoff note(s) waiting to sync, {f} failed — run \`wenlan outbox status\`.")
except Exception:
    pass
' 2>/dev/null
}

RESP=""
# shellcheck disable=SC2034  # the loop variable is a contract the plugin tests read
for i in 1 2 3; do
  RESP=$(curl -fsS -m 3 "$URL" 2>/dev/null) && break
  sleep 1
done

if [ -z "$RESP" ]; then
  cat <<MSG
[wenlan] Wenlan is not running. Handoff notes are saved locally and sync when it starts; run /wenlan or \`wenlan background on\`.
MSG
  report_outbox
  exit 0
fi

report_outbox

# Say which AI tool and conversation is asking, so a tool the person turned
# off is not answered and uses up no one-time notice. The health probe above
# stays unnamed: refused, it would read as Wenlan not running.
input=""
if [ ! -t 0 ]; then
  IFS= read -r -t 2 -d '' input 2>/dev/null || true
fi
sid=$(printf '%s' "$input" | tr -d '\r\n' |
  sed -n 's/.*"session_id"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' | head -n 1)
session="${WENLAN_SESSION:-}"
case "$sid" in
  '' | *[!A-Za-z0-9._-]*) ;;
  *) session="claude-code:$sid" ;;
esac
me=(-H "x-agent-name: ${WENLAN_AGENT_NAME:-claude-code}")
[ -z "$session" ] || me+=(-H "x-wenlan-session: $session")

# Installing the plugin is how the user connected Claude Code, so tell the
# daemon, as connecting a tool from the app does (POST /api/agents): its first
# recall then sees the user's pages, not only search results. Idempotent; a
# tool the user edited or turned off in Connections stays as it is. Silent.
case "$URL" in
  */api/health)
    curl -fsS -m 3 -o /dev/null -X POST -H 'Content-Type: application/json' "${me[@]}" \
      -d '{"name":"claude-code"}' "${URL%/api/health}/api/agents" 2>/dev/null || true
    ;;
esac

# Told once: after Wenlan began sharing what the person's AI tools remember
# and something came in, the first surface that asks the daemon gets the
# notice (terminal, web or here); every later ask gets none. Here it is
# printed for the agent to pass on to the person. Silent on any error.
tell_memory_notice() {
  command -v python3 >/dev/null 2>&1 || return 0
  told=$(curl -fsS -m 3 -X POST -H 'Content-Type: application/json' "${me[@]}" -d '{}' \
    "${URL%/api/health}/api/import/ai-memory/told" 2>/dev/null) || return 0
  printf '%s' "$told" | python3 -I -c '
import json, sys
try:
    notice = json.load(sys.stdin).get("notice") or {}
    text = " ".join(str(notice.get("text") or "").split())
    how = " ".join(str(notice.get("how") or "").split())
    if text:
        print("[wenlan] Tell the user this once, in your first reply, in their language: " + text + (" " + how if how else ""))
except Exception:
    pass
' 2>/dev/null
}
case "$URL" in
  */api/health) tell_memory_notice ;;
esac

# Compare daemon version vs plugin manifest version. Silent unless the
# major.minor differ: the daemon and plugin ride one release train, so a patch
# drift (e.g. 0.13.1 vs 0.13.2) is compatible and must NOT nag every session.
# version-drift.sh strips build metadata (`+g<sha8>`), which must never silence
# the drift check, and prints one `daemon=.. expected=.. release=.. result=..`
# line; `unknown` (manifest unreadable, health gone) stays silent.
DRIFT="${CLAUDE_PLUGIN_ROOT:-}/scripts/version-drift.sh"
[ -r "$DRIFT" ] || exit 0
LINE=$(bash "$DRIFT" --health-url "$URL" --manifest "$PLUGIN_JSON" --ignore-patch 2>/dev/null)
field() { printf '%s\n' "$LINE" | tr ' ' '\n' | sed -n "s/^$1=//p"; }
RESULT=$(field result)
DAEMON_VER=$(field daemon)
EXPECTED_VER=$(field expected)

if [ "$RESULT" = older ] || [ "$RESULT" = newer ]; then
  cat <<MSG
[wenlan] daemon v${DAEMON_VER}, plugin expects v${EXPECTED_VER}.
  Run /wenlan to repair: it updates an older runtime, or says when the plugin cache is stale, then verifies MCP.
MSG
fi

exit 0
