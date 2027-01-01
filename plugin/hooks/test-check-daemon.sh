#!/usr/bin/env bash
# Bash tests for check-daemon.sh. A closed port drives the not-running branch;
# a loopback HTTP stub answering /api/health drives the version-drift branch.

set -u

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
HOOK="$SCRIPT_DIR/check-daemon.sh"
tmpbase="$(mktemp -d)"
trap 'rm -rf "$tmpbase"' EXIT

pass=0
fail=0

check() {
    name="$1"; expect="$2"; shift 2
    case "$1" in
        contains)
            case "$2" in *"$expect"*) ok=1 ;; *) ok=0 ;; esac ;;
        missing)
            case "$2" in *"$expect"*) ok=0 ;; *) ok=1 ;; esac ;;
    esac
    if [ "$ok" -eq 1 ]; then
        printf 'PASS  %s\n' "$name"; pass=$((pass + 1))
    else
        printf 'FAIL  %s\n  needle: %s\n  got:    %s\n' "$name" "$expect" "$2" >&2
        fail=$((fail + 1))
    fi
}

stub="$tmpbase/wenlan"
cat > "$stub" <<'EOF'
#!/usr/bin/env bash
if [ "$1" = "--format" ] && [ "$2" = "json" ] && [ "$3" = "outbox" ] && [ "$4" = "status" ]; then
    printf '%s\n' "$OUTBOX_JSON"
    exit 0
fi
exit 1
EOF
chmod +x "$stub"

HEALTH='http://127.0.0.1:1/api/health'

out=$(OUTBOX_JSON='{"queued":2,"failed":1}' WENLAN_HEALTH_URL="$HEALTH" WENLAN_CLI="$stub" bash "$HOOK" 2>&1)
rc=$?
check 'not-running line present' 'Wenlan is not running' contains "$out"
check 'outbox counts reported' '2 handoff note(s) waiting to sync, 1 failed' contains "$out"
[ "$rc" -eq 0 ] || { echo "FAIL exit 0 with queued+failed (got $rc)" >&2; fail=$((fail + 1)); }

out=$(OUTBOX_JSON='{"queued":0,"failed":0}' WENLAN_HEALTH_URL="$HEALTH" WENLAN_CLI="$stub" bash "$HOOK" 2>&1)
rc=$?
check 'no outbox line when empty' 'waiting to sync' missing "$out"
[ "$rc" -eq 0 ] || { echo "FAIL exit 0 with empty outbox (got $rc)" >&2; fail=$((fail + 1)); }

out=$(WENLAN_HEALTH_URL="$HEALTH" WENLAN_CLI='/nonexistent' bash "$HOOK" 2>&1)
rc=$?
check 'no outbox line when CLI missing' 'waiting to sync' missing "$out"
[ "$rc" -eq 0 ] || { echo "FAIL exit 0 with missing CLI (got $rc)" >&2; fail=$((fail + 1)); }

# A program off PATH is found in each folder, by the hook and by the command
# that setup gives for a stopped Wenlan.
bare_path=""
old_ifs="$IFS"; IFS=:
for dir in $PATH; do
    [ -x "$dir/wenlan" ] || bare_path="$bare_path${bare_path:+:}$dir"
done
IFS="$old_ifs"
SETUP="$SCRIPT_DIR/../skills/setup/SKILL.md"
turn_on="$(awk '/^If present but/ {on=1} on && /^```$/ {exit} on && !/^```|^If present|^$/' "$SETUP")"
for bin_dir in .local/bin AppData/Local/Programs/Wenlan/bin .wenlan/bin; do
    home="$tmpbase/homes/$bin_dir"
    mkdir -p "$home/$bin_dir"
    cp "$stub" "$home/$bin_dir/wenlan"
    printf 'echo "asked: $*"\n' >> "$home/$bin_dir/wenlan"
    sed -i.bak 's/^exit 1$//' "$home/$bin_dir/wenlan"
    out=$(env -u WENLAN_CLI HOME="$home" PATH="$bare_path" OUTBOX_JSON='{"queued":2,"failed":0}' \
        WENLAN_HEALTH_URL="$HEALTH" bash "$HOOK" 2>&1)
    check "a program only in ~/$bin_dir reports its outbox" '2 handoff note(s)' contains "$out"
    out=$(HOME="$home" PATH="$bare_path" bash -c "$turn_on" 2>&1)
    check "setup turns on a program only in ~/$bin_dir" 'asked: background on' contains "$out"
done

# Version drift: the stub answers with a chosen daemon version.
www="$tmpbase/www"
mkdir -p "$www/api"
# The stub binds port 0 itself and publishes the port once bound: no
# pick-then-bind race, and readiness is the port file, not a guess.
cat > "$tmpbase/server.py" <<'PY'
import http.server
import os
import pathlib
import sys

os.chdir(sys.argv[1])


class Handler(http.server.SimpleHTTPRequestHandler):
    # Records each POST body under posts/<path>, so a test can read what the
    # hook sent.
    def do_POST(self):
        body = self.rfile.read(int(self.headers.get("Content-Length", 0)))
        target = pathlib.Path("posts" + self.path)
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(body)
        # The request headers go beside the body.
        pathlib.Path("posts" + self.path + ".headers").write_text(str(self.headers))
        # Answers answers/<path> once when a test put one there, as the
        # daemon gives its one-time notice to one asker only; otherwise {}.
        answer = pathlib.Path("answers" + self.path)
        reply = b"{}"
        if answer.is_file():
            reply = answer.read_bytes()
            answer.unlink()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.end_headers()
        self.wfile.write(reply)


