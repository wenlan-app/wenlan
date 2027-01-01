#!/usr/bin/env bash
# Fake-host tests for scripts/dev-channel.sh: update, rollback, data restore,
# a port taken by another daemon, a release-tag build, a failed backup, a
# known-bad commit, `stable`, and a tried PR staying off the real library.
# Every tool the script touches on a Mac (uname, launchctl, git, pnpm, cargo,
# curl, lsof, ps, pgrep, osascript) is a fake under a temporary HOME.
set -euo pipefail

REPO_ROOT=$(cd "$(dirname "$0")/.." && pwd)
TMP_ROOT=$(mktemp -d)
# The product check refuses a home reached through a link, and macOS's temp folder is one.
TMP_ROOT=$(cd "$TMP_ROOT" && pwd -P)
trap 'chmod -R u+rwX "$TMP_ROOT" 2>/dev/null; rm -rf "$TMP_ROOT"' EXIT
# Without this, a command that fails outside a check ends the run with no message.
trap 'echo "STOPPED at line $LINENO: $BASH_COMMAND" >&2' ERR

VERSION=0.22.10
STABLE_EXE=/Applications/Wenlan.app/Contents/MacOS/wenlan-server

make_fixture() {
  local root="$TMP_ROOT/$1"
  local fb="$root/fake-bin" st="$root/state"
  mkdir -p "$fb" "$root/home/.wenlan/bin" "$root/home/.wenlan/pages" \
    "$root/home/Library/Application Support/wenlan" "$root/home/Library/LaunchAgents" "$st"
  echo "real db" >"$root/home/Library/Application Support/wenlan/memory.db"
  echo "real key" >"$root/home/Library/Application Support/wenlan/person.key"
  echo "real sign-in" >"$root/home/Library/Application Support/wenlan/github-sign-in.json"
  echo "real sign-in" >"$root/home/Library/Application Support/wenlan/account.json"
  echo '{"spaces":{"x":{"folder":"/real/Google Drive/x"}}}' >"$root/home/Library/Application Support/wenlan/shared-spaces.json"
  echo '{"repo_root":"/real/repo"}' >"$root/home/Library/Application Support/wenlan/repo-wiki.json"
  echo "real page" >"$root/home/.wenlan/pages/one.md"
  mkdir -p "$root/vault"
  printf '{"knowledge_path": "%s", "sources": [{"path": "%s"}], "watch_paths": ["%s"]}\n' \
    "$root/home/.wenlan/pages" "$root/vault" "$root/vault" \
    >"$root/home/Library/Application Support/wenlan/config.json"
  echo "stable plist" >"$root/home/Library/LaunchAgents/com.wenlan.server.plist"

  # serve <port> [<version> <exe>]: what the fake port answers with.
  cat >"$fb/serve" <<EOF
#!/usr/bin/env bash
if [ -z "\${2:-}" ]; then rm -f "$st/\$1" "$st/\$1.exe"; else echo "\$2" >"$st/\$1"; echo "\$3" >"$st/\$1.exe"; fi
EOF
  # The installed app's CLI.
  cat >"$root/home/.wenlan/bin/wenlan" <<EOF
#!/usr/bin/env bash
case "\$1 \$2" in
  "background off") serve 7878 ;;
  "background on") serve 7878 $VERSION $STABLE_EXE ;;
esac
EOF
  chmod +x "$root/home/.wenlan/bin/wenlan"

  cat >"$fb/uname" <<'EOF'
#!/usr/bin/env bash
echo Darwin
EOF
  for t in osascript sleep pnpm node; do
    printf '#!/usr/bin/env bash\necho "$*" >>"%s/%s.log"\nexit 0\n' "$st" "$t" >"$fb/$t"
  done
  cat >"$fb/launchctl" <<EOF
#!/usr/bin/env bash
echo "\$*" >>"$st/launchctl.log"
case "\$1" in
  bootstrap) case "\$3" in *com.wenlan.server.plist) serve 7878 $VERSION $STABLE_EXE ;; esac ;;
  print) exit 1 ;;
esac
exit 0
EOF
  # df -Pk: state/free_kb is the free space (plenty when absent);
  # state/df-broken makes it fail.
  cat >"$fb/df" <<EOF
#!/usr/bin/env bash
[ -f "$st/df-broken" ] && exit 1
echo "Filesystem 1024-blocks Used Available Capacity Mounted on"
echo "/dev/fake 999999999 1 \$(cat "$st/free_kb" 2>/dev/null || echo 900000000) 1% /"
EOF
  cat >"$fb/id" <<'EOF'
#!/usr/bin/env bash
echo 501
EOF
  cat >"$fb/nohup" <<'EOF'
#!/usr/bin/env bash
"$@"
EOF
  # lsof -t prints the "pid" of a listener: the port number itself.
  # lsof -p <pid> -Fn lists open files: the real daemon (pid 7878) holds the
  # real database; pid 5555 is an isolated test daemon on its own folder.
  cat >"$fb/lsof" <<EOF
#!/usr/bin/env bash
if printf '%s\n' "\$@" | grep -qx -- -p; then
  pids=\$(printf '%s\n' "\$@" | sed -n '/^-p\$/{n;p;}' | tr , ' ')
  for pid in \$pids; do
    case "\$pid" in
      7878) echo "p7878"; echo "n$root/home/Library/Application Support/wenlan/memory.db" ;;
      5555) echo "p5555"; echo "n/tmp/wl-film/data/memory.db" ;;
    esac
  done
  exit 0
fi
port=\$(printf '%s\n' "\$@" | sed -n 's/^-iTCP:\([0-9]*\)$/\1/p')
[ -s "$st/\$port" ] || exit 1
cat "$st/\$port.pid" 2>/dev/null || echo "\$port"
EOF
  # ps -p <port-pid> -o comm= prints that listener's executable.
  cat >"$fb/ps" <<EOF
#!/usr/bin/env bash
if [ "\$1" = -p ] && [ -s "$st/\$2.exe" ]; then
  [ ! -f "$st/\$2.real" ] || /bin/kill -0 "\$2" 2>/dev/null || exit 1
  [ "\${3:-}" = -o ] && cat "$st/\$2.exe"
  exit 0
fi
[ "\$1" = -p ] && [ "\$2" = 5555 ] && [ -f "$st/other-daemon" ] && exit 0
exec /bin/ps "\$@"
EOF
  # pgrep -x wenlan-server: running while the port is served; `sticky` keeps
  # a process alive after `background off` (a job that will not stop).
  cat >"$fb/pgrep" <<EOF
#!/usr/bin/env bash
out=""
[ -f "$st/other-daemon" ] && out="5555"
if [ -s "$st/7878" ] || [ -f "$st/sticky" ]; then out="\$out 7878"; fi
[ -n "\$out" ] || exit 1
printf '%s\n' \$out
EOF
  cat >"$fb/git" <<EOF
