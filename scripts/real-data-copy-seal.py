#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""The file work of real-data-copy.sh: refuse a bad destination, copy, seal.

Reads the real folders; never writes to them. No name passes through a shell.
Only what is named here is copied: the database, the pages, the files of one
embedding model, a few plain settings, the AI tools' rules and skills and the
rules sync. The copy holds no links: every file in it is one this run made.
Only seal() writes `.sealed`, and real-data-daemon.sh refuses a copy without it,
then runs the seal's checks again before every start.

  real-data-copy-seal.py check REAL_DATA COPY
  real-data-copy-seal.py copy  REAL_DATA COPY
  real-data-copy-seal.py model COPY CACHE         the embedding model out of CACHE
  real-data-copy-seal.py seal  COPY               a setup built by hand
  real-data-copy-seal.py recheck COPY             the seal's checks, before a start
"""
import contextlib, fnmatch, json, os, pathlib, re, shutil, signal, sqlite3, stat, subprocess, sys

HOME = os.environ["HOME"]
os.umask(0o077)  # what this makes is for this user only
DB_FILES = ("origin_memory.db", "origin_memory.db-wal", "origin_memory.db-shm", "origin_memory.db-journal")
# The only settings carried over from config.json. Everything else in it (keys,
# providers, sources, watched folders, vaults) stays behind.
SETTINGS = ("setup_completed", "ui_language", "space_folders")
# What pages are made of. Wenlan's own state in .wenlan/ is .json.
PAGE_FILES = (".md", ".png", ".jpg", ".jpeg", ".gif", ".webp", ".svg", ".avif", ".heic", ".mp4", ".m4v", ".mov", ".webm",
              ".mp3", ".m4a", ".wav", ".flac", ".ogg", ".aac")
# The one embedding model the daemon loads (EmbeddingModel::BGEBaseENV15Q), as
# fastembed 5.13.1 lays it out: src/models/text_embedding.rs:159-164 and
# src/common.rs:39-43.
MODEL = "models--Qdrant--bge-base-en-v1.5-onnx-Q"
COMMIT = "738cad1c108e2f23649db9e44b2eab988626493b"
MODEL_FILES = ("model_optimized.onnx", "tokenizer.json", "config.json", "special_tokens_map.json", "tokenizer_config.json")
DATABASE = "data/memorydb/origin_memory.db"
# The AI tools' rule and skill files, as paths from the home folder. Their
# settings, MCP and hook files stay behind: they can hold keys.
TOOL_FILES = (
    ".claude/CLAUDE.md", ".claude/rules", ".claude/skills", ".claude/loop-engineering.md",
    ".codex/AGENTS.md", ".codex/AGENTS.codex.md", ".codex/RTK.md", ".codex/rules", ".codex/skills",
    ".agents/AGENTS.md", ".agents/skills", ".config/muse/AGENTS.md", ".config/muse/skills",
    ".copilot/copilot-instructions.md", ".copilot/skills",
    ".gemini/GEMINI.md", ".gemini/skills", ".gemini/config/GEMINI.md", ".gemini/config/skills",
    ".cursor/AGENTS.md", ".cursor/rules", ".cursor/skills", ".cursor/skills-cursor",
    ".config/opencode/AGENTS.md", ".config/opencode/skills", ".config/zed/AGENTS.md",
    ".codeium/windsurf/memories/global_rules.md", ".codeium/windsurf/skills",
    ".kiro/steering", ".kiro/skills",
    ".wenlan/rules", ".wenlan/skills", ".wenlan/spaces",
)
# File names never copied, wherever they are: logins and other secrets. Nor is
# any name that starts with .env, a folder's too.
SECRETS = ("auth.json", "credentials.json", ".credentials.json", ".npmrc", ".netrc",
           "*.pem", "id_*", "token*.json", "secrets*.json", "mcp.json")
# Stored rows that send the daemon, or a click, to a path outside the copy. Each
# kind is switched off: (table, what the summary says, change, rows that are on).
SWITCHES = (
    # A job opens its stored file, with no model needed: the lane is always on in
    # crates/wenlan-server/src/scheduler/ambient.rs:115, and the path is opened from
    # crates/wenlan-core/src/document_enrichment.rs:232.
    ("document_enrichment_queue", "queued document jobs closed",
     "UPDATE document_enrichment_queue SET status = 'done'", "status <> 'done'"),
    # Code citations run git in their repository, with no off setting:
    # crates/wenlan-core/src/code_basis.rs:667, code_basis_follow.rs:58.
    ("page_code_basis", "code citations dropped", "DELETE FROM page_code_basis", "1"),
    # Session titles are read from the transcript: crates/wenlan-core/src/db/things.rs:216,
    # crates/wenlan-server/src/conversation_routes.rs:186, session_routes.rs:159.
    ("agent_sessions", "session transcripts unlinked",
     "UPDATE agent_sessions SET transcript_path = NULL", "transcript_path IS NOT NULL"),
    # The Memory page looks into stored project folders:
    # crates/wenlan-core/src/memory_projects.rs:215 and :410.
    ("source_sync_state", "AI memory import records dropped",
     "DELETE FROM source_sync_state", "source_id = 'ai-memory'"),
    # Apply and Undo write the skill file at its stored path:
    # crates/wenlan-server/src/skill_grow.rs:4985.
    ("source_sync_state", "skill file suggestions dropped",
     "DELETE FROM source_sync_state", "source_id = 'skills' AND file_path LIKE 'suggestion:%'"),
    # Adding a folder source looks up every stored file address on the disk:
    # crates/wenlan-server/src/source_routes.rs:837-847,
    # crates/wenlan-core/src/db/legacy_directory_copies.rs:27-29.
    ("memories", "stored file addresses cleared",
     "UPDATE memories SET url = NULL", "source = 'local_files' AND url LIKE 'file://%'"),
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

def place(path):
    """What a real path is on the disk: the deepest folder of it that exists, as
    (device, inode), and the names under that. Another name of a folder
    (/System/Volumes/Data/Users for /Users) gives the same."""
    names = []
    while not os.path.exists(path):
        path, name = os.path.split(path)
        names.insert(0, name.casefold())
    found = os.stat(path)
    return found.st_dev, found.st_ino, *names

def places(path):
    """place() of a real path, then of each folder above it."""
    found = [place(path)]
    while os.path.dirname(path) != path:
        path = os.path.dirname(path)
        found.append(place(path))
    return found

def check(real_data, copy):
    """Refuses a destination before anything is written."""
    if not os.path.isdir(real_data):
        sys.exit(f"no Wenlan data folder at {real_data}")
    if os.path.lexists(copy):
        sys.exit(f"refusing: {copy} already exists")
    dest = os.path.dirname(os.path.realpath(copy))
    # Every real place that is read from: --dest may not be one, be inside one or
    # hold one.
    own = os.path.join(HOME, ".wenlan")
    cache = os.path.join(real_data, "memorydb/fastembed_cache")
    into = places(dest)
    for source in (real_data, os.path.join(real_data, "memorydb"), cache, os.path.join(cache, MODEL),
                   os.path.join(real_data, "pages"), own, os.path.join(own, "pages"), *named_folders(real_data),
                   os.path.join(real_data, "rulesync"), *(os.path.join(HOME, name) for name in (*TOOL_FILES, ".codex/agents"))):
        real = places(os.path.realpath(source))
        if real[0] in into or into[0] in real:
            sys.exit(f"refusing: --dest is, holds or is inside real data: {shorten(source)}")
    # The copy's fake home must not sit inside a Git checkout: Wenlan then treats
    # every AI tool folder in it as part of that project and refuses to write it.
    # Any ancestor with a .git entry counts, even an empty one, as Wenlan reads it.
    folder = dest
    while True:
        if os.path.exists(os.path.join(folder, ".git")):
            sys.exit(f"refusing: {dest} is inside the Git folder {folder}; pick a --dest outside it")
        if os.path.dirname(folder) == folder:
            return
        folder = os.path.dirname(folder)

def apart(real_data, root):
    """Refuses, before anything is made in root, a real data folder or a pages
    folder (the one make() reads) that is at or under it."""
    own = os.path.join(HOME, ".wenlan/pages")
    pages = settings(real_data).get("knowledge_path") \
        or (own if os.path.lexists(own) else os.path.join(real_data, "pages"))
    at = place(os.path.realpath(root))
    for source in (real_data, pages):
        if at in places(os.path.realpath(source)):
            sys.exit(f"refusing: real data is at or under {shorten(root)}: {shorten(source)}")

# --- Copy: only the named parts -----------------------------------------------

def wanted(rel, folder, pages, model=False):
    """Whether a part takes this path inside it. Letter case does not count:
    macOS disks read A.KEY as a.key."""
    rel = rel.casefold()
    names = [name for name in rel.split(os.sep) if name]
    folders = names if folder else names[:-1]
    if "keychains" in folders or not folder and rel.endswith((".key", ".keychain", ".keychain-db")):
        return False
    # A .git, folder or file, names a real repository.
    if {".git", ".codegraph"} & set(names) or any(name.startswith(".env") for name in names):
        return False
    # The model's own files keep their names: token*.json would take its tokenizer.
    if not folder and names and not (model and names[-1] in MODEL_FILES) \
            and any(fnmatch.fnmatchcase(names[-1], pattern) for pattern in SECRETS):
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

def copy(src, dst, part, pages=False, above=(), also=(), model=False):
    """Copies what src leads to into dst, which must not exist. A link is followed
    only to a place inside part or one of also, and no link is made."""
    link = os.path.islink(src)
    real = disk_path(src)
    try:
        mode = os.stat(real).st_mode if real else 0
        folder = stat.S_ISDIR(mode)
        root = next((p for p in (part, *also) if under(real, p)), None) if real else None
        if not (folder or stat.S_ISREG(mode)) or not root \
                or folder and any(under(p, real) for p in (COPY, *above)) \
                or not wanted(real[len(root):] or ("" if folder else os.path.basename(real)), folder, pages, model):  # the line above: it never ends
            if link:
                dropped.append(f"{os.path.relpath(dst, COPY)} -> {shorten(os.readlink(src))}")
            return
        if folder:
            os.mkdir(dst)
            for name in os.listdir(real):
                copy(os.path.join(real, name), os.path.join(dst, name), part, pages, (*above, real), also)
        else:
            with open(real, "rb") as source, new_file(dst) as out:
                shutil.copyfileobj(source, out)
        # Times and mode only: copystat would carry macOS lock flags (uchg), and
        # a locked copy cannot be removed.
        info = os.stat(real)
        os.utime(dst, ns=(info.st_atime_ns, info.st_mtime_ns))
        shutil.copymode(real, dst)
    except FileNotFoundError:
        return  # gone since it was listed
    except FileExistsError:
        sys.exit(f"refusing: the copy's disk takes {shorten(src)} and a neighbor as one name")

def copy_part(folder, name, dst, pages=False, also=()):
    """Copies the part `name` of folder. The folder may itself be a link."""
    src = os.path.join(folder, name)
    if os.path.lexists(src):
        os.makedirs(os.path.dirname(dst), exist_ok=True)
        copy(src, dst, os.path.join(os.path.realpath(folder), name), pages, also=also)

def copy_model(cache):
    """Copies the files of the one model out of a model cache, and nothing else of
    it, as a cache may hold login tokens. The reference is written, not copied."""
    model = os.path.join(cache, MODEL)
    into = os.path.join(COPY, "data/memorydb/fastembed_cache", MODEL)
    sources = [os.path.join(model, "snapshots", COMMIT, name) for name in MODEL_FILES]
    part = os.path.realpath(model)
    if not all(os.path.isfile(s) and under(os.path.realpath(s), part) for s in sources):
        note(f"the embedding model is not in {shorten(cache)} at commit {COMMIT}, so search in the copy is by keyword only")
        return
    os.makedirs(os.path.join(into, "snapshots", COMMIT))
    os.mkdir(os.path.join(into, "refs"))
    for source, name in zip(sources, MODEL_FILES):
        copy(source, os.path.join(into, "snapshots", COMMIT, name), part, model=True)
    with new_file(os.path.join(into, "refs/main")) as f:
        f.write(COMMIT.encode())

def note_dropped():
    note(f"links left out (they lead outside their part, or nowhere): {len(dropped)}")
    for line in dropped:
        note(f"  {line}")

def remove(folder):
    """Takes away a copy this run made and could not finish."""
    for dirpath, _, _ in os.walk(folder):
        os.chmod(dirpath, 0o700)  # a copy keeps read-only folders
    shutil.rmtree(folder)

# --- Seal: plain files only, and nothing switched on that reaches outside -----

def unreadable(error):
    sys.exit(f"cannot read a folder, so the copy is not checked: {error.filename}")

def only_plain_files():
    """A link, soft or hard, would let a write in the copy reach a real file."""
    def plain(path):
        s = os.lstat(path)
        return stat.S_ISDIR(s.st_mode) or stat.S_ISREG(s.st_mode) and s.st_nlink == 1
    # os.walk skips a folder it cannot list unless told what to do.
    found = [os.path.relpath(os.path.join(dirpath, name), COPY)
             for dirpath, dirnames, filenames in os.walk(COPY, onerror=unreadable)
             for name in dirnames + filenames if not plain(os.path.join(dirpath, name))]
    if found:
        sys.exit("refusing: the copy holds links or special files: " + ", ".join(found))

def switches(con):
    """The switches whose table this database has."""
    # lower(): SQLite takes a table's name in any case.
    tables = {row[0].lower() for row in con.execute("SELECT name FROM sqlite_master WHERE type = 'table'")}
    return [switch for switch in SWITCHES if switch[0] in tables]

def switch_off():
    """Switches off, in the copy's database, what would reach outside the copy.
    It opens only the copy's own file, never the real one, and returns it open."""
    only_plain_files()  # so that the writes below stay in the copy
    db_file = os.path.join(COPY, DATABASE)
    if not os.path.isfile(db_file):
        return
    con = sqlite3.connect(db_file)
    try:
        for _, what, change, on in switches(con):
            note(f"{what}: {con.execute(f'{change} WHERE {on}').rowcount}")
        con.commit()
    except sqlite3.Error as e:
        # A row left on would send the daemon to the real folder, so no seal.
        sys.exit(f"refusing: the copy's database could not be updated: {e}")
    return con

