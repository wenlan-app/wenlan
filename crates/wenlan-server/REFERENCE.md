# wenlan-server reference

Module map and RB-01 profiling flag reference. Read the active `AGENTS.md` first and
load this file only when the task touches the corresponding area.

Applies to agents working under `crates/wenlan-server/`. Read alongside root
`AGENTS.md`, which takes precedence on any topic not covered here.

## Key Modules (`crates/wenlan-server/src/`)

Route modules follow the file name: `*_routes.rs` owns the handlers for that surface and exposes one or more `TrackedRouter` registration helpers, which `router.rs` composes. Where a module has two or more helpers it is because their composition positions are separated and must stay that way. Read the directory for the current set.

The modules whose job is not evident from the name:

| Module | Purpose |
|---|---|
| `main.rs` | Binary entry — daemon startup plus internal maintenance commands, tracing init, port binding with existing-daemon fallback, `MemoryDB::new`, LLM provider init, background tasks, `axum::serve` |
| `state.rs` | `ServerState` with `db: Option<Arc<MemoryDB>>`, `shutdown`, `bound_port`, the LLM handles (`llm`, `api_llm`, `synthesis_llm`, `external_llm`), `reranker` + `reranker_status`, `prompts`, `tuning`, `quality_gate`, `write_signal`, `maintenance_coordinator`, `ingest_batcher`, `repair_root`, `presence_root`, `lint_config`. `SharedState = Arc<RwLock<ServerState>>` |
| `router.rs` | Axum composition root — assembles the module-owned registration helpers plus the remaining inline registrations, then applies the truth/security/lifecycle layers |
| `routes.rs` | General endpoints: health, status, search/context, diagnostics, recent activity, steep/distill |
| `memory_routes.rs` | Memory CRUD/search/enrichment, classification, statistics, scheduler-handoff, rerank, attribution, update, revision, contradiction tests |
| `ingest_batcher.rs` | Request-level coalescer for concurrent `/api/memory/store` — folds QualityGate in-line, async classify/extract, passes enrichment + hint through in the response |
| `scheduler.rs` | Background periodic tasks (distill cycles, distillation, the reconcile/backfill sweeps gated by the `WENLAN_ENABLE_*` flags) |
| `large_library_fixture.rs` | Test only. A made-up long-used library (338 ordinary pages, 60 hand-written rules on 12 pages, English and Chinese, tagged and over-long sentences, and skill names). `write_large_library` in `skill_grow_test.rs` writes it into a scratch daemon; list tests read it to check every item comes back once |

## Manual RB-01 profiling flags

These flags control ignored, target-Mac profiling tests; they are not daemon runtime settings and must not be set in normal service configuration.

| Flag | Contract |
|---|---|
| `WENLAN_RB01_BASELINE` | Set to `1` to opt into the five-minute daemon-off resource baseline test. |
| `WENLAN_RB01_THERMAL_HELPER` | Optional path to the frozen helper executable that prints the macOS `ProcessInfo.thermalState` raw value; the test falls back to `/usr/bin/swift` when absent. |
| `WENLAN_RB01_CALIBRATION_LOAD_DUTIES` | Comma-separated synthetic-load duty percentages, each `1..=100`, with a total cap of `300`; must be supplied together with the CPU band. |
| `WENLAN_RB01_CALIBRATION_CPU_BAND` | Required `min:max` observed system-CPU percentage band for a calibrated profile; must be supplied together with load duties. Outside the band, the test records a skipped calibration and performs no inference. |

## Product telemetry flag

| Flag | Contract |
|---|---|
| `WENLAN_TELEMETRY_DISABLED` | Set to `1` to make product telemetry unavailable: the daemon reports telemetry as unavailable and does not record or send operation counters, even when persisted consent is enabled. When unset, telemetry remains available only in non-debug builds with an initialized HTTP client. |
| `WENLAN_DEV_STATE_DIR` | When set (non-empty), `skill_grow.rs` reads the person's existing AI-tool skill folders from `$WENLAN_DEV_STATE_DIR/ai-tools/home` and `.../ai-tools/config` instead of the real home and config folders, mirroring the app's isolated dev roots, so a dev or scratch daemon never reads real skill files. Rule sync uses the same tool home: a scratch daemon (its own `WENLAN_DATA_DIR`) writes AI-tool rule files only with this set, and HOME must be `$WENLAN_DEV_STATE_DIR/ai-tools/home` for the tools to read them (`scripts/real-data-daemon.sh` sets both). Unset in normal use. |
| `WENLAN_DEV_SKILLS_ENDPOINTS` | Only read when `WENLAN_DATA_DIR` names a root other than the installed app's own (a test or trial daemon). When set (non-empty) to a base URL, `skill_registry_routes.rs` fetches skills from `<base>/skills-sh`, `<base>/wenlan-site`, `<base>/github-api` and `<base>/github-raw` instead of skills.sh, wenlan.app and GitHub, so a trial daemon can be driven against a local stand-in. The installed app's own run ignores it. Unset in normal use. |