#!/usr/bin/env bash
dir=.
if [ "\$1" = -C ]; then dir=\$2; shift 2; fi
args=("\$@"); n=\${#args[@]}
last=\${args[\$((n - 1))]}
case "\$1" in
  clone) mkdir -p "\$last/.git" ;;
  fetch) case "\$*" in *origin\ release*) [ -f "$st/release_sha" ] ;; esac ;;
  clean) ;;
  rev-parse)
    case "\$2" in
      origin/main) cat "$st/main_sha" ;;
      origin/release) cat "$st/release_sha" ;;
      HEAD) cat "\$dir/.git/HEAD" ;;
      --verify) echo "\${4%%^*}00000000" ;;
      --git-common-dir) if [ -f "\$dir/.foreign" ]; then echo /elsewhere/.git; else echo "$root/home/.wenlan-dev/src/.git"; fi ;;
    esac ;;
  checkout)
    ref=\$last
    case "\$ref" in refs/dev-channel/*) ref=\$(cat "$st/pr_sha") ;; esac
    echo "\$ref" >"\$dir/.git/HEAD" ;;
  worktree)
    case "\$2" in
      add) wt=\${args[\$((n - 2))]}; mkdir -p "\$wt/.git"; cat "$st/pr_sha" >"\$wt/.git/HEAD" ;;
      remove) rm -rf "\$last" ;;
    esac ;;
  log) echo "change \$last" ;;
  cat-file) exit 0 ;;
  diff) cat "$st/files-\${last##*...}" 2>/dev/null ;;
  show) f=\${2#*:}; [ -f "\$dir/\$f" ] || exit 128; cat "\$dir/\$f" ;;
esac
EOF
  # cargo writes four fake binaries for this tree's sha. A sha listed in
  # state/broken never comes up (and `background on` exits 1); state/foreign
  # makes the app's daemon take the port instead; state/damage makes the
  # failing start damage the data once; state/tagged builds a bare version.
  cat >"$fb/cargo" <<EOF
#!/usr/bin/env bash
sha=\$(cat .git/HEAD); short=\${sha:0:8}
v="$VERSION+g\$short"; [ -f "$st/tagged" ] && v=$VERSION
out="\${CARGO_TARGET_DIR:-\$PWD/target}/release"
if [ -n "\${CARGO_TARGET_DIR:-}" ]; then
  echo "\$CARGO_TARGET_DIR" >>"$st/cargo-targets.log"
  ls "\$out/.fingerprint" >"$st/pr-build-seen" 2>/dev/null || : >"$st/pr-build-seen"
fi
mkdir -p "\$out"
cat >"\$out/wenlan" <<BIN
#!/usr/bin/env bash
here=\\\$(cd "\\\$(dirname "\\\$0")" && pwd)
case "\\\$1 \\\$2" in
  "background off") [ -f "$st/sticky" ] || serve 7878 ;;
  "background on")
    if grep -qx \$short "$st/broken" 2>/dev/null; then
      [ -f "$st/foreign" ] && serve 7878 0.22.9 $STABLE_EXE
      if [ -f "$st/damage" ]; then
        echo damaged >"$root/home/Library/Application Support/wenlan/memory.db"
        mkdir -p "$root/home/Library/Application Support/wenlan/outbox"
        echo queued >"$root/home/Library/Application Support/wenlan/outbox/q1.json"
        mkdir -p "$root/home/Library/Application Support/wenlan/outbox/failed"
        echo rejected >"$root/home/Library/Application Support/wenlan/outbox/failed/r1.json"
        rm -f "$st/damage"
      fi
      exit 1
    fi
    serve 7878 \$v "\\\$here/wenlan-server" ;;
esac
BIN
cat >"\$out/wenlan-server" <<BIN
#!/usr/bin/env bash
echo "\\\$HOME|\\\$WENLAN_DATA_DIR" >"$st/server-env"
echo started >>"$st/\\\$WENLAN_PORT.starts"
[ -f "\\\$WENLAN_DATA_DIR/person.key" ] || echo "copy key" >"\\\$WENLAN_DATA_DIR/person.key"
serve \\\$WENLAN_PORT \$v "\\\$0"
echo "\\\$WENLAN_DATA_DIR" >"$st/\\\$WENLAN_PORT.root"
BIN
printf '#!/usr/bin/env bash\n' >"\$out/wenlan-mcp"
printf '#!/usr/bin/env bash\n' >"\$out/wenlan-tray"
chmod +x "\$out"/*
EOF
  cat >"$fb/curl" <<EOF
#!/usr/bin/env bash
case "\$*" in *api.github.com*)
  [ -f "$st/prs.json" ] || exit 22
  cat "$st/prs.json"; exit 0 ;;
esac
port=\$(printf '%s\n' "\$@" | sed -n 's|.*127.0.0.1:\([0-9]*\)/.*|\1|p')
v=\$(cat "$st/\$port" 2>/dev/null || true)
[ -n "\$v" ] || exit 7
printf '{"status":"ok","version":"%s","data_root":"%s"}\n' "\$v" "\$(cat "$st/\$port.root" 2>/dev/null)"
EOF
  chmod +x "$fb"/*
  PATH="$fb:$PATH" serve 7878 "$VERSION" "$STABLE_EXE"
  # Most tests swap several times in a row; 6b tests the daily limit.
  mkdir -p "$root/home/.wenlan-dev"
  touch "$root/home/.wenlan-dev/swap-every-merge"
  echo "$root"
}

run() {
  local root=$1
  shift
  env -i PATH="$root/fake-bin:/usr/bin:/bin" HOME="$root/home" \
    WENLAN_DEV_ROOT="$root/home/.wenlan-dev" \
    WENLAN_DEV_GH_DIRS= WENLAN_DEV_OSASCRIPT="$root/fake-bin/osascript" \
    ${WENLAN_DEV_CARGO_TARGET:+WENLAN_DEV_CARGO_TARGET="$WENLAN_DEV_CARGO_TARGET"} \
    ${CARGO_TARGET_DIR:+CARGO_TARGET_DIR="$CARGO_TARGET_DIR"} \
    ${WENLAN_DEV_MAX_PREVIEWS:+WENLAN_DEV_MAX_PREVIEWS="$WENLAN_DEV_MAX_PREVIEWS"} \
    WENLAN_DEV_NIGHTLY_HOUR="${NIGHTLY_HOUR:-12}" \
    ${AI_TOOL:+"$AI_TOOL=1"} \
    ${PRODUCT_CHECK_KEEP:+PRODUCT_CHECK_KEEP="$PRODUCT_CHECK_KEEP"} \
    bash "$REPO_ROOT/scripts/dev-channel.sh" "$@"
}

failures=0
check() {
  if eval "$2"; then echo "PASS $1"; else echo "FAIL $1"; failures=$((failures + 1)); fi
}

served() { cat "$1/state/7878" 2>/dev/null || true; }
served_by() { cat "$1/state/7878.exe" 2>/dev/null || true; }
dev() { echo "$1/home/.wenlan-dev"; }
db() { cat "$1/home/Library/Application Support/wenlan/memory.db"; }
set_db() { echo "$2" >"$1/home/Library/Application Support/wenlan/memory.db"; }
nbackups() { ls "$(dev "$1")/backups" | wc -l; }

# 1. Install + first update: main is live, backups exist, bin points at it.
root=$(make_fixture first)
echo aaaaaaaa11 >"$root/state/main_sha"
run "$root" install >/dev/null 2>&1 || true
check "first update serves main" '[ "$(served "$root")" = "$VERSION+gaaaaaaaa" ]'
check "first update is served by the build" '[ "$(served_by "$root")" = "$(dev "$root")/builds/aaaaaaaa/wenlan-server" ]'
check "first update keeps a backup of the real library" 'grep -q "real db" "$(dev "$root")"/backups/*/data/memory.db'
check "no backup holds the GitHub sign-in" '[ -z "$(find "$(dev "$root")" -name "*github-sign-in*")" ] && grep -q "real sign-in" "$root/home/Library/Application Support/wenlan/github-sign-in.json"'
check "no backup holds the account" '[ -z "$(find "$(dev "$root")" -name "account.json")" ] && grep -q "real sign-in" "$root/home/Library/Application Support/wenlan/account.json"'
check "the pre-dev snapshot is kept" 'grep -q "real db" "$(dev "$root")/stable/snapshot/data/memory.db"'
check "first update links the CLI at the build" \
  '[ "$(readlink "$root/home/.wenlan/bin/wenlan")" = "$(dev "$root")/builds/aaaaaaaa/wenlan" ]'
check "stable setup is saved" '[ -f "$(dev "$root")/stable/server.plist" ] && [ -f "$(dev "$root")/stable/bin/wenlan" ]'
check "the watcher is written" 'grep -q "<string>update</string>" "$root/home/Library/LaunchAgents/com.wenlan.dev-channel.plist"'

# 2. Main did not move: nothing is rebuilt and no new backup is taken.
before=$(nbackups "$root")
run "$root" update >/dev/null 2>&1
check "unchanged main takes no new backup" '[ "$(nbackups "$root")" = "$before" ]'

# 3. A broken new build: back on the previous build, data untouched.
echo bbbbbbbb22 >"$root/state/main_sha"
echo bbbbbbbb >"$root/state/broken"
set_db "$root" "written by main"
rc=0; run "$root" update >/dev/null 2>&1 || rc=$?
check "broken build exits non-zero" '[ "$rc" -ne 0 ]'
check "broken build rolls back to the previous build" '[ "$(served_by "$root")" = "$(dev "$root")/builds/aaaaaaaa/wenlan-server" ]'
check "rollback to a healthy build leaves the data alone" '[ "$(db "$root")" = "written by main" ]'
check "current still names the good build" '[ "$(readlink "$(dev "$root")/builds/current")" = "$(dev "$root")/builds/aaaaaaaa" ]'
check "the failed commit is remembered" '[ -f "$(dev "$root")/failed-bbbbbbbb" ]'

# 4. The same bad commit is not retried on the next round.
before=$(nbackups "$root")
run "$root" update >/dev/null 2>&1 || true
check "a known-bad commit is not retried" '[ "$(nbackups "$root")" = "$before" ]'

# 5. New and previous build both fail on the data: the backup from just
#    before the swap comes back, damaged data kept aside.
printf 'aaaaaaaa\nbbbbbbbb\n' >"$root/state/broken"
touch "$root/state/damage"
rc=0; run "$root" update --force >/dev/null 2>&1 || rc=$?
check "double failure exits non-zero" '[ "$rc" -ne 0 ]'
check "double failure restores the data from before the swap" '[ "$(db "$root")" = "written by main" ]'
check "double failure keeps the GitHub sign-in of now" 'grep -q "real sign-in" "$root/home/Library/Application Support/wenlan/github-sign-in.json"'
check "double failure keeps the account of now" 'grep -q "real sign-in" "$root/home/Library/Application Support/wenlan/account.json"'
check "double failure carries over writes queued while the daemon was down" \
  '[ -f "$root/home/Library/Application Support/wenlan/outbox/q1.json" ] && [ ! -e "$root/home/Library/Application Support/wenlan/outbox/r1.json" ]'
check "double failure keeps the damaged data aside" 'grep -q damaged "$(dev "$root")"/broken-*/data/memory.db'

# 6. The live build itself fails when taken back: falls back to previous.
root=$(make_fixture live_fails)
echo aaaaaaaa11 >"$root/state/main_sha"
run "$root" install >/dev/null 2>&1 || true
echo bbbbbbbb22 >"$root/state/main_sha"
run "$root" update >/dev/null 2>&1 || true
PATH="$root/fake-bin:$PATH" serve 7878 "$VERSION" "$STABLE_EXE"   # the app took the service
echo bbbbbbbb >"$root/state/broken"
run "$root" update >/dev/null 2>&1 || true
check "taking back a failing live build falls back to the previous one" \
  '[ "$(served_by "$root")" = "$(dev "$root")/builds/aaaaaaaa/wenlan-server" ]'

# 6b. By itself a new main goes in once a day; `swap` asks for one more, once.
root=$(make_fixture once_a_day)
echo aaaaaaaa11 >"$root/state/main_sha"
run "$root" install >/dev/null 2>&1 || true
rm "$(dev "$root")/swap-every-merge"
a_day_later() { sed -i.bak 's/^20[0-9-]* /2001-01-01 /' "$(dev "$root")/changes.log"; }
live_is() { [ "$(served_by "$root")" = "$(dev "$root")/builds/$1/wenlan-server" ]; }
echo bbbbbbbb22 >"$root/state/main_sha"
run "$root" update >/dev/null 2>&1 || true
check "a second merge the same day waits" 'live_is aaaaaaaa && [ ! -e "$(dev "$root")/builds/bbbbbbbb" ]'
out=$(run "$root" status 2>/dev/null || true)
check "status says when the next build goes in" '[[ $out == *"next build: after midnight"* ]]'
PATH="$root/fake-bin:$PATH" serve 7878 "$VERSION" "$STABLE_EXE"   # the app took the service
a_day_later; echo aaaaaaaa11 >"$root/state/main_sha"
run "$root" update >/dev/null 2>&1 || true
echo bbbbbbbb22 >"$root/state/main_sha"
run "$root" update >/dev/null 2>&1 || true
check "taking the service back does not use up the day's swap" 'live_is bbbbbbbb'
echo cccccccc33 >"$root/state/main_sha"
run "$root" swap >/dev/null 2>&1 || true
check "asking for a swap restarts nothing by itself" 'live_is bbbbbbbb'
run "$root" update >/dev/null 2>&1 || true
check "an asked-for swap goes in on the next round" 'live_is cccccccc && ! ls "$(dev "$root")"/swap-* >/dev/null 2>&1'
a_day_later; echo dddddddd44 >"$root/state/main_sha"; echo dddddddd >"$root/state/broken"
run "$root" update >/dev/null 2>&1 || true
echo eeeeeeee55 >"$root/state/main_sha"
run "$root" update >/dev/null 2>&1 || true
check "a swap that was rolled back counts for the day" 'live_is cccccccc'
rm -f "$root/state/broken"
a_day_later
run "$root" update >/dev/null 2>&1 || true
check "the next day main goes in by itself" 'live_is eeeeeeee'
# A merge and its `swap` during an update that has already read main.
cat >"$root/fake-bin/cp" <<EOF
#!/usr/bin/env bash
if [ -f "$root/state/ask" ]; then
  rm "$root/state/ask"; echo aaaaaaaa11 >"$root/state/main_sha"; touch "$(dev "$root")/swap-now"
