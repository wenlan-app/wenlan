#!/usr/bin/env bash
# Bash tests for session-pages.sh (UX-HAND-13): the SessionStart hook asks the conversation
# to write a few waiting pages only when steeping is On demand and material is
# waiting that no other run holds. A stand-in daemon on a free loopback port
# answers; the real daemon's port is never used.

set -u

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
HOOK="$SCRIPT_DIR/session-pages.sh"
tmpbase="$(mktemp -d)"
server_pid=""
cleanup() {
    [ -n "$server_pid" ] && kill "$server_pid" 2>/dev/null
    rm -rf "$tmpbase"
}
trap cleanup EXIT

pass=0
fail=0

check() { # name, expected, got
    if [ "$2" = "$3" ]; then
        printf 'PASS  %s\n' "$1"; pass=$((pass + 1))
    else
        printf 'FAIL  %s\n  expected: %s\n  got:      %s\n' "$1" "$2" "$3" >&2
        fail=$((fail + 1))
    fi
}

if ! command -v python3 >/dev/null 2>&1; then
    printf 'SKIP  python3 is not installed\n'
    exit 0
fi

# Stand-in daemon: GET /api/config answers $tmpbase/config.json and
# GET /api/steep/new answers $tmpbase/new.json.
cat >"$tmpbase/server.py" <<'PY'
import http.server, os, sys
base = sys.argv[1]
class Handler(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        # http.server reads header bytes as latin-1; keep the bytes as sent.
        with open(os.path.join(base, "headers"), "wb") as log:
            log.write("".join("%s: %s\n" % item for item in self.headers.items()).encode("latin-1"))
        name = "config.json" if self.path.startswith("/api/config") else "new.json"
        with open(os.path.join(base, name), "rb") as f:
            data = f.read()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)
    def log_message(self, *args):
        pass
server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
with open(os.path.join(base, "port"), "w") as f:
    f.write(str(server.server_address[1]))
server.serve_forever()
PY
python3 "$tmpbase/server.py" "$tmpbase" &
server_pid=$!
for _ in 1 2 3 4 5 6 7 8 9 10; do [ -s "$tmpbase/port" ] && break; sleep 0.2; done
port="$(cat "$tmpbase/port")"
host="http://127.0.0.1:$port"

run() { WENLAN_HOST="$host" bash "$HOOK" </dev/null; }

printf '{"background_ai_enabled": false}' >"$tmpbase/config.json"
printf '{"items": [], "total": 12, "held": 2}' >"$tmpbase/new.json"
out="$(run)"
case "$out" in
    *"10 item(s) in Wenlan are not in any page yet"*"at most 3 pages from the items on its subject"*) got=yes ;;
    *) got="$out" ;;
esac
check "On demand with waiting material asks for at most three pages" yes "$got"
case "$out" in
    *"If you wrote no new page, say nothing about this step or why"*) got=yes ;;
    *) got="$out" ;;
esac
check "silent when no page was written" "yes" "$got"
# A helper reports after the answer, so its report would be the last thing the person reads.
case "$out" in *"only your answer is left to write"*"Do all its tasks yourself"*"start a helper or background agent"*"answer their request in full"*) got=yes ;; *) got="$out" ;; esac
check "the answer comes last and is not held up" yes "$got"
case "$out" in *"own request comes first. When it is short"*"a question, a small fix or edit"*"only answer it: do not look at these items, write no page"*"When it is longer work"*) got=yes ;; *) got="$out" ;; esac
check "a short request is only answered" yes "$got"
case "$out" in *"Some have waited"*) got="$out" ;; *) got=yes ;; esac
check "nothing is overdue without an old item" yes "$got"
printf '{"items": [{"title": "Hike plan", "last_modified": %s}], "total": 12, "held": 2}' "$(($(date +%s) - 9 * 86400))" >"$tmpbase/new.json"
out="$(run)"
case "$out" in *"Some have waited 9 days"*"write one page on any other"*) got=yes ;; *) got="$out" ;; esac
check "after a week, longer work on any subject writes one page" yes "$got"
case "$out" in *"Hike plan"*) got="$out" ;; *) got=yes ;; esac
check "no saved title goes into the instruction" yes "$got"
case "$out" in *"lists the oldest"*) got="$out" ;; *) got=yes ;; esac
check "a short list needs no word on where the oldest are" yes "$got"
printf '{"items": [{"last_modified": %s}], "total": 300, "held": 0}' "$(($(date +%s) - 7 * 86400))" >"$tmpbase/new.json"
out="$(run)"
case "$out" in *"Some have waited 7 days"*'cursor="280"'*"which lists the oldest"*) got=yes ;; *) got="$out" ;; esac
check "a long list says where the oldest are" yes "$got"
for from in resume compact; do
    check "silent when a conversation goes on ($from)" "" "$(printf '{"session_id":"abc-123", "source": "%s"}' "$from" | WENLAN_HOST="$host" bash "$HOOK")"
done

printf '{"items": [], "total": 2, "held": 0}' >"$tmpbase/new.json"
out="$(run)"
case "$out" in *"at most 2 pages from the items on its subject"*) got=yes ;; *) got="$out" ;; esac
check "never asks for more pages than are waiting" yes "$got"

printf '{"items": [], "total": 4, "held": 4}' >"$tmpbase/new.json"
check "silent when every waiting item is already being written" "" "$(run)"

printf '{"items": [], "total": 2, "held": 0, "all_left": true}' >"$tmpbase/new.json"
check "silent when an AI tool already read what waits and left it" "" "$(run)"

printf '{"items": [], "total": 0}' >"$tmpbase/new.json"
check "silent when nothing is waiting" "" "$(run)"

printf '{"background_ai_enabled": true}' >"$tmpbase/config.json"
printf '{"items": [], "total": 12}' >"$tmpbase/new.json"
check "silent in Automatic, where Wenlan's own model writes pages" "" "$(run)"

printf '{"background_ai_enabled": false, "pages_in_chat": false}' >"$tmpbase/config.json"
check "silent once conversations may not work on pages" "" "$(run)"

printf '{"background_ai_enabled": false}' >"$tmpbase/config.json"
check "silent when the person turned it off" "" "$(WENLAN_SESSION_PAGES=0 WENLAN_HOST="$host" bash "$HOOK" </dev/null)"

printf '{"session_id":"abc-123"}' |
    env -u WENLAN_AGENT_NAME -u WENLAN_SESSION WENLAN_HOST="$host" bash "$HOOK" >/dev/null
sent="$(tr '[:upper:]' '[:lower:]' <"$tmpbase/headers")"
case "$sent" in
    *"x-agent-name: claude-code"*"x-wenlan-session: claude-code:abc-123"*) got=yes ;;
    *) got="$sent" ;;
esac
check "names the tool and the conversation that asks" yes "$got"

printf '{"items": [], "total": 2, "held": 0}' >"$tmpbase/new.json"
out="$(WENLAN_AGENT_NAME='文瀾助手' run)"
case "$out" in *"2 item(s) in Wenlan"*) got=yes ;; *) got="$out" ;; esac
grep -qiF 'x-agent-name: 文瀾助手' "$tmpbase/headers" || got="not sent as UTF-8: $got"
check "a tool name in any script is sent and answered" yes "$got"

check "silent when the daemon is not running" "" "$(WENLAN_HOST=http://127.0.0.1:9 bash "$HOOK" </dev/null)"

printf '\n%d passed, %d failed\n' "$pass" "$fail"
[ "$fail" -eq 0 ]
