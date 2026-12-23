#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""The file work of real-data-copy.sh: refuse a bad destination, copy, filter, seal.

Reads the real folders; never writes to them. No name passes through a shell.
Only seal() writes `.sealed`, and real-data-daemon.sh refuses a copy without it.

  real-data-copy-seal.py check REAL_DATA COPY
  real-data-copy-seal.py copy  REAL_DATA COPY WITH_LOGINS
  real-data-copy-seal.py seal  COPY [PART SOURCE]
      a setup built by hand, where COPY/PART was copied from SOURCE
"""
import fnmatch, json, os, re, shutil, sqlite3, stat, subprocess, sys

HOME = os.environ["HOME"]
# Tool folders in the fake home: a link into the real one is moved to the copy's.
COPIED = [".wenlan", ".claude", ".codex", ".agents", ".config/muse", ".copilot", ".gemini", ".cursor",
          ".config/opencode", ".config/zed", ".codeium/windsurf", ".kiro"]
summary, brought_in, removed, left_out = [], [], [], []

def note(s):
    print(s)
    summary.append(s)

def under(p, root):
    return p == root or p.startswith(root.rstrip(os.sep) + os.sep)

def shorten(p):
    return p.replace(HOME, "~")

def shown(p):
    return os.path.relpath(p, FAKE_HOME if under(p, FAKE_HOME) else COPY)

def disk_path(p):
    """Where the disk really goes from p, or None when it cannot get there."""
    # os.stat first: realpath(strict=True) needs Python 3.10, and the nightly
    # product check can run on macOS's 3.9.
    try:
        os.stat(p)
    except OSError:
        return None
    return os.path.realpath(p)

def check(real_data, copy):
    """Refuses a destination before anything is written."""
    if not os.path.isdir(real_data):
        sys.exit(f"no Wenlan data folder at {real_data}")
    if os.path.lexists(copy):
        sys.exit(f"refusing: {copy} already exists")
    copy = os.path.realpath(copy)
    for root in (real_data, os.path.join(HOME, ".wenlan")):
        if under(copy.casefold(), os.path.realpath(root).casefold()):
            sys.exit("refusing: destination is inside real data")
    # The copy's fake home must not sit inside a Git checkout: Wenlan then treats
    # every AI tool folder in it as part of that project and refuses to write it.
    # Any ancestor with a .git entry counts, even an empty one, as Wenlan reads it.
    dest = folder = os.path.dirname(copy)
    while True:
        if os.path.exists(os.path.join(folder, ".git")):
            sys.exit(f"refusing: {dest} is inside the Git folder {folder}; pick a --dest outside it")
        if os.path.dirname(folder) == folder:
            return
        folder = os.path.dirname(folder)

# --- Copy: every file and link as it is, a link as a link ---------------------

def skipped(name, path, top, patterns):
    """A leading / means the top of the tree only, a trailing / folders only."""
    try:
        mode = os.lstat(path).st_mode
    except FileNotFoundError:
        return True  # gone since it was listed
    if not (stat.S_ISREG(mode) or stat.S_ISDIR(mode) or stat.S_ISLNK(mode)):
        return True  # a socket or pipe has nothing to copy
    for pattern in patterns:
        if pattern.startswith("/") and not top or pattern.endswith("/") and not stat.S_ISDIR(mode):
            continue
        if fnmatch.fnmatchcase(name.casefold(), pattern.strip("/")):
            return True
    return False

def copy_tree(src, dst, exclude=()):
    """One real path into the copy. A missing source is noted, not fatal."""
    if not os.path.lexists(src):
        note(f"skip (absent): {shorten(src)}")
        return
    os.makedirs(os.path.dirname(dst), exist_ok=True)
    if os.path.isdir(src) and not os.path.islink(src):
        shutil.copytree(src, dst, symlinks=True, dirs_exist_ok=True, ignore=lambda folder, names:
                        [n for n in names if skipped(n, os.path.join(folder, n), folder == src, exclude)])
    else:
        shutil.copy2(src, dst, follow_symlinks=False)

def copy_items(folder, names):
    for name in names.split():
        copy_tree(os.path.join(HOME, folder, name), os.path.join(FAKE_HOME, folder, name))

# --- Links: none may lead out of the copy -------------------------------------
# A link to a place the copy holds is moved there. Any other link out (repos,
# installed tools) becomes a real copy of it, or is removed, so a write in the
# copy never reaches the person's files.

def unreadable(error):
    sys.exit(f"cannot read a folder, so the copy is not checked: {error.filename}")

def walk(root):
    # os.walk skips a folder it cannot list unless told what to do.
    return os.walk(root, onerror=unreadable)

def links(root):
    for dirpath, dirnames, filenames in walk(root):
        for name in dirnames + filenames:
            full = os.path.join(dirpath, name)
            if os.path.islink(full) and full != KEYCHAIN:
                yield full

# A link's target brings no .git, and no logins or secrets unless
# --with-tool-logins asked for them. Letter case does not count: macOS disks
# read AUTH.JSON as auth.json.
secret_file = re.compile(r"^auth\.json$|(^|[._-])credentials(\.|$)|\.env(\.|$)")
secret_folders = ("credentials", ".credentials", "keychains")

def held_back(name, folder):
    name = name.casefold()
    if name == ".git":
        return True
    if WITH_LOGINS:
        return False
    return name in secret_folders if folder else bool(secret_file.search(name))

def real_copy(src, dst, above=()):
    """Copy what src leads to into dst, following the links inside it."""
    real = disk_path(src)
    try:
        if real is None:
            raise OSError("missing or looping")
        mode = os.stat(real).st_mode
        folder = stat.S_ISDIR(mode)
        # Every folder above the target counts too: .git/config, credentials/token.
        if (any(held_back(part, True) for part in os.path.dirname(real).split(os.sep))
                or held_back(os.path.basename(dst), folder) or held_back(os.path.basename(real), folder)):
            left_out.append(f"{shown(dst)} -> {shorten(src)}")
        elif folder:
            # A folder that holds the copy, or one being copied, never ends.
            if any(under(p, real) for p in (COPY, *above)):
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
        removed.append(f"{shown(dst)} -> {shorten(src)}")

def replace(full, meant):
    target = os.readlink(full)
    os.remove(full)
    if meant is None:
        removed.append(f"{shown(full)} -> {shorten(target)}")
        return
    real_copy(meant, full)
    if os.path.lexists(full):
        brought_in.append(f"{shown(full)} -> {shorten(target)}")

def bring_inside(origin, place):
    """origin(path in the copy) is where it was copied from; place(real path) is
    where the copy holds it, or None."""
    # What each link meant where it was copied from, all read before any changes.
    # The disk reads it: ".." after a linked folder leaves the link's target.
    meant = {full: disk_path(os.path.join(os.path.dirname(origin(full)), os.readlink(full)))
             for full in links(COPY)}
    moving = {}
    for full in sorted(meant):
        real = meant[full]
        new = None if real is None else real if under(real, COPY) else place(real)
        # A tool folder that is itself a link maps to its own place: copy it in.
        if new and not under(new, full):
            moving[full] = new
        else:
            replace(full, real)
    moved = 0
    for full, new in moving.items():
        if not os.path.lexists(new):
            replace(full, meant[full])  # the copy does not hold it after all
        elif disk_path(full) != os.path.realpath(new):
            os.remove(full); os.symlink(new, full); moved += 1
    for full in list(links(COPY)):
        if disk_path(full) is None:
            removed.append(f"{shown(full)} -> {shorten(os.readlink(full))}")
            os.remove(full)
    return moved

def note_links(moved):
    note(f"links rewritten into the copy: {moved}")
    if KEYCHAIN and os.path.islink(KEYCHAIN):
        note("NOT sealed: links to the real keychain for logins")
        note(f"  Library/Keychains -> {shorten(os.readlink(KEYCHAIN))}")
    note(f"links replaced by a real copy: {len(brought_in)}")
    for line in brought_in:
        note(f"  {line}")
    note(f"removed (missing, unreadable or looping): {len(removed)}")
    for line in removed:
        note(f"  {line}")
    note(f"left out of what was copied in (.git, logins, secrets): {len(left_out)}")
    for line in left_out:
        note(f"  {line}")

def write_new(name, body):
    flags = os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW
    with os.fdopen(os.open(os.path.join(COPY, name), flags, 0o666), "wb") as f:
        f.write(body)

def seal(report=None):
    """Called last, after every copy. The only writer of `.sealed`."""
    escaping = [shown(p) for p in links(COPY) if not under(disk_path(p) or "", COPY)]
    if escaping:
        sys.exit("links still leading outside the copy: " + ", ".join(escaping))
    if report is not None:
        write_new("copy-summary.txt", report.encode("utf-8", "surrogateescape"))
    write_new(".sealed", b"")

# --- The whole copy of a real setup -------------------------------------------

def make(real_data):
    data = os.path.join(COPY, "data")
    os.makedirs(FAKE_HOME, exist_ok=True)
    os.makedirs(os.path.join(COPY, "ai-tools/config"), exist_ok=True)
    os.symlink("ai-tools/home", os.path.join(COPY, "home"))
    note(f"real-data copy {os.path.basename(COPY)}")
    note(f"copy:      {COPY}")
    note(f"fake HOME: {FAKE_HOME}")
    note(f"data dir:  {data}")
    note("")

    # The Wenlan data root. The database is already here (real-data-copy.sh).
    # data/pages is ~/.wenlan/pages where that exists: one step writes it, not two.
    own_pages = os.path.lexists(os.path.join(HOME, ".wenlan/pages"))
    # rulesync-stage-*: short-lived folders a running Wenlan creates and removes; a
    # file vanishing mid-copy would stop the whole copy.
    copy_tree(real_data, data, (
        "memorydb", "memorydb-backups/", "logs/", "outbox/", "team.json", "team.lock",
        "shared-spaces.json", "shared-spaces.lock", "person.key", "presence_secret*", "repo-wiki*",
        "*.bak*", "models/", "fastembed_cache/", "rulesync-stage-*/") + (("/pages",) if own_pages else ()))
    note("skipped from data root: backups, logs, outbox, team/shared-space files, person key, publisher, models, in-progress rule staging")

    copy_tree(os.path.join(HOME, ".wenlan"), os.path.join(FAKE_HOME, ".wenlan"), (
        "/bin/", "/backups/", "/pages/", "/pages-backup-*", "/orphan-quarantine-*", "/logs/",
        "/stash-archive/", "*.log", "*.err", "/.git/", "/db"))
    copy_tree(os.path.join(HOME, ".wenlan/pages"), os.path.join(data, "pages"))
    note("skipped from ~/.wenlan: bin, backups, page backups, quarantine, logs, git history")

    # AI tool rule, skill and settings files.
    copy_items(".claude", "CLAUDE.md settings.json keybindings.json skills agents commands hooks rules output-styles workflows loop-engineering.md statusline.sh")
    copy_items(".codex", "AGENTS.md AGENTS.codex.md RTK.md config.toml hooks.json skills prompts agents rules")
    copy_tree(os.path.join(HOME, ".agents"), os.path.join(FAKE_HOME, ".agents"), (".codegraph", ".git/"))
    copy_tree(os.path.join(HOME, ".config/muse"), os.path.join(FAKE_HOME, ".config/muse"), ("auth.json", "*.lock"))
    copy_items(".copilot", "copilot-instructions.md config.json hooks skills agents")
    copy_items(".gemini", "GEMINI.md settings.json skills commands config")
    copy_items(".cursor", "AGENTS.md rules skills skills-cursor mcp.json hooks.json")
    # The other tools Wenlan delivers to (crates/wenlan-core/src/skill_locations.rs):
    # without their whole folders the copy holds only the files Wenlan wrote there,
    # and each skill there reads as a copy that differs.
    copy_items(".config/opencode", "AGENTS.md opencode.json opencode.jsonc skills")
    copy_items(".config/zed", "AGENTS.md")
    copy_items(".codeium/windsurf", "memories/global_rules.md skills")
    copy_items(".kiro", "steering skills")
    note("skipped from tools: chat history, projects, sessions, logs, caches, plugins, extensions; tool logins only with --with-tool-logins")

    # Claude Code keeps its login in the macOS keychain, which it finds through
    # HOME. A link lets a run in the fake home use it; nothing is copied.
    keychains = os.path.join(HOME, "Library/Keychains")
    if WITH_LOGINS and sys.platform == "darwin" and os.path.isdir(keychains):
        os.makedirs(os.path.join(FAKE_HOME, "Library"), exist_ok=True)
        os.symlink(keychains, KEYCHAIN)
        note("Claude Code login: fake home links to the real keychain folder (read for login)")

    def map_path(p, home=HOME, library=real_data):
        """Real path -> copy path, or None when the copy does not hold it."""
        if under(p, library):
            return data + p[len(library):]
        pages = os.path.join(home, ".wenlan/pages")
        if under(p, pages):
            return os.path.join(data, "pages") + p[len(pages):]
        for c in COPIED:
            # A tool folder that is itself a link is named either way.
            for root in (os.path.join(home, c), os.path.realpath(os.path.join(home, c))):
                if under(p, root):
                    return os.path.join(FAKE_HOME, c) + p[len(root):]
        return None

    def origin(p):
        """The path in the real tree that a path of the copy was copied from."""
        pages, real_pages = os.path.join(data, "pages"), os.path.join(HOME, ".wenlan/pages")
        if under(p, pages) and os.path.lexists(real_pages):
            return real_pages + p[len(pages):]
        for root, source in ((data, real_data), (FAKE_HOME, HOME)):
            if under(p, root):
                return source + p[len(root):]
        return p  # made here: the home link

    home_real, library_real = os.path.realpath(HOME), os.path.realpath(real_data)
    moved_links = bring_inside(origin, lambda p: map_path(p, home_real, library_real))

    note("")
    # Any other file Wenlan already manages for a tool (its rules-sync state names
    # them), so the copy does not read as "removed outside Wenlan".
    state = os.path.join(data, "rulesync/personal.json")
    if os.path.isfile(state):
        roots = (".claude/", ".codex/", ".agents/", ".config/", ".copilot/", ".cursor/", ".gemini/")
        for rel in sorted(set(re.findall(r'"(\.[A-Za-z][\w.-]*/[^"\\]+)"', open(state).read()))):
            src, dst = os.path.join(HOME, rel), os.path.join(FAKE_HOME, rel)
            if rel.startswith(roots) and ".." not in rel.split("/") and not os.path.lexists(dst) \
                    and os.path.isfile(src) and not rel.casefold().endswith("auth.json"):
                os.makedirs(os.path.dirname(dst), exist_ok=True)
                real_copy(src, dst)
                if os.path.isfile(dst):
                    note(f"managed file copied: ~/{rel}")
    if WITH_LOGINS:
        for rel in (".codex/auth.json", ".config/muse/auth.json"):
            src, dst = os.path.join(HOME, rel), os.path.join(FAKE_HOME, rel)
            if os.path.isfile(src):
                os.makedirs(os.path.dirname(dst), exist_ok=True)
                real_copy(src, dst)
                if os.path.isfile(dst):
                    os.chmod(dst, 0o600)
                    note(f"tool login copied (private): ~/{rel}")

    note_links(moved_links)

    # Text configs: rewrite real paths into copied folders.
    pat = re.compile(re.escape(HOME) + r"(/[^\s\"'`,;)\]}]*)?")
    files_changed = []
    text_names = {"config.toml", "settings.json", "hooks.json", "mcp.json", "config.json", "spaces.toml"}
    for dirpath, dirnames, filenames in walk(FAKE_HOME):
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
                files_changed.append(full[len(FAKE_HOME) + 1:])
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
                elif p.startswith(HOME):
                    note(f"  source left pointing outside the copy: {shorten(p)}")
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
    for root in (FAKE_HOME, data):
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
                if real_data in text or os.path.join(HOME, ".wenlan") in text:
                    left.append(full.replace(FAKE_HOME, "<home>").replace(data, "<data>"))
    note(f"config files still naming the real Wenlan folders (not rewritten): {len(left)}")
    for f in left[:15]:
        note(f"  {f}")

    note("")
    note("sizes:")
    for part in ("data/memorydb", "data/pages", "data/rulesync", *(f"ai-tools/home/{t}" for t in (
            ".wenlan", ".claude", ".codex", ".agents", ".config/muse", ".copilot", ".gemini", ".cursor"))):
        path = os.path.join(COPY, part)
        if os.path.exists(path):
            size = subprocess.run(["du", "-sh", path], capture_output=True, text=True).stdout.split()
            note(f"  {size[0] if size else ''}  {part}")
    note("  (memorydb files are APFS clones where possible: they use no extra disk until changed)")
    note("")
    note(f"next: scripts/real-data-daemon.sh {COPY}")

mode, args = sys.argv[1], sys.argv[2:]
if mode == "check":
    check(*args)
    sys.exit()
COPY = os.path.realpath(args[1] if mode == "copy" else args[0])
FAKE_HOME = os.path.join(COPY, "ai-tools/home")
WITH_LOGINS = mode == "copy" and args[2] == "1"
# The one link made on purpose, and only with --with-tool-logins; it stays.
KEYCHAIN = os.path.join(FAKE_HOME, "Library/Keychains") if WITH_LOGINS else None
if mode == "copy":
    make(args[0])
    seal("".join(line + "\n" for line in summary))
    print(COPY)
else:
    part, source = args[1:] or (None, None)
    if part is None:
        note_links(bring_inside(lambda p: p, lambda p: None))
    else:
        to, source = os.path.join(COPY, part), source.rstrip(os.sep)
        real = os.path.realpath(source)
        note_links(bring_inside(lambda p: source + p[len(to):] if under(p, to) else p,
                                lambda p: to + p[len(real):] if under(p, real) else None))
    seal()