fi
exec /bin/cp "\$@"
EOF
chmod +x "$root/fake-bin/cp"
echo bbbbbbbb22 >"$root/state/main_sha"
touch "$root/state/ask"
run "$root" swap >/dev/null 2>&1 || true
run "$root" update >/dev/null 2>&1 || true
check "a swap asked for during an update is kept" 'live_is bbbbbbbb && [ -e "$(dev "$root")/swap-now" ]'
run "$root" update >/dev/null 2>&1 || true
check "and goes in on the next round" 'live_is aaaaaaaa'

# 7. Another daemon takes the port during the swap: data is not touched.
root=$(make_fixture port_taken)
echo aaaaaaaa11 >"$root/state/main_sha"
run "$root" install >/dev/null 2>&1 || true
echo cccccccc33 >"$root/state/main_sha"
echo cccccccc >"$root/state/broken"
touch "$root/state/foreign"
set_db "$root" "after a"
run "$root" update >"$root/out" 2>&1 || true
check "a port taken mid-swap is reported" 'grep -q "was taken by $STABLE_EXE" "$root/out"'
check "a port taken mid-swap leaves data alone" '[ "$(db "$root")" = "after a" ] && ! ls -d "$(dev "$root")"/broken-* >/dev/null 2>&1'
check "a port taken mid-swap is retried (not marked failed)" '[ ! -f "$(dev "$root")/failed-cccccccc" ]'

# 7b. The old build is started again while the data is copied: it is stopped,
# the data is copied again, and the update still goes through.
root=$(make_fixture restarted)
echo aaaaaaaa11 >"$root/state/main_sha"
run "$root" install >/dev/null 2>&1 || true
cat >"$root/fake-bin/cp" <<EOF
#!/usr/bin/env bash
if [ "\$1" = -cRH ] && [ -s "$root/state/restarts" ]; then
  sed -i.bak 1d "$root/state/restarts"
  serve 7878 $VERSION+gaaaaaaaa "$(dev "$root")/builds/aaaaaaaa/wenlan-server"
  [ ! -f "$root/state/copy-fails" ] || exit 1
fi
[ "\$1" != -RH ] || [ ! -f "$root/state/copy-fails" ] || [ ! -s "$root/state/7878" ] || exit 1
exec /bin/cp "\$@"
EOF
chmod +x "$root/fake-bin/cp"
echo bbbbbbbb22 >"$root/state/main_sha"
echo 1 >"$root/state/restarts"
before=$(nbackups "$root")
run "$root" update >"$root/out" 2>&1 || true
check "a daemon started during the backup does not stop the update" \
  'grep -q "copying again" "$root/out" && [ "$(served_by "$root")" = "$(dev "$root")/builds/bbbbbbbb/wenlan-server" ]'
check "the copy made while it ran is not kept" '[ "$(nbackups "$root")" -eq "$((before + 1))" ]'
echo cccccccc33 >"$root/state/main_sha"
echo 1 >"$root/state/restarts"
touch "$root/state/copy-fails"
run "$root" update >"$root/out" 2>&1 || true
check "a copy that failed because a daemon started is taken again" \
  '[ "$(served "$root")" = "$VERSION+gcccccccc" ] && [ "$(nbackups "$root")" -eq "$((before + 2))" ]'
rm -f "$root/state/copy-fails"
echo dddddddd44 >"$root/state/main_sha"
seq 1 20 >"$root/state/restarts"
run "$root" update >"$root/out" 2>&1 || true
check "a daemon started again every time leaves the live build serving" \
  'grep -q "three times; nothing changed" "$root/out" && [ "$(served "$root")" = "$VERSION+gcccccccc" ] && [ ! -f "$(dev "$root")/failed-dddddddd" ]'
check "none of its copies is kept" '[ "$(nbackups "$root")" -eq "$((before + 2))" ]'

# 8. A daemon that keeps running after stop: nothing changes.
root=$(make_fixture sticky)
echo aaaaaaaa11 >"$root/state/main_sha"
run "$root" install >/dev/null 2>&1 || true
echo dddddddd44 >"$root/state/main_sha"
touch "$root/state/sticky"
before=$(nbackups "$root")
run "$root" update >"$root/out" 2>&1 || true
check "a daemon that will not stop blocks the swap" \
  'grep -q "still running on your data" "$root/out" && [ "$(nbackups "$root")" = "$before" ]'
rm -f "$root/state/sticky"

# 8b. Isolated test daemons on other data folders do not block the swap.
root=$(make_fixture other_daemons)
echo aaaaaaaa11 >"$root/state/main_sha"
touch "$root/state/other-daemon"
run "$root" install >/dev/null 2>&1 || true
check "a test daemon on another folder does not block the swap" '[ "$(served "$root")" = "$VERSION+gaaaaaaaa" ]'

# 8c. Main's head failed before; the app takes the service: it is taken back.
echo bbbbbbbb22 >"$root/state/main_sha"
touch "$(dev "$root")/failed-bbbbbbbb"
PATH="$root/fake-bin:$PATH" serve 7878 "$VERSION" "$STABLE_EXE"
run "$root" update >/dev/null 2>&1 || true
check "with a failed head, the live build is still taken back" \
  '[ "$(served_by "$root")" = "$(dev "$root")/builds/aaaaaaaa/wenlan-server" ]'

# 9. A release-tag build reports a bare version and is still healthy.
root=$(make_fixture tagged)
echo aaaaaaaa11 >"$root/state/main_sha"
touch "$root/state/tagged"
run "$root" install >/dev/null 2>&1 || true
check "a release-tag build counts as healthy" \
  '[ "$(served "$root")" = "$VERSION" ] && [ "$(readlink "$(dev "$root")/builds/current")" = "$(dev "$root")/builds/aaaaaaaa" ]'

# 10. A failed backup stops the swap and changes nothing.
if [ "$(id -u)" = 0 ]; then
  echo "SKIP failed backup (root can read any file)"
else
  root=$(make_fixture backup_fails)
  echo aaaaaaaa11 >"$root/state/main_sha"
  run "$root" install >/dev/null 2>&1 || true
  echo eeeeeeee55 >"$root/state/main_sha"
  chmod 000 "$root/home/Library/Application Support/wenlan/memory.db"
  run "$root" update >"$root/out" 2>&1 || true
  chmod 644 "$root/home/Library/Application Support/wenlan/memory.db"
  check "a failed backup is reported" 'grep -q "backup failed" "$root/out"'
  check "a failed backup leaves the live build running" \
    '[ "$(served_by "$root")" = "$(dev "$root")/builds/aaaaaaaa/wenlan-server" ]'
fi

# 11. stable: the saved app CLI, plist and daemon come back; watcher removed.
root=$(make_fixture back_to_stable)
echo aaaaaaaa11 >"$root/state/main_sha"
run "$root" install >/dev/null 2>&1 || true
run "$root" stable >/dev/null 2>&1 || true
check "stable is served by the app again" '[ "$(served_by "$root")" = "$STABLE_EXE" ]'
check "stable puts the app CLI back" '[ ! -L "$root/home/.wenlan/bin/wenlan" ] && grep -q "background" "$root/home/.wenlan/bin/wenlan"'
check "stable restores the service plist" 'grep -q "stable plist" "$root/home/Library/LaunchAgents/com.wenlan.server.plist"'
check "stable removes the watcher" '[ ! -f "$root/home/Library/LaunchAgents/com.wenlan.dev-channel.plist" ]'

# 12. try <PR>: runs on a copy in its own HOME and data dir; real stays put.
root=$(make_fixture try_pr)
echo ffffffff66 >"$root/state/pr_sha"
run "$root" try 42 >/dev/null 2>&1 || true
pr="$(dev "$root")/pr/42"
copy_cfg="$pr/home/Library/Application Support/wenlan/config.json"
check "PR daemon answers on its own port" '[ "$(cat "$root/state/7942" 2>/dev/null)" = "$VERSION+gffffffff" ]'
check "PR daemon runs with a sandbox HOME" 'grep -q "^$pr/home|" "$root/state/server-env"'
check "PR copy points at copied pages" 'grep -q "$pr/home/Library/Application Support/wenlan/pages" "$copy_cfg"'
check "PR copy reads and watches no real folder" '! grep -q "$root/vault" "$copy_cfg"'
check "PR copy does not get the real shared folders" '[ ! -e "$pr/home/Library/Application Support/wenlan/shared-spaces.json" ] && grep -q "Google Drive" "$root/home/Library/Application Support/wenlan/shared-spaces.json"'
check "PR copy does not get the real repo wiki" '[ ! -e "$pr/home/Library/Application Support/wenlan/repo-wiki.json" ] && grep -q "/real/repo" "$root/home/Library/Application Support/wenlan/repo-wiki.json"'
check "PR copy does not get the real person key" '! grep -q "real key" "$pr/home/Library/Application Support/wenlan/person.key" && grep -q "real key" "$root/home/Library/Application Support/wenlan/person.key"'
check "PR copy does not get the real GitHub sign-in" '[ ! -e "$pr/home/Library/Application Support/wenlan/github-sign-in.json" ] && grep -q "real sign-in" "$root/home/Library/Application Support/wenlan/github-sign-in.json"'
check "PR copy does not get the real account" '[ ! -e "$pr/home/Library/Application Support/wenlan/account.json" ] && grep -q "real sign-in" "$root/home/Library/Application Support/wenlan/account.json"'
check "real config still points at real pages" \
  'grep -q "\"$root/home/.wenlan/pages\"" "$root/home/Library/Application Support/wenlan/config.json"'
check "real service untouched by try" '[ "$(served_by "$root")" = "$STABLE_EXE" ]'

# 13. try with a symlinked pages folder copies the files, not the link.
root=$(make_fixture try_link)
mv "$root/home/.wenlan/pages" "$root/elsewhere-pages"
ln -s "$root/elsewhere-pages" "$root/home/.wenlan/pages"
echo real >"$root/elsewhere-pages/inner-target"
ln -s "$root/elsewhere-pages/inner-target" "$root/elsewhere-pages/inner"
echo ffffffff66 >"$root/state/pr_sha"
run "$root" try 43 >/dev/null 2>&1 || true
copied="$(dev "$root")/pr/43/home/Library/Application Support/wenlan/pages"
check "links inside the copied pages are left out" '[ ! -e "$copied/inner" ] && [ -f "$root/elsewhere-pages/inner-target" ]'
check "a symlinked pages folder is copied as files" '[ -d "$copied" ] && [ ! -L "$copied" ] && [ -f "$copied/one.md" ]'

