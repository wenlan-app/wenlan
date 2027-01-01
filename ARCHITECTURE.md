# Architecture

How Wenlan's parts fit together, where a person's data lives, and what a change
must not break. Read it before your first change, or when you do not know which
part a change belongs in. It covers only what changes rarely: details live in
the pages linked from each section.

## The big picture

Wenlan is one local service, the **daemon**, with several thin clients.

```text
 AI tools           terminal         browser            desktop app
 (Claude Code,      wenlan           web UI             Tauri + React
  Codex, Cursor…)     |                |                  |
    | MCP             |                |                  |
 wenlan-mcp           |                |                  |
    |                 |                |                  |
    +-----------------+---- HTTP ------+------------------+
                            |
                     wenlan-server          127.0.0.1:7878
                     routes, background work
                            |
                       wenlan-core          all business logic
                            |
          +-----------------+------------------+
          |                 |                  |
     pages folder      write log and       database
     (Markdown)        file copy           (index)
```

Memory, page and search behavior lives behind the daemon, so every client gives
the same answer. If two clients would need the same logic, it belongs in
`wenlan-core`. A few things run without the daemon, such as connecting an AI tool
or queuing a save while the daemon is down. None of them touch the database.

## Where things are

| Part | What it does | What it must not do |
|---|---|---|
| `crates/wenlan-types` | The request and response shapes the daemon, core, CLI, MCP server and app share | Take on heavy dependencies |
| `crates/wenlan-format` | Reads and writes library files and shared page versions | Depend on the database, network or async runtime |
| `crates/wenlan-core` | Storage, search, pages, checks, rule and skill sync, team sharing | Depend on Tauri or Axum |
| `crates/wenlan-server` | The daemon: HTTP routes, who may call them, background work, applying rule and skill files | Take on new logic that could live in core |
| `crates/wenlan-cli` | The `wenlan` command | Open the library's database |
| `crates/wenlan-mcp` | The tools AI apps call, over stdio or HTTP | Pass daemon replies through as untyped JSON |
| `crates/wenlan-remote-link` | Lets web and phone AI apps reach this computer. The app uses it for pairing and consent | Open the connection from anywhere but the daemon |
| `crates/wenlan-tray` | The menu bar or tray icon, started by the daemon | |
| `app/` | The desktop shell: windows, updater, native features | Talk to the daemon except through `app/src/api.rs` |
| `app/ui/` | The React interface | Call app commands with raw `invoke`; add a wrapper in `app/ui/lib/tauri.ts` |
| `relay/` | The Cloudflare Worker at the other end of the remote link | |
| `plugin*/` | Skills and hooks for Claude Code, Codex and other tools | |

The desktop app and the browser run the same React code. The app sends commands
through Tauri. In the browser build, `app/ui/web/` answers the same commands with
HTTP calls, and the daemon serves that build itself. A new screen has to work in
both, unless it is about a native feature such as the updater.

Dependencies point one way: `wenlan-types` and `wenlan-format`, then `wenlan-core`, then the daemon,
the CLI and the desktop app. The daemon also builds in `wenlan-mcp`, for a team server's own MCP
address, and `wenlan-remote-link`.

Module maps: [core](crates/wenlan-core/REFERENCE.md),
[daemon](crates/wenlan-server/REFERENCE.md).

## Where data lives

| What | Where | Role |
|---|---|---|
| Pages | `~/.wenlan/pages/` as Markdown | What people read and edit, in Wenlan or any editor |
| Write log | `files-mirror/log/` in the data folder | Every change to lasting data, written before the database accepts it |
| File copy | `files-mirror/files/` in the data folder | The same data as readable files, a few minutes behind the log |
| Database | `memorydb/origin_memory.db` in the data folder | An index for search and fast reads |

The **file copy and the log are the source of truth, and the database is an index
of them**. If the database is missing or empty when the daemon starts, it is
rebuilt from the file copy plus the log lines after it. The pages folder is not
used for that: it is where people read and edit. Setting `WENLAN_FILES_MIRROR=0`
turns the log and the file copy off, and then there is only the database.

A few settings live beside the database in their own files, such as
`config.json`, the team list and the person's key. The log does not cover them.

Each database table is classed as file, history, cache or retired in
`crates/wenlan-core/src/db/table_classes.rs`. Class a new table there: only file
and history tables are logged and can be restored. Search vectors and page backlinks
are cache; the knowledge graph is not.

The data folder is `~/Library/Application Support/wenlan` on macOS,
`~/.local/share/wenlan` on Linux and `%LOCALAPPDATA%\wenlan` on Windows.
`WENLAN_DATA_DIR` moves it, and puts pages in its `pages/` folder by default.
A test daemon needs its own data folder and its own port (`WENLAN_PORT`), and its
clients must point at that port; otherwise the test can reach your own library. See
"Real data, logins and worktrees" in [AGENTS.md](AGENTS.md).

