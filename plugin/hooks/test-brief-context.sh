#!/usr/bin/env bash
set -eu
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
HOOK="$SCRIPT_DIR/brief-context.sh"
tmpbase="$(mktemp -d)"
# Never the home of whoever runs this: the hook looks there for the program.
export HOME="$tmpbase/home"
mkdir -p "$HOME"
server_pid=""
cleanup() {
    if [ -n "$server_pid" ]; then
        kill "$server_pid" 2>/dev/null || true
        wait "$server_pid" 2>/dev/null || true
    fi
    rm -rf "$tmpbase"
}
trap cleanup EXIT

cat >"$tmpbase/server.py" <<'PY'
import http.server, json, os, sys, time
base = sys.argv[1]
class H(http.server.BaseHTTPRequestHandler):
    def do_POST(self):
        if os.path.exists(os.path.join(base, "no-brief")): return self.send_error(404)
        if os.path.exists(os.path.join(base, "slow")): time.sleep(1.5)
        n = int(self.headers.get("content-length") or 0)
        open(os.path.join(base, "request"), "wb").write(self.rfile.read(n))
        open(os.path.join(base, "headers"), "w").write(str(self.headers))
        # http.server reads header bytes as latin-1; keep the bytes as sent.
        open(os.path.join(base, "agent"), "wb").write(self.headers.get("x-agent-name", "").encode("latin-1"))
        body = open(os.path.join(base, "response"), "rb").read()
        self.send_response(200); self.send_header("content-type", "application/json")
        self.send_header("content-length", str(len(body))); self.end_headers(); self.wfile.write(body)
    def do_GET(self):
        # Like the daemon, which refuses a tool the person turned off everywhere.
        if os.path.exists(os.path.join(base, "refuse")): return self.send_error(403)
        if self.path == "/api/import/ai-memory/session":
            if os.path.exists(os.path.join(base, "slow")): time.sleep(1.5)
        name = {"/api/import/ai-memory/session": "notes", "/api/steep/sentences": "sentences", "/api/about-you?chat=true": "about"}.get(self.path)
        body = open(os.path.join(base, name), "rb").read() if name else b"{}"
        self.send_response(200); self.send_header("content-length", str(len(body))); self.end_headers(); self.wfile.write(body)
    def log_message(self, *args): pass
s=http.server.ThreadingHTTPServer(("127.0.0.1",0),H)
open(os.path.join(base,"port"),"w").write(str(s.server_address[1])); s.serve_forever()
PY
printf '{"state":"done","unread":0}' >"$tmpbase/notes"
printf '{"state":"done","decisions":0,"pages":0}' >"$tmpbase/sentences"
printf '{"text":"","version":"v1"}' >"$tmpbase/about"
cat >"$tmpbase/response" <<'JSON'
{"state":"ready","space":"work","brief":{"space_id":"s","space":"work","last_session_summary":"","version":3,"active":[{"id":"item-1","text":"Ship S2","details":"SECRET DETAIL","state":"active","added_at":1,"version":2}],"backlog":[{"id":"item-2","text":"Later work","state":"backlog","added_at":1,"version":1}]}}
JSON
python3 -I "$tmpbase/server.py" "$tmpbase" & server_pid=$!
for _ in $(seq 1 50); do [ -s "$tmpbase/port" ] && break; sleep 0.05; done
[ -s "$tmpbase/port" ]
host="http://127.0.0.1:$(cat "$tmpbase/port")"

mkdir -p "$tmpbase/bin"
cat >"$tmpbase/bin/wenlan" <<'SH'
#!/usr/bin/env bash
printf '%s\n' "${WENLAN_NO_AUTOSTART:-unset}" >>"$WENLAN_STUB_RECORD"
printf '%s\n' "$*" >>"$WENLAN_STUB_ARGS"
printf '%s\n' "${WENLAN_AGENT_NAME:-unset}" >>"$WENLAN_STUB_ARGS.agent"
exit 1
SH
chmod +x "$tmpbase/bin/wenlan"
env -u WENLAN_NO_AUTOSTART \
    PATH="$tmpbase/bin:$PATH" \
    CLAUDE_PLUGIN_ROOT="$SCRIPT_DIR/.." \
    WENLAN_STUB_RECORD="$tmpbase/wenlan-env" \
    WENLAN_STUB_ARGS="$tmpbase/wenlan-args" \
    WENLAN_HOST="$host" \
    bash "$HOOK" <<JSON >/dev/null
{"cwd":"$PWD"}
JSON
[ -s "$tmpbase/wenlan-env" ]
[ -z "$(grep -v '^1$' "$tmpbase/wenlan-env")" ]
if grep -q 'import-pending' "$tmpbase/wenlan-args"; then echo "the hook imported with no Space" >&2; exit 1; fi

