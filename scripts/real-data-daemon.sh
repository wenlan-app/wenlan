#!/usr/bin/env bash
# Start (or stop) a scratch wenlan-server on a copy made by real-data-copy.sh.
# Builds nothing: it takes the binaries already in this checkout's target dir, or
# in WENLAN_BIN_DIR when set. The daemon runs from its own copy of wenlan-server
# in <copy>/bin, and --stop kills no process that runs anything else.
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
PIDFILE="$STATE/wenlan-server.pid"
# The daemon's program, and how it is told from another that now has its pid.
SERVER="$COPY/bin/wenlan-server"
FILES="$(dirname "$0")/real-data-copy-seal.py"

pid_alive() { kill -0 "$1" 2>/dev/null; }
runs_server() {
  local file
  [[ /proc/$1/exe -ef $SERVER ]] && return 0
  while read -r file; do
    [[ $file -ef $SERVER ]] && return 0
  done < <(lsof -w -a -p "$1" -d txt -Fn 2>/dev/null | sed -n 's/^n//p')
  return 1
}

# The copy is checked before the pid file is touched: a link could lead it, or
# daemon/, anywhere.
if ((STOP)); then
  # The files only: a daemon that has since stored a row that reaches outside must
  # still be stopped.
  python3 "$FILES" files "$COPY"
  [[ -f "$PIDFILE" ]] || { echo "no recorded daemon for $COPY"; exit 0; }
  pid="$(cat "$PIDFILE")"
  if pid_alive "$pid"; then
    runs_server "$pid" || { echo "pid $pid is not running $SERVER; not stopped" >&2; exit 1; }
    kill "$pid"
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

if [[ -f "$PIDFILE" ]] && pid_alive "$(cat "$PIDFILE")"; then
  echo "a daemon for this copy is already running (pid $(cat "$PIDFILE"))" >&2; exit 1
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
cat >"$COPY/scratch.env" <<EOF
# source this before any CLI, MCP or AI-tool run against the copy
export HOME="$FAKE_HOME"
export WENLAN_DATA_DIR="$DATA"
export WENLAN_DEV_STATE_DIR="$COPY"
# No CLAUDE_CONFIG_DIR: with it set, Claude Code looks for a login under another
# keychain name and reports "Not logged in". HOME alone points it at the copy.
export CODEX_HOME="$FAKE_HOME/.codex"
export WENLAN_PORT="$PORT"
export WENLAN_HOST="$HOST"
export WENLAN_NO_AUTOSTART=1
export WENLAN_BIN="$TARGET"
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
if os.fork():
    os.wait(); sys.exit(0)  # first child writes the pid file before exiting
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
echo "started wenlan-server pid $pid on $HOST (log: $LOG)"
ok=0
for _ in $(seq 1 240); do
  pid_alive "$pid" || { echo "daemon exited during start; last log lines:" >&2; tail -20 "$LOG" >&2; rm -f "$PIDFILE"; exit 1; }
  if curl -fsS -m 2 "$HOST/api/health" >/dev/null 2>&1; then ok=1; break; fi
  sleep 1
done
((ok)) || { echo "no health answer after 240 s; stopping" >&2; kill "$pid"; exit 1; }

refuse() { echo "REFUSING: $1; stopping pid $pid" >&2; kill "$pid"; rm -f "$PIDFILE"; exit 1; }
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
