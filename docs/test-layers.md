# Test layers: local vs CI responsibilities

Extracted from the root `AGENTS.md` so it loads when you are adding a test or
changing CI routing, rather than in every session.

Wenlan runs across several layers. The split is driven by three questions: **(1) Can a hosted runner do this?** (no GPU, no API keys, no cost). **(2) Is it under 60s on cold cache?** **(3) Does it gate correctness or measure quality?** Quality measures never gate.

### Terminology: e2e / smoke / live

- **`_e2e.rs`** (`chat_import_e2e`, `doc_reconcile_e2e`, `page_citations_e2e`, ...) = hermetic: full internal pipeline, in-process, external deps (the LLM) faked/stubbed. Fast, deterministic, CI-safe (L4).
- **`scripts/smoke-*.sh`** = HTTP black-box check against a running daemon. Depth varies — check whether the script actually invokes the real on-device model:
  - No real model touched (`smoke-folder-ingest.sh`, `smoke-linux.sh`, `smoke-windows.ps1`) → plain **smoke test**, CI-safe (L4).
  - Real on-device model touched → **live smoke test**, filename folds the qualifier in (`live-smoke-doc-reconcile.sh`, `live-smoke-page-citations.sh`, `live-smoke-distill.sh`), L7 manual-only (needs the qwen3-4b GGUF cached; GitHub runners have no Metal/GPU).
- Never write bare "smoke test" for a GPU-gated script — the word alone doesn't signal depth. Always pair it with "live" so the non-hermetic tier is legible at a glance, in code comments and docs alike.

