#!/usr/bin/env bash
# Fake-host tests for scripts/dev-channel.sh: update, rollback, data restore,
# a port held by another daemon, and a tried PR staying off the real library.
# Every tool the script touches on a Mac (uname, launchctl, git, pnpm, cargo,
# curl, osascript) is a fake under a temporary HOME; nothing real is used.
set -euo pipefail

REPO_ROOT=$(cd "$(dirname "$0")/.." && pwd)
TMP_ROOT=$(mktemp -d)
trap 'rm -rf "$TMP_ROOT"' EXIT

VERSION=0.22.10

make_fixture() {
  local root="$TMP_ROOT/$1"
  local fb="$root/fake-bin"
  mkdir -p "$fb" "$root/home/.wenlan/bin" "$root/home/.wenlan/pages" \
    "$root/home/Library/Application Support/wenlan" "$root/home/Library/LaunchAgents" "$root/state"
  echo "real db" >"$root/home/Library/Application Support/wenlan/memory.db"
  echo "real page" >"$root/home/.wenlan/pages/one.md"
  printf '{"knowledge_path": "%s"}\n' "$root/home/.wenlan/pages" \
    >"$root/home/Library/Application Support/wenlan/config.json"
  echo "stable plist" >"$root/home/Library/LaunchAgents/com.wenlan.server.plist"

  # The installed app's CLI: `background off/on` stops/starts the stable daemon.
  cat >"$root/home/.wenlan/bin/wenlan" <<EOF
#!/usr/bin/env bash
case "\$1 \$2" in
  "background off") : >"$root/state/7878" ;;
  "background on") echo "$VERSION" >"$root/state/7878" ;;
esac
EOF
  chmod +x "$root/home/.wenlan/bin/wenlan"
  echo "$VERSION" >"$root/state/7878"

  cat >"$fb/uname" <<'EOF'
#!/usr/bin/env bash
echo Darwin
EOF
  for t in launchctl osascript sleep pnpm; do
    printf '#!/usr/bin/env bash\necho "$*" >>"%s/state/%s.log"\nexit 0\n' "$root" "$t" >"$fb/$t"
  done
  cat >"$fb/id" <<'EOF'
#!/usr/bin/env bash
echo 501
EOF
  cat >"$fb/nohup" <<'EOF'
#!/usr/bin/env bash
"$@"
EOF
  # git: a repo is a directory with .git/HEAD; origin/main comes from a file.
  cat >"$fb/git" <<EOF
#!/usr/bin/env bash
dir=.
if [ "\$1" = -C ]; then dir=\$2; shift 2; fi
case "\$1" in
  clone) mkdir -p "\${@: -1}/.git" ;;
  fetch|clean) ;;
  rev-parse)
    case "\$2" in
      origin/main) cat "$root/state/main_sha" ;;
      HEAD) cat "\$dir/.git/HEAD" ;;
    esac ;;
  checkout)
    ref=\${@: -1}
    case "\$ref" in refs/dev-channel/*) ref=\$(cat "$root/state/pr_sha") ;; esac
    echo "\$ref" >"\$dir/.git/HEAD" ;;
  worktree) mkdir -p "\${@: -2:1}/.git"; cat "$root/state/pr_sha" >"\${@: -2:1}/.git/HEAD" ;;
  log) echo "change \${@: -1}" ;;
  cat-file) exit 0 ;;
esac
EOF
  # cargo: writes three fake binaries that report this tree's sha. A sha listed
  # in state/broken never comes up.
  cat >"$fb/cargo" <<EOF
#!/usr/bin/env bash
sha=\$(cat .git/HEAD); short=\${sha:0:8}
out="\${CARGO_TARGET_DIR:-\$PWD/target}/release"
mkdir -p "\$out"
cat >"\$out/wenlan" <<BIN
#!/usr/bin/env bash
case "\\\$1 \\\$2" in
  "background off") : >"$root/state/7878" ;;
  "background on")
    if grep -qx \$short "$root/state/broken" 2>/dev/null; then
      if [ -f "$root/state/foreign" ]; then echo 0.22.9 >"$root/state/7878"; fi
      if [ -f "$root/state/damage" ]; then echo damaged >"$root/home/Library/Application Support/wenlan/memory.db"; rm -f "$root/state/damage"; fi
    else
      echo "$VERSION+g\$short" >"$root/state/7878"
    fi ;;
esac
BIN
cat >"\$out/wenlan-server" <<BIN
#!/usr/bin/env bash
echo "\\\$HOME|\\\$WENLAN_DATA_DIR" >"$root/state/server-env"
echo "$VERSION+g\$short" >"$root/state/\\\$WENLAN_PORT"
BIN
printf '#!/usr/bin/env bash\n' >"\$out/wenlan-mcp"
chmod +x "\$out"/*
EOF
  cat >"$fb/curl" <<EOF
#!/usr/bin/env bash
port=\$(printf '%s\n' "\$@" | sed -n 's|.*127.0.0.1:\([0-9]*\)/.*|\1|p')
v=\$(cat "$root/state/\$port" 2>/dev/null || true)
[ -n "\$v" ] || exit 7
printf '{"status":"ok","version":"%s"}\n' "\$v"
EOF
  chmod +x "$fb"/*
  echo "$root"
}

run() {
  local root=$1
  shift
  env -i PATH="$root/fake-bin:/usr/bin:/bin" HOME="$root/home" \
    WENLAN_DEV_ROOT="$root/home/.wenlan-dev" \
    bash "$REPO_ROOT/scripts/dev-channel.sh" "$@"
}

failures=0
check() {
  if eval "$2"; then echo "PASS $1"; else echo "FAIL $1"; failures=$((failures + 1)); fi
}

served() { cat "$1/state/7878"; }
dev() { echo "$1/home/.wenlan-dev"; }

# 1. Install + first update: main is live, a backup exists, bin points at it.
root=$(make_fixture first)
echo aaaaaaaa11 >"$root/state/main_sha"
run "$root" install >/dev/null 2>&1 || true
check "first update serves main" '[ "$(served "$root")" = "$VERSION+gaaaaaaaa" ]'
check "first update keeps a backup of the real library" \
  'grep -q "real db" "$(dev "$root")"/backups/*/data/memory.db'
