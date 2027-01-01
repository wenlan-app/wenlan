#!/usr/bin/env bash
# SessionStart: print the current Space Brief's one-line items and ids, and ask
# this conversation to read the AI tools' new notes when no background AI does
# (`wenlan sources ai-memory stop` turns that off). It says to look in Wenlan before
# answering about earlier decisions (UX-WHO-14), and to save what the person
# settles (UX-WHO-13), and gives the "About you" page. Silent when Wenlan is down. Output is capped near 2k tokens (8k
# characters) so starting work never floods the context.
set -u
export WENLAN_NO_AUTOSTART=1
command -v python3 >/dev/null 2>&1 || exit 0

input=""
if [ ! -t 0 ]; then
  IFS= read -r -t 2 -d '' input 2>/dev/null || true
fi
[ -n "$input" ] || exit 0

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
if [ -n "${CLAUDE_PLUGIN_ROOT:-}" ]; then
  RESOLVE="$CLAUDE_PLUGIN_ROOT/scripts/resolve-space.sh"
elif [ -f "$SCRIPT_DIR/../bin/resolve-space.sh" ]; then
  RESOLVE="$SCRIPT_DIR/../bin/resolve-space.sh"
else
  RESOLVE="$SCRIPT_DIR/resolve-space.sh"
fi
HOST="${WENLAN_HOST:-http://127.0.0.1:7878}"
cwd=$(printf '%s' "$input" | python3 -I -c 'import json,sys
try: print(json.load(sys.stdin).get("cwd") or "")
except Exception: pass' 2>/dev/null)
codex=0
if [ "${WENLAN_HOOK_HOST:-}" = "codex" ]; then
  codex=1
fi
space="${WENLAN_SPACE:-}"
if [ -z "$space" ] && [ -n "$cwd" ] && [ -f "$RESOLVE" ]; then
  space=$(WENLAN_RESOLVE="$RESOLVE" WENLAN_RESOLVE_CWD="$cwd" python3 -I -c '
import os, subprocess
try:
    result = subprocess.run(
        ["bash", os.environ["WENLAN_RESOLVE"], "--cwd", os.environ["WENLAN_RESOLVE_CWD"]],
        capture_output=True, text=True, timeout=2, check=False)
    line = result.stdout.splitlines()[0] if result.stdout.splitlines() else ""
    print(line.split("\t", 1)[0])
except Exception:
    pass
' 2>/dev/null)
fi
# Say which AI tool and conversation is asking, so a tool the person turned
# off gets no answer. `wenlan` below reads the name from the environment too.
tool=claude-code
[ "$codex" = 1 ] && tool=codex
export WENLAN_AGENT_NAME="${WENLAN_AGENT_NAME:-$tool}"
sid=$(printf '%s' "$input" | tr -d '\r\n' |
  sed -n 's/.*"session_id"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' | head -n 1)
session="${WENLAN_SESSION:-}"
case "$sid" in
  '' | *[!A-Za-z0-9._-]*) ;;
  *) session="$tool:$sid" ;;
