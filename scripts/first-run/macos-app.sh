#!/usr/bin/env bash
# First-run gauntlet: macOS desktop app (macos-15, arm64).
# Part A mounts the published .dmg and inspects the bundle. Part B runs the
# README one-liner verbatim, lets it launch the app, and proves the daemon,
# bundled CLI, and bundled MCP connector from a new user's seat.
# No `set -e`: a failed step records a row and the later steps still run.
# shellcheck disable=SC2016  # bash -c snippets take $1/$2 positionally on purpose
set -u -o pipefail
# shellcheck source-path=SCRIPTDIR
# shellcheck source=lib.sh
. "$(dirname "$0")/lib.sh"
: "${TAG:?}" "${VERSION:?}" "${IS_LATEST:?}" "${REPO_ROOT:?}"
HELPERS="$REPO_ROOT/scripts/first-run"
HEALTH="http://127.0.0.1:7878/api/health"
APP="/Applications/Wenlan.app"
MACOS="$APP/Contents/MacOS"
AGENTS="$HOME/Library/LaunchAgents"
UID_NUM="$(id -u)"
MOUNT="$(mktemp -d "${TMPDIR:-/tmp}/wenlan-dmg.XXXXXX")"
DL="$(mktemp -d "${TMPDIR:-/tmp}/wenlan-dl.XXXXXX")"

cleanup() {
    trap - EXIT
    hdiutil detach "$MOUNT" -quiet 2>/dev/null || true
    pkill -x wenlan-app 2>/dev/null || true
    sleep 3
    if curl -sf --max-time 2 "$HEALTH" >/dev/null 2>&1; then
        info daemon-after-app-quit "still healthy after wenlan-app quit (launchd-owned com.wenlan.server)"
    else
        info daemon-after-app-quit "unreachable after wenlan-app quit"
    fi
    if [ -x "$MACOS/wenlan" ]; then
        "$MACOS/wenlan" background off >"$GAUNTLET_OUT/logs/teardown-background-off.log" 2>&1 || true
    fi
    launchctl bootout "gui/$UID_NUM/com.wenlan.desktop" 2>/dev/null || true
    launchctl bootout "gui/$UID_NUM/com.wenlan.server" 2>/dev/null || true
    daemon_postmortem "$MACOS/wenlan-server" "$HOME/Library/Application Support/wenlan"
    rm -f "$AGENTS/com.wenlan.desktop.plist" "$AGENTS/com.wenlan.server.plist"
    rm -rf "$APP" "$HOME/Library/Application Support/wenlan" "$MOUNT" "$DL"
    collect "$HOME/Library/Logs/com.wenlan.desktop/wenlan.log"
    # Empty substring: PASS purely on the nonzero exit.
    check_fails no-leftover-service "" -- launchctl print "gui/$UID_NUM/com.wenlan.server"
    check port-7878-closed -- bash -c '! lsof -nP -iTCP:7878 -sTCP:LISTEN'
    check no-leftover-process -- bash -c '! { pgrep -x wenlan-app; pgrep -x wenlan-server; } | grep -q .'
    evaluate
    exit $?
}
trap cleanup EXIT