# 14. previews: one copy per open PR from this repository, the same key for
# all of them, nothing for a fork, a draft or the release PR, and a closed
# PR's copy is stopped and removed.
root=$(make_fixture previews)
today=$(date -u '+%Y-%m-%dT%H:%M:%SZ')
pr_json() { # number sha repo ref draft
  printf '{"number":%s,"draft":%s,"updated_at":"%s","head":{"sha":"%s","ref":"%s","repo":{"full_name":"%s"}}}' \
    "$1" "$5" "$today" "$2" "$4" "$3"
}
echo abcdabcd77 >"$root/state/pr_sha"
printf '[%s,%s,%s,%s,%s,%s]\n' \
  "$(pr_json 56 abcdabcd77 gone feat/e false | sed 's|{"full_name":"gone"}|null|')" \
  "$(pr_json 51 abcdabcd77 wenlan-app/wenlan feat/a false)" \
  "$(pr_json 52 abcdabcd77 wenlan-app/wenlan feat/b false)" \
  "$(pr_json 53 abcdabcd77 stranger/wenlan feat/c false)" \
  "$(pr_json 54 abcdabcd77 wenlan-app/wenlan feat/d true)" \
  "$(pr_json 55 abcdabcd77 wenlan-app/wenlan release-please--branches--main false)" \
  >"$root/state/prs.json"
run "$root" previews >/dev/null 2>&1 || true
pr="$(dev "$root")/pr"
check "one PR is built per round" '[ -s "$root/state/7951" ] && [ ! -s "$root/state/7952" ]'
out=$(run "$root" previews 2>/dev/null || true)
check "previews start each open PR of this repository" \
  '[ -s "$root/state/7951" ] && [ -s "$root/state/7952" ]'
check "previews print each address" 'printf "%s\n" "$out" | grep -q "PR #51  http://127.0.0.1:7951/  abcdabcd  running"'
check "previews skip a fork, a draft and the release PR" \
  '[ ! -e "$pr/53" ] && [ ! -e "$pr/54" ] && [ ! -e "$pr/55" ] && [ ! -e "$pr/56" ]'
check "tried PRs share a key that is not the real one" \
  'cmp -s "$pr/51/home/Library/Application Support/wenlan/person.key" "$pr/52/home/Library/Application Support/wenlan/person.key" && ! grep -q "real key" "$pr/52/home/Library/Application Support/wenlan/person.key"'
run "$root" previews >/dev/null 2>&1 || true
check "every PR builds in the one shared build folder" \
  '[ "$(sort -u "$root/state/cargo-targets.log" | wc -l | tr -d " ")" = 1 ] && grep -qx "$(dev "$root")/cargo-target" "$root/state/cargo-targets.log"'
check "a built preview keeps no build folder" \
  '[ ! -e "$pr/51/target" ] && [ ! -e "$pr/52/target" ] && [ -x "$pr/51/bin/wenlan-server" ]'
check "an unchanged running preview is left alone" '[ "$(wc -l <"$root/state/7951.starts" | tr -d " ")" = 1 ]'
PATH="$root/fake-bin:$PATH" serve 7951
run "$root" previews >/dev/null 2>&1 || true
check "a preview that stopped is started again on the copy it has" \
  '[ -s "$root/state/7951" ] && [ "$(wc -l <"$root/state/7951.starts" | tr -d " ")" = 2 ]'
mv "$root/state/prs.json" "$root/state/prs.keep"
run "$root" previews >/dev/null 2>&1 || true
check "previews stay when GitHub cannot be asked" '[ -d "$pr/51" ] && [ -d "$pr/52" ]'
PATH="$root/fake-bin:$PATH" serve 7952
run "$root" previews >/dev/null 2>&1 || true
check "a stopped preview comes back even when GitHub cannot be asked" '[ -s "$root/state/7952" ]'
printf '#!/usr/bin/env bash\necho "$*" >>"%s/state/gh.log"\ncat "%s/state/prs.keep"\n' "$root" "$root" >"$root/fake-bin/gh"
chmod +x "$root/fake-bin/gh"
PATH="$root/fake-bin:$PATH" serve 7951
: >"$(dev "$root")/dev-channel.log"
run "$root" previews >/dev/null 2>&1 || true
check "the open PRs are asked through gh when it is there" 'grep -q "repos/wenlan-app/wenlan/pulls" "$root/state/gh.log"'
check "gh's answer is used" '! grep -q "could not ask GitHub" "$(dev "$root")/dev-channel.log" && [ -s "$root/state/7951" ]'
printf '#!/usr/bin/env bash\nexit 4\n' >"$root/fake-bin/gh"
cp "$root/state/prs.keep" "$root/state/prs.json"
: >"$(dev "$root")/dev-channel.log"
run "$root" previews >/dev/null 2>&1 || true
check "a failing gh falls back to the unsigned call" '! grep -q "could not ask GitHub" "$(dev "$root")/dev-channel.log"'
rm "$root/fake-bin/gh" "$root/state/prs.json"
printf '[%s]\n' "$(pr_json 52 abcdabcd77 wenlan-app/wenlan feat/b false)" >"$root/state/prs.json"
run "$root" previews >/dev/null 2>&1 || true
check "a closed PR's copy stays while its server still answers" '[ -d "$pr/51" ]'
PATH="$root/fake-bin:$PATH" serve 7951
run "$root" previews >/dev/null 2>&1 || true
check "a closed PR's preview is removed" '[ ! -e "$pr/51" ] && [ -d "$pr/52" ]'
mkdir -p "$pr/57"
printf '[%s,%s]\n' "$(pr_json 52 abcdabcd77 wenlan-app/wenlan feat/b true)" \
  "$(pr_json 57 abcdabcd77 wenlan-app/wenlan feat/f true)" >"$root/state/prs.json"
PATH="$root/fake-bin:$PATH" serve 7952
run "$root" previews >/dev/null 2>&1 || true
check "a PR turned draft loses its preview" '[ ! -e "$pr/52" ]'
check "a draft tried by hand keeps its copy" '[ -d "$pr/57" ]'
check "the real library is untouched by previews" \
  '[ "$(db "$root")" = "real db" ] && grep -q "real key" "$root/home/Library/Application Support/wenlan/person.key" && [ "$(served_by "$root")" = "$STABLE_EXE" ]'

# 14b. A PR with nothing to look at is not built, and leaves its turn to the next one.
root=$(make_fixture previews_nothing)
echo abcdabcd77 >"$root/state/pr_sha"
printf 'scripts/product_check.py\ndocs/ux/spec.md\nAGENTS.md\napp/ui/App.test.tsx\ncrates/wenlan-core/AGENTS.md\n' >"$root/state/files-eeeeeeee58"
printf 'scripts/product_check.py\nplugin/skills/brief/SKILL.md\n' >"$root/state/files-abcdabcd77"
printf '[%s,%s]\n' "$(pr_json 58 eeeeeeee58 wenlan-app/wenlan feat/s false)" \
  "$(pr_json 59 abcdabcd77 wenlan-app/wenlan feat/t false)" >"$root/state/prs.json"
run "$root" previews >/dev/null 2>&1 || true
check "a PR of only scripts, tests and docs gets no preview" '[ ! -e "$(dev "$root")/pr/58" ] && [ ! -s "$root/state/7958" ]'
check "a PR that also changes the product is built in the same round" '[ -s "$root/state/7959" ]'
echo eeeeeeee99 >"$root/state/pr_sha"
echo docs/a.md >"$root/state/files-eeeeeeee99"
printf '[%s]\n' "$(pr_json 59 eeeeeeee99 wenlan-app/wenlan feat/t false)" >"$root/state/prs.json"
PATH="$root/fake-bin:$PATH" serve 7959
run "$root" previews >/dev/null 2>&1 || true
check "a preview goes when its PR no longer changes the product" '[ ! -e "$(dev "$root")/pr/59" ]'
echo abcdabcd66 >"$root/state/pr_sha"
seq 1 5000 | sed 's|.*|app/ui/components/some/long/folder/File&.tsx|' >"$root/state/files-abcdabcd66"
printf '[%s]\n' "$(pr_json 60 abcdabcd66 wenlan-app/wenlan feat/u false)" >"$root/state/prs.json"
run "$root" previews >/dev/null 2>&1 || true
check "a PR that changes thousands of files is built" '[ -s "$root/state/7960" ]'

# 14c. A PR tried by hand comes before newer ones, follows its new commits, and
# keeps its place after a rebuild or a start that failed.
root=$(make_fixture previews_tried)
pr="$(dev "$root")/pr"
echo abcdabcd62 >"$root/state/pr_sha"
run "$root" try 62 >/dev/null 2>&1 || true
tried_prs() { # sha
  echo "$1" >"$root/state/pr_sha"
  printf '[%s,%s]\n' "$(pr_json 63 "$1" wenlan-app/wenlan feat/n false)" \
    "$(pr_json 62 "$1" wenlan-app/wenlan feat/o "${2:-false}")" >"$root/state/prs.json"
}
tried_prs eeeeeeee62
PATH="$root/fake-bin:$PATH" serve 7962
WENLAN_DEV_MAX_PREVIEWS=1 run "$root" previews >/dev/null 2>&1 || true
WENLAN_DEV_MAX_PREVIEWS=1 run "$root" previews >/dev/null 2>&1 || true
check "a PR tried by hand is rebuilt and takes the last place before a newer PR" \
  '[ "$(cat "$pr/62/live-sha")" = eeeeeeee62 ] && [ ! -e "$pr/63" ]'
rm -f "$pr/62/live-sha"
PATH="$root/fake-bin:$PATH" serve 7962
tried_prs ffffffff62
WENLAN_DEV_MAX_PREVIEWS=1 run "$root" previews >/dev/null 2>&1 || true
check "a PR tried by hand keeps its place after a start that failed" \
  '[ "$(cat "$pr/62/live-sha")" = ffffffff62 ] && [ ! -e "$pr/63" ]'
tried_prs ffffffff62 true
PATH="$root/fake-bin:$PATH" serve 7962
WENLAN_DEV_MAX_PREVIEWS=1 run "$root" previews >/dev/null 2>&1 || true
check "a PR tried by hand keeps its copy as a draft, and the place goes to another" \
  '[ -s "$pr/62/live-sha" ] && [ -s "$pr/63/live-sha" ]'
run "$root" try-stop 62 >/dev/null 2>&1 || true
WENLAN_DEV_MAX_PREVIEWS=1 run "$root" previews >/dev/null 2>&1 || true
check "try-stop gives the place back" '[ ! -e "$pr/62" ] && [ -d "$pr/63" ]'
run "$root" try 64 >/dev/null 2>&1 || true
PATH="$root/fake-bin:$PATH" serve 7964
run "$root" try-stop 64 >/dev/null 2>&1 || true
printf '[%s,%s]\n' "$(pr_json 63 ffffffff62 wenlan-app/wenlan feat/n false)" \
  "$(pr_json 64 ffffffff62 wenlan-app/wenlan feat/p false)" >"$root/state/prs.json"
