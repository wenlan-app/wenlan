# AGENTS.md

Wenlan is a local-first agent memory system. This monorepo ships the daemon, CLI,
shared wire types, business-logic core, MCP server, and Tauri desktop app.

Keep this file to repository-wide behavior. Detailed facts, flag receipts, eval
methodology, and historical decisions belong in the owning reference or runbook and
are read only when the task needs them.

## Start here

| Work | Read |
|---|---|
| Business logic, storage, retrieval, enrichment | `crates/wenlan-core/AGENTS.md` |
| HTTP daemon and runtime workers | `crates/wenlan-server/AGENTS.md` |
| Desktop app and frontend | `app/AGENTS.md` or the closest nested `AGENTS.md` |
| Anything that changes what a person sees or how an AI tool behaves for them | `docs/ux/spec.md` (product goal first, then agreed UX rules with ids and tests) |
| React frontend (Tauri UI) | `src/AGENTS.md` |
| Browser e2e tests | `e2e/AGENTS.md` |
| Browser-only preview harness | `preview/AGENTS.md` |
| Release, sidecar, and repo-inventory scripts | `scripts/AGENTS.md` |
| Eval fixtures and artifacts | `app/eval/AGENTS.md` |
| Rust eval runners and experiment design | `crates/wenlan-core/src/eval/AGENTS.md` |
| Test routing and CI layers | `docs/test-layers.md` |
| Platform and release work | `docs/cross-platform.md`, `docs/RELEASING.md` |
| Live daemon/app verification | `.claude/skills/run-wenlan/SKILL.md`, then the relevant verify/prove skill |

## Build and verification

The default Cargo workspace covers the five daemon crates; the desktop app must be
selected explicitly with `-p wenlan-app`.

- One `target/` per checkout, never shared across checkouts; low-disk build stop
  and freeing space: `docs/build-folders.md`.
- During implementation, run the smallest test that exercises the changed behavior.
- Before publishing a stable head, run the affected-package and reverse-dependency
  closure selected by the existing CI planner, or locally via `WENLAN_PUSH_FULL=1
  git push` (pre-push is fast/non-compiling by default; CI is the required gate).
- The full workspace suite is the CI/main backstop, not a per-worker or per-review-pass
  default. Do not rerun an unchanged, trustworthy receipt without a concrete reason.
- Eval quality runs, live GPU smokes, and deployed checks are measurement lanes. Run
  them only when the change or requested evidence requires them.
- A change to what a person sees (a screen, wording, a flow) is not done on green tests:
  walk the changed screens on a copy of real data (`scripts/dev-channel.sh try <PR>`,
  or the maintainer's dev build after merge), screenshot them, and have an independent
  agent review the shots before reporting. Changes nobody sees need no screen.
- Live testing is in the browser by default, for agents and for the maintainer. Walk
  screens in the web build, and when asking the maintainer to try something, send him
  a web link: after merge, http://127.0.0.1:7878/ (his dev build, which his browser
  opened with `wenlan open`, so it is connected as him); before merge, the PR's preview
  address (next rule). No
  shortcut apps. Use the desktop app only when the change is native (window, tray,
  menus, installer, updater, file pickers) or the web build cannot show it, and say why.
  Agents walk screens in their own browser (headless, on a copy), never in the
  maintainer's connected browser: a page there is him and can answer his own confirms.
- Every open PR gets a preview by itself on the maintainer's Mac, on a copy of his
  library: `http://127.0.0.1:<7900 + PR number % 90>/`, usually within fifteen minutes
  of a push and longer when several PRs move (one is built per round). Drafts, forks,
  the Release PR, PRs untouched for two weeks and those past the newest six get none.
  `dev-channel.sh status` lists them. A report on a change a person sees leads with
  that link, then the before and after screenshots, and the change is on the Director
  desk with the same link. Before sending the link, check that the list shows it
  running on the PR's latest commit; a preview that did not build is said so, never
  linked. Previews stop and are removed by themselves when the PR merges or closes.
- Work that changes rules, skills, sync or delivery is not done on sample data alone:
  also run the changed journey on a copy of a real setup (`scripts/real-data-copy.sh`,
  then `scripts/real-data-daemon.sh <copy>`). The copy reads the real folders and never
  writes them; sample data hides what real setups hold (dead links, old lines, huge skills).