def still_off(con=None):
    """Refuses a copy whose database has a switched-off row on again. It only reads,
    through con when the database is already open."""
    db_file = os.path.join(COPY, DATABASE)
    if not os.path.isfile(db_file):
        return
    try:
        if not con:
            # Not mode=ro: macOS's own python3, which the nightly check runs with, cannot
            # open the database that way once close() has removed its -wal and -shm files.
            con = sqlite3.connect(pathlib.Path(db_file).as_uri() + "?mode=rw", uri=True)
        found = [table for table, _, _, on in switches(con)
                 if con.execute(f"SELECT 1 FROM {table} WHERE {on}").fetchone()]
    except sqlite3.Error as e:
        sys.exit(f"refusing: the copy's database could not be checked: {e}")
    if found:
        sys.exit(f"refusing: the copy's database has rows that reach outside it, in: {', '.join(found)}\n"
                 "Make a new copy with scripts/real-data-copy.sh.")

def close(con):
    """Leaves the whole database in its one file: the page preview tool refuses a
    copy with a -wal or -shm file, and some SQLite builds keep them at close."""
    if con.execute("PRAGMA wal_checkpoint(TRUNCATE)").fetchone()[0]:
        sys.exit("refusing: the copy's database is in use")
    con.close()
    for end in ("-wal", "-shm"):
        with contextlib.suppress(FileNotFoundError):
            os.remove(os.path.join(COPY, DATABASE) + end)