WENLAN_DEV_MAX_PREVIEWS=1 run "$root" previews >/dev/null 2>&1 || true
check "try-stop gives the place back before any rebuild too" '[ ! -e "$pr/64" ]'
run "$root" try 65 >/dev/null 2>&1 || true
rm "$root/state/prs.json"
PATH="$root/fake-bin:$PATH" serve 7965
run "$root" previews >/dev/null 2>&1 || true
check "a stopped PR tried by hand starts again when GitHub cannot be asked" '[ -s "$root/state/7965" ]'

# 15. A PR that does not build is not built again until it gets a new commit.
root=$(make_fixture previews_fail)
echo deadbeef88 >"$root/state/pr_sha"
printf '[%s]\n' "$(pr_json 61 deadbeef88 wenlan-app/wenlan feat/x false)" >"$root/state/prs.json"
printf '#!/usr/bin/env bash\necho build >>"%s/state/cargo.log"\nmkdir -p "$CARGO_TARGET_DIR/release"\nexit 1\n' "$root" >"$root/fake-bin/cargo"
run "$root" previews >/dev/null 2>&1 || true
check "a failed PR build keeps no build folder" '[ -d "$(dev "$root")/pr/61" ] && [ ! -e "$(dev "$root")/pr/61/target" ]'
run "$root" previews >/dev/null 2>&1 || true
check "a failed PR build is not tried again at once" '[ "$(wc -l <"$root/state/cargo.log" | tr -d " ")" = 1 ]'
touch -t 202001010000 "$(dev "$root")/pr/61/failed-sha"
run "$root" previews >/dev/null 2>&1 || true
check "a failed PR build is tried again after an hour" '[ "$(wc -l <"$root/state/cargo.log" | tr -d " ")" = 2 ]'

# 15b. A source folder another session made by hand is neither used nor removed.
root=$(make_fixture previews_foreign)
echo abcdabcd77 >"$root/state/pr_sha"
mkdir -p "$(dev "$root")/pr/62/src"
touch "$(dev "$root")/pr/62/src/.foreign"
printf '[%s]\n' "$(pr_json 62 abcdabcd77 wenlan-app/wenlan feat/y false)" >"$root/state/prs.json"
run "$root" previews >/dev/null 2>&1 || true
check "a hand-made source folder costs no notification" '! grep -q "PR #62" "$root/state/osascript.log" 2>/dev/null'
check "a hand-made source folder is not built in" '[ ! -s "$root/state/7962" ] && [ -f "$(dev "$root")/pr/62/src/.foreign" ]'
echo '[]' >"$root/state/prs.json"
run "$root" previews >/dev/null 2>&1 || true
check "a hand-made source folder is not removed when the PR closes" '[ -f "$(dev "$root")/pr/62/src/.foreign" ]'

# 16. The watcher's `update` also keeps the previews, unless they are off.
root=$(make_fixture update_previews)
echo aaaaaaaa11 >"$root/state/main_sha"
echo abcdabcd77 >"$root/state/pr_sha"
run "$root" install >/dev/null 2>&1 || true
printf '[%s]\n' "$(pr_json 71 abcdabcd77 wenlan-app/wenlan feat/a false)" >"$root/state/prs.json"
mkdir -p "$(dev "$root")/cargo-target/release/.fingerprint/wenlan-core-1" "$(dev "$root")/cargo-target/release/.fingerprint/serde-1" "$(dev "$root")/cargo-target/release/incremental/x"
touch "$(dev "$root")/previews.off"
run "$root" update >/dev/null 2>&1 || true
check "update starts no preview while previews are off" '[ ! -e "$(dev "$root")/pr/71" ]'
rm "$(dev "$root")/previews.off"
run "$root" update >/dev/null 2>&1 || true
check "update keeps the previews" '[ -s "$root/state/7971" ]'
check "a PR build reuses outside crates, not Wenlan's own, and drops incremental data" \
  'grep -qx serde-1 "$root/state/pr-build-seen" && ! grep -q wenlan-core "$root/state/pr-build-seen" && [ ! -e "$(dev "$root")/cargo-target/release/incremental" ]'
check "main stays live next to a preview" '[ "$(served "$root")" = "$VERSION+gaaaaaaaa" ]'

# 17. Old backups go even when they hold read-only folders, a link in the
# backups folder is removed without touching what it points at, and the
# backup just taken is kept.
root=$(make_fixture backup_prune)
echo aaaaaaaa11 >"$root/state/main_sha"
run "$root" install >/dev/null 2>&1 || true
b="$(dev "$root")/backups"
for i in 01 02 03 04 05 06 07 08 09 10; do
  mkdir -p "$b/20200101-0000$i-1/home-wenlan/artifacts/docs"
  echo x >"$b/20200101-0000$i-1/home-wenlan/artifacts/docs/a.md"
  chmod 555 "$b/20200101-0000$i-1/home-wenlan/artifacts/docs" "$b/20200101-0000$i-1/home-wenlan/artifacts"
done
mkdir -p "$root/outside"
echo keep >"$root/outside/file"
ln -s "$root/outside" "$b/19990101-000000-1"
echo bbbbbbbb22 >"$root/state/main_sha"
run "$root" update >/dev/null 2>&1 || true
check "backups past the newest seven are removed" '[ "$(nbackups "$root" | tr -d " ")" = 7 ]'
check "a backup with read-only folders is removed fully" '[ ! -e "$b/20200101-000001-1" ] && [ ! -e "$b/20200101-000005-1" ]'
check "the newest backups are kept" '[ -d "$b/20200101-000010-1" ] && ls "$b" | grep -q "^$(date +%Y)"'
check "a link among the backups is removed, never followed" '[ ! -e "$b/19990101-000000-1" ] && [ "$(cat "$root/outside/file")" = keep ]'
check "the real library is untouched by pruning" '[ "$(db "$root")" = "real db" ]'
# Names a clock gone wrong made, and files that are not backups, do not push
# out the backup just taken.
for i in 1 2 3 4 5 6 7 8; do mkdir -p "$b/20991231-00000$i-1"; done
echo note >"$b/README"
echo cccccccc33 >"$root/state/main_sha"
run "$root" update >/dev/null 2>&1 || true
check "the backup just taken is kept" '[ "$(ls "$b" | grep -c "^$(date +%Y)")" = 1 ] && [ -f "$b/README" ]'
# A PR folder that is a link to elsewhere is never emptied through.
mkdir -p "$root/elsewhere/mywork/target/release"
echo mine >"$root/elsewhere/mywork/target/release/f"
ln -s "$root/elsewhere/mywork" "$(dev "$root")/pr/90" 2>/dev/null || { mkdir -p "$(dev "$root")/pr"; ln -s "$root/elsewhere/mywork" "$(dev "$root")/pr/90"; }
run "$root" cleanup >/dev/null 2>&1 || true
check "cleanup never removes through a linked PR folder" '[ -f "$root/elsewhere/mywork/target/release/f" ]'
# A backups folder that is a link to elsewhere is never pruned through.
rm -rf "$(dev "$root")/pr/90"
mv "$b" "$root/ext-backups"
ln -s "$root/ext-backups" "$b"
for i in 1 2 3; do mkdir -p "$root/ext-backups/20991231-10000$i-1"; done
run "$root" cleanup >/dev/null 2>&1 || true
check "pruning never removes through a linked backups folder" \
  '[ "$(ls "$root/ext-backups" | grep -c "^2099")" = 10 ] && grep -q "a link on the way leads out" "$(dev "$root")/dev-channel.log"'

# 18. Low disk: no build of main or of a PR starts, the log says why, and one
# notification is shown until space is back. Could-not-measure counts as low.
root=$(make_fixture low_disk)
echo aaaaaaaa11 >"$root/state/main_sha"
echo abcdabcd77 >"$root/state/pr_sha"
run "$root" install >/dev/null 2>&1 || true
printf '[%s]\n' "$(pr_json 81 abcdabcd77 wenlan-app/wenlan feat/a false)" >"$root/state/prs.json"
echo bbbbbbbb22 >"$root/state/main_sha"
echo 10485760 >"$root/state/free_kb"   # 10 GB
run "$root" update >/dev/null 2>&1 || true
run "$root" update >/dev/null 2>&1 || true
log="$(dev "$root")/dev-channel.log"
check "low disk skips the build of main" '[ ! -e "$(dev "$root")/builds/bbbbbbbb" ] && [ "$(served "$root")" = "$VERSION+gaaaaaaaa" ]'
check "low disk skips the preview builds" '[ ! -e "$(dev "$root")/pr/81/bin" ] && [ ! -f "$(dev "$root")/pr/81/failed-sha" ]'
check "low disk is a warning in the log" 'grep -q "warning: only 10 GB free, under the 40 GB a build needs; skipping the build of main bbbbbbbb" "$log" && grep -q "skipping the preview build of PR #81" "$log"'
check "low disk notifies once" '[ "$(grep -c "Dev builds are paused" "$root/state/osascript.log")" = 1 ]'
rm "$root/state/free_kb"
touch "$root/state/df-broken"
run "$root" update >/dev/null 2>&1 || true
check "free disk that cannot be measured also skips the build" '[ ! -e "$(dev "$root")/builds/bbbbbbbb" ] && grep -q "could not measure free disk" "$log"'
rm "$root/state/df-broken"
run "$root" update >/dev/null 2>&1 || true
check "builds resume once space is back" '[ "$(served "$root")" = "$VERSION+gbbbbbbbb" ] && [ -x "$(dev "$root")/pr/81/bin/wenlan-server" ] && [ ! -f "$(dev "$root")/low-disk" ]'
rc=0; echo 10485760 >"$root/state/free_kb"; run "$root" try 82 >/dev/null 2>&1 || rc=$?
check "a hand-run try refuses on low disk" \
  '[ "$rc" -ne 0 ] && [ ! -e "$(dev "$root")/pr/82/bin" ] && grep -q "not enough free disk to build PR #82" "$log"'
# A stopped preview later in the list is started again while a newer PR
# waits for space.
printf '[%s,%s]\n' "$(pr_json 84 abcdabcd77 wenlan-app/wenlan feat/n false)" \
  "$(pr_json 81 abcdabcd77 wenlan-app/wenlan feat/a false)" >"$root/state/prs.json"
PATH="$root/fake-bin:$PATH" serve 7981
run "$root" previews >/dev/null 2>&1 || true
check "on low disk a stopped preview still starts again" '[ -s "$root/state/7981" ] && [ ! -e "$(dev "$root")/pr/84/bin" ]'