env -u WENLAN_NO_AUTOSTART \
    PATH="$tmpbase/bin:$PATH" \
    WENLAN_SPACE=work \
    CLAUDE_PLUGIN_ROOT="$SCRIPT_DIR/.." \
    WENLAN_STUB_RECORD="$tmpbase/wenlan-env" \
    WENLAN_STUB_ARGS="$tmpbase/wenlan-args" \
    WENLAN_HOST="$host" \
    bash "$HOOK" <<JSON >/dev/null
{"cwd":"$PWD"}
JSON
[ -z "$(grep -v '^1$' "$tmpbase/wenlan-env")" ]
grep -Eq '^--space .+ handoff import-pending$' "$tmpbase/wenlan-args"

# A program off PATH imports too: the new folder, the Windows one, the old one.
bare_path=""
old_ifs="$IFS"; IFS=:
for dir in $PATH; do
    [ -x "$dir/wenlan" ] || bare_path="$bare_path${bare_path:+:}$dir"
done
IFS="$old_ifs"
for bin_dir in .local/bin AppData/Local/Programs/Wenlan/bin .wenlan/bin; do
    mkdir -p "$tmpbase/homes/$bin_dir/$bin_dir"
    cp "$tmpbase/bin/wenlan" "$tmpbase/homes/$bin_dir/$bin_dir/wenlan"
    : >"$tmpbase/wenlan-args"
    printf '{"cwd":"%s"}' "$PWD" | HOME="$tmpbase/homes/$bin_dir" PATH="$bare_path" \
        WENLAN_SPACE=work CLAUDE_PLUGIN_ROOT="$SCRIPT_DIR/.." \
        WENLAN_STUB_RECORD="$tmpbase/wenlan-env" WENLAN_STUB_ARGS="$tmpbase/wenlan-args" \
        WENLAN_HOST="$host" bash "$HOOK" >/dev/null
    grep -Eq '^--space .+ handoff import-pending$' "$tmpbase/wenlan-args" ||
        { echo "a program only in ~/$bin_dir did not import" >&2; exit 1; }
done

mkdir -p "$tmpbase/no-space-plugin/scripts"
cat >"$tmpbase/no-space-plugin/scripts/resolve-space.sh" <<'SH'
#!/usr/bin/env bash
exit 0
SH
chmod +x "$tmpbase/no-space-plugin/scripts/resolve-space.sh"
: >"$tmpbase/wenlan-args"
no_space=$(printf '{"cwd":"%s"}' "$PWD" | env -u WENLAN_SPACE \
    PATH="$tmpbase/bin:$PATH" \
    CLAUDE_PLUGIN_ROOT="$tmpbase/no-space-plugin" \
    WENLAN_STUB_RECORD="$tmpbase/wenlan-env" \
    WENLAN_STUB_ARGS="$tmpbase/wenlan-args" \
    WENLAN_HOST="$host" \
    bash "$HOOK")
printf '%s' "$no_space" | grep -Fq 'call recall for it'
if printf '%s' "$no_space" | grep -Fq 'Wenlan Brief'; then echo "a Brief was shown with no Space" >&2; exit 1; fi
if grep -q 'import-pending' "$tmpbase/wenlan-args"; then echo "the hook imported with no Space" >&2; exit 1; fi

out=$(printf '{"cwd":"%s"}' "$PWD" | WENLAN_HOST="$host" WENLAN_SPACE=work bash "$HOOK")
printf '%s' "$out" | grep -Fq 'item-1: Ship S2'
printf '%s' "$out" | grep -Fq 'item-2: Later work'
if printf '%s' "$out" | grep -Fq 'SECRET DETAIL'; then echo "an item's details were shown" >&2; exit 1; fi
[ "$(printf '%s' "$out" | wc -c | tr -d ' ')" -le 8000 ]
codex=$(printf '{"cwd":"%s","model":"gpt-6.2","source":"startup","hook_event_name":"SessionStart"}' "$PWD" | WENLAN_HOOK_HOST=codex WENLAN_HOST="$host" WENLAN_SPACE=work bash "$HOOK")
# UX-WHO-13: both are told to save what the person settles.
printf '%s' "$codex" | python3 -c 'import json,sys
body=json.load(sys.stdin)
assert body["hookSpecificOutput"]["hookEventName"] == "SessionStart"
context = body["hookSpecificOutput"]["additionalContext"]
assert "item-1: Ship S2" in context
assert "call recall for it" in context and "settles or changes a decision" in context and "forget that" in context'
printf '%s' "$out" | grep -Fq 'fact that will still matter in a later chat, even in passing while they ask for something else, keep each such point' # Claude Code too
printf '%s' "$out" | grep -Fq 'goes in about_you and not in capture' # UX-YOU-2: one fact, one home
# UX-YOU-1: both get the person's page, and nothing about it when it is empty.
if printf '%s' "$out" | grep -Fq 'About the person.'; then echo "an empty page was shown" >&2; exit 1; fi
printf '%s' '{"text":"","version":"v2","start_text":"About the person. Facts.\n- Lives in Lyon"}' >"$tmpbase/about"
for tool in claude codex; do
    known=$(printf '{"cwd":"%s"}' "$PWD" | WENLAN_HOOK_HOST=$tool WENLAN_HOST="$host" WENLAN_SPACE=work bash "$HOOK")
    printf '%s' "$known" | grep -Fq -- '- Lives in Lyon'
    printf '%s' "$known" | grep -Fq 'item-1: Ship S2'