| Layer | What runs | Where | When | Time | Blocks? |
|---|---|---|---|---|---|
| **L1 dev loop** | rust-analyzer / IDE | Local | Every save | <1s | No |
| **L2 pre-commit** | `cargo fmt --all -- --check`; Clippy on directly changed crates only | Local | `git commit` | ~5s | Yes |
| **L3 pre-push** | Reader-inventory freshness check (Python, no compile); `WENLAN_PUSH_FULL=1` opts into the planner-selected Clippy + lib-test closure | Local | `git push` | ~4s when core/server changed, ~0.1s otherwise (opt-in run: change-dependent) | Yes (fast checks only) |
| **L4 CI on PR/queue/main** | Fail-closed differential plan: affected lib, integration, contract, platform, and HTTP smoke owners only; aggregate `conclusion` verifies every expected job. Each merge queue entry (`merge_group`) reruns the plan on the exact commit `main` will become, planned like a PR from the files that differ from the queue base, without the Linux Rust test jobs (see below); see [`ci-flake-policy.md`](ci-flake-policy.md#multiple-merge-ready-prs). Pushes to `main` run every Linux Rust test, route the other jobs by the same source ownership, and skip each Linux lane the merge queue already passed on the same commit (`scripts/ci_queue_tested.py`); release-sensitive pushes retain the Windows release-profile cache warmer, while CI-only pushes skip it. Manual dispatch is the full backstop, and the only run with the macOS tests; `-f macos=false` leaves them out. Browser e2e (`app-e2e`) and `release-preflight` skip ordinary PR pushes and run in the merge queue, on main, on manual runs and on the Release PR; run `gh workflow run ci.yml --ref <branch>` to check them on a branch before queueing. An exact same-repository Release PR whose current-main diff passes the semantic validator omits duplicate base-tree Rust/platform lanes only after independently proving that base's main CI succeeded; release-managed plugin/npm/docs checks and all four shipped-target preflights remain. | GitHub (`ci.yml`) | Every PR, merge queue entry, and main push | target ≤20min | Yes (required) |
| **L5 coverage** | `cargo llvm-cov` on wenlan-core + wenlan-server only | GitHub (`coverage.yml`) | Once a day when a relevant source owner changed on `main` since the last green run, or manual dispatch | ~30min | **No (informational)** |
| **L6 main canary** | Exact retrieval-quality + ranking-drift pair (`test_run_quality_cost_eval_basic`, `ranking_drift_vs_golden`) | GitHub (`main-canary.yml`) | Relevant core/eval-owner push to `main`, or manual dispatch | <20min | No (post-merge; a failure opens one issue, the next pass closes it) |
| **L4b nightly full test** | Every CI job on main's newest commit, all macOS and Windows tests included, whatever changed. A red run opens or updates one issue, "The full test of main is red" | GitHub (`nightly-full-test.yml` starts `ci.yml`) | Every night between 04:00 and 08:00 UTC, when GitHub is least short of Macs: the first CI run that ends then starts it, because schedules here run hours late; skipped when that commit already has a green or running one, or a release is being finished or published |
| **L6b Windows unit tests** | Every `--lib` and `--bins` unit test of the core, server, CLI and MCP crates on `windows-2022`. A red run opens or updates one issue, "Unit tests fail on Windows"; a green one closes it | GitHub (`windows-unit.yml`) | Daily on `main`, or manual dispatch on any branch | about 75min, nobody waits | No (post-merge) |
| **L7 manual local** | `bash scripts/coverage.sh` (HTML coverage), GPU eval suite (`cargo test -- --ignored`), Anthropic batch judge (`ANTHROPIC_API_KEY=... cargo test ...`), live smokes with a real on-device judge (`bash scripts/live-smoke-doc-reconcile.sh`, `bash scripts/live-smoke-page-citations.sh`, `bash scripts/live-smoke-distill.sh`) — run the matching live smoke before merging a feature whose e2e stubs the LLM or never boots the daemon | Your laptop | On demand | minutes-hours | No |
| **L7b first-run gauntlet** | Installs the *published* release artifacts (DMG, `npx wenlan setup`, Homebrew tap, `npx wenlan-mcp`, Linux tarball, Windows zip + NSIS, `cargo install`, Claude Code plugin) on clean hosted runners the way a new user would; every channel reports a `findings.tsv` and the summary job turns the run red on any FAIL. Scripts under `scripts/first-run/` run by hand with the same env. | GitHub (`first-run-gauntlet.yml`) | Manual dispatch, after a release is published | ~30min | No (findings) |
| **L8 pre-release** | Full eval suite vs saved baseline. Commit a **curated, env-stamped snapshot** of headline numbers to a results doc/README (single-run tagged "scaffold"; headline claims need N≥3 + stddev). Raw per-run baselines + history series stay gitignored. See "Commit policy" under Eval Citation Discipline. | Your laptop | Per release | hours | Soft gate |

Windows release preflight treats cache availability as an optimization: a measured host+target cold miss waits 25 seconds and makes one pinned restore-only retry before Cargo. The final probe fails on partial or exact-but-empty state, records exact/fallback/cold plus the selected Cargo job bound, and continues a coherent cold build with two jobs.

The ignored tests that call the real pinned rulesync binary run in the `rulesync real renderer` job whenever a `rulesync_*` source file in `wenlan-core` or `wenlan-server`, or `scripts/rulesync-real-renderer-tests.sh`, changes. The script downloads the pinned Linux release asset, checks its SHA-256 against `rulesync_renderer.rs`, and fails unless every listed test ran and passed; `drift_guard` keeps that list equal to the ignored tests that read `WENLAN_TEST_RULESYNC_BINARY`. The macOS Seatbelt variants and the copied-real-home and manual Codex checks stay local.

Tests of what a long-used setup holds (dead links, folders without a `SKILL.md`, a skill of hundreds of files, folded descriptions) build their home with the shared skills-shapes helper `crates/wenlan-server/src/rulesync_routes/real_setup_home.rs` (the rules journey keeps its own shapes in `personal_rules/tests/real_shapes.rs`): every name and line in it is made up, and it also writes the three homes a new user has. `scripts/real-setup-shapes.py` prints the structure of an AI-tool home given to it (counts and sizes, never a name or a line), which is how a new shape is found and added to the helper; a copy made by `scripts/real-data-copy.sh` holds only the AI tools' rule and skill files, as plain files, so it shows no link or settings file there. The journeys on that home are in `real_setup_tests.rs` beside it and run in the workspace-lib suite; the full-size run (668 files, 19 MB) is `#[ignore]`d and stays local.

Every L4 plan for a Rust source under `crates/` or a workflow file also runs `wenlan-core`'s `drift_guard::` tests on Linux, inside the workspace-lib archive. The guard reads text across the workspace (a `cfg!` in a server file must appear in the native path lists in `ci.yml`), so selecting packages by dependency alone missed it: a server-only change never builds `wenlan-core`'s tests, and #1492 left main red until an unrelated PR ran the guard. It adds `wenlan-core`'s lib test binary to the archive but does not widen Clippy, `wenlan-core`'s integration tests, or the native lanes.

A required CI check failed intermittently? Follow [`ci-flake-policy.md`](ci-flake-policy.md) before rerunning, quarantining, rerouting, or reverting.

### What does NOT run in CI and why

- **GPU evals (LongMemEval / LoCoMo runner functions, Qwen3.5-9B inference)** — GitHub macOS runners have no Metal acceleration. The tests are `#[ignore]`d so they don't accidentally run.
- **Anthropic API batch judge** — costs $0.35/run and requires `ANTHROPIC_API_KEY` which we don't expose to PR runs from forks.
- **Tauri / desktop coverage** — the path-filtered `app-check` job on macos-15 owns Rust format/Clippy/tests, updater/installer and script contracts, and the real fixture-only Review `.app` build/verification. Portable TypeScript, i18n, the full frontend unit suite, mandatory production first-paint checks and Review browser tests run beside it in `app-frontend` on ubuntu-24.04. The four-shard `app-e2e` job stays separate under the same path filter, but it skips ordinary PR pushes: it runs once in the merge queue, on the main push, on manual runs and on the Release PR. All three jobs are required when selected. Because `app-check` runs only at night and in manual runs, `app-linux-compile` (ubuntu-24.04) compiles and lints the app and its tests (`cargo clippy -p wenlan-app --all-targets`) on every PR and queue run that touches the app or a crate it builds against; macOS- and Windows-only code paths still compile only in the nightly `app-check`. Line/branch coverage (`.github/workflows/coverage.yml`) stays scoped to `wenlan-core + wenlan-server`.

### Why pre-push doesn't run coverage

Tried 90% `cargo llvm-cov` gate in pre-push, removed because:
- **Slow:** instrumented rebuild 5-15min, memory pressure.
- **Not mirrored in CI:** `ci.yml` has no coverage gate, so local-only friction.
- **Percentage gates rot:** new untestable surface forces busywork.

Pre-push now runs planner-selected Clippy + non-instrumented tests only. Coverage = L5 (daily/manual, informational) or L7 (manual HTML).

### Why pre-push doesn't run the full workspace lib suite

The planner is fail-closed, so a workflow file, an unowned path, or any shared
build input widens the plan to the whole workspace. Running that locally cost
more than it caught:

- **Slow, and worst exactly where it is least informative:** over an hour on
  Windows for changes — a YAML edit, a new script — that are the least likely to
  break a specific package.
- **Already owned by CI:** `workspace-lib-required` runs the same suite on every
  PR and main push, so the local run was duplicate work, not extra coverage.
- **It made whole platforms unpushable:** any Windows-only test failure turned
  every broad change into a hard block, regardless of what the change touched.

A widened plan now prints `local checks: plan widened to the full workspace; CI
owns that suite` and stops at Clippy. Narrow plans still run their own lib and
integration tests locally, which is where the fast local signal is worth paying
for.

**macOS never blocks a merge.** Hosted macOS allows five jobs at once and its
arm64 pool is often short: a queued macOS job that no runner picks up within 15
minutes is cancelled ("not acquired by Runner"), and the merge queue drops the
entry. On 2026-11-16 five queue entries in three hours were dropped this way and
on 2026-11-18 one PR was dropped three times; none was a macOS test failure. So
ordinary PR runs, merge-queue runs and main pushes skip every macOS job
(`detect-changes.outputs.macos-allowed == 'false'`): the macOS nextest archive
and slices, the macOS `platform-compile` and `native-platform-contracts`
legs, `app-check`, and the darwin release preflight.

Every macOS job runs once a night on main's newest commit (L4b). A macOS-only
break therefore shows up the next morning, not before merge, and must be fixed
forward before the next release: no version lands without a green night of the
last 48 hours ([the macOS tests](RELEASING.md#the-macos-tests)). The Release PR
only builds the macOS download and checks that it starts. From 2026-12-05 to
2026-12-26 the macOS jobs found no confirmed macOS-only fault in the product,
and about one in four got no machine. For a change aimed at macOS
(the app, the updater, packaging, `target_os = "macos"` code), run the workflow
by hand on the branch before queueing.

**Windows runs before merge only when native code changed.** On a PR push and
in the merge queue, `scripts/ci_native_lane.py` reads the files that woke any
macOS or Windows filter. Windows (`windows-allowed`) runs only when one of them
is native code: the desktop app (`app/`), a Windows script or packaging file
(`*.ps1`, `*.nsi`, `*.wxs`, any path naming Windows), a `build.rs`, or a
C-family source. Shared Rust, the CLI, the MCP server and the web UI are proved
on Linux. The main push after merge and the Release PR run every
Windows job, so a Windows-only break shows up red on main and is fixed forward
before the next release. Until 2026-12-02 every PR ran the Windows service
tests; they had grown from 16 to 38 minutes and set the pace of every PR.

**The merge queue does not repeat the Linux Rust tests.** They run on the PR
and again on the main push after the merge; a queue entry skips the nextest
archive and slices, the integration and contract tests and
`canonical-acceptance` (`QUEUE_SKIPPED_GATES` in `scripts/ci_test_plan.py`). In
two weeks of December 2026 repeating them in the queue found no real problem in
394 runs. Two PRs that pass alone but clash therefore show up red on main and
are fixed forward. The queue still compiles and lints all of it (`lint`) and
runs every other check. GitHub keeps only one waiting main run and drops an
older one when the next PR lands, so a main push plans the full Linux suite
instead of its own diff: the run that finishes also covers the dropped ones.

**Machines.** GitHub runs 20 of our jobs at a time, first come first served, and
has no way to let the merge queue go first. So most long jobs of pull requests and
of the main push take turns: each has a `concurrency` group they all share
(`turn-...` in `ci.yml`). Together these hold at most twelve Linux and two Windows
machines, and the queue finds the rest free or held by short jobs. The two slowest,
`linux-integration` and `canonical-acceptance`, have two turns each: with one, a
replay of a day's runs made them wait hours. A pull request alone on a quiet day
runs as before, except that `lint` and the contract tests share a turn. The Release
PR, the `release` branch and the nightly run take no turns. Put a new long job in
one of these groups.

**One watcher for the merge queue.** `merge-queue-watch.yml` looks at every
unfinished queue run and cancels it at the first failed job, or once the queue
has rebuilt the entry on a new branch. When an entry has been testing for an hour it
comments on that pull request. It is not a required check.

**The main push does not repeat Linux work the merge queue just did.** Main is
fast-forwarded to the exact commit the queue tested, so on a push to `main`
`detect-changes` runs `scripts/ci_queue_tested.py`. It finds the successful
`merge_group` CI run for the same commit, built on the commit main moved from
(so it planned the same diff), and lists each Linux lane in which every job of
that run succeeded (`queue-passed-jobs`). Those lanes are skipped on the main
push and `conclusion` expects them skipped. A lane the queue skipped, and every
Windows lane, still runs. A direct push, a commit with no passing
queue run, or any API error lists nothing and runs every lane. Linux jobs with
a macOS or Windows leg in the same matrix (`release-preflight`,
`mcp-platform`, `native-platform-contracts`) are not split and keep running.
Jobs that save a cache only `main` may write (`lint`'s Rust cache and the
`linux-nextest archive` sccache) always run on main too: PRs and the queue only
read those caches, so skipping them would leave them stale and every PR would
build cold. The nextest slices still skip; the archive they would use is then
just unused.

**Runner shortages re-run themselves.** `ci-runner-retry.yml` watches finished
CI runs, and Release runs under a stricter rule (`docs/RELEASING.md`). GitHub does
not announce the end of the nightly run, because a workflow started it, so every other
finished run looks after it. When every failed job is one GitHub never gave a runner (no steps, a
"was not acquired by Runner" annotation), it re-runs the failed jobs of a PR,
main or manual run, at most twice, and of the Release PR or a manual run on
`main`, at most five times. GitHub allows a re-run only once the whole run has finished, so a job
dropped early waits for the longest job beside it. It leaves merge-queue drops alone: a PR it put back in
the queue got no CI run, because GitHub starts no workflow for an event made
with the workflow's own token, so whoever queued the PR queues it again.
A job whose machine died mid-step ("The hosted runner lost communication with
the server", with no failed step of its own; or a step killed with exit 143
where the job log ends with the runner's shutdown line) is retried the same way; on
2026-12-02 that failed three green PRs. A PR whose own code
kills the machine looks the same and is retried too; the retry limit is
what stops it. A real test failure is never retried.

Skipped lanes are expected skipped by `conclusion`. `app-frontend` also runs
`pnpm build:web`, the bundle the daemon embeds.

**Linux Rust lanes split by ownership.** `linux-nextest` compiles the selected
workspace-lib inventory once and fans it out to five archive-only slices.
`linux-integration` independently owns the planner-selected CLI/server and
core integration tests, while `canonical-acceptance` owns only the page-lint
receipt and end-to-end background, ingest, CLI, and MCP smokes. `conclusion`
requires each job from its own planner output, so an integration-only change
does not schedule the smoke lane and a smoke-only change does not schedule the
integration lane.

The Linux desktop bundle (`linux-app-bundle.yml`, about 90 minutes) follows the
same rule on PRs: it runs for the app, updater, dependency graph, build scripts
and packaging, not for frontend source or crate source alone.

**Focused Windows unit coverage.** `workspace-lib-required` runs on Linux and
macOS; on Windows the full suite runs once a day (L6b), not in CI. The required
`native-platform-contracts` matrix now executes selected platform behavior on
Windows, macOS, and Linux without compiling Tauri or the ML runtime. Its standalone
manifest imports the actual production modules for process ownership, service XML,
root/path identity, source migration, secret input, document opening, and export
filenames. Its Windows leg also exercises SDK LiteralPath handling and native
backend paths through Git Bash. Ownership filters and `conclusion` require this
job when those sources change.

Run the focused lane locally with `cargo test --manifest-path
scripts/platform-contracts/Cargo.toml --locked`. This does not replace the
CLI/server integration and actual schtasks round-trip, nor does it cover every
Windows-only workspace test. For example,
`projection_state_mode_tracks_windows_readonly_attribute` is outside this focused
lane and runs only in the daily suite.

### Why pre-push no longer compiles

The route-catalog `cargo test` and the `ci_test_plan.py` planner call each
compiled `wenlan-core` from scratch: ~5 min warm, 19–45 min cold, and both
contended with rust-analyzer for the `target/` directory lock. Change
detection was also wrong — it diffed against the stdin `remote_sha`, the *old*
remote tip, so a rebase onto a newer `main` plus a force-push made every
upstream commit look like a local change, pulling the Rust closure into a
docs- or plugin-only push. CI already owns clippy, the lib suites, and the
route-catalog test (it's a `wenlan-core` lib test, so the nextest slices run
it). Community consensus puts a local hook's ceiling at 30 s–2 min; past that,
routine `--no-verify` is a hook defect, not developer misconduct. The heavy
affected-closure run stays available on demand via `WENLAN_PUSH_FULL=1`.


### Build output and disk (workers and previews)

Rust build output is the biggest thing that fills a disk (about 20 GB for one
full build of the four binaries, measured on the Linux container).

- `scripts/dev-channel.sh` builds main and every PR preview, one at a time, into
  one shared folder, `~/.wenlan-dev/cargo-target` (override:
  `WENLAN_DEV_CARGO_TARGET`). Before each build it drops Wenlan's own crates
  from that folder, and after it Cargo's incremental data; it keeps the outside
  crates, which are the part worth sharing. That folder belongs to the dev
  channel: a worker never points `CARGO_TARGET_DIR` at it, because the trim
  would break a worker's build running at the same time, and two branches'
  builds would overwrite each other's.
- A worker builds into its own worktree's `target/` (the default). Before it
  ends it deletes `<worktree>/target` together with its test output and preview
  builds, and then the worktree itself after the only-copy check in
  `AGENTS.md`. When a worktree is kept, `<worktree>/target` is still deleted: a
  `target/` is never left behind.
- Below `WENLAN_DEV_MIN_FREE_GB` (default 40, a guess to be measured on the Mac:
  one build is about 20 GB, plus room for the built copy and kept builds of
  main) the dev channel frees space itself, each step once, in this order: main's
  old build folder, incremental data, Wenlan's own crates, old builds of main. If that is not enough it skips the build and
  `dev-channel.sh status` prints "builds paused" with the reason. Nobody is asked
  to delete anything.

## CI time budget

Read this before touching CI or adding a native check or a test that starts a daemon
or a browser.

The goal and the two hard rules (no native check on every PR, no raised limit) are in the
root `AGENTS.md` "CI time budget". Limits live in
`.github/ci-time-budget.txt`; `scripts/ci_time_budget.py` checks them on every PR and
once a day against real runs.

- PR and merge-queue checks cover the core, the CLI, the MCP server and the web UI,
  on Linux. Windows checks run only when native code changes
  (`scripts/ci_native_lane.py`), on the main push after merge, and on the Release PR;
  desktop app and other macOS checks once a night.
  Exception: `app-linux-compile` (above).
- A new CI job needs a line in the budget file, and that file waits for the
  maintainer's yes. When a PR goes over a limit, make the check faster,
  or move it to the main push after merge or to the release checks.
- A test that starts a daemon or a browser costs seconds on every PR. Before adding
  one, extend an existing test that already has that setup, and delete any test the
  new one makes redundant in the same PR.
- When the daily check reports a passed limit, the next thread that touches CI fixes
  the cause first: remove or merge slow tests, or split the job. Raising the limit is
  the maintainer's call.