# ── Part A: the .dmg a user downloads from the Releases page ─────────────────
DMG="Wenlan_${VERSION}_aarch64.dmg"
check dmg-download -- curl -fsSL --retry 3 -o "$DL/$DMG" "https://github.com/wenlan-app/wenlan/releases/download/$TAG/$DMG"
# A browser stamps com.apple.quarantine on everything it downloads and curl
# stamps nothing, and that attribute is the only reason Gatekeeper is consulted
# at all. Set it by hand, in the four-field shape Safari writes, so the
# assessments below run against a quarantined file rather than the quieter path
# curl takes. This marks the file only; no LaunchServices quarantine event is
# recorded, so it stands in for a browser download, it does not reproduce one.
QUARANTINE="0083;$(printf '%x' "$(date +%s)");Safari;$(uuidgen)"
check dmg-quarantine-applied -- xattr -w com.apple.quarantine "$QUARANTINE" "$DL/$DMG"
check dmg-stapled -- xcrun stapler validate "$DL/$DMG"
check_output dmg-gatekeeper "accepted" -- spctl -a -t open --context context:primary-signature -vv "$DL/$DMG"
check dmg-attach -- hdiutil attach -nobrowse -readonly -mountpoint "$MOUNT" "$DL/$DMG"
check dmg-has-app -- test -d "$MOUNT/Wenlan.app"
check_output dmg-bundle-version "$VERSION" -- plutil -extract CFBundleShortVersionString raw "$MOUNT/Wenlan.app/Contents/Info.plist"
check_output dmg-developer-id "Authority=Developer ID Application" -- codesign -dv --verbose=2 "$MOUNT/Wenlan.app"
check dmg-codesign-valid -- codesign --verify --deep --strict "$MOUNT/Wenlan.app"
# "Notarized Developer ID" is the verdict that stops Gatekeeper from blocking
# the app: no "cannot be opened" refusal and no detour through System Settings
# to approve it. macOS still shows the one-time "downloaded from the Internet,
# are you sure you want to open it?" confirmation for any quarantined app,
# notarized or not, and spctl assesses policy rather than replaying that launch.
# A signed-but-unnotarized bundle is rejected here, and an ad-hoc signed one is
# rejected without any source line.
check_output app-gatekeeper "source=Notarized Developer ID" -- spctl -a -t exec -vv "$MOUNT/Wenlan.app"
check dmg-detach -- hdiutil detach "$MOUNT"

# ── Part B: the README one-liner, launching the app ──────────────────────────
ONE_LINER='/bin/bash -c "$(curl -fsSL https://raw.githubusercontent.com/wenlan-app/wenlan/main/scripts/install-macos-app.sh)"'
if [ "$IS_LATEST" != true ]; then
    export WENLAN_APP_RELEASE_JSON_URL="https://api.github.com/repos/wenlan-app/wenlan/releases/tags/$TAG"
    info pinned-mode "WENLAN_APP_RELEASE_JSON_URL=$WENLAN_APP_RELEASE_JSON_URL (unpinned installer reads releases/latest)"
fi
info app-install-command "$ONE_LINER"
GAUNTLET_TIMEOUT=600 check app-install -- bash -c "$ONE_LINER"

check app-installed -- test -d "$APP"
check app-no-quarantine -- bash -c '! xattr -l "$1" | grep -q com.apple.quarantine' _ "$APP"
check_eventually app-process-started 30 -- pgrep -x wenlan-app
wait_health "$HEALTH" 240 || true
assert_version "$HEALTH" "$VERSION"
# The app writes each plist, runs `launchctl load` on it, and deletes the file
# again when that load fails (app/src/lifecycle.rs, install_app_plist). Testing
# for the file races both the write and that rollback, and can go green on a
# broken install by catching the file mid-window. The loaded job is the state
# run-at-login actually depends on and is only reachable after a load that
# stuck, so wait for that; the file tests below then run on a settled install.
# Probing the domain rather than a label keeps the headless fallback honest: a
# label that is merely not loaded yet must not read as "no launchd here".
if launchctl print "gui/$UID_NUM" >"$GAUNTLET_OUT/checks/launchctl-print-domain.log" 2>&1; then
    check_eventually launchctl-server-loaded 30 -- launchctl print "gui/$UID_NUM/com.wenlan.server"
    check_eventually launchctl-desktop-loaded 30 -- launchctl print "gui/$UID_NUM/com.wenlan.desktop"
else
    # Headless runners may have no usable GUI launchd domain; a runner artifact, not a product finding.
    NO_DOMAIN="no usable GUI launchd domain: $(head -c 400 "$GAUNTLET_OUT/checks/launchctl-print-domain.log")"
    info launchctl-server-loaded "$NO_DOMAIN"
    info launchctl-desktop-loaded "$NO_DOMAIN"
fi
check_eventually plist-desktop-exists 30 -- test -f "$AGENTS/com.wenlan.desktop.plist"
check_eventually plist-server-exists 30 -- test -f "$AGENTS/com.wenlan.server.plist"
SERVER_PID="$(pgrep -x wenlan-server | head -1 || true)"
SERVER_CMD="$(ps -o command= -p "${SERVER_PID:-0}" 2>/dev/null || true)"
info daemon-command "pid=${SERVER_PID:-none} cmd=$SERVER_CMD"
check daemon-binary-in-bundle -- bash -c '[[ "$1" == "$2"/wenlan-server* ]]' _ "$SERVER_CMD" "$MACOS"

