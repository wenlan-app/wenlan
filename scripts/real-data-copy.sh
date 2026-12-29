#!/usr/bin/env bash
# Make a private, throwaway copy of this person's real Wenlan setup for
# everyday-use checks. Reads the real folders; never writes to them.
#
#   scripts/real-data-copy.sh [--dest DIR] [--data DIR]
#
# --data reads the library from that data folder (a backup, say) instead of the one in
# use; the AI tools' rules and skills are still today's.
#
# Layout of <dest>/<stamp>/:
#   ai-tools/home/   fake HOME, with the AI tools' rules and skills. The daemon
#                    treats <stamp> as WENLAN_DEV_STATE_DIR, whose AI-tool home
#                    is <stamp>/ai-tools/home, so rule and skill delivery lands here.
#   ai-tools/config/ fake config dir for the same delivery code
#   data/            WENLAN_DATA_DIR: the database, the rules sync and a new config.json
#   data/pages/      the pages folder config.json names, else ~/.wenlan/pages
#   copy-summary.txt what was copied, what was switched off, sizes
#   .sealed          written last; real-data-daemon.sh refuses a copy without it
# real-data-copy-seal.py does the file work and is all that writes .sealed.
#
# Only these are copied: the database files; the pages (Markdown, images, video
# and Wenlan's own .wenlan/*.json); the files of the one embedding model the
# daemon uses; from config.json the settings setup_completed, ui_language and
# space_folders; the AI tools' rule and skill files and Codex's agent files; the
# rules sync's switch and records, without its project checkouts. Settings, logins, .env
# files, keys, keychains, sources, watched folders, backups and logs all stay
# behind, so what they feed is empty in a copy. The copy holds no links: a linked
# file is copied when it is among these, else left out and listed. A --dest that
# is, holds or is inside a folder read here, or one the real settings name (pages,
# vaults, sources, shared Spaces), is refused.
#
# Then what would reach outside the copy is switched off in its database: queued
# document jobs, code citations, session transcripts, AI memory import records,
# skill file suggestions and stored file addresses. Other stored paths stay as text.
#
# Next: scripts/real-data-daemon.sh <dest>/<stamp>
set -euo pipefail
umask 077 # the copy is for this user only

REAL_HOME="${HOME:?HOME is not set}"
# Outside ~/Repos: AI tool folders inside a Git checkout read as project folders.
DEST_ROOT="${WENLAN_REAL_COPY_ROOT:-$REAL_HOME/wenlan-real-copy}"
DATA=""
while (($#)); do
  case "$1" in
    --dest) DEST_ROOT="$2"; shift 2 ;;
    --data) DATA="$2"; shift 2 ;;
    -h|--help) sed -n '2,36p' "$0"; exit 0 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
done

case "$(uname -s)" in
  Darwin) REAL_DATA="$REAL_HOME/Library/Application Support/wenlan" ;;
  *) REAL_DATA="${XDG_DATA_HOME:-$REAL_HOME/.local/share}/wenlan" ;;
esac
[[ -z $DATA ]] || REAL_DATA="$DATA"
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

# Copies the named parts, switches off what reaches outside, and seals. exec, so
# a TERM to this script reaches the copier, which removes its half-made folder.
exec python3 "$FILES" copy "$REAL_DATA" "$COPY"
