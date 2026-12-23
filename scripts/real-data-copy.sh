#!/usr/bin/env bash
# Make a private, throwaway copy of this person's real Wenlan setup for
# everyday-use checks. Reads the real folders; never writes to them.
#
#   scripts/real-data-copy.sh [--dest DIR]
#
# Layout of <dest>/<stamp>/:
#   ai-tools/home/   fake HOME. The daemon treats <stamp> as
#                    WENLAN_DEV_STATE_DIR, whose AI-tool home is
#                    <stamp>/ai-tools/home, so rule and skill delivery lands here.
#   ai-tools/config/ fake config dir for the same delivery code
#   data/            WENLAN_DATA_DIR (library db, rules and skills store, config)
#   data/pages/      the pages folder (copied from ~/.wenlan/pages)
#   copy-summary.txt what was copied, sizes, links handled, what was skipped
#   .sealed          written last; real-data-daemon.sh refuses a copy without it
# real-data-copy-seal.py does the file work and is all that writes .sealed.
#
# The copy holds no links. A link is copied as the file or folder it leads to
# only when that is inside the data folder, ~/.wenlan or one of the AI tool
# folders; any other link is left out. Then the copy is sealed: every source and
# folder path in its settings and database that leads outside it is moved to
# the copy's place for it, or to a folder that does not exist.
#
# Skipped on purpose: model caches; backups, logs, chat histories and sessions;
# the team, shared-space, person key and publisher files, so the copy can never
# act as the person on a real team. Tool logins are never copied (Codex and Muse
# auth.json, the macOS keychain), nor auth.json, credentials or .env files, nor
# .git. A key written inside a settings file, Wenlan's config.json included, is
# copied with that file.
#
# Next: scripts/real-data-daemon.sh <dest>/<stamp>
set -euo pipefail

REAL_HOME="${HOME:?HOME is not set}"
# Outside ~/Repos: AI tool folders inside a Git checkout read as project folders.
DEST_ROOT="${WENLAN_REAL_COPY_ROOT:-$REAL_HOME/wenlan-real-copy}"
while (($#)); do
  case "$1" in
    --dest) DEST_ROOT="$2"; shift 2 ;;
    -h|--help) sed -n '2,31p' "$0"; exit 0 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
done

case "$(uname -s)" in
  Darwin) REAL_DATA="$REAL_HOME/Library/Application Support/wenlan" ;;
  *) REAL_DATA="${XDG_DATA_HOME:-$REAL_HOME/.local/share}/wenlan" ;;
esac
# All the file work: names from the disk never pass through this shell.
FILES="$(dirname "$0")/real-data-copy-seal.py"
COPY="$DEST_ROOT/$(date +%Y%m%d-%H%M%S)"
python3 "$FILES" check "$REAL_DATA" "$COPY"

# A copy takes a few GB: every file is copied byte for byte. A full disk also
# breaks the person's real Wenlan, so refuse rather than fill it.
MIN_FREE_KB=$(( ${WENLAN_REAL_COPY_MIN_FREE_GB:-8} * 1024 * 1024 ))
mkdir -p "$DEST_ROOT"
free_kb="$(df -Pk "$DEST_ROOT" | awk 'NR==2 {print $4}')"
[[ "$free_kb" =~ ^[0-9]+$ ]] || { echo "refusing: could not measure free space at $DEST_ROOT" >&2; exit 1; }
((free_kb >= MIN_FREE_KB)) || { echo "refusing: only $((free_kb / 1024)) MB free at $DEST_ROOT; delete old copies there first (each is a few GB)" >&2; exit 1; }

# Copies everything, leaves no link and no path that leads outside, and seals.
python3 "$FILES" copy "$REAL_DATA" "$COPY"
