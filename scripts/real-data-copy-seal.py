#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""The file work of real-data-copy.sh: refuse a bad destination, copy, seal.

Reads the real folders; never writes to them. No name passes through a shell.
Only what is named here is copied: the database, the pages, the embedding model
and a few plain settings. The copy holds no links: every file in it is one this
run made. Only seal() writes `.sealed`, and real-data-daemon.sh refuses a copy
without it, then runs the seal's checks again before every start.

  real-data-copy-seal.py check REAL_DATA COPY
  real-data-copy-seal.py copy  REAL_DATA COPY
  real-data-copy-seal.py add   COPY PART SOURCE   copy SOURCE to COPY/PART
  real-data-copy-seal.py seal  COPY               a setup built by hand
  real-data-copy-seal.py recheck COPY             the seal's checks, before a start
"""
import contextlib, json, os, re, shutil, sqlite3, stat, subprocess, sys

HOME = os.environ["HOME"]
DB_FILES = ("origin_memory.db", "origin_memory.db-wal", "origin_memory.db-shm", "origin_memory.db-journal")
# The only settings carried over from config.json. Everything else in it (keys,
# providers, sources, watched folders, vaults) stays behind.
SETTINGS = ("setup_completed", "ui_language", "space_folders")
# What pages are made of. Wenlan's own state in .wenlan/ is .json.
PAGE_FILES = (".md", ".png", ".jpg", ".jpeg", ".gif", ".webp", ".svg", ".avif", ".heic", ".mp4", ".m4v", ".mov", ".webm")
# Stored rows that send the daemon, or a click, to a path outside the copy.
# Each kind is switched off: (table, what the summary says, statement).
SWITCHES = (
    # A job opens its stored file, with no model needed: the lane is always on in
    # crates/wenlan-server/src/scheduler/ambient.rs:115, and the path is opened from
    # crates/wenlan-core/src/document_enrichment.rs:232.
    ("document_enrichment_queue", "queued document jobs closed",
     "UPDATE document_enrichment_queue SET status = 'done' WHERE status <> 'done'"),
    # Code citations run git in their repository, with no off setting:
    # crates/wenlan-core/src/code_basis.rs:667, code_basis_follow.rs:58.
    ("page_code_basis", "code citations dropped", "DELETE FROM page_code_basis"),
    # Session titles are read from the transcript: crates/wenlan-core/src/db/things.rs:216,
    # crates/wenlan-server/src/conversation_routes.rs:186, session_routes.rs:159.
    ("agent_sessions", "session transcripts unlinked",
     "UPDATE agent_sessions SET transcript_path = NULL WHERE transcript_path IS NOT NULL"),
    # The Memory page looks into stored project folders:
    # crates/wenlan-core/src/memory_projects.rs:215 and :410.
    ("source_sync_state", "AI memory import records dropped",
     "DELETE FROM source_sync_state WHERE source_id = 'ai-memory'"),
    # Apply and Undo write the skill file at its stored path:
    # crates/wenlan-server/src/skill_grow.rs:4985.
    ("source_sync_state", "skill file suggestions dropped",
     "DELETE FROM source_sync_state WHERE source_id = 'skills' AND file_path LIKE 'suggestion:%'"),
    # Adding a folder source looks up every stored file address on the disk:
    # crates/wenlan-server/src/source_routes.rs:837-847,
    # crates/wenlan-core/src/db/legacy_directory_copies.rs:27-29.
    ("memories", "stored file addresses cleared",
     "UPDATE memories SET url = NULL WHERE source = 'local_files' AND url LIKE 'file://%'"),
)
summary, dropped = [], []

def note(s):
    print(s)
    summary.append(s)

def under(p, root):
    return p == root or p.startswith(root.rstrip(os.sep) + os.sep)

def shorten(p):
    return p.replace(HOME, "~")

def disk_path(p):
    """Where the disk really goes from p, or None when it cannot get there."""
    # os.stat first: realpath(strict=True) needs Python 3.10, and the nightly
    # product check can run on macOS's 3.9.
    try:
        os.stat(p)
    except OSError:
        return None
    return os.path.realpath(p)

def settings(folder, name="config.json"):
    """A data folder's settings file, or {} when there is none."""
    try:
        with open(os.path.join(folder, name), encoding="utf-8") as f:
            return json.load(f)
    except FileNotFoundError:
        return {}
    except ValueError:
        sys.exit(f"refusing: {shorten(os.path.join(folder, name))} could not be read, so its folders are not known")

def named_folders(folder):
    """Every folder a data folder's settings name: pages, a waiting pages move,
    linked vaults, sources, watched folders and shared Spaces."""
    config, shared = settings(folder), settings(folder, "shared-spaces.json")
    named = [config.get("knowledge_path"), config.get("pending_knowledge_path")]
    named += [entry.get("path") for key in ("linked_vaults", "sources") for entry in config.get(key) or []]
    named += config.get("watch_paths") or []
    shares = [*(shared.get("spaces") or {}).values(), *(shared.get("pages") or {}).values(), shared.get("library") or {}]
    named += [share.get("folder") for share in shares]
    return [name for name in named if name]