**Planned, not built:** one visible folder, `~/Wenlan/`, with a folder per Space that holds
its pages, memories, rules and skills, and its Brief and handoffs to read (not in a team Space), `agents/` and `connectors/` beside them at the top, and a hidden `.wenlan/` inside it for the library's own
files. Pages, rules, skills and `USER.md` move there once, after the person says yes: from
`~/.wenlan/`, and the rules also from the store in the data folder (`rulesync/`). Agents and connectors come from each AI tool's own folder and settings. The data folder, with the log, the file copy and the database, stays where it is.
The layout is UX-ANYWHERE-25 in the [UX spec](docs/ux/spec.md#your-library-from-anywhere), and the reasons are in
[decisions](docs/decisions.md).

More: [setup and data](docs/setup-and-data.md),
[how page files and edits are reconciled](docs/markdown-projection.md).

## What happens when

**An AI tool saves a memory.** `wenlan-mcp` posts it to the daemon. Saves that
arrive together are grouped, pass a quality gate, and are stored. The answer
goes back without waiting for a language model. Sorting, linking and page
updates happen later, in the background.

**Someone searches.** Exact-word search and meaning search run on this computer,
and their rankings are combined. Neither needs an API key. More:
[technical foundations](docs/technical-foundations.md).

**A page changes.** For an update, the daemon normally writes the Markdown file
first, then the page and its history in the database. If the database write
fails, the file is put back. An edit made in another editor is picked up from
the file and merged in. Text a person wrote is not silently replaced: an AI
change to it becomes a suggestion, unless the person asked for that change.

**Background work runs.** The scheduler runs small jobs: indexing documents,
sorting memories, growing pages, checking sources. Jobs that need a model run
only when background AI is on and a chosen model is working. Without a model,
saving and searching still work.

**A web or phone AI app connects.** The daemon opens an outgoing connection to
the relay, and the relay passes requests down it. The computer needs no
open port for this.

**A team shares pages.** A team server is the same daemon with a second, separate
listener that checks each member's key or sign-in. More: [team server](docs/team-server.md).
A hosted version for one person is in a closed trial:
[personal cloud](docs/personal-cloud.md).

## Where this is going

Planned, not built (agreed 2026-12-29): reach the library from any device and any
tool while one of the person's computers is asleep. The computer keeps the full
library and all of Wenlan. A small online service, never the full app, handles
sign-in, the account and its devices, syncing, and reading and saving for AI tools
on the web. The library is kept in the person's own GitHub or Google Drive.

```text
 AI tools on the web            another computer
        |                       (app, web UI, terminal, AI tools)
        |                               |
 small online service                   |
 sign-in, devices,                      |
 read and save                          |
        |                               |
        +--- the person's GitHub -------+
             or Google Drive
                    |
             this computer (may be asleep)
             the full Wenlan
```

The host, the storage and the other parts can each be swapped. For a person who is
signed in, connecting a web AI tool gives the service lasting access to their library,
to read and save, until they switch it off (decided 2026-12-31). Rules and state: [UX
spec](docs/ux/spec.md#your-library-from-anywhere). Why: [decisions](docs/decisions.md).

## What must not break

1. **One writer.** Only the daemon writes the live database. The app, CLI and MCP
   server go through its API. The daemon's own maintenance commands run only while
   it is stopped.
2. **Logged first.** While the log is running, a change to lasting data that
   cannot be logged is refused. If the log cannot be opened at startup, the daemon
   runs without it.
3. **The core stays framework-free.** `wenlan-core` has no Tauri or Axum
   dependency. It reports events through its own `EventEmitter`.
4. **Local by default.** The daemon listens on this computer only and refuses
   requests from other sites' web pages. `WENLAN_BIND_ADDR` and the team listener
   are the deliberate exceptions to the first part.
5. **Some actions are the person's alone.** An AI tool cannot take them by saying
   it is the person. See the [threat model](docs/threat-model.md).
6. **A Space's limits hold everywhere.** A caller limited to a Space gets only that
   Space from search, pages and team routes. One that names none sees the whole
   library. A new route that reads a person's data is added to the route lists
   named in `crates/wenlan-server/AGENTS.md`.
7. **No shared-state lock across a wait.** Never hold a `tokio::sync::RwLock` guard
   across an `.await`: copy what you need and drop it first. The database's own
   async mutex is the exception.
8. **Everything works without the app.** What a person can do through an AI tool
   or the CLI never depends on the desktop app being open.

The full rules for contributors and agents are in [AGENTS.md](AGENTS.md). What a
person should see is in the [UX spec](docs/ux/spec.md), how the app looks is in
[DESIGN.md](docs/DESIGN.md), and why the big choices were made is in
[decisions](docs/decisions.md).

## Keeping this page true

Update it in the same change that adds or removes a part, moves where data lives,
or changes a rule above. Leave out anything that changes from release to release.