def check_copy(con=None):
    """What must hold when the copy is sealed, and again before every start."""
    only_plain_files()
    still_off(con)
    data = os.path.join(COPY, "data")
    # The daemon moves the pages there as it starts, before it looks at where they
    # are: crates/wenlan-server/src/main/startup.rs:31, core pages_folder.rs:308-312.
    if settings(data).get("pending_knowledge_path"):
        sys.exit("refusing: a pages folder move is waiting in the copy's config.json")
    for folder in named_folders(data):
        # The daemon and this check would each start a relative name somewhere else.
        if not os.path.isabs(folder):
            sys.exit(f"refusing: the copy's settings name a relative folder: {shorten(folder)}")
        if not under(os.path.realpath(folder), COPY):
            sys.exit(f"refusing: the copy's settings name a folder outside it: {shorten(folder)}")
    # The model library puts a reference's text into a path as it is
    # (hf-hub-0.4.3/src/lib.rs:141-146), so it must be the one copy_model() wrote.
    cache = os.path.join(data, "memorydb/fastembed_cache")
    for dirpath, _, filenames in os.walk(cache):
        # casefold: a macOS disk reads Refs as refs.
        if "refs" in os.path.relpath(dirpath, cache).casefold().split(os.sep):
            for path in (os.path.join(dirpath, name) for name in filenames):
                with open(path, "rb") as f:
                    if f.read() != COMMIT.encode():
                        sys.exit(f"refusing: not the model's commit id: {os.path.relpath(path, COPY)}")