def check(real_data, copy):
    """Refuses a destination before anything is written."""
    if not os.path.isdir(real_data):
        sys.exit(f"no Wenlan data folder at {real_data}")
    if os.path.lexists(copy):
        sys.exit(f"refusing: {copy} already exists")
    copy = os.path.realpath(copy)
    # Real data, and every folder its settings name, wherever that is.
    own = os.path.join(HOME, ".wenlan")
    for root in (real_data, os.path.join(real_data, "pages"), own, os.path.join(own, "pages"), *named_folders(real_data)):
        if under(copy.casefold(), os.path.realpath(root).casefold()):
            sys.exit(f"refusing: destination is inside real data: {shorten(root)}")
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

# --- Copy: only the named parts -----------------------------------------------

def wanted(rel, folder, pages):
    """Whether a part takes this path inside it. Letter case does not count:
    macOS disks read A.KEY as a.key."""
    rel = rel.casefold()
    names = [name for name in rel.split(os.sep) if name]
    folders = names if folder else names[:-1]
    if "keychains" in folders or not folder and rel.endswith((".key", ".keychain", ".keychain-db")):
        return False
    if not pages:
        return True
    if ".wenlan" in folders:
        return folder or rel.endswith(".json")
    return not any(name.startswith(".") for name in folders) and (folder or rel.endswith(PAGE_FILES))

def new_file(path):
    """Opens a file that must not exist yet, so nothing is written through a link."""
    flags = os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW
    return os.fdopen(os.open(path, flags, 0o666), "wb")

def copy(src, dst, part, pages=False, above=()):
    """Copies what src leads to into dst, which must not exist. A link is followed
    only to a place inside part, and no link is made."""
    link = os.path.islink(src)
    real = disk_path(src)
    try:
        mode = os.stat(real).st_mode if real else 0
        folder = stat.S_ISDIR(mode)
        if not (folder or stat.S_ISREG(mode)) or not under(real, part) \
                or folder and any(under(p, real) for p in (COPY, *above)) \
                or not wanted(real[len(part):], folder, pages):  # the line above: it never ends
            if link:
                dropped.append(f"{os.path.relpath(dst, COPY)} -> {shorten(os.readlink(src))}")
            return
        if folder:
            os.mkdir(dst)
            for name in os.listdir(real):
                copy(os.path.join(real, name), os.path.join(dst, name), part, pages, (*above, real))
        else:
            with open(real, "rb") as source, new_file(dst) as out:
                shutil.copyfileobj(source, out)
        shutil.copystat(real, dst)
    except FileNotFoundError:
        return  # gone since it was listed
    except FileExistsError:
        sys.exit(f"refusing: the copy's disk takes {shorten(src)} and a neighbor as one name")

def copy_part(folder, name, dst, pages=False):
    """Copies the part `name` of folder. The folder may itself be a link."""
    src = os.path.join(folder, name)
    if os.path.lexists(src):
        os.makedirs(os.path.dirname(dst), exist_ok=True)
        copy(src, dst, os.path.join(os.path.realpath(folder), name), pages)

def note_dropped():
    note(f"links left out (they lead outside their part, or nowhere): {len(dropped)}")
    for line in dropped:
        note(f"  {line}")

def remove(folder):
    """Takes away a copy this run made and could not finish."""
    for dirpath, _, _ in os.walk(folder):
        os.chmod(dirpath, 0o700)  # a copy keeps read-only folders
    shutil.rmtree(folder)

# --- Seal: no link, and nothing switched on that reaches outside --------------

def unreadable(error):
    sys.exit(f"cannot read a folder, so the copy is not checked: {error.filename}")

def no_links():
    # os.walk skips a folder it cannot list unless told what to do.
    found = [os.path.relpath(os.path.join(dirpath, name), COPY)
             for dirpath, dirnames, filenames in os.walk(COPY, onerror=unreadable)
             for name in dirnames + filenames if os.path.islink(os.path.join(dirpath, name))]
    if found:
        sys.exit("refusing: the copy holds links: " + ", ".join(found))

def switch_off():
    """Switches off, in the copy's database, what would reach outside the copy.
    It opens only the copy's own file, never the real one."""
    no_links()  # so that the writes below stay in the copy
    db_file = os.path.join(COPY, "data/memorydb/origin_memory.db")
    if not os.path.isfile(db_file):
        return
    con = sqlite3.connect(db_file)
    try:
        tables = {row[0] for row in con.execute("SELECT name FROM sqlite_master WHERE type = 'table'")}
        for table, what, statement in SWITCHES:
            if table in tables:
                note(f"{what}: {con.execute(statement).rowcount}")
        con.commit()
    except sqlite3.Error as e:
        # A row left on would send the daemon to the real folder, so no seal.
        sys.exit(f"refusing: the copy's database could not be updated: {e}")
    con.close()