- Rules, skills, sync or keys work: run `scripts/product-check.sh --fresh`; report it in "How verified".
- Test lists for completeness and readability with `crates/wenlan-server/src/large_library_fixture.rs`.
- A missing fixture or unavailable gate is `unchecked`, never a pass. Follow
  `docs/ci-flake-policy.md` before rerunning or quarantining an intermittent CI failure.

## Before a person sees it

During the walk above, the lead answers each question for every changed screen, and
the independent reviewer answers them again. A change seen only in the terminal or an
AI tool (MCP) gets the same questions, answered on the real command output or tool
reply. A "no" is fixed first, or stated at the top of the report (after the preview
link when there is one). Where a rule in `docs/ux/spec.md` says otherwise, the spec
wins.

- Remove: can a person remove, undo or hide each item they or an AI tool added, from
  where it is shown? An outdated tile, card or row that cannot be removed is a bug.
- Duplicates: is each thing shown and asked once? Check on the real-setup copy
  (`scripts/real-data-copy.sh`), where the same skill or rule lives in several tools.
- Numbers: does every cap and count ("show 4", "at most 3") come from the
  maintainer's words or a measurement the PR cites? Otherwise show everything, or
  ask the maintainer. Does the change add no setting nobody asked for?
- Long lists: does a list that can outgrow one screen have search or a filter?
- Navigation: can the person reach the changed screen from where they already are?
  Is there one way back, and no two controls on one screen that do the same thing?
- Cause: does each message name what actually happened and the right actor? A tool
  is not "deleted" when one file is missing.
- Next step: does every error, refusal and empty result, in the terminal and in an
  AI tool too, say what to do next without needing the app?
- Reviews: where the spec does not require the person's own yes, does the change go
  ahead, tell the person after and offer Undo, rather than ask them to review items
  one by one? A button they must press before the work starts is an ask too. Can
  each ask that remains be judged at a glance?
- Same everywhere: does the action behave and read the same from the web, the CLI and
  an AI tool? Does it also work on a fresh setup (the shared fake-home helper) that
  has none of the maintainer's own folders?
- Leftovers: are the old name and screen of anything this replaces gone? Do counts of
  the same thing agree everywhere they are shown?
- Look: in screenshots placed side by side with the screens and tabs around it, does
  the changed screen match their layout, borders and contrast, and is everything on
  screen something the person needs there?
- Words: is the text free of internal ids, paths and jargon, of one tool's name in
  copy meant for any tool, and of "Untitled"? Does English fit as the spec's wrap
  rules allow, at the widths they name and at 1280 and 2000 px?
- Desk: is every open PR and preview of this work on the Director desk (the
  maintainer's pinned status page, kept by leads; its link is in the lead's project
  notes) before the report is sent?

## Helper sessions

A lead that hands work to a helper session (on the maintainer's Mac through Remote
Control, or another agent) makes sure the helper's answer reaches the lead's thread.

- The helper writes its final report to a file first, then sends it to the lead. On
  the Mac the file is `~/Repos/sol-reviews/helper-reports/<date>-<topic>.md`. If its
  send tool is missing or fails, it says so on its last line and stops.
- A lead that hands work to the Mac sets its own check-in when it does, so the
  work never sits unseen; a missed report is looked into and said, not waited on.
- The lead closes the helper's connection only after reading the final report. A
  closed helper cannot be messaged, so if no report arrived the lead starts a new
  helper to read the report file back, and tells the maintainer the report is missing
  rather than saying nothing.
- The helper's brief says it does not answer the maintainer's messages; the lead does.
  After the connection is closed, the maintainer's messages in the thread reach only
  the lead. If the maintainer types into a finished helper's own window, the helper
  acts on nothing: it copies the message into its report file and replies only that
  the project thread will answer.
- Fable owns designs; Astra 6.3 (Codex, on the Mac) reviews them and big changes; Codex builds.
- The lead owns a helper's result (Codex often over-tests and over-engineers): it gives
  a narrow brief and cuts tests, unused abstractions and scope beyond what the brief,
  the spec and these rules require. Real review findings are fixed, or stated with the PR
  held; never dropped.
- A helper AI tool keeps its native login; never copy its login files into a temp home.
  Test only on a scratch daemon (`scripts/REFERENCE.md`, "Scratch runs").