server = http.server.HTTPServer(("127.0.0.1", 0), Handler)
pathlib.Path(sys.argv[2]).write_text(str(server.server_address[1]))
server.serve_forever()
PY
python3 "$tmpbase/server.py" "$www" "$tmpbase/port" >/dev/null 2>&1 &
server=$!
trap 'kill "$server" 2>/dev/null; wait "$server" 2>/dev/null; rm -rf "$tmpbase"' EXIT
for _ in $(seq 1 50); do
    [ -s "$tmpbase/port" ] && break
    sleep 0.1
done
[ -s "$tmpbase/port" ] || { echo "FAIL stub daemon did not start" >&2; exit 1; }
port=$(cat "$tmpbase/port")
plugin_root="$tmpbase/plugin"
mkdir -p "$plugin_root/.claude-plugin"
mkdir -p "$plugin_root/scripts"
cp "$SCRIPT_DIR/../scripts/version-drift.sh" "$plugin_root/scripts/version-drift.sh"

drift_run() { # $1 daemon version, $2 plugin version
    printf '{"status":"ok","version":"%s"}' "$1" > "$www/api/health"
    printf '{"version":"%s"}' "$2" > "$plugin_root/.claude-plugin/plugin.json"
    CLAUDE_PLUGIN_ROOT="$plugin_root" WENLAN_HEALTH_URL="http://127.0.0.1:$port/api/health" \
        WENLAN_CLI='/nonexistent' bash "$HOOK" 2>&1 </dev/null
}

out=$(drift_run '0.17.0+gf240c141' '0.18.0')
check 'published daemon with build metadata still warns on minor drift' \
    'daemon v0.17.0+gf240c141, plugin expects v0.18.0' contains "$out"
out=$(drift_run '0.17.0+gf240c141' '0.17.0')
check 'build metadata alone is not drift' 'plugin expects' missing "$out"
out=$(drift_run '0.17.2' '0.17.0')
check 'patch drift stays quiet' 'plugin expects' missing "$out"
out=$(drift_run '0.16.0+gd1c92ea2' '0.17.0')
check 'source build a minor behind warns' 'plugin expects v0.17.0' contains "$out"

# A proxy that answers nothing must not hide a Wenlan that runs.
out=$(export http_proxy=http://127.0.0.1:9 no_proxy='' NO_PROXY=''; drift_run '0.17.0' '0.17.0')
check 'a proxy does not hide a running daemon' 'not running' missing "$out"

# A running daemon is told the plugin connected Claude Code.
rm -rf "$www/posts"
drift_run '0.17.0' '0.17.0' >/dev/null
registered=$(cat "$www/posts/api/agents" 2>/dev/null)
check 'registers claude-code with a running daemon' '"name":"claude-code"' contains "$registered"

# Told once (UX-MEM-9): the daemon's one-time notice that Wenlan began
# sharing what the AI tools remember is passed on with how to take it back;
# the next session, which gets none, says nothing.
mkdir -p "$www/answers/api/import/ai-memory"
printf '%s' '{"notice":{"memories":14,"tools":["Claude Code","Codex"],"more":true,"text":"Wenlan now shares what your AI tools remember. 14 memories came in from Claude Code and Codex, and more are being read. Every AI tool you use can now use them. Passwords stay out. Nothing is shared with a team.","how":"To take them back or turn this off, run `wenlan sources ai-memory`."}}' \
    > "$www/answers/api/import/ai-memory/told"
out=$(drift_run '0.17.0' '0.17.0')
check 'ux_mem_9 first session relays the notice' \
    '14 memories came in from Claude Code and Codex, and more are being read. Every AI tool you use can now use them. Passwords stay out. Nothing is shared with a team. To take them back or turn this off, run `wenlan sources ai-memory`.' contains "$out"
out=$(drift_run '0.17.0' '0.17.0')
check 'ux_mem_9 second session says nothing' 'what your AI tools remember' missing "$out"
printf '%s' '{"notice":null}' > "$www/answers/api/import/ai-memory/told"
out=$(drift_run '0.17.0' '0.17.0')
check 'ux_mem_9 nothing came in, nothing said' 'what your AI tools remember' missing "$out"

# The hook says which tool and conversation is asking, so a tool the person
# turned off is not answered and uses up no notice. The health probe stays
# unnamed: refused, it would read as Wenlan not running.
rm -rf "$www/posts"
printf '{"session_id":"abc-123","hook_event_name":"SessionStart"}' |
    env -u WENLAN_AGENT_NAME -u WENLAN_SESSION CLAUDE_PLUGIN_ROOT="$plugin_root" \
        WENLAN_HEALTH_URL="http://127.0.0.1:$port/api/health" WENLAN_CLI='/nonexistent' \
        bash "$HOOK" >/dev/null 2>&1
for route in agents import/ai-memory/told; do
    sent=$(cat "$www/posts/api/$route.headers" 2>/dev/null | tr '[:upper:]' '[:lower:]')
    check "$route names the tool" 'x-agent-name: claude-code' contains "$sent"
    check "$route names the session" 'x-wenlan-session: claude-code:abc-123' contains "$sent"
done

printf '\n%d passed, %d failed\n' "$pass" "$fail"
[ "$fail" -eq 0 ]
