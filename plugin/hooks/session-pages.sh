#!/usr/bin/env bash
# SessionStart hook: when material in Wenlan is not in any page yet and the
# person left page writing to their AI tool (steeping "On demand"), ask this
# conversation to write a few of those pages, so they get written as a side
# effect of using Claude Code instead of a command the person has to remember.
#
# The answer comes first (UX-HAND-13): only longer work on the subject of what
# waits writes pages. So that nobody goes without, once a day longer work on
# any subject writes one page from what has waited over a week.
#
# The pages are written here, in the person's own conversation, by the model
# they are already using. Wenlan never runs Claude Code itself.
#
# Prints one context line, or nothing. Silent (exit 0) when:
#   - the person turned it off (`wenlan steep in-chat off`, or
#     WENLAN_SESSION_PAGES=0),
#   - steeping is Automatic (Wenlan's own model writes the pages),
#   - the conversation was resumed or compacted: its first request is over,
#   - nothing is waiting, or every waiting item is already being written, or an
#     AI tool already read them all and left them (short, and no page fits),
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

state="${TMPDIR:-/tmp}/wenlan-hook-state/session-pages"
[ -n "${WENLAN_DATA_DIR:-}" ] && state="$WENLAN_DATA_DIR/hook-state/session-pages"

WENLAN_PAGES_STATE="$state" WENLAN_PAGES_HOST="$HOST" WENLAN_PAGES_AGENT="${WENLAN_AGENT_NAME:-claude-code}" WENLAN_PAGES_SESSION="$session" python3 -I -c '
import json, os, sys, time, urllib.request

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
    listing = get("/api/steep/new?limit=5")
    waiting = int(listing.get("total") or 0) - int(listing.get("held") or 0)
except Exception:
    sys.exit(0)
if waiting <= 0 or listing.get("all_left") is True:
    sys.exit(0)

def oldest_days():
    total = int(listing.get("total") or 0)
    last = get(f"/api/steep/new?limit=1&cursor={total - 1}")["items"][-1]
    return int((time.time() - last["last_modified"]) // 86400)

def first_today():
    folder = os.environ["WENLAN_PAGES_STATE"]
    os.makedirs(folder, mode=0o700, exist_ok=True)
    today = time.strftime("%Y-%m-%d")
    try:
        os.close(os.open(os.path.join(folder, today), os.O_CREAT | os.O_EXCL, 0o600))
    except FileExistsError:
        return False
    for name in os.listdir(folder):
        if name < today:
            os.remove(os.path.join(folder, name))
    return True

titles = []
for item in listing.get("items") or []:
    title = " ".join(str(item.get("title") or "").split())
    if title and not item.get("held"):
        titles.append(json.dumps(title[:80], ensure_ascii=False))
about = " Among them: " + ", ".join(titles) + "." if titles else ""
overdue = ""
try:
    days = oldest_days()
    if days > 7 and first_today():
        overdue = (
            f" Some have waited {days} days, so after longer work on any other subject write "
            "one page too, from the oldest."
        )
except Exception:
    pass

print(
    f"[wenlan] {waiting} item(s) in Wenlan are not in any page yet, and the user "
    f"leaves writing pages to you.{about} The user’s own request comes first. Is it short (a "
    "question, a small fix or edit), or about something else? Then only answer it: write no "
    "page and do not mention this. Only when it is longer work on the subject of what waits, "
    f"write at most {min(3, waiting)} pages from that with the Wenlan steep workflow for new "
    f"material, as its last step, when only your answer is left to write.{overdue} Do all its "
    "tasks yourself, also where the workflow or a tool reply says to "
    "start a helper or background agent: its report would come after your answer. "
    "Then answer their request in full, with which pages you wrote in one short line under it instead of the workflow’s report. If you wrote no new page, say nothing about this step or why. Skip it if the user asks you not to."
)
' 2>/dev/null
exit 0