done
# The Brief can fail, as for a deleted Space, and the page still arrives.
touch "$tmpbase/no-brief"
known=$(printf '{"cwd":"%s"}' "$PWD" | WENLAN_HOST="$host" WENLAN_SPACE=work bash "$HOOK")
printf '%s' "$known" | grep -Fq -- '- Lives in Lyon'
rm "$tmpbase/no-brief"
printf '{"text":"","version":"v1"}' >"$tmpbase/about"
down=$(printf '{"cwd":"%s"}' "$PWD" | WENLAN_HOST=http://127.0.0.1:9 WENLAN_SPACE=work bash "$HOOK")
[ -z "$down" ]
down=$(printf '{"cwd":"%s"}' "$PWD" | WENLAN_HOOK_HOST=codex WENLAN_HOST=http://127.0.0.1:9 WENLAN_SPACE=work bash "$HOOK")
[ -z "$down" ]
python3 - "$tmpbase/response" <<'PY'
import json, sys
body = json.load(open(sys.argv[1]))
body["brief"]["backlog"] = [
    {"id": "old-%03d" % n, "text": "older work " + "x" * 80, "state": "backlog",
     "added_at": 100 + n, "version": 1} for n in range(200)
] + [{"id": "recently-changed", "text": "changed last", "state": "backlog",
      "added_at": 1, "updated_at": 9999, "version": 2}]
json.dump(body, open(sys.argv[1], "w"))
PY
big=$(printf '{"cwd":"%s"}' "$PWD" | WENLAN_HOST="$host" WENLAN_SPACE=work bash "$HOOK")
printf '%s' "$big" | grep -Fq 'recently-changed: changed last'
if printf '%s' "$big" | grep -Fq 'old-000'; then echo "oldest line was not the one cut" >&2; exit 1; fi
[ "$(printf '%s' "$big" | wc -c | tr -d ' ')" -le 8000 ]
printf '%s' "{\"cwd\":\"$PWD\"}" | WENLAN_HOOK_HOST=codex WENLAN_HOST="$host" WENLAN_SPACE=work bash "$HOOK" | python3 -c 'import json,sys
context = json.load(sys.stdin)["hookSpecificOutput"]["additionalContext"]
assert len(context) <= 8000 and "forget that" in context and "recently-changed" in context'
# The hook says which tool and conversation is asking, on its own requests
# and on the `wenlan` command it runs.
ask_as() { # host tool as WENLAN_HOOK_HOST, session id
    printf '{"cwd":"%s","session_id":"%s"}' "$PWD" "$2" |
        env -u WENLAN_AGENT_NAME -u WENLAN_SESSION PATH="$tmpbase/bin:$PATH" \
            WENLAN_HOOK_HOST="$1" WENLAN_HOST="$host" WENLAN_SPACE=work \
            WENLAN_STUB_RECORD="$tmpbase/wenlan-env" \
            WENLAN_STUB_ARGS="$tmpbase/wenlan-args" bash "$HOOK" >/dev/null
}
: >"$tmpbase/wenlan-args.agent"
ask_as "" abc-123
grep -iq '^x-agent-name: claude-code$' "$tmpbase/headers"
grep -iq '^x-wenlan-session: claude-code:abc-123$' "$tmpbase/headers"
grep -qx 'claude-code' "$tmpbase/wenlan-args.agent"
ask_as codex 019a-77b
grep -iq '^x-agent-name: codex$' "$tmpbase/headers"
grep -iq '^x-wenlan-session: codex:019a-77b$' "$tmpbase/headers"
# A tool name in any script goes out as UTF-8 bytes, and the Brief still shows.
named=$(printf '{"cwd":"%s"}' "$PWD" |
    PATH="$tmpbase/bin:$PATH" WENLAN_AGENT_NAME='文瀾助手' WENLAN_HOST="$host" WENLAN_SPACE=work \
        WENLAN_STUB_RECORD="$tmpbase/wenlan-env" WENLAN_STUB_ARGS="$tmpbase/wenlan-args" bash "$HOOK")
printf '%s' "$named" | grep -Fq 'recently-changed: changed last' ||
    { echo "a Chinese tool name lost the Brief" >&2; exit 1; }
[ "$(cat "$tmpbase/agent")" = '文瀾助手' ]
# New notes are asked for in a folder with no Space too, never from a
# conversation locked to one Space, and not once the person turned it off.
nowhere=$(mktemp -d "$tmpbase/nowhere.XXXX")
printf '{"state":"waiting","unread":7}' >"$tmpbase/notes"
notes=$(printf '{"cwd":"%s"}' "$nowhere" | env -u WENLAN_SPACE HOME="$nowhere" WENLAN_HOST="$host" bash "$HOOK")
printf '%s' "$notes" | grep -Fq 'keep 7 note(s)'
printf '%s' "$notes" | grep -Fq 'ai_memory(action="read_notes")'
locked=$(printf '{"cwd":"%s"}' "$nowhere" | WENLAN_SPACE=work HOME="$nowhere" WENLAN_HOST="$host" bash "$HOOK")
if printf '%s' "$locked" | grep -Fq 'note(s)'; then echo "a locked conversation was asked to read notes" >&2; exit 1; fi
printf '{"state":"off","unread":7}' >"$tmpbase/notes"
off=$(printf '{"cwd":"%s"}' "$nowhere" | env -u WENLAN_SPACE HOME="$nowhere" WENLAN_HOST="$host" bash "$HOOK")
if printf '%s' "$off" | grep -Fq 'note(s)'; then echo "asked to read notes after they were turned off" >&2; exit 1; fi
# Pages a changed decision may contradict are asked for the same way (UX-HAND-9).
printf '{"state":"waiting","decisions":1,"pages":2}' >"$tmpbase/sentences"
pages=$(printf '{"cwd":"%s"}' "$nowhere" | env -u WENLAN_SPACE HOME="$nowhere" WENLAN_HOST="$host" bash "$HOOK")
printf '%s' "$pages" | grep -Fq 'when only your answer is left to write, call steep(action="check"); answer'
if printf '%s' "$pages" | grep -Fq 'note(s)'; then echo "asked to read notes when only pages wait" >&2; exit 1; fi
printf '{"state":"waiting","unread":7}' >"$tmpbase/notes"
both=$(printf '{"cwd":"%s"}' "$nowhere" | env -u WENLAN_SPACE HOME="$nowhere" WENLAN_HOST="$host" bash "$HOOK")
printf '%s' "$both" | grep -Fq 'ai_memory(action="read_notes"), then steep(action="check")'
locked_pages=$(printf '{"cwd":"%s"}' "$nowhere" | WENLAN_SPACE=work HOME="$nowhere" WENLAN_HOST="$host" bash "$HOOK")
if printf '%s' "$locked_pages" | grep -Fq 'action="check"'; then echo "a locked conversation was asked to check pages" >&2; exit 1; fi
printf '{"state":"off","decisions":0,"pages":0}' >"$tmpbase/sentences"
# UX-WHO-14: every conversation is told to look in Wenlan first, in a folder with no Space too.
for said in "$off" "$notes" "$locked" "$named"; do
    printf '%s' "$said" | grep -Fq 'call recall for it' ||
        { echo "a conversation was not told to look in Wenlan first" >&2; exit 1; }
done
# A slow answer still means Wenlan is there; a tool turned off hears nothing.
: >"$tmpbase/slow"
slow=$(printf '{"cwd":"%s"}' "$nowhere" | env -u WENLAN_SPACE HOME="$nowhere" WENLAN_HOST="$host" bash "$HOOK")
printf '%s' "$slow" | grep -Fq 'call recall for it'
slow=$(printf '{"cwd":"%s"}' "$nowhere" | WENLAN_SPACE=work HOME="$nowhere" WENLAN_HOST="$host" bash "$HOOK")
printf '%s' "$slow" | grep -Fq 'call recall for it'
: >"$tmpbase/refuse"
refused=$(printf '{"cwd":"%s"}' "$nowhere" | env -u WENLAN_SPACE HOME="$nowhere" WENLAN_HOOK_HOST=codex WENLAN_HOST="$host" bash "$HOOK")
[ -z "$refused" ] || { echo "a tool the person turned off was told something" >&2; exit 1; }
printf '16 passed, 0 failed\n'