## Rulesync writer flags (UX-SKILL-15..17)

| Flag | Contract |
|---|---|
| `WENLAN_RULESYNC` | `1` switches every writer to the person's AI-tool folders to the one rulesync writer (`wenlan_core::rulesync_personal::enabled`): rules and skills render through the pinned rulesync into private staging and `rulesync_apply.rs` places them with compare-and-swap, pull-back and journaled restore. `0` turns it off. Unset, the `rulesync.on` file in the data root decides (`wenlan setup`, `wenlan rules on`/`off`); without it the older per-tool writer in `skill_grow.rs` stays in charge and `wenlan rules adopt/sync/restore` refuse. |
| `WENLAN_RULESYNC_BINARY` | Path of a local rulesync binary to use instead of `<data root>/rulesync/<pinned name>` (`rulesync_routes.rs`, `wenlan_core::repo_wiki_project_rules`). The file is copied to a private snapshot and must match the pinned version's SHA-256 before it runs (`rulesync_renderer.rs`), so it only chooses where the pinned binary is read from. Unset in normal use. When this is unset and the file is missing, the first preview, adopt or sync downloads the pinned release asset into that folder and checks its SHA-256. |
| `WENLAN_TEST_RULESYNC_BINARY` | Test-only path of the pinned rulesync release executable for the `#[ignore]`d real-renderer tests in `wenlan-core` and `wenlan-server` (team → personal → project order, markers kept, no team block in a person's home files). `scripts/rulesync-real-renderer-tests.sh` downloads the pinned asset, checks its SHA-256, sets this and runs them; the `rulesync real renderer` CI job runs that script on Linux. Unset in normal use. |
| `WENLAN_RULESYNC_DOWNLOAD_BASE` | Test-only base URL for the pinned rulesync download, used instead of `https://github.com/dyoshikawa/rulesync/releases/download` (`wenlan_core::rulesync_renderer::ensure_pinned_binary`). The file is still checked against the pinned SHA-256. Unset in normal use. |

## Files mirror flag (storage migration step 3)

| Flag | Contract |
|---|---|
| `WENLAN_FILES_MIRROR` | Set to `0` to stop `files_mirror.rs` from keeping `<data root>/files-mirror/`. When unset, from two minutes after start the daemon brings `files-mirror/files/` up to date at most every two minutes after the database changed (longer when a refresh is slow: at most a tenth of the time goes to refreshing), writing only the files that changed (read from one snapshot of the database, no copy). Once a day, and only after a change, from ten minutes after start, it also copies the database (`VACUUM INTO`), refreshes the files from the copy and rebuild-checks them. At start, when `memorydb/origin_memory.db` is missing or empty and the copy has a manifest, the daemon rebuilds the database from it (`store/restore.rs`) and moves the files it read to `files-mirror/files-restored-<time>/`. Every change to a table the files hold is first appended to `files-mirror/log/` and synced (`store/write_log.rs`, installed through a SQLite auto extension on each connection to the database file); a commit whose log line cannot be written is refused. Each refresh records how far into the log its files go (`files/log-position.json`) and removes the log segments they hold; a restore applies the lines after that position, and at start the last logged transaction is applied when the database lost it. With it off, nothing is logged, refreshed or restored (a missing database with a copy present is logged); `/api/status` then reports `files_mirror.state: off`. |
| `WENLAN_DAILY_BACKUP_FIRST_SECS` | For process tests: seconds from start to the first daily backup check, in place of the usual wait (`daily_backup.rs`). Unset in normal use. |
| `WENLAN_FILES_MIRROR_REFRESH_SECS` | For process tests: seconds before the first `files-mirror/` refresh and the least gap between two refreshes, in place of two minutes (`files_mirror.rs`). `tests/delete_database_rebuild.rs` sets it to `1` so a saved page and memory reach the files within seconds. Unset in normal use. |

## Menu bar icon supervisor (`icon_supervisor.rs`)

The daemon owns the icon: a task started with the other workers runs the separate `wenlan-tray` binary as its child and stops it at shutdown (and from `exit_daemon`, which ends in `_exit`). The child gets `--data-dir <absolute data root> --host <this daemon's loopback URL>`, `WENLAN_DATA_DIR`, `WENLAN_TRAY_OWNED_BY_DAEMON=1`, `DBUS_SESSION_BUS_ADDRESS` when the daemon has one, null stdio and its own process group (Windows: `DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP`). The task checks every two seconds and starts the helper only when all of these hold; the pure rules are in `wenlan_core::menubar`.

- A desktop session: macOS `launchctl managername` prints `Aqua`; Linux `DISPLAY` or `WAYLAND_DISPLAY` is non-empty; Windows is assumed (untested). This is asked once, when the supervisor starts (on a blocking thread, never at each check), so a daemon started before the session was ready needs a restart.
- No `icon.off` marker and no `tray.stop` file in the data root. The daemon deletes a stale `tray.stop` at start.
- `tray-helper.lock` is not held by another process.
- A `wenlan-tray` binary sits next to the daemon executable or in `~/.wenlan/bin`.
- `WENLAN_NO_AUTOSTART` is unset or empty.

A helper that exits within 30 seconds counts as a failure; after three in a row the supervisor stops trying until `icon.off` changes or the daemon restarts, and a longer run resets the count. The `tray-app.lock` and `tray-visible.lock` handoff with the desktop app is the helper's own and is unchanged.

When the supervisor starts (never when `WENLAN_NO_AUTOSTART` is set) it first removes the login item 0.23.x made for the helper: the LaunchAgent `com.wenlan.wenlan-tray-<sha256 of the data root>` on macOS, `~/.config/autostart/wenlan-tray-<sha256>.desktop` on Linux, the `WenlanTray-<sha256>` scheduled task on Windows. It does so only while the registration still matches the receipt (`tray-registration.sha256`) that version wrote; anything else is left and logged. When one was removed and a helper still holds `tray-helper.lock`, it writes `tray.stop`, waits up to 10 seconds for the lock, and clears the file, so the daemon's own helper can take over. `wenlan start` and `wenlan setup` run the same cleanup. The path and label rules live in `wenlan_core::menubar`; the Windows removal is unchecked.

A helper started this way exits by itself after 15 failed health checks in a row (about 30 seconds), so a daemon that crashed leaves no stale icon; the supervisor of the next daemon starts a new one. A helper started by hand, without `WENLAN_TRAY_OWNED_BY_DAEMON`, never exits this way.

On Linux the daemon usually runs as a `systemd --user` service, and that service does not see `DISPLAY` or `WAYLAND_DISPLAY` unless the user manager has them. Without either, the supervisor finds no desktop session and starts no icon. From the desktop session, run `systemctl --user import-environment DISPLAY WAYLAND_DISPLAY` (and `DBUS_SESSION_BUS_ADDRESS` when `systemctl --user show-environment` lacks it), then restart Wenlan (`wenlan restart`). The helper gets the daemon's environment, with `DBUS_SESSION_BUS_ADDRESS` passed on when the daemon has it.

| Flag | Contract |
|---|---|
| `WENLAN_NO_AUTOSTART` | Any non-empty value keeps the daemon from starting the icon helper (the CLI reads it to skip starting the daemon). Every test harness that starts a real daemon must set it so a run never starts an installed helper. |
| `WENLAN_TRAY_OWNED_BY_DAEMON` | Set to `1` by the supervisor on the helper it starts (`wenlan_core::menubar::OWNED_BY_DAEMON_ENV`, read by `wenlan-tray`). Any non-empty value makes the helper exit after 15 failed health checks in a row. Not meant to be set by hand. |
| `WENLAN_TEST_TRAY_EXECUTABLE` | Test-only path of a stand-in for the `wenlan-tray` binary (`wenlan_core::menubar::find_helper_executable`). Unset in normal use. |

## Remote-link and relay environment

| Flag | Contract |
|---|---|
| `WENLAN_REMOTE_LINK_DIR` | Optional absolute override for the daemon's remote-link profile directory. The daemon rejects an empty or relative value. |
| `WENLAN_REMOTE_STORE_DIR` | Legacy fallback directory override for the remote-link store, used only when `WENLAN_REMOTE_LINK_DIR` is unset. |
| `WENLAN_DIRECTORY_SURFACE` | Set by the daemon on its remote MCP child: this daemon leaves out the pages that hold rules for a connection made through an app directory. Without it the child reports no `surfaces` and the relay refuses such a connection. Not meant to be set by hand. |
| `WENLAN_REMOTE_MCP_TOKEN` | Secret passed to the remote MCP child process for authenticating its relay connection; never log or expose it. |
| `WENLAN_DEV_RELAY_ORIGIN` | Development-only relay origin override used by the remote-link supervisor; unset for normal relay discovery. |
| `WENLAN_RELAY_CONTRACT_ORIGIN` | Required synthetic origin for the relay transport contract test fixture. |
| `WENLAN_RELAY_CONTRACT_TRANSPORT` | Selects the synthetic relay contract transport variant (including `reverse` and `reverse-runtime`) in relay contract tests. |
| `WENLAN_RELAY_CONTRACT_MCP_PORT` | Local MCP listener port supplied by the reverse-transport relay contract fixture. |
| `WENLAN_REMOTE_LINK_RELOAD_RACE_CHILD` | Child-process marker used only by the remote-link reload race regression test. |
| `WENLAN_REMOTE_LINK_TEST_STUB` | Enables the in-process test MCP stub entry point; test harness only. |
| `WENLAN_REMOTE_LINK_TEST_STUB_LOG` | Log file path consumed by the test MCP stub; test harness only. |
| `WENLAN_REMOTE_LINK_TEST_STUB_PORT` | Listener port consumed by the test MCP stub; test harness only. |
| `WENLAN_TEST_MCP_BIN` | Absolute path to a specifically rebuilt MCP binary for opt-in native sidecar contract tests; no installed binary is substituted. |
| `WENLAN_TEST_PUBLIC_RELAY` | Explicit opt-in gate for tests that contact the public relay; unset tests use synthetic/local fixtures. |
| `WENLAN_TEST_RELEASE_ORIGIN_CHILD` | Child-process marker used only by release-origin isolation tests. |

### Local delivery observations

`GET /api/telemetry` additionally returns nullable `last_delivery`. This is a
process-local observation for the latest batch in the current consent epoch:
`http_accepted` (204), `http_capped` (429), `http_unavailable` (503),
`http_rejected` (other 4xx), `unexpected_http_status` (all other responses),
`transport_error`, or `cancelled`. No attempt is `null`, not success. A pending
count of zero only means the volatile batch was drained/dropped.

The observation is not included in the four-field outbound payload, not persisted,
and cleared on revocation/restart. A late response from an old consent epoch cannot
repopulate it. It contains no IDs, timestamps, body, URL, error details or operation
counts. `http_accepted` proves only the HTTP response, not unique-client attribution,
independent database persistence, installs or real-user usage. The existing desktop
Settings IPC currently projects only consent/availability/pending fields; operators
read this diagnostic through the isolated daemon HTTP API, not the Settings UI.

The hourly clock begins at daemon startup, not at opt-in. Short sessions, restarts,
failed requests and capped responses intentionally lose counters; there is no retry
or disk queue. Search counters also include topic-scoped Brief retrieval, not only
manual search-button actions.

Revocation turns off the live gate even if preference persistence fails. A failed
write is returned as an error, not durable success: an old `enabled: true` file may
be read after restart. After such an error, keep the process disabled (or set the
emergency-off environment flag), resolve the filesystem failure, retry revocation,
and verify the persisted state before restarting. Never describe an errored revoke
as a successfully persisted opt-out.

## Team sign-in (`team_auth.rs`)

Web sign-in on the team listener, with an OpenID Connect provider (Google
today). It is on only when the team's address (`WENLAN_TEAM_URL`, else the
address saved in `team.json`) is `https://` and a provider is configured;
otherwise every `/auth/start`, `/auth/callback`, `/auth/link` and
`/auth/reauth` route answers 404 and one line says why at start.