# 19. Leftover PR build folders are removed by the next round, and by
# `cleanup`, without touching a running preview or a hand-made folder.
rm -f "$root/state/free_kb"
p81="$(dev "$root")/pr/81"
mkdir -p "$p81/target/release" "$p81/target.seed"
chmod 555 "$p81/target/release"
run "$root" previews >/dev/null 2>&1 || true
check "a leftover PR build folder is removed by the next round" '[ ! -e "$p81/target" ] && [ ! -e "$p81/target.seed" ]'
check "the preview keeps running after its build folder goes" '[ -s "$root/state/7981" ] && [ -x "$p81/bin/wenlan-server" ]'
mkdir -p "$p81/target" "$(dev "$root")/pr/83/src" "$(dev "$root")/pr/83/target"
touch "$(dev "$root")/pr/83/src/.foreign"
touch "$(dev "$root")/previews.off"
run "$root" update >/dev/null 2>&1 || true
check "with previews off, update still cleans up" '[ ! -e "$p81/target" ]'
check "a hand-made PR folder keeps its build folder" '[ -d "$(dev "$root")/pr/83/target" ]'
mkdir -p "$p81/target"
run "$root" cleanup >/dev/null 2>&1 || true
check "cleanup removes leftover build folders" '[ ! -e "$p81/target" ]'

# A preview server whose pid file is gone is still found by its port and stopped. Its
# program decides, not its number. Where ps cannot run, nothing is touched.
base="$(dev "$root")/pr/77"; mkdir -p "$base/bin"
/bin/sleep 300 & lost=$!
/bin/sleep 300 & other=$!
port=$((7900 + 77)); echo 0.0.9 >"$root/state/$port"; echo "$lost" >"$root/state/$port.pid"
echo "$base/bin/wenlan-server" >"$root/state/$lost.exe"
touch "$root/state/$lost.real"
echo "$other" >"$base/server.pid"; echo /somewhere/else >"$root/state/$other.exe"
mv "$root/fake-bin/ps" "$root/state/ps"; printf '#!/bin/sh\nexit 126\n' >"$root/fake-bin/ps"; chmod +x "$root/fake-bin/ps"
check "without ps a preview is not stopped, and its pid file stays" \
  '! run "$root" try-stop 77 >/dev/null 2>&1 && [ -s "$base/server.pid" ] && /bin/kill -0 "$lost"'
mv "$root/state/ps" "$root/fake-bin/ps"
run "$root" try-stop 77 >/dev/null 2>&1 || true
/bin/sleep 0.5
check "a preview without a pid file is found by its port and stopped" '! /bin/kill -0 "$lost" 2>/dev/null && /bin/kill -0 "$other" && [ ! -e "$base/server.pid" ]'
/bin/kill "$other" 2>/dev/null || true
rm -rf "$base" "$root/state/$port"* "$root/state/$lost."* "$root/state/$other.exe"

# 19b. The nightly product check: only between 2 and 5 AM, once a day, from
# main's own copy of the script, on main's build, in the background.
rm -f "$(dev "$root")/previews.off"
mkdir -p "$(dev "$root")/src/scripts"
for f in product_check.py product_check_catches.json real-data-copy.sh real-data-copy-seal.py real-data-daemon.sh; do
  echo "# $f" >"$(dev "$root")/src/scripts/$f"
done
printf '#!/usr/bin/env bash\necho "$*" >>"%s/state/product-check.log"\n' "$root" >"$(dev "$root")/src/scripts/product-check.sh"
NIGHTLY_HOUR=13 run "$root" nightly >/dev/null 2>&1 || true
check "the product check does not start in the day" '[ ! -e "$root/state/product-check.log" ] && [ ! -e "$(dev "$root")/product-check" ]'
NIGHTLY_HOUR=03 run "$root" nightly >/dev/null 2>&1 || true
for _ in 1 2 3 4 5 6 7 8 9 10; do [ -s "$root/state/product-check.log" ] && break; /bin/sleep 0.5; done
check "the product check starts at night on main's build" \
  'grep -q -- "--fresh --your-setup --bin $(dev "$root")/builds/[0-9a-f]* --embed-cache " "$root/state/product-check.log" && grep -q -- "--publish --sha " "$root/state/product-check.log" && ! grep -q -- "--web-from" "$root/state/product-check.log"'
check "the product check runs from its own copy of main's scripts" \
  '[ -f "$(ls -d "$(dev "$root")"/product-check/*/ | head -1)check/scripts/product-check.sh" ]'
NIGHTLY_HOUR=04 run "$root" update >/dev/null 2>&1 || true
/bin/sleep 1
check "the product check runs once a night" '[ "$(wc -l <"$root/state/product-check.log")" -eq 1 ]'
rm -rf "$(dev "$root")/product-check" "$root/state/product-check.log"
# A build that has the web walk gets it, from the dev channel's own checkout.
echo "// walk" >"$(dev "$root")/src/scripts/product_check_web.cjs"
echo "# --judge) " >>"$(dev "$root")/src/scripts/product-check.sh"
NIGHTLY_HOUR=03 run "$root" nightly >/dev/null 2>&1 || true
for _ in 1 2 3 4 5 6 7 8 9 10; do [ -s "$root/state/product-check.log" ] && break; /bin/sleep 0.5; done
check "the product check walks the web screens when the build has the walk" \
  'grep -q -- "--web-from $(dev "$root")/src --judge" "$root/state/product-check.log"'
rm -rf "$(dev "$root")/product-check" "$root/state/product-check.log" "$(dev "$root")/src/scripts/product_check_web.cjs"
touch "$(dev "$root")/product-check.off"
NIGHTLY_HOUR=03 run "$root" nightly >/dev/null 2>&1 || true
/bin/sleep 1
check "product-check.off turns it off" '[ ! -e "$root/state/product-check.log" ]'
# A start that died before it was in its own session is tried again, three times.
rm -f "$(dev "$root")/product-check.off"
d="$(dev "$root")/product-check/$(date +%Y-%m-%d)"
mkdir -p "$d"; echo 1 >"$d/tries"
NIGHTLY_HOUR=03 run "$root" nightly >/dev/null 2>&1 || true
for _ in 1 2 3 4 5 6 7 8 9 10; do [ -s "$root/state/product-check.log" ] && break; /bin/sleep 0.5; done
check "a start that died is tried again" '[ -s "$root/state/product-check.log" ] && [ -e "$d/started" ] && [ "$(cat "$d/tries")" = 2 ]'
rm -rf "$d" "$root/state/product-check.log"; mkdir -p "$d"; echo 3 >"$d/tries"
NIGHTLY_HOUR=03 run "$root" nightly >/dev/null 2>&1 || true
/bin/sleep 1
check "a night stops trying after three starts" '[ ! -e "$root/state/product-check.log" ]'
rm -rf "$d"; touch "$(dev "$root")/product-check.off"
rm -f "$(dev "$root")/product-check.off" "$(dev "$root")/src/scripts/real-data-daemon.sh"
NIGHTLY_HOUR=03 run "$root" nightly >/dev/null 2>&1 || true
/bin/sleep 1
check "a build without every check script skips the night" '[ ! -e "$root/state/product-check.log" ]'
# The real check scripts take what the nightly passes them and get as far as the
# page. The daemons are the fixture's fakes, and product_check.py stays a stub.
rm -rf "$(dev "$root")/product-check"
for f in product-check.sh real-data-copy.sh real-data-copy-seal.py real-data-daemon.sh; do
  cp "$REPO_ROOT/scripts/$f" "$(dev "$root")/src/scripts/$f"
done
mkdir -p "$root/home/Library/Application Support/wenlan/memorydb/fastembed_cache"
# A fake gh, so the publish step can never reach the real one.
printf '#!/usr/bin/env bash\n' >"$root/fake-bin/gh"; chmod +x "$root/fake-bin/gh"
# Kept, so that the seal of a setup can be read here.
PRODUCT_CHECK_KEEP=1 NIGHTLY_HOUR=03 run "$root" nightly >/dev/null 2>&1 || true
night="$(dev "$root")/product-check/$(date +%Y-%m-%d)/nightly.log"
for _ in $(seq 60); do grep -q " page: " "$night" 2>/dev/null && break; /bin/sleep 0.5; done
check "the real check scripts run as the nightly starts them" \
  'grep -q " page: " "$night" && ls "$root"/home/wenlan-real-copy/product-check/*/setups/fresh.*/.sealed >/dev/null'
# 19c. The release check: the last release's published build first, then main's, which
# is told where the first one's results are and gets the marks.
src="$(dev "$root")/src"
echo "0.0.9" >"$src/version.txt"
echo 'import os, sys; sys.exit(os.path.exists("behind"))' >"$src/scripts/release_stop.py"
cat >"$src/scripts/product-check.sh" <<EOF
echo "\$*" >>"$root/state/release-check.log"
out="\$(mktemp -d "$root/state/results.XXXXXX")"
echo "results: \$out"
case "\$*" in *"--publish"*) [ -e "$root/state/no-post" ] || echo "success nothing worse since v0.0.9" >"\$out/release" ;; esac
EOF
mkdir "$root/state/published" && touch "$root/state/published/wenlan"
printf '#!/usr/bin/env bash\ntar -czf - -C "%s/state/published" .\n' "$root" >"$root/fake-bin/gh"
log="$root/state/release-check.log"
shells="$(sed -n '/^const AI_TOOL_SHELLS/,/^];/s/^ *"\([A-Z_]*\)",$/\1/p' "$REPO_ROOT/crates/wenlan-cli/src/commands/page_tools.rs")"
refused=0
for name in $shells; do
  got="$(AI_TOOL=$name run "$root" release-check 2>&1)" || { grep -q "$name is set" <<<"$got" && refused=$((refused + 1)); }
done
check "no AI tool that Wenlan refuses teams to gets past the start of a release check" \
  '[ "$refused" -ge 5 ] && [ "$refused" -eq "$(wc -w <<<"$shells")" ] && [ ! -e "$log" ]'
got="$(AI_TOOL=CLAUDECODE run "$root" release-check release 2>&1)" || true
check "for the release branch it does not point to the nightly check, which compares main only" \
  'grep -q "CLAUDECODE is set" <<<"$got" && grep -q "compares main only" <<<"$got" && ! grep -q "same comparison" <<<"$got" && [ ! -e "$log" ]'
got="$(run "$root" release-check 2>&1)" || true
check "the release check tries the last release, then main's build against it" \
  '[ "$(wc -l <"$log")" -eq 2 ] && head -1 "$log" | grep -q -- "--fresh --your-setup --bin .*/last " \
   && ! head -1 "$log" | grep -q -- --publish \
   && tail -1 "$log" | grep -Eq -- "--bin $(dev "$root")/builds/[0-9a-f]+ .*--publish --sha .* --since v0.0.9 $root/state/results\\.[^ ]+ " \
   && grep -q "nothing worse since v0.0.9" <<<"$got"'