esac
import_note=""
wenlan_bin="$(PATH="$PATH:$HOME/.local/bin:$HOME/AppData/Local/Programs/Wenlan/bin:$HOME/.wenlan/bin"; command -v wenlan || true)"
if [ -n "$space" ] && [ -n "$cwd" ] && [ -n "$wenlan_bin" ]; then
  import_note=$(WENLAN_IMPORT_BIN="$wenlan_bin" WENLAN_IMPORT_CWD="$cwd" WENLAN_IMPORT_SPACE="$space" python3 -I -c '
import os, subprocess
try:
    result = subprocess.run(
        [os.environ["WENLAN_IMPORT_BIN"], "--space", os.environ["WENLAN_IMPORT_SPACE"], "handoff", "import-pending"],
        cwd=os.environ["WENLAN_IMPORT_CWD"], capture_output=True, text=True, timeout=2, check=False)
    notes = [line.strip() for line in (result.stdout + "\n" + result.stderr).splitlines() if line.strip()]
    print("; ".join(notes)[:1000])
except Exception:
    pass
' 2>/dev/null)
fi

WENLAN_BRIEF_HOST="$HOST" WENLAN_BRIEF_SPACE="$space" WENLAN_BRIEF_CODEX="$codex" WENLAN_BRIEF_SESSION="$session" WENLAN_IMPORT_NOTE="$import_note" python3 -I - <<'PY' 2>/dev/null || true
import json, os, socket, urllib.request
try:
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    # As UTF-8 bytes: urllib sends text as Latin-1, which fails on most scripts.
    name = os.environ["WENLAN_AGENT_NAME"].encode("utf-8", "surrogateescape")
    headers = {"content-type": "application/json", "x-agent-name": name}
    if os.environ["WENLAN_BRIEF_SESSION"]:
        headers["x-wenlan-session"] = os.environ["WENLAN_BRIEF_SESSION"]
    host = os.environ["WENLAN_BRIEF_HOST"].rstrip("/")
    def ask(path, timeout, body=None):
        data = None if body is None else json.dumps(body).encode()
        with opener.open(urllib.request.Request(host + path, data=data, headers=headers), timeout=timeout) as response:
            return json.load(response)
except Exception:
    raise SystemExit(0)
body = {}
up = False
if os.environ["WENLAN_BRIEF_SPACE"]:
    try:
        body = ask("/api/brief", 1, {"topic": None, "space": os.environ["WENLAN_BRIEF_SPACE"]})
        up = True
    except socket.timeout:
        up = True  # Slow, but there: a tool the person turned off is refused at once.
    except Exception:
        pass
unread = 0
unchecked = 0
# Both cover the whole library, so a conversation held to one Space is asked neither.
if not os.environ.get("WENLAN_SPACE"):
    try:
        waiting = ask("/api/import/ai-memory/session", 0.8)
        up = True
        unread = int(waiting.get("unread") or 0) if waiting.get("state") == "waiting" else 0
    except socket.timeout:
        up = True
    except Exception:
        pass
    try:
        waiting = ask("/api/steep/sentences", 0.5)
        if waiting.get("state") == "waiting":
            unchecked = int(waiting.get("decisions") or 0) + int(waiting.get("pages") or 0)
    except Exception:
        pass
# Who the person is (UX-YOU-1): on a small task no tool is called, so it comes here.
about = ""
try:
    about = str(ask("/api/about-you?chat=true", 0.5).get("start_text") or "")
    up = True  # It counts as asked to tell what is new, so it has to be shown.
except Exception:
    pass
brief = body.get("brief") or {}
def newest(group):
    # Last change first (added time for an older daemon), so the cut below drops old lines.
    return sorted(group or [], key=lambda i: max(i.get("updated_at") or 0, i.get("added_at") or 0), reverse=True)
items = newest(brief.get("active")) + newest(brief.get("backlog"))
note = os.environ.get("WENLAN_IMPORT_NOTE")
if not up and not note:
    raise SystemExit(0)
lines = []
if note:
    lines.append("Wenlan handoff import: " + note)
if items:
    lines.append("Wenlan Brief (one line per thing; use its id to read details):")
for item in items:
    item_id = str(item.get("id") or "").strip()
    text = " ".join(str(item.get("text") or "").split())
    if item_id and text:
        label = " [filled in by Wenlan / Wenlan 補的; not confirmed]" if item.get("filled_by_wenlan") else ""
        lines.append(f"- {item_id}: {text}{label}")
out = "\n".join(lines)[:8000]
work = []
if unread > 0:
    work.append((
        f"The user's AI tools (Claude Code, Codex) keep {unread} note(s) on this computer "
        "that Wenlan has not read, and no background AI can read them, so this conversation reads them.",
        'ai_memory(action="read_notes")', "how many notes you read"))
if unchecked > 0:
    work.append((
        "Some of the user's pages may still say what a newer decision changed, and no background AI "
        "checks them, so this conversation does.",
        'steep(action="check")', "which page changed and why (nothing about pages when none did)"))
if work:
    out = (
        "[wenlan] " + " ".join(why for why, _, _ in work)
        + " Once, as the last step of the user's first request, when only your answer is left to write, call "
        + ", then ".join(call for _, call, _ in work)
        + "; answer the question each returns, and call it again with your "
        "answer; answer one question from each if the request was short, up to three from each if it was long, "
        "the next conversation carries on. Write nothing to the user "
        "about it meanwhile. Then answer their request in full, with under it one short line that says "
        + ", and ".join(tell for _, _, tell in work)
        + ". Skip it if the user asks you not to.\n" + out
    ).rstrip()
if about:
    out = ("[wenlan] " + about + "\n" + out).rstrip()
if up:
    out = (
        "[wenlan] When the user settles or changes a decision, a plan or a fact that will still matter in a later chat, even in "
        "passing while they ask for something else, keep each such point, also after you saved another: "
        "look it up with recall, then save it once with capture, with the id of what it replaces in `supersedes`. Never save something they only "
        "consider, or anything private or sensitive. A lasting fact about the user themself, such as where they live or what they do, goes in about_you and not in capture. The user may see only your last message: give the "
        "full answer to their request there, and under it one short line on what you saved, or that it "
        'waits for their yes, and that "forget that" takes it back, also when the tool asks for a line of its own. If you saved nothing, say nothing about it.\n' + out
    ).rstrip()
if up:
    out = (
        "[wenlan] Before you answer about something the user decided, planned or told an AI tool "
        "earlier, or do work that depends on it, call recall for it, even when nothing here mentions "
        "it. If what you find has been replaced, use the newer one.\n" + out
    ).rstrip()
# The notes come first, so a long Brief loses its oldest lines.
out = out[:8000]
if os.environ.get("WENLAN_BRIEF_CODEX") == "1":
    print(json.dumps({"hookSpecificOutput": {
        "hookEventName": "SessionStart", "additionalContext": out
    }}))
else:
    print(out)
PY
exit 0