check "first update links the CLI at the build" \
  '[ "$(readlink "$root/home/.wenlan/bin/wenlan")" = "$(dev "$root")/builds/aaaaaaaa/wenlan" ]'
check "stable setup is saved" '[ -f "$(dev "$root")/stable/server.plist" ]'

# 2. Main did not move: nothing is rebuilt and no new backup is taken.
before=$(ls "$(dev "$root")/backups" | wc -l)
run "$root" update >/dev/null 2>&1
check "unchanged main takes no new backup" '[ "$(ls "$(dev "$root")/backups" | wc -l)" = "$before" ]'

# 3. A broken new build: back on the previous build, data untouched.
echo bbbbbbbb22 >"$root/state/main_sha"
echo bbbbbbbb >"$root/state/broken"
echo "written by main" >"$root/home/Library/Application Support/wenlan/memory.db"
rc=0; run "$root" update >/dev/null 2>&1 || rc=$?
check "broken build exits non-zero" '[ "$rc" -ne 0 ]'
check "broken build rolls back to the previous build" '[ "$(served "$root")" = "$VERSION+gaaaaaaaa" ]'
check "rollback to a healthy build leaves the data alone" \
  'grep -q "written by main" "$root/home/Library/Application Support/wenlan/memory.db"'
check "current still names the good build" '[ "$(readlink "$(dev "$root")/builds/current")" = "$(dev "$root")/builds/aaaaaaaa" ]'
check "builds dir still has the good build after pruning" '[ -x "$(dev "$root")/builds/aaaaaaaa/wenlan" ]'

# 4. New and previous build both fail on the data: newest backup comes back,
#    broken data is kept aside.
printf 'aaaaaaaa\nbbbbbbbb\n' >"$root/state/broken"
touch "$root/state/damage"  # the failing start damages the data
rc=0; run "$root" update >/dev/null 2>&1 || rc=$?
check "double failure exits non-zero" '[ "$rc" -ne 0 ]'
check "double failure restores the data from before the swap" \
  'grep -q "written by main" "$root/home/Library/Application Support/wenlan/memory.db"'
check "double failure keeps the damaged data aside" 'grep -q damaged "$(dev "$root")"/broken-*/data/memory.db'

# 5. Another daemon holds the port after the swap: data is not touched.
root=$(make_fixture port_held)
echo aaaaaaaa11 >"$root/state/main_sha"
run "$root" install >/dev/null 2>&1 || true
echo cccccccc33 >"$root/state/main_sha"
echo cccccccc >"$root/state/broken"
touch "$root/state/foreign"  # the app starts its own daemon during the swap
echo "after a" >"$root/home/Library/Application Support/wenlan/memory.db"
rc=0; run "$root" update >"$root/out" 2>&1 || rc=$?
check "port held by another daemon is reported" 'grep -q "held by Wenlan 0.22.9" "$root/out"'
check "port held by another daemon leaves data alone" \
  'grep -q "after a" "$root/home/Library/Application Support/wenlan/memory.db" && ! ls -d "$(dev "$root")"/broken-* >/dev/null 2>&1'

# 6. stable: the saved app CLI, plist and daemon come back; watcher removed.
root=$(make_fixture back_to_stable)
echo aaaaaaaa11 >"$root/state/main_sha"
run "$root" install >/dev/null 2>&1 || true
run "$root" stable >/dev/null 2>&1 || true
check "stable serves the app's release again" '[ "$(served "$root")" = "$VERSION" ]'
check "stable puts the app CLI back" '[ ! -L "$root/home/.wenlan/bin/wenlan" ] && grep -q "background" "$root/home/.wenlan/bin/wenlan"'
check "stable restores the service plist" 'grep -q "stable plist" "$root/home/Library/LaunchAgents/com.wenlan.server.plist"'
check "stable removes the watcher" '[ ! -f "$root/home/Library/LaunchAgents/com.wenlan.dev-channel.plist" ]'

# 7. try <PR>: runs on a copy in its own HOME and data dir; real stays put.
root=$(make_fixture try_pr)
echo dddddddd44 >"$root/state/pr_sha"
run "$root" try 42 >/dev/null 2>&1 || true
pr="$(dev "$root")/pr/42"
check "PR daemon answers on its own port" '[ "$(cat "$root/state/7942" 2>/dev/null)" = "$VERSION+gdddddddd" ]'
check "PR daemon runs with a sandbox HOME" 'grep -q "^$pr/home|" "$root/state/server-env"'
check "PR copy config points at copied pages" \
  'grep -q "$pr/home/Library/Application Support/wenlan/pages" "$pr/home/Library/Application Support/wenlan/config.json"'
check "real config still points at real pages" \
  'grep -q "\"$root/home/.wenlan/pages\"" "$root/home/Library/Application Support/wenlan/config.json"'
check "real service untouched by try" '[ "$(served "$root")" = "$VERSION" ]'

if [ "$failures" -ne 0 ]; then
  echo "$failures failure(s)"
  exit 1
fi
echo "all passed"