# The last release can't open a library in a newer format: then both builds are also tried on
# the newest backup it can open, and the result is told where to find that.
library() { mkdir -p "$1/memorydb" && python3 -c 'import sys; open(sys.argv[1], "wb").write(bytes(60) + int(sys.argv[2]).to_bytes(4, "big"))' "$1/memorydb/origin_memory.db" "$2"; }
cp "$src/scripts/product-check.sh" "$root/state/plain-check.sh"
echo 'case "$*" in *"--data"*) touch "$out/your-setup.json" ;; esac' >>"$src/scripts/product-check.sh"
backups="$(dev "$root")/backups"
library "$root/home/Library/Application Support/wenlan" 178
library "$backups/20260101-000000-1/data" 176; library "$backups/20260102-000000-1/data" 177
library "$backups/20260103-000000-1/data" 178
rm -f "$log"; run "$root" release-check >/dev/null 2>&1 || true
check "a release that cannot open today's library is compared on one it can" \
  '[ "$(wc -l <"$log")" -eq 4 ] && [ "$(grep -c -- "--your-setup --data .*/20260102-000000-1/data --bin" "$log")" -eq 2 ] \
   && sed -n 2p "$log" | grep -q -- "--bin .*/last$" && sed -n 3p "$log" | grep -Eq -- "/builds/[0-9a-f]+$" \
   && ! sed -n 2,3p "$log" | grep -q -- --publish \
   && tail -1 "$log" | grep -Eq -- "--since .* --same-library $root/state/results\\.[^ ]+ $root/state/results\\.[^ ]+$"'
sed -i.bak 's/"--data"\*)/"--data"*last)/' "$src/scripts/product-check.sh"
rm -f "$log"; run "$root" release-check >/dev/null 2>&1 || true
check "main's build giving no result on it is told, not left out" \
  'tail -1 "$log" | grep -Eq -- "--same-library $root/state/results\\.[^ ]+ .*/no-result$"'
rm -rf "${backups:?}"/2026010[12]-000000-1
rm -f "$log"; got="$(run "$root" release-check 2>&1)" || true
check "with no such backup it says so and goes by earlier nights" \
  '[ "$(wc -l <"$log")" -eq 2 ] && ! grep -q -- --same-library "$log" && grep -q "comparing with earlier nights" <<<"$got"'
rm -rf "$backups/20260103-000000-1" "$root/home/Library/Application Support/wenlan/memorydb/origin_memory.db"
mv "$root/state/plain-check.sh" "$src/scripts/product-check.sh"
# The nightly check does the same, so a release of last night's build needs no check of its own.
rm -rf "$log" "$(dev "$root")/product-check"
NIGHTLY_HOUR=03 run "$root" nightly >/dev/null 2>&1 || true
for _ in $(seq 40); do [ "$(cat "$log" 2>/dev/null | wc -l)" -eq 2 ] && break; /bin/sleep 0.5; done
check "the nightly check compares main's build with the last release" \
  'head -1 "$log" | grep -q -- "--bin .*/last --embed-cache .*fastembed_cache$" \
   && tail -1 "$log" | grep -Eq -- "--bin $(dev "$root")/builds/[0-9a-f]+ .*--publish --sha .* --since v0.0.9 $root/state/results\\.[^ ]+ "'
# While merges are held for a release, the same check starts by itself at any hour, once
# for main's last build: nobody has to open a file or wait for 2 AM.
hold() { printf '{"description": "%s"}' "$1" >"$root/state/hold.json"; }
cp "$root/fake-bin/gh" "$root/state/plain-gh"
printf '#!/usr/bin/env bash\ncase "$*" in *labels/merge-hold*) cat "%s/state/hold.json" ;; *statuses*) cat "%s/state/marks.json" ;; *) tar -czf - -C "%s/state/published" . ;; esac\n' "$root" "$root" "$root" >"$root/fake-bin/gh"
echo '[{"context": "product-check/web", "description": "fine since v0.0.9"}]' >"$root/state/marks.json"
day_check() {
  rm -rf "$log" "$(dev "$root")/product-check"
  NIGHTLY_HOUR=${1:-15} run "$root" nightly >/dev/null 2>&1 || true
  for _ in $(seq "${2:-4}"); do [ "$(cat "$log" 2>/dev/null | wc -l)" -eq 2 ] && break; /bin/sleep 0.5; done
}
hold "Merging is open"; day_check
check "without a release hold the check waits for the night" '[ ! -e "$log" ]'
hold "Held until 2020-01-01T00:00Z for v0.1.0"; day_check
check "a release hold that is over starts nothing" '[ ! -e "$log" ]'
hold "Held until 2999-01-01T00:00Z for v0.1.0"; touch "$src/behind"; day_check
check "a build that is behind main is not compared for a release" '[ ! -e "$log" ]'
rm -f "$src/behind"; day_check 01
check "just before the nightly check a release waits for it" '[ ! -e "$log" ]'
day_check 15 40
check "during a release hold the comparison starts by itself in the day" \
  '[ "$(wc -l <"$log")" -eq 2 ] && tail -1 "$log" | grep -Eq -- "--publish --sha .* --since v0.0.9 "'
