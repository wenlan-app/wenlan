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
    -h|--help) sed -n '2,28p' "$0"; exit 0 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
done

case "$(uname -s)" in
  Darwin) REAL_DATA="$REAL_HOME/Library/Application Support/wenlan" ;;
  *) REAL_DATA="${XDG_DATA_HOME:-$REAL_HOME/.local/share}/wenlan" ;;
esac
[[ -d "$REAL_DATA" ]] || { echo "no Wenlan data folder at $REAL_DATA" >&2; exit 1; }

STAMP="$(date +%Y%m%d-%H%M%S)"
COPY="$DEST_ROOT/$STAMP"
[[ ! -e "$COPY" ]] || { echo "refusing: $COPY already exists" >&2; exit 1; }
case "$COPY/" in
  "$REAL_DATA/"*|"$REAL_HOME/.wenlan/"*) echo "refusing: destination is inside real data" >&2; exit 1 ;;
esac

# The copy's fake home must not sit inside a Git checkout: Wenlan then treats
# every AI tool folder in it as part of that project and refuses to write it.
# Any ancestor with a .git entry counts, even an empty one, as Wenlan reads it.
# Walk the real, absolute path (symlinks and .. resolved) so a relative or
# linked --dest is judged by where the copy will actually land.
DEST_ROOT="$(python3 -c 'import os,sys; print(os.path.realpath(sys.argv[1]))' "$DEST_ROOT")"
dir="$DEST_ROOT"
while :; do
  [[ -e "$dir/.git" ]] && { echo "refusing: $DEST_ROOT is inside the Git folder $dir; pick a --dest outside it" >&2; exit 1; }
  parent="$(dirname "$dir")"
  [[ "$parent" != "$dir" ]] || break
  dir="$parent"
done

# A copy takes a few GB where APFS cannot clone. A full disk also breaks the
# person's real Wenlan, so refuse rather than fill it.
MIN_FREE_KB=$(( ${WENLAN_REAL_COPY_MIN_FREE_GB:-8} * 1024 * 1024 ))
mkdir -p "$DEST_ROOT"
free_kb="$(df -Pk "$DEST_ROOT" | awk 'NR==2 {print $4}')"
[[ "$free_kb" =~ ^[0-9]+$ ]] || { echo "refusing: could not measure free space at $DEST_ROOT" >&2; exit 1; }
((free_kb >= MIN_FREE_KB)) || { echo "refusing: only $((free_kb / 1024)) MB free at $DEST_ROOT; delete old copies there first (each is a few GB)" >&2; exit 1; }

FAKE_HOME="$COPY/ai-tools/home"
DATA="$COPY/data"
mkdir -p "$FAKE_HOME" "$COPY/ai-tools/config" "$DATA"
ln -s ai-tools/home "$COPY/home"
# The summary is held here and written once the copy is sealed.
SUMMARY=""
note() { printf '%s\n' "$*"; SUMMARY+="$*"$'\n'; }

# rsync one real path into the copy. Missing sources are noted, not fatal.
copy_tree() {
  local src="$1" dst="$2"; shift 2
  if [[ ! -e "$src" && ! -L "$src" ]]; then note "skip (absent): ${src/#$REAL_HOME/~}"; return 0; fi
  mkdir -p "$(dirname "$dst")"
  if [[ -d "$src" && ! -L "$src" ]]; then
    rsync -a "$@" "$src/" "$dst/"
  else
    rsync -a "$@" "$src" "$dst"
  fi
}

# APFS clone (no extra disk) when possible, else a plain copy. A link stays a link.
clone() {
  local src="$1" dst="$2"
  [[ -e "$src" ]] || return 0
  mkdir -p "$(dirname "$dst")"
  if [[ -L "$src" ]]; then cp -P "$src" "$dst"
  elif [[ -d "$src" ]]; then cp -c -R -p "$src" "$dst" 2>/dev/null || rsync -a "$src/" "$dst/"
  else cp -c -p "$src" "$dst" 2>/dev/null || cp -p "$src" "$dst"
  fi
}