- A helper whose step is refused by a safety check does not retry it or proceed on
  another agent's approval: it reports the step as one question, the lead asks the
  maintainer once, and restarts the helper only with the maintainer's own answer.
- Before it ends, a helper stops every server it started (scratch daemons, dev
  servers, preview builds) by the PID it recorded at start, checks the ports are free,
  and removes the worktrees it created, after the only-copy check under "Git and
  release". It never stops a server or removes a worktree it did not start, and its
  report lists what it stopped, removed and left.
- A session puts an untracked `IN-USE` file (its thread or session name, and the
  date) at the top of each worktree and data copy it creates, never commits it, and
  removes only folders whose `IN-USE` file names itself. The maintainer's Mac removes
  merged-looking worktrees by itself and spares one with an untracked file. A folder with another name in it, or with no marker,
  is someone else's: leave it and list it in the report. Never build by hand inside
  `~/.wenlan-dev/pr/`, which `scripts/dev-channel.sh` owns and cleans; use
  `dev-channel.sh try <PR>` or a folder of your own.

## CI time budget

The goal is a PR merged within 30 minutes of its last push. Limits live in
`.github/ci-time-budget.txt`; `scripts/ci_time_budget.py` checks them on every PR and
once a day against real runs.

- PR and merge-queue checks cover the core, the CLI, the MCP server and the web UI,
  on Linux. Desktop app, Windows and macOS checks run only when native code changes
  (`scripts/ci_native_lane.py`), on the main push after merge, and on the Release PR.
  Exception: `app-linux-compile` (docs/test-layers.md).
  Do not add a native check to every PR.
- A new CI job needs a line in the budget file, and that file waits for the
  maintainer's yes. Do not raise a limit to get a PR through; make the check faster,
  or move it to the main push after merge or to the release checks.
- A test that starts a daemon or a browser costs seconds on every PR. Before adding
  one, extend an existing test that already has that setup, and delete any test the
  new one makes redundant in the same PR.
- When the daily check reports a passed limit, the next thread that touches CI fixes
  the cause first: remove or merge slow tests, or split the job. Raising the limit is
  the maintainer's call.

## Writing changes

- Everything a person or AI does through an AI tool (MCP) or the CLI works fully without
  the app or web UI. The app may offer the same step, but it is never the only way;
  person-only confirms appear inside the AI tool where it can prove the person answered.
- A rare case the change cannot handle safely (a crash mid-write, an unusual permission,
  a concurrent edit) is refused with a clear reason and left untouched, with one test for
  the refusal. Add handling for it only when real use shows people hit it.
- Do not add compatibility code for state that no release ever produced; refuse it and
  say how to start over.
- Put setup that tests repeat (a fake home, tool folders, a scratch daemon) in a shared
  helper. Reuse or extend the helper instead of copying setup into a new test.

Hooks install automatically via `package.json`'s `postinstall`
(`scripts/install-git-hooks.mjs`) when you run `pnpm install`. The manual fallback for
a checkout without `pnpm install` is `git config core.hooksPath .githooks`. Do not
claim hooks are active without checking the current worktree.
Cloud threads skip `.claude/settings.json` hooks; guards they need live in CI.

## Repository invariants

- `wenlan-core` stays framework-agnostic: no Tauri or Axum dependencies.
- `wenlan-types` stays lightweight: its production dependencies are only `anyhow`,
  `serde`, and `serde_json`. Shared wire shapes live there; do not add `chrono`,
  `tokio`, or other heavy dependencies.
- `wenlan-server` owns HTTP framing and the single database writer. Business logic
  belongs in `wenlan-core`; the app and CLI use daemon APIs.
- MCP wrappers typed-deserialize daemon responses; do not pass arbitrary
  `serde_json::Value` envelopes through the boundary.
- Never hold a `tokio::sync::RwLock` guard across `.await`; snapshot state and drop the
  guard first.
