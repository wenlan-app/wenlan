#!/usr/bin/env bash
# SessionStart hook: when material in Wenlan is not in any page yet and the
# person left page writing to their AI tool (steeping "On demand"), ask this
# conversation to write one of those pages, so they get written as a side
# effect of using Claude Code instead of a command the person has to remember.
#
# The pages are written here, in the person's own conversation, by the model
# they are already using. Wenlan never runs Claude Code itself.
#
# Prints one context line, or nothing. Silent (exit 0) when:
#   - the person turned it off (`wenlan steep in-chat off`, or
#     WENLAN_SESSION_PAGES=0),
#   - steeping is Automatic (Wenlan's own model writes the pages),
#   - the conversation was resumed or compacted: its first request is over,
#   - nothing is waiting, or every waiting item is already being written,
#   - the daemon does not answer within two seconds, or python3 is missing.
# Never blocks the session.
set -u

[ "${WENLAN_SESSION_PAGES:-1}" = "0" ] && exit 0
command -v python3 >/dev/null 2>&1 || exit 0

HOST="${WENLAN_HOST:-http://127.0.0.1:7878}"

# Say which AI tool and conversation is asking, so a tool the person turned
# off is not answered.
input=""
if [ ! -t 0 ]; then
  IFS= read -r -t 2 -d '' input 2>/dev/null || true
fi
sid=$(printf '%s' "$input" | tr -d '\r\n' |
  sed -n 's/.*"session_id"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' | head -n 1)
case "$(printf '%s' "$input" | tr -d ' \t\r\n')" in
  *'"source":"resume"'* | *'"source":"compact"'*) exit 0 ;;
esac
session="${WENLAN_SESSION:-}"
case "$sid" in
  '' | *[!A-Za-z0-9._-]*) ;;
  *) session="claude-code:$sid" ;;
esac

WENLAN_PAGES_HOST="$HOST" WENLAN_PAGES_AGENT="${WENLAN_AGENT_NAME:-claude-code}" WENLAN_PAGES_SESSION="$session" python3 -I -c '
import json, os, sys, urllib.request

host = os.environ.get("WENLAN_PAGES_HOST", "").rstrip("/")
opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))

# As UTF-8 bytes: urllib sends text as Latin-1, which fails on most scripts.
headers = {"x-agent-name": os.environ["WENLAN_PAGES_AGENT"].encode("utf-8", "surrogateescape")}
if os.environ["WENLAN_PAGES_SESSION"]:
    headers["x-wenlan-session"] = os.environ["WENLAN_PAGES_SESSION"]

def get(path):
    with opener.open(urllib.request.Request(host + path, headers=headers), timeout=2) as response:
        return json.load(response)

try:
    config = get("/api/config")
    if config.get("background_ai_enabled") is True or config.get("pages_in_chat") is False:
        sys.exit(0)
    listing = get("/api/steep/new?limit=1")
    waiting = int(listing.get("total") or 0) - int(listing.get("held") or 0)
except Exception:
    sys.exit(0)
if waiting <= 0:
    sys.exit(0)

print(
    f"[wenlan] {waiting} item(s) in Wenlan are not in any page yet, and the user "
    "leaves writing pages to you. If their first request is long work, write one page "
    "as its last step, when only your answer is left to write. Use the Wenlan steep "
    "workflow for new material, cut short: claim one group, do its tasks yourself in this "
    "conversation with no helper or background agent, because its report would come after "
    "your answer, and refresh no pages. Write none when the request is short, or when you "
    "read notes or check pages for Wenlan in this conversation; a later one carries on. "
    "Then answer their request in full, with the page you wrote in one short line under "
    "it instead of the workflow’s report. Skip it if the user asks you not to."
)
' 2>/dev/null
exit 0
