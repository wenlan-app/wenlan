#!/usr/bin/env bash
# Make a private, throwaway copy of this person's real Wenlan setup for
# everyday-use checks. Reads the real folders; never writes to them.
#
#   scripts/real-data-copy.sh [--dest DIR] [--with-tool-logins]
#
# Layout of <dest>/<stamp>/:
#   ai-tools/home/   fake HOME (also linked as home/). The daemon treats
#                    <stamp> as WENLAN_DEV_STATE_DIR, whose AI-tool home is
#                    <stamp>/ai-tools/home, so rule and skill delivery lands here.
#   ai-tools/config/ fake config dir for the same delivery code
#   data/            WENLAN_DATA_DIR (library db, rules and skills store, config)
#   data/pages/      the pages folder (copied from ~/.wenlan/pages)
#   copy-summary.txt what was copied, sizes, links handled, what was skipped
#   .sealed          written last; real-data-daemon.sh refuses a copy without it
# real-data-copy-seal.py does the file work and is all that writes .sealed.
#
# First every file and link is copied as it is, a link as a link. Then the copy
# is sealed: each link that leads out of it becomes a real copy, or goes.
#
# Skipped on purpose: model caches are cloned, not copied, where APFS allows
# it; backups, logs, chat histories and sessions are left out; the team,
# shared-space, person key and publisher files are left out so the copy can
# never act as the person on a real team. Tool logins (Codex auth.json, Muse
# auth.json, and a link to the macOS keychain for Claude Code) come only with
# --with-tool-logins. Nor, without it, do auth.json, credentials or .env files
# come in with a link's target; .git never does.
#
# Next: scripts/real-data-daemon.sh <dest>/<stamp>
set -euo pipefail

REAL_HOME="${HOME:?HOME is not set}"
# Outside ~/Repos: AI tool folders inside a Git checkout read as project folders.
DEST_ROOT="${WENLAN_REAL_COPY_ROOT:-$REAL_HOME/wenlan-real-copy}"
WITH_LOGINS=0
while (($#)); do
  case "$1" in
    --dest) DEST_ROOT="$2"; shift 2 ;;
    --with-tool-logins) WITH_LOGINS=1; shift ;;
    -h|--help) sed -n '2,29p' "$0"; exit 0 ;;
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

# A copy takes a few GB where APFS cannot clone. A full disk also breaks the
# person's real Wenlan, so refuse rather than fill it.
MIN_FREE_KB=$(( ${WENLAN_REAL_COPY_MIN_FREE_GB:-8} * 1024 * 1024 ))
mkdir -p "$DEST_ROOT"
free_kb="$(df -Pk "$DEST_ROOT" | awk 'NR==2 {print $4}')"
[[ "$free_kb" =~ ^[0-9]+$ ]] || { echo "refusing: could not measure free space at $DEST_ROOT" >&2; exit 1; }
((free_kb >= MIN_FREE_KB)) || { echo "refusing: only $((free_kb / 1024)) MB free at $DEST_ROOT; delete old copies there first (each is a few GB)" >&2; exit 1; }

# The library database, by name so no backup comes along: the live db and its
# write-ahead log, and the embedding model, so the copy needs no download.
# APFS clones (no extra disk) when possible, else plain copies; a link stays a link.
mkdir -p "$COPY/data/memorydb"
for name in origin_memory.db origin_memory.db-wal origin_memory.db-shm origin_memory.db-journal fastembed_cache; do
  src="$REAL_DATA/memorydb/$name" dst="$COPY/data/memorydb/$name"
  [[ -e "$src" ]] || continue
  if [[ -L "$src" ]]; then cp -P "$src" "$dst"
  elif [[ -d "$src" ]]; then cp -c -R -p "$src" "$dst" 2>/dev/null || rsync -a "$src/" "$dst/"
  else cp -c -p "$src" "$dst" 2>/dev/null || cp -p "$src" "$dst"
  fi
done

# Copies everything else, makes sure no link leads out, and seals the copy.
python3 "$FILES" copy "$REAL_DATA" "$COPY" "$WITH_LOGINS"
