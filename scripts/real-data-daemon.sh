#!/usr/bin/env bash
# Start (or stop) a scratch wenlan-server on a copy made by real-data-copy.sh.
# Builds nothing: it takes the binaries already in this checkout's target dir, or
# in WENLAN_BIN_DIR when set. The daemon runs from its own copy of wenlan-server
# in <copy>/bin. A recorded pid is killed only while its whole command line and
# its start time are the ones the pid file holds.
#
#   scripts/real-data-daemon.sh <copy dir> [--port N]   start, verify, print env
#   scripts/real-data-daemon.sh <copy dir> --stop        stop the recorded pid
#
# Before every start the copy is checked again, as when it was sealed.
# The daemon gets HOME, WENLAN_DATA_DIR, WENLAN_DEV_STATE_DIR, CODEX_HOME, TMPDIR
# and the model cache inside the copy, no way to download a model, the reranker
# off, its own port, WENLAN_NO_AUTOSTART=1, and of your environment only the
# program path, language, logging and library settings: any other variable could
# name a real folder. It is stopped again unless
# /api/health's data root and /api/knowledge/path are both inside the copy. It
# runs detached, so it outlives the shell that started it.
#
# The env file it writes (<copy>/scratch.env) is what any CLI, MCP or AI-tool
# run against the copy must source. wenlan-mcp ignores the environment for its
# daemon address: always pass --origin-url "$WENLAN_HOST", or it talks to the
# real app on 7878.
set -euo pipefail

COPY="${1:-}"
[[ -n "$COPY" && -d "$COPY/data" && -d "$COPY/ai-tools/home" ]] || {
  echo "usage: $0 <copy dir made by real-data-copy.sh> [--port N|--stop]" >&2; exit 2; }
COPY="$(cd "$COPY" && pwd -P)"
shift
PORT=17931
STOP=0
while (($#)); do
  case "$1" in
    --port) PORT="$2"; shift 2 ;;
    --stop) STOP=1; shift ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
done

STATE="$COPY/daemon"
PIDFILE="$STATE/wenlan-server.pid" # the pid and when it started; then its command line
SERVER="$COPY/bin/wenlan-server"
FILES="$(dirname "$0")/real-data-copy-seal.py"

pid_alive() { kill -0 "$1" 2>/dev/null; }
# When $pid started and its command line, each in one form whatever the shell's
# language and time zone.
started() { LC_ALL=C TZ=UTC0 ps -o lstart= -p "$pid" 2>/dev/null | xargs || true; }
command_line() { LC_ALL=C ps -ww -o args= -p "$pid" 2>/dev/null || true; }
# A dead daemon's pid goes to other programs.
stop_own() {
  if [[ -n $born && "$(command_line)" == "$args" && "$(started)" == "$born" ]]; then
    kill "$pid"
  else
    echo "pid $pid is not the copy's daemon; nothing was stopped" >&2; return 1
  fi
}

# The copy is checked before the pid file is touched: a link could lead it, or
# daemon/, anywhere.
if ((STOP)); then
  # The files only: a daemon that has since stored a row that reaches outside must
  # still be stopped.
  python3 "$FILES" files "$COPY"
  [[ -f "$PIDFILE" ]] || { echo "no recorded daemon for $COPY"; exit 0; }
  { read -r pid born; IFS= read -r args; } <"$PIDFILE" || true
  if pid_alive "$pid"; then
    stop_own || exit 1
    for _ in $(seq 1 60); do pid_alive "$pid" || break; sleep 0.5; done
    pid_alive "$pid" && { echo "pid $pid did not exit" >&2; exit 1; }
  fi
  rm -f "$PIDFILE"; echo "stopped pid $pid"; exit 0
fi

# real-data-copy-seal.py writes this last: without it a link may still reach real files.
[[ -f "$COPY/.sealed" && ! -L "$COPY/.sealed" ]] || { echo "refusing: $COPY has no .sealed, so it is not a finished copy" >&2; exit 1; }
# The seal is not taken on trust: the copy may have changed since.
python3 "$FILES" recheck "$COPY"

REPO="$(cd "$(dirname "$0")/.." && pwd -P)"
# WENLAN_BIN_DIR: a folder of built binaries (the dev channel's builds), instead of
# this checkout's target/debug.
TARGET="${WENLAN_BIN_DIR:-${CARGO_TARGET_DIR:-$REPO/target}/debug}"
for bin in wenlan-server wenlan-mcp wenlan; do
  [[ -x "$TARGET/$bin" ]] || { echo "missing $TARGET/$bin: build first (cargo build -p wenlan-server -p wenlan-mcp -p wenlan)" >&2; exit 1; }
done

if [[ -f "$PIDFILE" ]] && pid="$(head -n 1 "$PIDFILE" | cut -d' ' -f1)" && pid_alive "$pid"; then
  echo "a daemon for this copy is already running (pid $pid)" >&2; exit 1
fi
if curl -fsS -m 2 "http://127.0.0.1:$PORT/api/health" >/dev/null 2>&1; then
  echo "port $PORT already answers: pick another with --port" >&2; exit 1
fi

mkdir -p "$STATE" "$COPY/bin"
cp "$TARGET/wenlan-server" "$SERVER.new"
mv -f "$SERVER.new" "$SERVER" # in one step, even when TARGET is the copy's bin/