again() { NIGHTLY_HOUR=$1 run "$root" nightly >/dev/null 2>&1 || true; for _ in $(seq "$2"); do [ "$(cat "$log" 2>/dev/null | wc -l)" -eq "$3" ] && break; /bin/sleep 0.5; done; }
hours_ago() { touch -t 202001010000 "$(dev "$root")"/product-check/*/started; }
again 16 2 0; again 03 2 0
check "while a check may still run, no other starts, by day or night" '[ "$(wc -l <"$log")" -eq 2 ]'
hours_ago; again 16 40 4
check "a check that left no result is made again hours later" '[ "$(wc -l <"$log")" -eq 4 ]'
hours_ago; echo '[{"context": "product-check/release", "description": "nothing worse since v0.0.9"}]' >"$root/state/marks.json"
again 16 4 0
check "a build that has its comparison is not compared again for a release" '[ "$(wc -l <"$log")" -eq 4 ]'
again 03 40 6
check "the night's check still runs" '[ "$(wc -l <"$log")" -eq 6 ]'
echo '[]' >"$root/state/marks.json"
mkdir -p "$root/home/wenlan-real-copy/product-check"; echo $$ >"$root/home/wenlan-real-copy/product-check/running"
day_check
check "a check started by hand is not disturbed" '[ ! -e "$log" ]'
rm -f "$root/home/wenlan-real-copy/product-check/running"
rm -rf "$log" "$(dev "$root")/product-check"; mkdir -p "$(dev "$root")/product-check/release.abc123"
again 15 4 2
check "a check run by hand is not disturbed between its two halves" '[ ! -e "$log" ]'
rm -f "$root/state/marks.json"; day_check
check "without an answer from GitHub nothing starts" '[ ! -e "$log" ]'
mv "$root/state/plain-gh" "$root/fake-bin/gh"
# A check of the last release that did not finish is no comparison; main is still checked.
rm -rf "$log" "$(dev "$root")/product-check"
echo 'case "$*" in *"--publish"*) ;; *) exit 1 ;; esac' >>"$src/scripts/product-check.sh"
NIGHTLY_HOUR=03 run "$root" nightly >/dev/null 2>&1 || true
for _ in $(seq 40); do [ "$(cat "$log" 2>/dev/null | wc -l)" -eq 2 ] && break; /bin/sleep 0.5; done
check "a failed check of the last release is not compared with" \
  'tail -1 "$log" | grep -q -- "--publish --sha" && ! grep -q -- --since "$log"'
sed -i.bak '$d' "$src/scripts/product-check.sh"
touch "$root/state/no-post"
check "a release check whose result was not posted fails" '! run "$root" release-check >/dev/null 2>&1'
rm "$log"; touch "$src/behind"
check "a build behind main is not checked for a release" '! run "$root" release-check >/dev/null 2>&1 && [ ! -e "$log" ]'
# A release branch: main's live build when it holds the same product, else a build of its own.
rm -f "$root/state/no-post"
check "without a release branch there is nothing to check" '! run "$root" release-check release >/dev/null 2>&1 && [ ! -e "$log" ]'
check "no other branch is checked for a release" '! run "$root" release-check topic >/dev/null 2>&1 && [ ! -e "$log" ]'
echo cccccccc99 >"$root/state/release_sha"
live="$(readlink "$(dev "$root")/builds/current")"
run "$root" release-check release >/dev/null 2>&1 || true
check "a release branch ahead of main's build is built for its check, and main stays live" \
  '[ "$(wc -l <"$log")" -eq 2 ] \
   && tail -1 "$log" | grep -Eq -- "--bin $(dev "$root")/product-check/release\\.[^/ ]+/build .*--publish --sha cccccccc99 --since v0.0.9 " \
   && [ "$(readlink "$(dev "$root")/builds/current")" = "$live" ] \
   && grep -qx "$(cat "$root/state/main_sha")" "$src/.git/HEAD" \
   && [ ! -e "$(dev "$root")/.lock" ] && ! ls -d "$(dev "$root")"/product-check/release.*/build >/dev/null 2>&1'
mkdir "$(dev "$root")/.lock" && echo $$ >"$(dev "$root")/.lock/pid"
rm -f "$log"
check "while another run builds, the release branch is not checked on an older build" \
  '! run "$root" release-check release >/dev/null 2>&1 && [ ! -e "$log" ]'
rm -r "$(dev "$root")/.lock"
cp "$root/fake-bin/pnpm" "$root/state/pnpm"
printf '#!/usr/bin/env bash\nexit 1\n' >"$root/fake-bin/pnpm"
check "a release branch whose web screens did not build is not checked" \
  '! run "$root" release-check release >/dev/null 2>&1 && [ ! -e "$log" ] \
   && grep -qx "$(cat "$root/state/main_sha")" "$src/.git/HEAD"'
cp "$root/state/pnpm" "$root/fake-bin/pnpm"
rm -f "$log" "$src/behind"; run "$root" release-check release >/dev/null 2>&1 || true
check "a release branch cut from main's live build is checked on that build" \
  'tail -1 "$log" | grep -Eq -- "--bin $(dev "$root")/builds/[0-9a-f]+ .*--publish --sha "'

# 20. Low disk frees space first (incremental data, Wenlan's own crates, old
# builds of main) and builds when that is
# enough; when it is not, the build is skipped and `status` says why.
root=$(make_fixture free_space)
d=$(dev "$root")
st="$root/state"
echo aaaaaaaa11 >"$st/main_sha"
run "$root" install >/dev/null 2>&1 || true
mkdir -p "$d/cargo-target/release/incremental/x" "$d/cargo-target/release/.fingerprint/wenlan-core-1" \
  "$d/cargo-target/release/.fingerprint/serde-1" "$d/cargo-target/release/deps"
touch "$d/cargo-target/release/deps/libwenlan_core-1.rlib" "$d/cargo-target/release/deps/libserde-1.rlib"
mkdir -p "$d/builds/old1" "$d/builds/old2"
printf '[]\n' >"$st/prs.json"
echo bbbbbbbb22 >"$st/main_sha"
# df is faked: 10 GB free while the path named in state/df-needs-gone exists.
cat >"$root/fake-bin/df" <<EOF
#!/usr/bin/env bash
need=\$(cat "$st/df-needs-gone" 2>/dev/null || true)
if [ -n "\$need" ] && [ -e "\$need" ]; then free=10485760; else free=900000000; fi
echo "Filesystem 1K-blocks Used Available Capacity Mounted"
echo "/dev/fake 999999999 1 \$free 1% /"
EOF
chmod +x "$root/fake-bin/df"
log="$d/dev-channel.log"
# Enough once incremental data is gone: nothing else is removed.
echo "$d/cargo-target/release/incremental" >"$st/df-needs-gone"
run "$root" update >/dev/null 2>&1 || true
check "low disk first removes incremental data, then builds" \
  '[ ! -e "$d/cargo-target/release/incremental" ] && [ "$(served "$root")" = "$VERSION+gbbbbbbbb" ] && grep -q "freeing space before a build" "$log"'
check "incremental data was enough: Wenlan crates of the shared folder and old builds stay until needed" \
  '[ -d "$d/builds/old1" ] && [ -d "$d/builds/old2" ]'
# Enough only once the old builds are gone.
echo cccccccc33 >"$st/main_sha"
echo "$d/builds/old1" >"$st/df-needs-gone"
run "$root" update >/dev/null 2>&1 || true
check "low disk then removes old builds of main, keeping the live one" \
  '[ ! -e "$d/builds/old1" ] && [ ! -e "$d/builds/old2" ] && [ "$(served "$root")" = "$VERSION+gcccccccc" ]'
check "outside crates stay in the shared build folder" \
  '[ -e "$d/cargo-target/release/.fingerprint/serde-1" ] && [ -e "$d/cargo-target/release/deps/libserde-1.rlib" ] && [ ! -e "$d/cargo-target/release/deps/libwenlan_core-1.rlib" ]'
# Still low after everything: skipped, said in status, nothing asked of the person.
echo eeeeeeee55 >"$st/main_sha"
echo "$d" >"$st/df-needs-gone"
: >"$log"
run "$root" update >/dev/null 2>&1 || true
out=$(run "$root" status 2>/dev/null || true)
check "still low: main is not built" '[ "$(served "$root")" = "$VERSION+gcccccccc" ] && [ ! -e "$d/builds/eeeeeeee" ]'
check "the free-space steps each run once, in order, and end (bounded)" \
  '[ "$(grep -c "low disk; freeing space" "$log")" = 1 ] && [ "$(grep -c "refusing" "$log")" = 0 ]'
check "status says builds are paused and why" \
  'printf "%s\n" "$out" | grep -q "builds paused: only 10 GB free, under the 40 GB a build needs; skipping the build of main eeeeeeee"'

# 21. Main's old build folder is removed, never moved into the shared one:
# CMake refuses a build folder that changed place, and every build that has to
# rebuild llama-cpp-sys-2 there then fails.
root=$(make_fixture legacy_target)
d=$(dev "$root")
run "$root" install >/dev/null 2>&1 || true
rm -rf "$d/cargo-target"
mkdir -p "$d/src/target/release/build/llama-cpp-sys-2-1/out/build"
touch "$d/src/target/release/build/llama-cpp-sys-2-1/out/build/CMakeCache.txt"
run "$root" cleanup >/dev/null 2>&1 || true
check "main's old build folder is removed and nothing of it reaches the shared one" \
  '[ ! -e "$d/src/target" ] && [ ! -e "$d/cargo-target/release/build/llama-cpp-sys-2-1" ]'

# 21b. Only a real folder inside the dev root is removed: a link in its place,
# or a source folder that is itself a link, never reaches what it points at.
root=$(make_fixture legacy_links)
d=$(dev "$root")
run "$root" install >/dev/null 2>&1 || true
mkdir -p "$root/mine/target/release"; touch "$root/mine/target/release/keep"
ln -s "$root/mine/target" "$d/src/target"
run "$root" cleanup >/dev/null 2>&1 || true
check "a link in place of main's old build folder is not followed" \
  '[ -L "$d/src/target" ] && [ -e "$root/mine/target/release/keep" ]'
rm -f "$d/src/target"
mkdir -p "$d/src/target/notes"
run "$root" cleanup >/dev/null 2>&1 || true
check "a folder that is not cargo's build output is kept" '[ -d "$d/src/target/notes" ]'
mkdir -p "$d/src/target/release"
WENLAN_DEV_CARGO_TARGET="$d/src/target" run "$root" cleanup >/dev/null 2>&1 || true
check "the build folder in use is kept" '[ -d "$d/src/target/release" ]'
mv "$d/src/.git" "$d/src/.git.gone" && run "$root" cleanup >/dev/null 2>&1 || true
check "a folder outside the script's own clone is kept" '[ -d "$d/src/target/release" ]'
mv "$d/src" "$d/src.real"; mkdir -p "$root/mine/.git"; ln -s "$root/mine" "$d/src"
run "$root" cleanup >/dev/null 2>&1 || true
check "a source folder that is a link out of the dev root keeps its build folder" \
  '[ -e "$root/mine/target/release/keep" ] && grep -q "a link on the way leads out of" "$d/dev-channel.log"'

# 22. The old build folder goes before the free-space check, so a full disk
# cannot skip a build while the folder that fills it sits unused; and it is
# the first free-space step.
root=$(make_fixture legacy_order)
d=$(dev "$root"); st="$root/state"
echo aaaaaaaa11 >"$st/main_sha"
run "$root" install >/dev/null 2>&1 || true
rm -rf "$d/cargo-target"
mkdir -p "$d/src/target/release/deps"; touch "$d/src/target/release/deps/libserde-1.rlib"
echo bbbbbbbb22 >"$st/main_sha"
cat >"$root/fake-bin/df" <<EOF2
#!/usr/bin/env bash
echo "Filesystem 1K-blocks Used Available Capacity Mounted"
if [ -e "$d/src/target" ]; then free=10485760; else free=900000000; fi
echo "/dev/fake 999999999 1 \$free 1% /"
EOF2
chmod +x "$root/fake-bin/df"
run "$root" update >/dev/null 2>&1 || true
check "a legacy build folder is removed before the disk check, so the build is not skipped" \
  '[ ! -e "$d/src/target" ] && [ -d "$d/builds/bbbbbbbb" ] && ! grep -q "skipping" "$d/dev-channel.log"'
check "the removal comes before any low-disk warning" \
  '! grep -q "low disk" "$d/dev-channel.log"'

# 22b. A legacy folder that cannot be removed is logged and left; the update
# still goes on to the build. A relative override falls back to the dev root's folder.
root=$(make_fixture legacy_fail)
d=$(dev "$root"); st="$root/state"
echo aaaaaaaa11 >"$st/main_sha"
run "$root" install >/dev/null 2>&1 || true
mkdir -p "$d/src/target/release/deps"; touch "$d/src/target/release/deps/libserde-1.rlib"
cat >"$root/fake-bin/rm" <<EOF2
#!/usr/bin/env bash
case "\$*" in *src/target*) exit 1 ;; esac
exec /bin/rm "\$@"
EOF2
chmod +x "$root/fake-bin/rm"
echo bbbbbbbb22 >"$st/main_sha"
run "$root" update >/dev/null 2>&1 || true
check "a legacy folder that cannot be removed is logged and kept, and the update goes on" \
  '[ -e "$d/src/target/release/deps/libserde-1.rlib" ] && grep -q "could not remove $d/src/target" "$d/dev-channel.log" && [ -d "$d/builds/bbbbbbbb" ]'
root=$(make_fixture relative_override)
d=$(dev "$root"); st="$root/state"
echo aaaaaaaa11 >"$st/main_sha"
WENLAN_DEV_CARGO_TARGET="relative/target" run "$root" install >/dev/null 2>&1 || true
echo bbbbbbbb22 >"$st/main_sha"
WENLAN_DEV_CARGO_TARGET="relative/target" run "$root" update >/dev/null 2>&1 || true
check "a relative build-folder override falls back to the dev root's folder" \
  '[ "$(sort -u "$st/cargo-targets.log")" = "$d/cargo-target" ]'

# 23. trim_target refuses folders that are not the dev channel's own build
# folder, and keeps the files in them.
root=$(make_fixture trim_refuse)
d=$(dev "$root"); st="$root/state"
echo aaaaaaaa11 >"$st/main_sha"
run "$root" install >/dev/null 2>&1 || true
outside="$root/elsewhere"
mkdir -p "$outside/release/incremental/x" "$outside/release/deps"; touch "$outside/release/deps/libwenlan_core-1.rlib"
echo bbbbbbbb22 >"$st/main_sha"
# The override points outside the dev root at a plain folder: accepted only when
# it is exactly the override and has a cargo layout. A non-cargo folder is refused.
plain="$root/plain"; mkdir -p "$plain/keep"; touch "$plain/keep/file"
WENLAN_DEV_CARGO_TARGET="$plain" run "$root" update >/dev/null 2>&1 || true
check "trim refuses a folder that is not shaped like a cargo target" \
  '[ -e "$plain/keep/file" ] && grep -q "refusing to trim $plain" "$d/dev-channel.log"'
echo cccccccc33 >"$st/main_sha"
WENLAN_DEV_CARGO_TARGET="$outside" run "$root" update >/dev/null 2>&1 || true
check "trim accepts exactly the override folder when it has a cargo layout" \
  '[ ! -e "$outside/release/incremental" ] && [ ! -e "$outside/release/deps/libwenlan_core-1.rlib" ]'
# An ambient CARGO_TARGET_DIR is ignored; a folder outside the dev root is never trimmed.
other="$root/ambient"; mkdir -p "$other/release/incremental/x"
echo dddddddd44 >"$st/main_sha"
CARGO_TARGET_DIR="$other" run "$root" update >/dev/null 2>&1 || true
check "an ambient CARGO_TARGET_DIR is ignored" '[ -e "$other/release/incremental/x" ]'

if [ "$failures" -ne 0 ]; then
  echo "$failures failure(s)"
  exit 1
fi
echo "all passed"