WENLAN_BIN="$MACOS/wenlan" bash "$HELPERS/cli-roundtrip.sh"
MCP_BIN="$MACOS/wenlan-mcp" MCP_ARGS='[]' EXPECT_TOOL_COUNT=80 MCP_TOOLS=capture,recall,brief \
    python3 "$HELPERS/mcp-roundtrip.py"
check_output doctor "Daemon: running on" -- "$MACOS/wenlan" doctor

# ── Part C: the menu bar panel and the editor, used with real clicks and keys ─
UI="$DL/app-ui"
PAGE_TITLE="Gauntlet heron page"
PAGE_TEXT="The heron stands by the river."
TYPED="Typed in the installed app."
shot() { screencapture -x "$GAUNTLET_OUT/logs/$1.png" 2>/dev/null || true; }
check ui-driver-builds -- swiftc -O -o "$UI" "$HELPERS/app-ui.swift"
check page-created -- bash -c 'curl -fsS --max-time 20 -H "content-type: application/json" -d "{\"title\":\"$2\",\"content\":\"$3\"}" "$1/api/pages" -o "$4"' \
    _ "${HEALTH%/api/health}" "$PAGE_TITLE" "$PAGE_TEXT" "$DL/page.json"
PAGE_ID="$(python3 -c 'import json, sys; page = json.load(open(sys.argv[1])); print(page.get("id") or page["page"]["id"])' "$DL/page.json" 2>/dev/null || true)"
info page-id "${PAGE_ID:-none}"
# A person's first start: the welcome screen covers the app until they pick a way in.
shot ui-1-welcome
check welcome-shows -- "$UI" wait main 60 "Where do you want to start?"
check welcome-start-empty -- "$UI" click main 10 "Start empty"
# On 2026-12-27 one of 32 first starts still showed this screen, usable and with no
# error, after the click (cause unknown). A person would click again, so do that once
# and record it. Never retry over the app's own error (setup.notesFirst.openFailed):
# that is a product failure, and welcome-leaves below must fail on it.
if ! "$UI" gone main 20 "Where do you want to start?" >/dev/null 2>&1; then
    shot ui-1b-after-first-click
    "$UI" dump >"$GAUNTLET_OUT/logs/app-ui-after-first-click.txt" 2>&1 || true
    if "$UI" wait main 1 "Could not open your pages" >/dev/null 2>&1; then
        info welcome-second-click "not sent: the app says it could not open the pages"
    else
        info welcome-second-click "not past the welcome screen 20s after the first click; $("$UI" click main 5 "Start empty" 2>&1 || true)"
    fi
fi
check welcome-leaves -- "$UI" gone main 60 "Where do you want to start?"
shot ui-2-started
check panel-icon-click-sent -- "$UI" icon
check panel-opens -- "$UI" wait panel 20 "New in your brain"
check panel-says-running -- "$UI" wait panel 20 "Running"
shot ui-3-panel
"$UI" dump >"$GAUNTLET_OUT/logs/app-ui-panel.txt" 2>&1 || true
check panel-page-click-sent -- "$UI" click panel 20 "Open $PAGE_TITLE"
check panel-page-opens -- "$UI" wait main 30 "$PAGE_TEXT" "Page editor"
shot ui-4-page
check page-text-click-sent -- "$UI" click main 10 "$PAGE_TEXT" "Page editor"
check page-typing-sent -- "$UI" type "$TYPED"
# The editor saves by itself; the daemon must have the words, not only the screen.
check_eventually page-edit-saved 30 -- bash -c 'curl -fsS --max-time 5 "$1/api/pages/$2" | grep -qF "$3"' \
    _ "${HEALTH%/api/health}" "$PAGE_ID" "$TYPED"
shot ui-5-edited
"$UI" dump >"$GAUNTLET_OUT/logs/app-ui-page.txt" 2>&1 || true

sleep 60
check app-alive-after-60s -- pgrep -x wenlan-app
if screencapture -x "$GAUNTLET_OUT/logs/macos-app.png" 2>/dev/null; then
    info screenshot "logs/macos-app.png"
else
    info screenshot "screencapture failed (no window server session?)"
fi