def check_copy():
    """What must hold when the copy is sealed, and again before every start."""
    no_links()
    data = os.path.join(COPY, "data")
    # The daemon moves the pages there as it starts, before it looks at where they
    # are: crates/wenlan-server/src/main/startup.rs:31, core pages_folder.rs:308-312.
    if settings(data).get("pending_knowledge_path"):
        sys.exit("refusing: a pages folder move is waiting in the copy's config.json")
    for folder in named_folders(data):
        # The daemon runs in daemon/, so a relative name starts there.
        if not under(os.path.realpath(os.path.join(COPY, "daemon", folder)), COPY):
            sys.exit(f"refusing: the copy's settings name a folder outside it: {shorten(folder)}")
    # The model library puts a cache reference's text into a path as it is
    # (hf-hub-0.4.3/src/lib.rs:141-146), so a reference must be a commit id.
    cache = os.path.join(data, "memorydb/fastembed_cache")
    for dirpath, _, filenames in os.walk(cache):
        if "refs" in os.path.relpath(dirpath, cache).split(os.sep):
            for path in (os.path.join(dirpath, name) for name in filenames):
                with open(path, "rb") as f:
                    if not re.fullmatch(rb"[0-9a-f]+", f.read()):
                        sys.exit(f"refusing: not a model commit id: {os.path.relpath(path, COPY)}")

def seal(report=None):
    """Called last, after every copy and switch_off(). The only writer of `.sealed`."""
    check_copy()
    if report is not None:
        with new_file(os.path.join(COPY, "copy-summary.txt")) as f:
            f.write(report.encode("utf-8", "surrogateescape"))
    new_file(os.path.join(COPY, ".sealed")).close()

# --- The whole copy of a real setup -------------------------------------------

def write_settings(real_data):
    """Writes the copy's config.json: the settings it keeps, and its own pages."""
    real = settings(real_data)
    kept = {key: real[key] for key in SETTINGS if key in real}
    kept["knowledge_path"] = os.path.join(COPY, "data/pages")
    kept["background_ai_enabled"] = False
    path = os.path.join(COPY, "data/config.json")
    with new_file(path) as f:
        f.write(json.dumps(kept, indent=2).encode())
    os.chmod(path, 0o600)
    note(f"config.json, written anew with: {', '.join(sorted(kept))}")

def make(real_data):
    data = os.path.join(COPY, "data")
    fake_home = os.path.join(COPY, "ai-tools/home")
    os.makedirs(fake_home)
    os.makedirs(os.path.join(COPY, "ai-tools/config"))
    note(f"real-data copy {os.path.basename(COPY)}")
    note(f"copy:      {COPY}")
    note(f"fake HOME: {fake_home}")
    note(f"data dir:  {data}")
    note("")

    # The database, by name so no backup comes along. It is never opened while the
    # real files are read. A checkpoint rewrites it from the log, so copy them
    # again if it changed meanwhile.
    memorydb = os.path.join(real_data, "memorydb")
    into = os.path.join(data, "memorydb")
    os.makedirs(into)

    def changed():
        with contextlib.suppress(FileNotFoundError):
            s = os.stat(os.path.join(memorydb, DB_FILES[0]))
            return s.st_mtime_ns, s.st_size

    for _ in range(5):
        before = changed()
        for name in DB_FILES:
            copy_part(memorydb, name, os.path.join(into, name))
        if changed() == before:
            break
        for name in DB_FILES:
            with contextlib.suppress(FileNotFoundError):
                os.remove(os.path.join(into, name))
    else:
        sys.exit("refusing: the database kept changing while it was copied; try again")
    # The embedding model, as the daemon on the copy downloads nothing. The cache
    # folder may be a link to elsewhere: its files are copied all the same.
    cache = os.path.join(memorydb, "fastembed_cache")
    if os.path.lexists(cache):
        copy(cache, os.path.join(into, "fastembed_cache"), os.path.realpath(cache))

    # The pages folder in use: the one config.json names, else ~/.wenlan/pages.
    # Each Space's folder is inside it (core space_folders.rs:1-12), and so is the
    # mirror of a linked vault (core linked_vault.rs:9-18).
    named = settings(real_data).get("knowledge_path")
    if named:
        if not os.path.isdir(named):
            sys.exit(f"refusing: the pages folder config.json names is not there: {shorten(named)}")
        copy(named, os.path.join(data, "pages"), os.path.realpath(named), pages=True)
    else:
        own = os.path.join(HOME, ".wenlan")
        pages = own if os.path.lexists(os.path.join(own, "pages")) else real_data
        copy_part(pages, "pages", os.path.join(data, "pages"), pages=True)

    write_settings(real_data)
    note("copied: the database, the pages, the embedding model and those settings; nothing else")
    note_dropped()
    switch_off()

    note("")
    note("sizes:")
    for part in ("data/memorydb", "data/pages"):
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
    os.makedirs(os.path.dirname(os.path.join(COPY, part)), exist_ok=True)
    copy(source, os.path.join(COPY, part), os.path.realpath(source))
    note_dropped()
elif mode == "recheck":
    check_copy()
else:
    switch_off()
    seal()
