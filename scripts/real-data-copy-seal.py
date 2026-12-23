#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""The file work of real-data-copy.sh: refuse a bad destination, copy, seal.

Reads the real folders; never writes to them. No name passes through a shell.
The copy holds no links: every file in it is one this run made, so a write in
the copy stays there. Only seal() writes `.sealed`, and real-data-daemon.sh
refuses a copy without it.

  real-data-copy-seal.py check REAL_DATA COPY
  real-data-copy-seal.py copy  REAL_DATA COPY
  real-data-copy-seal.py add   COPY PART SOURCE   copy SOURCE to COPY/PART
  real-data-copy-seal.py seal  COPY               a setup built by hand
"""
import contextlib, fnmatch, json, os, re, shutil, sqlite3, stat, subprocess, sys, unicodedata

HOME = os.environ["HOME"]
# Tool folders in the fake home: a stored path into the real one is moved to the copy's.
COPIED = [".wenlan", ".claude", ".codex", ".agents", ".config/muse", ".copilot", ".gemini", ".cursor",
          ".config/opencode", ".config/zed", ".codeium/windsurf", ".kiro"]
DB_FILES = ("origin_memory.db", "origin_memory.db-wal", "origin_memory.db-shm", "origin_memory.db-journal")
# The database columns that hold paths the daemon reads from disk.
DB_PATHS = [("document_enrichment_queue", "file_path"), ("import_state", "source_path"),
            ("source_sync_state", "file_path"), ("page_code_basis", "repo_root"),
            ("agent_sessions", "cwd"), ("agent_sessions", "repo_root"), ("agent_sessions", "transcript_path"),
            ("profiles", "avatar_path"), ("app_metadata", "value")]
# Logins and secrets are never copied, and neither is .git. A longer .md name that
# ends in "credentials" is a note about them (a page, a skill's text), so it stays.
SECRET_FILE = re.compile(r"^auth\.json$|^\.?credentials(\.|$)|[._-]credentials(\.(?!md$)|$)|\.env(\.|$)")
SECRET_FOLDERS = ("credentials", ".credentials", "keychains")
summary, followed, dropped, left_out = [], [], [], []
# The source folders and files by real path, each with the names left out of it.
roots = {}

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

# --- Copy: one walk, which follows a link only inside the source folders ------

def secret(name, folder):
    # Letter case does not count: macOS disks read AUTH.JSON as auth.json.
    name = name.casefold()
    if folder:
        return name == ".git" or name in SECRET_FOLDERS
    return name == ".git" or bool(SECRET_FILE.search(name))

def excluded(name, folder, top, patterns):
    """A leading / means the top of a source folder only, a trailing / folders only."""
    return any((top or not p.startswith("/")) and (folder or not p.endswith("/"))
               and fnmatch.fnmatchcase(name.casefold(), p.strip("/")) for p in patterns)

def root_of(real):
    return max((r for r in roots if under(real, r)), key=len, default=None)

def allowed(real, folder):
    """Whether a source folder holds real, with no left-out name on the way down."""
    root = root_of(real)
    if root is None:
        return False
    parts = [part for part in real[len(root):].split(os.sep) if part]
    for i, part in enumerate(parts):
        is_folder = folder or i + 1 < len(parts)
        if secret(part, is_folder) or excluded(part, is_folder, i == 0, roots[root]):
            return False
    return True

def new_file(path):
    """Opens a file that must not exist yet, so nothing is written through a link."""
    flags = os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW
    return os.fdopen(os.open(path, flags, 0o666), "wb")

def no_collision(names, folder):
    seen = {}
    for name in names:
        other = seen.setdefault(unicodedata.normalize("NFD", name).casefold(), name)
        if other != name:
            sys.exit(f"refusing: {shorten(folder)} holds both {other!r} and {name!r}, "
                     "which the copy's disk may take as one name")

def copy(src, dst, above=()):
    """Copies what src leads to into dst, which must not exist. No link is made."""
    link = os.path.islink(src)
    real = disk_path(src)
    try:
        mode = os.stat(real).st_mode if real else 0
        folder = stat.S_ISDIR(mode)
        if not (folder or stat.S_ISREG(mode)) or not allowed(real, folder) \
                or folder and any(under(p, real) for p in (COPY, *above)):  # it never ends
            if link or folder or stat.S_ISREG(mode):  # not a socket, pipe or gone file
                dropped.append(f"{shown(dst)} -> {shorten(os.readlink(src) if link else real)}")
            return
        if folder:
            names = os.listdir(real)
            no_collision(names, real)
            os.mkdir(dst)
            root = root_of(real)
            for name in names:
                child = os.path.join(real, name)
                child_folder = os.path.isdir(child)
                if secret(name, child_folder):
                    left_out.append(shown(os.path.join(dst, name)))
                elif not excluded(name, child_folder, real == root, roots[root]):
                    copy(child, os.path.join(dst, name), (*above, real))
        else:
            with open(real, "rb") as source, new_file(dst) as out:
                shutil.copyfileobj(source, out)
        shutil.copystat(real, dst)
    except FileNotFoundError:
        return  # gone since it was listed
    if link:
        followed.append(f"{shown(dst)} -> {shorten(os.readlink(src))}")

def note_copied():
    for title, lines in (("links copied as what they lead to", followed),
                         ("links left out (they lead outside the source folders, or nowhere)", dropped),
                         ("left out (.git, logins, secrets)", left_out)):
        note(f"{title}: {len(lines)}")
        for line in lines:
            note(f"  {line}")

def remove(folder):
    """Takes away a copy this run made and could not finish."""
    for dirpath, _, _ in os.walk(folder):
        os.chmod(dirpath, 0o700)  # a copy keeps read-only folders
    shutil.rmtree(folder)

# --- Seal: no link, and no stored path that leads outside ---------------------

def unreadable(error):
    sys.exit(f"cannot read a folder, so the copy is not checked: {error.filename}")

def walk(root):
    # os.walk skips a folder it cannot list unless told what to do.
    return os.walk(root, onerror=unreadable)

def no_links():
    found = [shown(os.path.join(dirpath, name)) for dirpath, dirnames, filenames in walk(COPY)
             for name in dirnames + filenames if os.path.islink(os.path.join(dirpath, name))]
    if found:
        sys.exit("refusing: the copy holds links: " + ", ".join(found))

def rewrite(path, text, mode=None):
    """Puts a new file in the place of one in the copy."""
    mode = mode or stat.S_IMODE(os.stat(path).st_mode)
    folder = os.path.dirname(path)
    was = stat.S_IMODE(os.stat(folder).st_mode)
    os.chmod(folder, was | 0o200)  # a copy keeps read-only folders
    os.remove(path)
    with new_file(path) as f:
        f.write(text.encode("utf-8", "surrogateescape"))
    os.chmod(path, mode)
    os.chmod(folder, was)

def fence(place):
    """Keeps the daemon inside the copy: a stored path that leads outside it moves
    to where the copy holds it (place), or else to a folder that does not exist."""
    no_links()  # so that no write below can leave the copy
    data = os.path.join(COPY, "data")
    nowhere = os.path.join(COPY, "outside")

    def inside(p):
        return os.path.isabs(p) and under(os.path.normpath(p), COPY)

    def kept(p):
        if not p or inside(p):
            return p
        new = place(os.path.normpath(p)) if os.path.isabs(p) else None
        return new or nowhere + os.path.normpath(os.sep + p.lstrip(os.sep))

    def kept_value(v):
        if not isinstance(v, str):
            return v
        if "\t" in v:  # an imported memory's key: tool, project folder, hash
            parts = v.split("\t")
            if len(parts) == 3 and os.path.isabs(parts[1]):
                parts[1] = kept(parts[1])
            return "\t".join(parts)
        return kept(v) if os.path.isabs(v) else v

    # Wenlan config: the pages folder, sources, watched folders and vaults.
    moved_sources = []
    cfg_path = os.path.join(data, "config.json")
    if os.path.exists(cfg_path):
        with open(cfg_path) as f:
            cfg = json.load(f)
        cfg["knowledge_path"] = os.path.join(data, "pages")
        cfg.pop("pending_knowledge_path", None)
        moved = 0
        for src in (cfg.get("sources") or []) + (cfg.get("linked_vaults") or []):
            p = src.get("path")
            if not isinstance(p, str) or kept(p) == p:
                continue
            src["path"] = kept(p)
            moved_sources.append((src.get("id"), p, src["path"]))
            if under(src["path"], nowhere):
                note(f"  source outside the copy, disabled: {shorten(p)}")
            else:
                moved += 1
        cfg["watch_paths"] = [kept(p) for p in cfg.get("watch_paths") or []]
        rewrite(cfg_path, json.dumps(cfg, indent=2), 0o600)
        note(f"wenlan config: pages folder -> {cfg['knowledge_path']}; sources moved: {moved}")

    # Project copies of rules: the daemon reads and writes these repositories.
    removed = 0
    checkouts = os.path.join(data, "checkouts")
    if os.path.isdir(checkouts):
        for name in os.listdir(checkouts):
            path = os.path.join(checkouts, name)
            if not name.endswith(".json"):
                continue
            try:
                with open(path) as f:
                    repo = json.load(f)["checkout"]["repo"]
            except (ValueError, KeyError, TypeError):
                repo = ""
            if not inside(repo):
                os.remove(path)
                removed += 1
    for name in ("project-checkouts.json", "project-checkout-blocks.json"):
        path = os.path.join(data, "rulesync", name)
        if not os.path.isfile(path):
            continue
        with open(path) as f:
            value = json.load(f)
        here = {p: v for p, v in value.items() if inside(p)} if isinstance(value, dict) \
            else [p for p in value if inside(p)]
        if here != value:
            removed += len(value) - len(here)
            rewrite(path, json.dumps(here))
    note(f"project checkouts outside the copy, removed: {removed}")

    # Folders tied to a Space. "~" is the fake home.
    spaces = os.path.join(FAKE_HOME, ".wenlan/spaces.toml")
    if os.path.isfile(spaces):
        def folder(m):
            p = m.group(2)
            at = FAKE_HOME + p[1:] if p.startswith("~") else p
            return m.group(0) if inside(at) else m.group(1) + kept(p) + m.group(1)
        with open(spaces, encoding="utf-8") as f:
            text = f.read()
        new_text = re.sub(r"""(["'])([/~](?:(?!\1)[^\n])*)\1""", folder, text)
        if new_text != text:
            rewrite(spaces, new_text)

    # The database. This opens only the copy's own file, never the real one.
    db_file = os.path.join(data, "memorydb", "origin_memory.db")
    if not os.path.isfile(db_file):
        if moved_sources:
            note("  indexed file ids NOT rewritten: the copy has no database file")
        return
    con = sqlite3.connect(db_file)
    try:
        con.create_function("kept", 1, kept_value)
        tables = {row[0] for row in con.execute("SELECT name FROM sqlite_master WHERE type = 'table'")}
        cleared = 0
        for table, column in DB_PATHS:
            if table in tables:
                cleared += con.execute(f"UPDATE {table} SET {column} = kept({column}) "
                                       f"WHERE kept({column}) IS NOT {column}").rowcount
        con.commit()
        note(f"stored paths moved inside the copy: {cleared}")
    except sqlite3.Error as e:
        # A path left as it was would send the daemon to the real folder, so no seal.
        sys.exit(f"refusing: the copy's database could not be updated: {e}")
    # An indexed row names its file as `<source id>::<path>`. Follow the moved
    # path, or the copy cannot tell a source's files from other rows.
    if moved_sources:
        rows = 0
        try:
            for sid, old, new in moved_sources:
                if not sid:
                    continue
                old_key, new_key = f"{sid}::{old}", f"{sid}::{new}"
                rows += con.execute(
                    "UPDATE memories SET source_id = ? || substr(source_id, ?) "
                    "WHERE substr(source_id, 1, ?) = ? AND (length(source_id) = ? OR substr(source_id, ?, 1) IN ('/', ':'))",
                    (new_key, len(old_key) + 1, len(old_key), old_key, len(old_key), len(old_key) + 1)).rowcount
            con.commit()
            note(f"indexed file ids rewritten to the copy's paths: {rows}")
            if rows == 0:
                note("  indexed file ids NOT rewritten: no row named a moved source's path")
        except sqlite3.Error as e:
            # The memories table can carry a vector index (libsql_vector_idx)
            # that stock sqlite3 may refuse to update through. Say so: the
            # copy's indexed files would not match its folders.
            con.rollback()
            note(f"  indexed file ids NOT rewritten (database refused the update, nothing changed): {e}")
    con.close()

def seal(report=None):
    """Called last, after every copy and fence(). The only writer of `.sealed`."""
    no_links()
    if report is not None:
        with new_file(os.path.join(COPY, "copy-summary.txt")) as f:
            f.write(report.encode("utf-8", "surrogateescape"))
    new_file(os.path.join(COPY, ".sealed")).close()

# --- The whole copy of a real setup -------------------------------------------

def make(real_data):
    data = os.path.join(COPY, "data")
    os.makedirs(FAKE_HOME)
    os.makedirs(os.path.join(COPY, "ai-tools/config"))
    note(f"real-data copy {os.path.basename(COPY)}")
    note(f"copy:      {COPY}")
    note(f"fake HOME: {FAKE_HOME}")
    note(f"data dir:  {data}")
    note("")

    items = []  # (in the real setup, in the copy)

    def item(folder, name, dst, skip=()):
        # The folder may itself be a link and is followed. A link at name, or
        # below, is followed only to a place inside one of these source folders.
        root = os.path.realpath(folder)
        if name:
            folder, root = os.path.join(folder, name), os.path.join(root, name)
        roots[root] = roots.get(root, ()) + skip
        items.append((folder, dst))

    def tool(folder, names):
        for name in names.split():
            item(os.path.join(HOME, folder), name, os.path.join(FAKE_HOME, folder, name))

    # The Wenlan data root. The database follows below.
    # data/pages is ~/.wenlan/pages where that exists: one step writes it, not two.
    own_pages = os.path.lexists(os.path.join(HOME, ".wenlan/pages"))
    # rulesync-stage-*: short-lived folders a running Wenlan creates and removes.
    item(real_data, "", data, (
        "memorydb", "memorydb-backups/", "logs/", "outbox/", "team.json", "team.lock",
        "shared-spaces.json", "shared-spaces.lock", "person.key", "presence_secret*", "repo-wiki*",
        "*.bak*", "models/", "fastembed_cache/", "rulesync-stage-*/") + (("/pages",) if own_pages else ()))
    item(os.path.join(HOME, ".wenlan"), "", os.path.join(FAKE_HOME, ".wenlan"), (
        "/bin/", "/backups/", "/pages/", "/pages-backup-*", "/orphan-quarantine-*", "/logs/",
        "/stash-archive/", "*.log", "*.err", "/db"))
    item(os.path.join(HOME, ".wenlan"), "pages", os.path.join(data, "pages"))

    # AI tool rule, skill and settings files.
    tool(".claude", "CLAUDE.md settings.json keybindings.json skills agents commands hooks rules output-styles workflows loop-engineering.md statusline.sh")
    tool(".codex", "AGENTS.md AGENTS.codex.md RTK.md config.toml hooks.json skills prompts agents rules")
    item(os.path.join(HOME, ".agents"), "", os.path.join(FAKE_HOME, ".agents"), (".codegraph",))
    item(os.path.join(HOME, ".config/muse"), "", os.path.join(FAKE_HOME, ".config/muse"), ("*.lock",))
    tool(".copilot", "copilot-instructions.md config.json hooks skills agents")
    tool(".gemini", "GEMINI.md settings.json skills commands config")
    tool(".cursor", "AGENTS.md rules skills skills-cursor mcp.json hooks.json")
    # The other tools Wenlan delivers to (crates/wenlan-core/src/skill_locations.rs):
    # without their whole folders the copy holds only the files Wenlan wrote there,
    # and each skill there reads as a copy that differs.
    tool(".config/opencode", "AGENTS.md opencode.json opencode.jsonc skills")
    tool(".config/zed", "AGENTS.md")
    tool(".codeium/windsurf", "memories/global_rules.md skills")
    tool(".kiro", "steering skills")

    # The library database, by name so no backup comes along: the live db and its
    # write-ahead log, and the embedding model, so the copy needs no download.
    database = [os.path.join(real_data, "memorydb", name) for name in (*DB_FILES, "fastembed_cache")]
    for name in (*DB_FILES, "fastembed_cache"):
        roots[os.path.join(os.path.realpath(real_data), "memorydb", name)] = ()

    for src, dst in items:
        if not os.path.lexists(src):
            note(f"skip (absent): {shorten(src)}")
            continue
        os.makedirs(os.path.dirname(dst), exist_ok=True)
        copy(src, dst)

    # The database is never opened here. A checkpoint rewrites it from the log,
    # so copy them again if it changed meanwhile.
    def changed():
        with contextlib.suppress(FileNotFoundError):
            s = os.stat(database[0])
            return s.st_mtime_ns, s.st_size

    into = os.path.join(data, "memorydb")
    os.makedirs(into)
    for _ in range(5):
        before = changed()
        for src in database[:-1]:
            if os.path.lexists(src):
                copy(src, os.path.join(into, os.path.basename(src)))
        if changed() == before:
            break
        for name in DB_FILES:
            with contextlib.suppress(FileNotFoundError):
                os.remove(os.path.join(into, name))
    else:
        sys.exit("refusing: the database kept changing while it was copied; try again")
    if os.path.lexists(database[-1]):
        copy(database[-1], os.path.join(into, "fastembed_cache"))

    note("skipped from data root: backups, logs, outbox, team/shared-space files, person key, publisher, models, in-progress rule staging")
    note("skipped from ~/.wenlan: bin, backups, page backups, quarantine, logs, git history")
    note("skipped from tools: chat history, projects, sessions, logs, caches, plugins, extensions; tool logins")

    note("")
    # Any other file Wenlan already manages for a tool (its rules-sync state names
    # them), so the copy does not read as "removed outside Wenlan".
    state = os.path.join(data, "rulesync/personal.json")
    if os.path.isfile(state):
        tools = (".claude/", ".codex/", ".agents/", ".config/", ".copilot/", ".cursor/", ".gemini/")
        with open(state) as f:
            named = sorted(set(re.findall(r'"(\.[A-Za-z][\w.-]*/[^"\\]+)"', f.read())))
        for rel in named:
            src, dst, parts = os.path.join(HOME, rel), os.path.join(FAKE_HOME, rel), rel.split("/")
            if not rel.startswith(tools) or ".." in parts or os.path.lexists(dst) or not os.path.isfile(src) \
                    or any(secret(part, i + 1 < len(parts)) for i, part in enumerate(parts)):
                continue
            top = next((c for c in COPIED if rel.startswith(c + "/")), "")  # it may be a link
            roots.setdefault(os.path.join(os.path.realpath(os.path.join(HOME, top)), rel[len(top):].lstrip("/")), ())
            os.makedirs(os.path.dirname(dst), exist_ok=True)
            copy(src, dst)
            if os.path.isfile(dst):
                note(f"managed file copied: ~/{rel}")

    note_copied()

    def map_path(p):
        """Real path -> copy path, or None when the copy does not hold it."""
        if under(p, real_data):
            return data + p[len(real_data):]
        pages = os.path.join(HOME, ".wenlan/pages")
        if under(p, pages):
            return os.path.join(data, "pages") + p[len(pages):]
        for c in COPIED:
            # A tool folder that is itself a link is named either way.
            for root in (os.path.join(HOME, c), os.path.realpath(os.path.join(HOME, c))):
                if under(p, root):
                    return os.path.join(FAKE_HOME, c) + p[len(root):]
        return None

    # Text configs: rewrite real paths into copied folders.
    pat = re.compile(re.escape(HOME) + r"(/[^\s\"'`,;)\]}]*)?")
    files_changed = []
    text_names = {"config.toml", "settings.json", "hooks.json", "mcp.json", "config.json", "spaces.toml"}
    for dirpath, dirnames, filenames in walk(FAKE_HOME):
        for name in filenames:
            if name not in text_names:
                continue
            full = os.path.join(dirpath, name)
            try:
                with open(full, encoding="utf-8") as f:
                    text = f.read()
            except (UnicodeDecodeError, OSError):
                continue
            new_text = pat.sub(lambda m: map_path(m.group(0)) or m.group(0), text)
            if new_text != text:
                rewrite(full, new_text)
                files_changed.append(full[len(FAKE_HOME) + 1:])
    note(f"tool config files with paths rewritten: {len(files_changed)}")
    for f in files_changed:
        note(f"  {f}")

    fence(map_path)

    # Anything left that still names the real Wenlan data or pages.
    left = []
    for root in (FAKE_HOME, data):
        for dirpath, dirnames, filenames in walk(root):
            dirnames[:] = [d for d in dirnames if d not in ("memorydb", "pages", "files-mirror", "repairs", "skills-blobs", "personal-blobs")]
            for name in filenames:
                if not name.endswith((".json", ".toml", ".yaml", ".yml")) or "/specs" in dirpath:
                    continue
                full = os.path.join(dirpath, name)
                try:
                    with open(full, encoding="utf-8") as f:
                        text = f.read()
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
    note("")
    note(f"next: scripts/real-data-daemon.sh {COPY}")

mode, args = sys.argv[1], sys.argv[2:]
if mode == "check":
    check(*args)
    sys.exit()
COPY = os.path.realpath(args[1] if mode == "copy" else args[0])
FAKE_HOME = os.path.join(COPY, "ai-tools/home")
if mode == "copy":
    os.mkdir(COPY)  # it must be new: everything in it is made by this run
    try:
        make(args[0])
        seal("".join(line + "\n" for line in summary))
    except BaseException:
        remove(COPY)
        raise
    print(COPY)
elif mode == "add":
    no_links()
    part, source = args[1:]
    if not os.path.isdir(source):
        sys.exit(f"no folder to copy at {source}")
    roots[os.path.realpath(source)] = ()
    os.makedirs(os.path.dirname(os.path.join(COPY, part)), exist_ok=True)
    copy(source, os.path.join(COPY, part))
    note_copied()
else:
    fence(lambda p: None)
    seal()