note "real-data copy $STAMP"
note "copy:      $COPY"
note "fake HOME: $FAKE_HOME"
note "data dir:  $DATA"
note ""

# --- Wenlan data root -------------------------------------------------------
# data/pages is ~/.wenlan/pages where that exists: one step writes it, not two.
own_pages=""
[[ -e "$REAL_HOME/.wenlan/pages" || -L "$REAL_HOME/.wenlan/pages" ]] && own_pages=1
copy_tree "$REAL_DATA" "$DATA" ${own_pages:+--exclude=/pages} \
  --exclude 'memorydb' --exclude 'memorydb-backups/' --exclude 'logs/' \
  --exclude 'outbox/' --exclude 'team.json' --exclude 'team.lock' \
  --exclude 'shared-spaces.json' --exclude 'shared-spaces.lock' \
  --exclude 'person.key' --exclude 'presence_secret*' --exclude 'repo-wiki*' \
  --exclude '*.bak*' --exclude 'models/' --exclude 'fastembed_cache/' \
  --exclude 'rulesync-stage-*/'
# The library database: the live db and its write-ahead log, no backups.
mkdir -p "$DATA/memorydb"
for f in "$REAL_DATA/memorydb"/*; do
  name="$(basename "$f")"
  case "$name" in
    *backup*|pre_migration_*|fastembed_cache) continue ;;
  esac
  clone "$f" "$DATA/memorydb/$name"
done
# The embedding model, cloned so the copy needs no download.
clone "$REAL_DATA/memorydb/fastembed_cache" "$DATA/memorydb/fastembed_cache"
# rulesync-stage-*: short-lived folders a running Wenlan creates and removes; a file
# vanishing mid-copy made rsync fail and the whole copy stop.
note "skipped from data root: backups, logs, outbox, team/shared-space files, person key, publisher, models, in-progress rule staging"

# --- ~/.wenlan --------------------------------------------------------------
copy_tree "$REAL_HOME/.wenlan" "$FAKE_HOME/.wenlan" \
  --exclude '/bin/' --exclude '/backups/' --exclude '/pages/' --exclude '/pages-backup-*' \
  --exclude '/orphan-quarantine-*' --exclude '/logs/' --exclude '/stash-archive/' \
  --exclude '*.log' --exclude '*.err' --exclude '/.git/' --exclude '/db'
copy_tree "$REAL_HOME/.wenlan/pages" "$DATA/pages"
note "skipped from ~/.wenlan: bin, backups, page backups, quarantine, logs, git history"

# --- AI tool rule, skill and settings files ---------------------------------
for item in CLAUDE.md settings.json keybindings.json skills agents commands hooks rules output-styles workflows loop-engineering.md statusline.sh; do
  copy_tree "$REAL_HOME/.claude/$item" "$FAKE_HOME/.claude/$item"
done
for item in AGENTS.md AGENTS.codex.md RTK.md config.toml hooks.json skills prompts agents rules; do
  copy_tree "$REAL_HOME/.codex/$item" "$FAKE_HOME/.codex/$item"
done
copy_tree "$REAL_HOME/.agents" "$FAKE_HOME/.agents" --exclude '.codegraph' --exclude '.git/'
copy_tree "$REAL_HOME/.config/muse" "$FAKE_HOME/.config/muse" --exclude 'auth.json' --exclude '*.lock'
for item in copilot-instructions.md config.json hooks skills agents; do
  copy_tree "$REAL_HOME/.copilot/$item" "$FAKE_HOME/.copilot/$item"
done
for item in GEMINI.md settings.json skills commands config; do
  copy_tree "$REAL_HOME/.gemini/$item" "$FAKE_HOME/.gemini/$item"
done
for item in AGENTS.md rules skills skills-cursor mcp.json hooks.json; do
  copy_tree "$REAL_HOME/.cursor/$item" "$FAKE_HOME/.cursor/$item"
done
# The other tools Wenlan delivers to (crates/wenlan-core/src/skill_locations.rs):
# without their whole folders the copy holds only the files Wenlan wrote there,
# and each skill there reads as a copy that differs.
for item in AGENTS.md opencode.json opencode.jsonc skills; do
  copy_tree "$REAL_HOME/.config/opencode/$item" "$FAKE_HOME/.config/opencode/$item"
done
copy_tree "$REAL_HOME/.config/zed/AGENTS.md" "$FAKE_HOME/.config/zed/AGENTS.md"
for item in memories/global_rules.md skills; do
  copy_tree "$REAL_HOME/.codeium/windsurf/$item" "$FAKE_HOME/.codeium/windsurf/$item"
done
for item in steering skills; do
  copy_tree "$REAL_HOME/.kiro/$item" "$FAKE_HOME/.kiro/$item"
done
note "skipped from tools: chat history, projects, sessions, logs, caches, plugins, extensions; tool logins only with --with-tool-logins"

# Claude Code keeps its login in the macOS keychain, which it finds through
# HOME. A link lets a run in the fake home use it; nothing is copied.
if ((WITH_LOGINS)) && [[ "$(uname)" == Darwin && -d "$REAL_HOME/Library/Keychains" ]]; then
  mkdir -p "$FAKE_HOME/Library"
  ln -s "$REAL_HOME/Library/Keychains" "$FAKE_HOME/Library/Keychains"
  note "Claude Code login: fake home links to the real keychain folder (read for login)"
fi

# --- Seal the copy, then rewrite paths that point into the real home ---------
# A link to a place this copy holds is moved there. Any other link out (repos,
# installed tools) becomes a real copy of it, or is removed, so a write in the
# copy never reaches the person's files.
REPORT="$(mktemp "${TMPDIR:-/tmp}/real-data-copy.XXXXXX")"
trap 'rm -f "$REPORT"' EXIT
python3 - "$REAL_HOME" "$FAKE_HOME" "$DATA" "$REAL_DATA" "$REPORT" "$WITH_LOGINS" <<'PY'
import json, os, re, shutil, sqlite3, stat, sys
real_home, fake_home, data, real_data, report, with_logins = sys.argv[1:]
copied = [".wenlan", ".claude", ".codex", ".agents", ".config/muse", ".copilot", ".gemini", ".cursor",
          ".config/opencode", ".config/zed", ".codeium/windsurf", ".kiro"]
out = open(report, "w")
def note(s):
    print(s); out.write(s + "\n")

def under(p, root):
    return p == root or p.startswith(root.rstrip(os.sep) + os.sep)

def map_path(p, home=real_home, library=real_data):
    """Real path -> copy path, or None when the copy does not hold it."""
    if under(p, library):
        return data + p[len(library):]
    pages = os.path.join(home, ".wenlan/pages")
    if under(p, pages):
        return os.path.join(data, "pages") + p[len(pages):]
    for c in copied:
        # A tool folder that is itself a link is named either way.
        for root in (os.path.join(home, c), os.path.realpath(os.path.join(home, c))):
            if under(p, root):
                return os.path.join(fake_home, c) + p[len(root):]
    return None

def origin(p):
    """The path in the real tree that a path of the copy was copied from."""
    pages, real_pages = os.path.join(data, "pages"), os.path.join(real_home, ".wenlan/pages")
    if under(p, pages) and os.path.lexists(real_pages):
        return real_pages + p[len(pages):]
    if under(p, data):
        return real_data + p[len(data):]
    return real_home + p[len(fake_home):]

def unreadable(error):
    sys.exit(f"cannot read a folder, so the copy is not checked: {error.filename}")

def walk(root):
    # os.walk skips a folder it cannot list unless told what to do.
    return os.walk(root, onerror=unreadable)

# The one link made on purpose, and only with --with-tool-logins; it stays.
keychain = os.path.join(fake_home, "Library/Keychains") if with_logins == "1" else None

copy = os.path.dirname(data)
copy_real = os.path.realpath(copy)

def links(root):
    for dirpath, dirnames, filenames in walk(root):
        for name in dirnames + filenames:
            full = os.path.join(dirpath, name)
            if os.path.islink(full) and full != keychain:
                yield full

def shown(p):
    return os.path.relpath(p, fake_home if under(p, fake_home) else copy)

brought_in, removed, left_out = [], [], []
# A link's target brings no .git, and no logins or secrets unless
# --with-tool-logins asked for them.
secret_file = re.compile(r"^auth\.json$|(^|[._-])credentials(\.|$)|\.env(\.|$)")
secret_folders = ("credentials", ".credentials", "Keychains")

def held_back(name, folder):
    if name == ".git":
        return True
    if with_logins == "1":
        return False
    return name in secret_folders if folder else bool(secret_file.search(name))

def real_copy(src, dst, above=()):
    """Copy what src leads to into dst, following the links inside it."""
    real = os.path.realpath(src)
    try:
        mode = os.stat(real).st_mode
        folder = stat.S_ISDIR(mode)
        # Every folder above the target counts too: .git/config, credentials/token.
        if (any(held_back(part, True) for part in os.path.dirname(real).split(os.sep))
                or held_back(os.path.basename(dst), folder) or held_back(os.path.basename(real), folder)):
            left_out.append(f"{shown(dst)} -> {src.replace(real_home, '~')}")
        elif folder:
            # A folder that holds the copy, or one being copied, never ends.
            if any(under(p, real) for p in (copy_real, *above)):
                raise OSError("loops")
            names = os.listdir(real)
            os.mkdir(dst)
            for name in names:
                real_copy(os.path.join(real, name), os.path.join(dst, name), (*above, real))
        elif stat.S_ISREG(mode):
            shutil.copy2(real, dst)
        else:
            raise OSError("not a file or folder")
    except OSError:
        if os.path.isfile(dst):
            os.remove(dst)  # half written
        removed.append(f"{shown(dst)} -> {src.replace(real_home, '~')}")

def replace(full, meant):
    target = os.readlink(full)
    os.remove(full)
    real_copy(meant, full)
    if os.path.lexists(full):
        brought_in.append(f"{shown(full)} -> {target.replace(real_home, '~')}")

# What each link meant where it was copied from, all read before any changes.
# realpath, not normpath: ".." after a linked folder leaves the link's target.
meant = {full: os.path.realpath(os.path.join(os.path.dirname(origin(full)), os.readlink(full)))
         for root in (fake_home, data) for full in links(root)}
home_real, library_real = os.path.realpath(real_home), os.path.realpath(real_data)
moving = {}
for full in sorted(meant):
    new = map_path(meant[full], home_real, library_real)
    # A tool folder that is itself a link maps to its own place: copy it in.
    if new and not under(new, full) and os.path.exists(meant[full]):
        moving[full] = new
    else:
        replace(full, meant[full])
links_moved = 0
for full, new in moving.items():
    if not os.path.lexists(new):
        replace(full, meant[full])  # the copy does not hold it after all
    elif os.path.realpath(full) != os.path.realpath(new):
        os.remove(full); os.symlink(new, full); links_moved += 1
for full in list(links(copy)):
    if not os.path.exists(full):
        removed.append(f"{shown(full)} -> {os.readlink(full).replace(real_home, '~')}")
        os.remove(full)

note("")
# Any other file Wenlan already manages for a tool (its rules-sync state names
# them), so the copy does not read as "removed outside Wenlan".
state = os.path.join(data, "rulesync/personal.json")
if os.path.isfile(state):
    roots = (".claude/", ".codex/", ".agents/", ".config/", ".copilot/", ".cursor/", ".gemini/")
    for rel in sorted(set(re.findall(r'"(\.[A-Za-z][\w.-]*/[^"\\]+)"', open(state).read()))):
        src, dst = os.path.join(real_home, rel), os.path.join(fake_home, rel)
        if rel.startswith(roots) and ".." not in rel.split("/") and not os.path.lexists(dst) \
                and os.path.isfile(src) and not rel.endswith("auth.json"):
            os.makedirs(os.path.dirname(dst), exist_ok=True)
            real_copy(src, dst)
            if os.path.isfile(dst):
                note(f"managed file copied: ~/{rel}")
if with_logins == "1":
    for rel in (".codex/auth.json", ".config/muse/auth.json"):
        src, dst = os.path.join(real_home, rel), os.path.join(fake_home, rel)
        if os.path.isfile(src):
            os.makedirs(os.path.dirname(dst), exist_ok=True)
            real_copy(src, dst)
            if os.path.isfile(dst):
                os.chmod(dst, 0o600)
                note(f"tool login copied (private): ~/{rel}")

note(f"links rewritten into the copy: {links_moved}")
if keychain and os.path.islink(keychain):
    note("NOT sealed: links to the real keychain for logins")
    note(f"  Library/Keychains -> {os.readlink(keychain).replace(real_home, '~')}")
note(f"links replaced by a real copy: {len(brought_in)}")
for line in brought_in:
    note(f"  {line}")
note(f"removed (missing, unreadable or looping): {len(removed)}")
for line in removed:
    note(f"  {line}")
note(f"left out of what was copied in (.git, logins, secrets): {len(left_out)}")
for line in left_out:
    note(f"  {line}")
escaping = [shown(p) for p in links(copy) if not under(os.path.realpath(p), copy_real)]
if escaping:
    sys.exit("links still leading outside the copy: " + ", ".join(escaping))

# Text configs: rewrite real paths into copied folders.
pat = re.compile(re.escape(real_home) + r"(/[^\s\"'`,;)\]}]*)?")
files_changed = []
text_names = {"config.toml", "settings.json", "hooks.json", "mcp.json", "config.json", "spaces.toml"}
for dirpath, dirnames, filenames in walk(fake_home):
    for name in filenames:
        if name not in text_names:
            continue
        full = os.path.join(dirpath, name)
        if os.path.islink(full):
            continue
        try:
            text = open(full, encoding="utf-8").read()
        except (UnicodeDecodeError, OSError):
            continue
        def sub(m):
            new = map_path(m.group(0))
            return new if new else m.group(0)
        new_text = pat.sub(sub, text)
        if new_text != text:
            open(full, "w", encoding="utf-8").write(new_text)
            files_changed.append(full[len(fake_home) + 1:])
note(f"tool config files with paths rewritten: {len(files_changed)}")
for f in files_changed:
    note(f"  {f}")

# Wenlan config: pages folder and data paths into the copy.
cfg_path = os.path.join(data, "config.json")
if os.path.exists(cfg_path):
    cfg = json.load(open(cfg_path))
    cfg["knowledge_path"] = os.path.join(data, "pages")
    cfg.pop("pending_knowledge_path", None)
    moved = 0
    moved_sources = []
    for src in cfg.get("sources", []) or []:
        p = src.get("path")
        if isinstance(p, str) and os.path.isabs(p):
            new = map_path(p)
            if new:
                moved_sources.append((src.get("id"), p, new))
                src["path"] = new; moved += 1
            elif p.startswith(real_home):
                note(f"  source left pointing outside the copy: {p.replace(real_home, '~')}")
    for key in ("watch_paths",):
        cfg[key] = [map_path(p) or p for p in cfg.get(key, []) or []]
    json.dump(cfg, open(cfg_path, "w"), indent=2)
    os.chmod(cfg_path, 0o600)
    note(f"wenlan config: pages folder -> {cfg['knowledge_path']}; sources moved: {moved}")
    # An indexed row names its file as `<source id>::<path>`. Follow the moved
    # path, or the copy cannot tell a source's files from other rows. This opens
    # only the copy's own database file, never the real one.
    db_file = os.path.join(data, "memorydb", "origin_memory.db")
    if moved_sources and not os.path.exists(db_file):
        note("  indexed file ids NOT rewritten: the copy has no database file")
    if moved_sources and os.path.exists(db_file):
        if os.path.realpath(db_file) == os.path.realpath(os.path.join(real_data, "memorydb", "origin_memory.db")):
            note("  indexed file ids NOT rewritten: the copy shares its database file with the real one")
        else:
            rows = 0
            try:
                con = sqlite3.connect(db_file)
                for sid, old, new in moved_sources:
                    if not sid:
                        continue
                    old_key, new_key = f"{sid}::{old}", f"{sid}::{new}"
                    cur = con.execute(
                        "UPDATE memories SET source_id = ? || substr(source_id, ?) "
                        "WHERE substr(source_id, 1, ?) = ? AND (length(source_id) = ? OR substr(source_id, ?, 1) IN ('/', ':'))",
                        (new_key, len(old_key) + 1, len(old_key), old_key, len(old_key), len(old_key) + 1))
                    rows += cur.rowcount
                con.commit(); con.close()
                note(f"indexed file ids rewritten to the copy's paths: {rows}")
                if rows == 0:
                    note("  indexed file ids NOT rewritten: no row named a moved source's path")
            except sqlite3.Error as e:
                # The memories table can carry a vector index (libsql_vector_idx)
                # that stock sqlite3 may refuse to update through. Say so: the
                # copy's indexed files would not match its folders.
                try:
                    con.rollback(); con.close()
                except Exception:
                    pass
                note(f"  indexed file ids NOT rewritten (database refused the update, nothing changed): {e}")

# Anything left that still names the real Wenlan data or pages.
left = []
for root in (fake_home, data):
    for dirpath, dirnames, filenames in walk(root):
        dirnames[:] = [d for d in dirnames if d not in ("memorydb", "pages", "files-mirror", "repairs", "skills-blobs", "personal-blobs")]
        for name in filenames:
            if not name.endswith((".json", ".toml", ".yaml", ".yml")) or "/specs" in dirpath:
                continue
            full = os.path.join(dirpath, name)
            if os.path.islink(full):
                continue
            try:
                text = open(full, encoding="utf-8").read()
            except (UnicodeDecodeError, OSError):
                continue
            if real_data in text or os.path.join(real_home, ".wenlan") in text:
                left.append(full.replace(fake_home, "<home>").replace(data, "<data>"))
note(f"config files still naming the real Wenlan folders (not rewritten): {len(left)}")
for f in left[:15]:
    note(f"  {f}")
PY

# --- Summary ------------------------------------------------------------------
SUMMARY+="$(cat "$REPORT")"$'\n'
note ""
note "sizes:"
for p in "$DATA/memorydb" "$DATA/pages" "$DATA/rulesync" "$FAKE_HOME/.wenlan" \
         "$FAKE_HOME/.claude" "$FAKE_HOME/.codex" "$FAKE_HOME/.agents" "$FAKE_HOME/.config/muse" \
         "$FAKE_HOME/.copilot" "$FAKE_HOME/.gemini" "$FAKE_HOME/.cursor"; do
  [[ -e "$p" ]] && note "  $(du -sh "$p" 2>/dev/null | awk '{print $1}')  ${p#$COPY/}"
done
note "  (memorydb files are APFS clones where possible: they use no extra disk until changed)"
note ""
note "next: scripts/real-data-daemon.sh $COPY"
# Only now, with no link leading out, the summary and the mark of a finished copy.
printf '%s' "$SUMMARY" | python3 -c '
import os, stat, sys
copy = sys.argv[1]
if not stat.S_ISDIR(os.lstat(copy).st_mode):
    sys.exit("the copy folder is not a real folder: " + copy)
for name, body in (("copy-summary.txt", sys.stdin.buffer.read()), (".sealed", b"")):
    flags = os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW
    with os.fdopen(os.open(os.path.join(copy, name), flags, 0o666), "wb") as f:
        f.write(body)
' "$COPY"
echo "$COPY"