- Canonical write-time enrichment routing: see `crates/wenlan-core/AGENTS.md` ("Core
  invariants").
- Dev and production use the same daemon port and data roots by default. Isolated tests
  that can create pages must isolate the daemon port, `WENLAN_DATA_DIR`, and the
  configured knowledge/page path, then verify the live daemon reports those scratch
  paths. For a scratch daemon, the CLI reads `WENLAN_HOST` (a full URL such as
  `http://127.0.0.1:17917`, not a port), `wenlan-mcp` takes `--origin-url`, and a
  `WENLAN_DATA_DIR` other than the installed app's root puts the default pages folder
  at `$WENLAN_DATA_DIR/pages`; such a daemon refuses a `knowledge_path` inside the
  real pages folder.
- Request defaults: `WENLAN_AGENT_NAME` supplies the CLI identity when no explicit
  agent name is given; `WENLAN_DEFAULT_SPACE` is an overridable CLI/MCP fallback, while
  the strict `WENLAN_SPACE` lock wins over both explicit and default values. With none
  of them, the CLI and the stdio MCP server use the Space their working folder points
  at (`wenlan_types::folder_space`); a test that must not pick one runs outside a
  repository whose folder name is a registered Space.
- Daemon recovery: on a connect failure to a loopback host the CLI starts the registered
  background service once and re-polls health before failing. `WENLAN_NO_AUTOSTART=1`
  turns that off — every test harness and CI job must set it so a run can never start the
  developer's daemon. The `autostart.off` marker file in the data root is the persistent
  equivalent (`wenlan background off` writes it).
- Preserve cross-platform behavior on macOS arm64, Linux x86_64/aarch64, and Windows
  x86_64. Read `docs/cross-platform.md` before changing platform conditionals or release
  matrices.
- For platform bugs, check the equivalent Windows, macOS, and Linux paths in
  the same change. Add regression coverage for each applicable platform; never
  treat one platform's pass as evidence for another, and report untested paths.

## Git and release

GitHub steps with no API or CLI (a social preview image, some repo settings) are done
by the agent through the maintainer's signed-in local browser, not handed to the
maintainer. Before saying a step needs a person, try the API, the CLI and that browser.

Coding agents do not open GitHub issues on their own. Put flaky tests, follow-ups,
and ideas in the PR description or the task's handoff instead. Open an issue only
when the maintainer asks for one in that task, or a workflow under
`.github/workflows/` opens it by design.

Use conventional PR titles because release-please uses the squash title for the
changelog. Version changes must keep `version.txt`, `.release-please-manifest.json`, the
workspace version, and the app version surfaces in lockstep; the existing verifier is
the authority.

Who merges: an agent enqueues its own PR once CI is green and an independent AI
reviewer (an agent that did not write the change) reports no open findings on the
final head. This covers fixes, polish, and building features or designs the
maintainer already approved; the screen-review rule above still applies to visible
changes. The maintainer judges the result on the live dev build, not by reading the
PR. Product direction, new features, and big design changes are decided by the
maintainer before work starts (a sketch first, then the maintainer's OK); without
that OK, do not build or enqueue them. Only these wait for the maintainer's explicit
yes at merge: the Release PR, deleting the maintainer's data, security changes
(saved keys, sign-in, team access), and anything posted outside the project. The `Maintainer gate` check decides
this from `.github/maintainer-gate.txt`, not from judgment: red means wait. The
independent reviewer adds the `needs-maintainer` label when a PR changes direction or
adds an unapproved feature; only after the maintainer's yes does the agent add
`maintainer-ok`. Never edit the rule file to get a PR through. Keep PRs small; split one that still has findings after 2 review rounds. New UI that is
finished and reviewed lands switched on. Only half-done work goes behind a switch that is
off by default; keeping finished UI off needs the maintainer's OK. When the maintainer reports a
merged change as wrong, revert it or fix forward the same day.

Before enqueueing, run `gh api repos/wenlan-app/wenlan/labels/merge-hold --jq .description`.
"Held until <time>", not yet passed: a release is going out; enqueue after, unless the
release thread named your PR. If reads keep failing, enqueue and say so.

PRs land on `main` only through the merge queue (`gh pr merge <number>` enqueues), so
never update a branch and rerun CI by hand to land it. Queue the Release PR alone and
last, only after the maintainer's yes, as `docs/RELEASING.md` describes.

Removing a worktree also removes its gitignored artifacts. Before cleanup, check for
the only copy of eval databases, model downloads, or other valuable caches and migrate
them to their documented external cache location.

## Documentation ownership

An `AGENTS.md` instruction must change agent behavior in that directory. Module maps,
environment-flag wiring, experimental receipts, benchmark statistics, and long-form
rationale go in the closest `REFERENCE.md` or existing `docs/` page. Link to them from
the short instruction file; do not copy them back into always-loaded context.