def seal(con, report=None):
    """Called last, after every copy and switch_off(), whose open database it takes.
    The only writer of `.sealed`."""
    check_copy(con)
    if con:
        close(con)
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

def forget_settings_left_out(manifest, fake_home):
    """Drops the rules sync's records of settings in files that stay behind (the
    tools' settings can hold keys). Kept, each would read in the copy as a setting
    the person took out, and wait as a card that their real setup does not have. A
    file that is gone from the real home too keeps its records: that card is real."""
    with open(manifest, encoding="utf-8") as f:
        try:
            record = json.load(f)
        except ValueError:
            return  # the daemon says itself that it can't read this
    state = record.get("state") if isinstance(record, dict) else None
    held = state.get("personal_settings") if isinstance(state, dict) else None
    if not held:
        return
    gone = [rel for rel in held if os.path.isabs(rel) or (
        os.path.lexists(os.path.join(HOME, rel)) and not os.path.lexists(os.path.join(fake_home, rel)))]
    if not gone:
        return
    note(f"records of settings in files left out, dropped: {sum(len(held.pop(rel)) for rel in gone)}")
    mode = stat.S_IMODE(os.stat(manifest).st_mode)
    os.remove(manifest)
    with new_file(manifest) as f:
        f.write(json.dumps(record).encode())
    os.chmod(manifest, mode)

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
    # The daemon on the copy downloads nothing.
    copy_model(os.path.join(memorydb, "fastembed_cache"))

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

    # Rules sync: its switch and its records. Not checkouts/: those records name
    # real repositories, which the sync writes into.
    for name in ("rulesync.on", "rulesync"):
        copy_part(real_data, name, os.path.join(data, name))
    checkouts = os.path.join(data, "rulesync/checkouts")
    if os.path.isdir(checkouts):
        remove(checkouts)
    # A tool folder may itself be a link, and one skill may be linked into several.
    found = [os.path.split(os.path.join(HOME, name)) for name in TOOL_FILES]
    parts = [os.path.join(os.path.realpath(folder), name) for folder, name in found]
    for name, source in zip(TOOL_FILES, found):
        copy_part(*source, os.path.join(fake_home, name), also=parts)
    # Codex's agent files, which the rules sync manages too. Never config.toml.
    agents = os.path.join(HOME, ".codex/agents")
    if os.path.isdir(agents):
        for name in os.listdir(agents):
            if name.casefold().endswith(".toml") and name.casefold() != "config.toml":
                copy_part(agents, name, os.path.join(fake_home, ".codex/agents", name), also=parts)
    # Any other rule or skill file the rules sync manages: without it the copy
    # reads as "removed outside Wenlan".
    manifest = os.path.join(data, "rulesync/personal.json")
    if os.path.isfile(manifest):
        roots = (".claude/", ".codex/", ".agents/", ".config/", ".copilot/", ".cursor/", ".gemini/")
        with open(manifest, encoding="utf-8") as f:
            for rel in sorted(set(re.findall(r'"(\.[A-Za-z][\w.-]*/[^"\\]+\.mdc?)"', f.read()))):
                dst = os.path.join(fake_home, rel)
                if rel.startswith(roots) and ".." not in rel.split("/") and not os.path.lexists(dst):
                    copy_part(*os.path.split(os.path.join(HOME, rel)), dst, also=parts)
        forget_settings_left_out(manifest, fake_home)

    note("copied: the database, the pages, the embedding model, those settings, "
         "the AI tools' rules and skills and the rules sync; nothing else")
    note_dropped()
    con = switch_off()

    note("")
    note("sizes:")
    for part in ("data/memorydb", "data/pages", "data/rulesync", "ai-tools/home"):
        path = os.path.join(COPY, part)
        if os.path.exists(path):
            size = subprocess.run(["du", "-sh", path], capture_output=True, text=True).stdout.split()
            note(f"  {size[0] if size else ''}  {part}")
    note("")
    note(f"next: scripts/real-data-daemon.sh {COPY}")
    return con

mode, args = sys.argv[1], sys.argv[2:]
if mode == "check":
    check(*args)
    sys.exit()
if mode == "apart":
    apart(*args)
    sys.exit()
COPY = os.path.realpath(args[1] if mode == "copy" else args[0])
if mode == "copy":
    # A stopped copy takes its half-made folder with it, as a failed one does.
    signal.signal(signal.SIGTERM, lambda number, frame: sys.exit(128 + number))
    os.mkdir(COPY)  # it must be new: everything in it is made by this run
    try:
        con = make(args[0])
        seal(con, "".join(line + "\n" for line in summary))
    except BaseException:
        remove(COPY)
        raise
    print(COPY)
elif mode == "model":
    only_plain_files()
    if not os.path.isdir(args[1]):
        sys.exit(f"no folder to copy at {args[1]}")
    copy_model(args[1])
    note_dropped()
elif mode == "recheck":
    check_copy()
elif mode == "seal":
    seal(switch_off())
else:
    sys.exit(f"unknown mode: {mode}")