| Setting | Meaning |
|---|---|
| `WENLAN_TEAM_GOOGLE_CLIENT_ID` | The Google OAuth client id. Beats `team-auth.json`. |
| `WENLAN_TEAM_GOOGLE_CLIENT_SECRET` | The client secret. Never logged. Beats `team-auth.json`. |
| `team-auth.json` | In the data root next to `team.json`, mode 0600 on Unix: `{"google": {"client_id": "...", "client_secret": "..."}}`. An `https://` `issuer` may be added for another OIDC issuer. |

Register `<WENLAN_TEAM_URL>/auth/callback/google` as the redirect URL; Google
accepts a domain name, not an IP address. Login transactions and browser
sessions live in memory, so a restart signs everyone out. Requests to the
`/auth` routes are limited per direct peer IP (a token bucket, burst 30, one
request per two seconds after): behind a reverse proxy all clients share the
proxy's bucket, and there is no trusted-proxy list yet. Re-signing-in
("reauth") needs the provider to return `auth_time`; a provider that never
does cannot complete it.

## Personal cloud (`cloud_gateway.rs`, `cloud_locator.rs`, `cloud_pass.rs`)

`wenlan-server gateway` is the entrance; `docs/personal-cloud.md` says how it
runs. It starts each person's Wenlan with this flag:

| Flag | Effect |
|---|---|
| `WENLAN_CLOUD_ACCOUNT` | This Wenlan is that account's in the personal cloud: the team listener takes only the entrance's pass for it (checked with `cloud-pass.key` in the data folder) and no member key or cookie, and the daemon starts no background work. Set by the entrance, never by hand. |