FAKE_HOME="$COPY/ai-tools/home"
DATA="$COPY/data"
HOST="http://127.0.0.1:$PORT"
# Quoted for a shell and for product_check.py, which reads the file with shlex.
# Not printf %q: the macOS bash writes a name beyond ASCII in a form shlex cannot read.
q() { python3 -c 'import shlex,sys; print(shlex.quote(sys.argv[1]))' "$1"; }
cat >"$COPY/scratch.env" <<EOF
# source this before any CLI, MCP or AI-tool run against the copy
export HOME=$(q "$FAKE_HOME")
export WENLAN_DATA_DIR=$(q "$DATA")
export WENLAN_DEV_STATE_DIR=$(q "$COPY")
# No CLAUDE_CONFIG_DIR: with it set, Claude Code looks for a login under another
# keychain name and reports "Not logged in". HOME alone points it at the copy.
export CODEX_HOME=$(q "$FAKE_HOME/.codex")
export WENLAN_PORT=$(q "$PORT")
export WENLAN_HOST=$(q "$HOST")
export WENLAN_NO_AUTOSTART=1
export WENLAN_BIN=$(q "$TARGET")
unset WENLAN_SESSION
EOF
# An MCP config a Claude run can pass with --mcp-config --strict-mcp-config.
cat >"$COPY/scratch-mcp.json" <<EOF
{"mcpServers":{"wenlan":{"command":"$TARGET/wenlan-mcp","args":["--origin-url","$HOST"]}}}
EOF

LOG="$STATE/wenlan-server.log"
# Double fork + setsid: the daemon must not die with this shell's session.
python3 - "$SERVER" "$LOG" "$PIDFILE" "$FAKE_HOME" "$DATA" "$COPY" "$PORT" <<'PY'
import os, sys
server, log, pidfile, home, data, state, port = sys.argv[1:]
keep = ("PATH", "LANG", "LC_ALL", "LC_CTYPE", "RUST_LOG", "RUST_BACKTRACE",
        "LD_LIBRARY_PATH", "DYLD_LIBRARY_PATH", "ORT_DYLIB_PATH")
env = {k: os.environ[k] for k in keep if k in os.environ}
env.update(HOME=home, WENLAN_DATA_DIR=data, WENLAN_DEV_STATE_DIR=state,
           CODEX_HOME=os.path.join(home, ".codex"), TMPDIR=os.path.dirname(pidfile),
           WENLAN_PORT=port, WENLAN_NO_AUTOSTART="1")
# The model comes from the copy's cache, and a missing one is not downloaded.
# fastembed 5.13.1 reads HF_HOME and HF_ENDPOINT (src/common.rs:170-174). Neither
# it nor hf-hub 0.4.3 reads HF_HUB_OFFLINE, so the dead address is what stops it.
# The reranker's download ignores that address (src/reranking/impl.rs:66-74), so
# the reranker is off; the variable wins over config.json (core reranker.rs:271).
env.update(HF_HOME=os.path.join(data, "memorydb/fastembed_cache"),
           HF_HUB_OFFLINE="1", HF_ENDPOINT="http://127.0.0.1:0",
           WENLAN_RERANKER_MODE="off")
execed, open_until_exec = os.pipe()  # Python closes both on exec
if os.fork():
    os.close(open_until_exec)
    os.wait()  # first child writes the pid file before exiting
    os.read(execed, 1); sys.exit(0)  # until the daemon runs, ps shows this script
os.setsid()
pid = os.fork()
if pid:
    open(pidfile, "w").write(str(pid)); os._exit(0)
fd = os.open(log, os.O_WRONLY | os.O_CREAT | os.O_APPEND, 0o600)
os.dup2(fd, 1); os.dup2(fd, 2)
os.dup2(os.open(os.devnull, os.O_RDONLY), 0)
os.chdir(state)
os.execve(server, [server], env)
PY

pid="$(cat "$PIDFILE")"
born="$(started)"
args="$(command_line)"
printf '%s %s\n%s\n' "$pid" "$born" "$args" >"$PIDFILE"
echo "started wenlan-server pid $pid on $HOST (log: $LOG)"
refuse() { echo "REFUSING: $1" >&2; stop_own && { rm -f "$PIDFILE"; echo "stopped pid $pid" >&2; }; exit 1; }
ok=0
for _ in $(seq 1 240); do
  pid_alive "$pid" || { echo "daemon exited during start; last log lines:" >&2; tail -20 "$LOG" >&2; rm -f "$PIDFILE"; exit 1; }
  if curl -fsS -m 2 "$HOST/api/health" >/dev/null 2>&1; then ok=1; break; fi
  sleep 1
done
((ok)) || refuse "no health answer after 240 s"

inside() { python3 -c 'import os,sys; a,b=map(os.path.realpath,sys.argv[1:]); sys.exit(0 if a==b or a.startswith(b+os.sep) else 1)' "$1" "$2"; }
health="$(curl -fsS -m 5 "$HOST/api/health")"
kpath="$(curl -fsS -m 5 "$HOST/api/knowledge/path")"
root="$(printf '%s' "$health" | python3 -c 'import json,sys; print(json.load(sys.stdin).get("data_root") or "")')"
pages="$(printf '%s' "$kpath" | python3 -c 'import json,sys; print(json.load(sys.stdin).get("path") or "")')"
[[ -n "$root" ]] || refuse "daemon did not report its data root"
[[ -n "$pages" ]] || refuse "daemon did not report its pages folder"
inside "$root" "$COPY" || refuse "data root $root is outside the copy"
inside "$pages" "$COPY" || refuse "pages folder $pages is outside the copy"
echo "verified: data root $root"
echo "verified: pages     $pages"
echo "env file: $COPY/scratch.env   (source it before any CLI or AI-tool run)"
echo "mcp file: $COPY/scratch-mcp.json"
echo "stop:     $0 $COPY --stop"
