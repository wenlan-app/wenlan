# AGENTS.md

Wenlan is a local-first agent memory system. `ARCHITECTURE.md` shows how the
parts fit together. Before reopening a big choice, read `docs/decisions.md`.

This page is a map plus the rules every session needs. A document named below is part
of these rules: read it when you reach the moment it is named for.

## Start here

|Work|Read|
|---|---|
|Business logic, storage, retrieval, enrichment|`crates/wenlan-core/AGENTS.md`|
|HTTP daemon and runtime workers|`crates/wenlan-server/AGENTS.md`|
|Desktop app and frontend|`app/AGENTS.md` or the closest nested `AGENTS.md`|
|Anything that changes what a person sees or how an AI tool behaves for them|`docs/DESIGN.md`, "Person and agent" (what is asked of a person, what the agent does), then `docs/ux/spec.md` (its first page; then agreed UX requirements with ids and tests)|
|Security review|`docs/threat-model.md`|
|React frontend (Tauri UI)|`app/ui/AGENTS.md`|
|Browser e2e tests|`app/e2e/AGENTS.md`|
|Browser-only preview harness|`tooling/preview/AGENTS.md`|
|Release, sidecar, and repo-inventory scripts|`scripts/AGENTS.md`|
|Eval fixtures and artifacts|`app/eval/AGENTS.md`|
|Rust eval runners and experiment design|`crates/wenlan-core/src/eval/AGENTS.md`|
|Test routing and CI layers|`docs/test-layers.md`|
|Platform and release work|`docs/cross-platform.md`, `docs/RELEASING.md`|
|Live daemon/app verification|`.claude/skills/run-wenlan/SKILL.md`, then the relevant verify/prove skill|

|When you are about to|Read first|
|---|---|
|Test live, show the maintainer a sketch, ask them to try something, or finish or report a change a person sees (a screen, wording, CLI output, an AI-tool reply) or one to rules, skills, sync, delivery, keys or lists|`docs/before-a-person-sees-it.md`|
|Call merged work done, or close its thread|`docs/how-we-check.md`, "After the merge"|
|Write a new rule for agents, or see a rule broken a second time|`docs/how-we-check.md`, "A check or a rule"|
|Hand work to a worker session, work as one, or start a design or a big change|`docs/workers.md`|
|Touch CI, or add a native check or a test that starts a daemon or browser|`docs/test-layers.md`, "CI time budget"|
|Rerun or quarantine an intermittent CI failure|`docs/ci-flake-policy.md`|
|Start a scratch daemon, CLI or MCP server|`scripts/REFERENCE.md`, "Scratch runs"|
|Write a test that runs the CLI or MCP server, or change how they pick their agent name, Space or daemon|`crates/wenlan-cli/REFERENCE.md`, "Request defaults and daemon recovery"|
|Share or free build folders, or a build stops on low disk|`docs/build-folders.md`|

Before the first task, read the person's Wenlan rules (`read_personal_rules`, layer `shared`);
if you can't, say so in your first reply and carry on.

## Build and verification

- The default Cargo workspace covers the five daemon crates; select the desktop app
  with `-p wenlan-app`. One `target/` per checkout, never shared across checkouts.
- During implementation, run the smallest test that exercises the changed behavior.
  Before publishing a stable head, run the affected-package and reverse-dependency
  closure: CI's planner selects it, or `WENLAN_PUSH_FULL=1 git push` runs it locally
  (pre-push is otherwise fast and non-compiling). CI is the required gate, and the full
  workspace suite is its backstop, not a per-worker or per-review step.
- Do not rerun an unchanged, trustworthy receipt without a concrete reason. A failing
  scripted check (tests, lint, build) gets three runs at most, local or cloud, each
  rerun after a fix; then stop and report the failing output to whoever handed you the
  work.
- Eval quality runs, live GPU smokes and deployed checks run only when the change or
  the requested evidence requires them.
- A missing fixture or unavailable gate is `unchecked`, never a pass.
- Hooks install on `pnpm install`; without it, run `git config core.hooksPath .githooks`.
  Do not claim hooks are active without checking the current worktree. Cloud threads skip
  `.claude/settings.json` hooks; guards they need live in CI.

## Before a person sees it

A change to what a person sees is not done on green tests. Walk the changed screens in
your own browser on a copy of real data, screenshot them, answer the questions in
`docs/before-a-person-sees-it.md`, and have an independent agent answer them again. A
report leads with the preview link, checked to be running the PR's latest commit. Rules,
skills, sync, delivery and keys work also runs the checks named there. A CLI or AI-tool
change answers the same questions on its real output. Changes nobody sees need no
screen. Walk Wenlan's own screens in the browser, and in its desktop app only for native
changes, and say why. This does not limit AI-tool checks.

What a check covers:

- AI tool: every surface we support, at least its CLI and its desktop app. Claude Code:
  the CLI and the Claude desktop app. Codex: the CLI and the ChatGPT desktop app.
- Wenlan UI: Wenlan's own desktop app and web UI. The maintainer may say "app UI" or
  "web". This is a separate check.
- A report names each surface that was tried and each one that wasn't.

## Real data, logins and worktrees

These apply in every session, cloud included.

- Agents never walk screens in the maintainer's connected browser: a page there is the
  maintainer and can answer their own confirms.
- Dev and production share a port and data folders by default. A test that starts
  or talks to a daemon, or can create pages, isolates the port, `WENLAN_DATA_DIR` and the
  pages path, and checks the daemon it reaches reports those, so it never reaches the
  real library.
- On a computer with a real library, a scratch command that writes AI-tool settings or
  starts a service (`wenlan setup`, `connect`, an AI tool's own CLI) runs only as
  `scripts/scratch-run.py <copy> -- <command>`. Never `source scratch.env` and go on:
  zsh does not stop when that file is missing, and the command then runs on the real home.
- Every test harness and CI job must set `WENLAN_NO_AUTOSTART=1`: without it, a CLI that
  cannot connect starts the developer's real daemon.
- A worker AI tool keeps its native login; never copy its login files into a temp home.
  Test only on a scratch daemon (`scripts/REFERENCE.md`, "Scratch runs").
- A worker whose step is refused by a safety check does not retry it or proceed on
  another agent's approval: it reports the step as one question, the lead asks the
  maintainer once, and restarts the worker only with the maintainer's own answer.
- Before it ends, a worker stops every server it started (scratch daemons, dev
  servers, preview builds) by the PID it recorded at start, checks the ports are free,
  and removes the worktrees it created, after the only-copy check under "Git and
  release". It never stops a server or removes a worktree it did not start, and its
  report lists what it stopped, removed and left.
- A session puts an untracked `IN-USE` file (its thread or session name, and the
  date) at the top of each worktree and data copy it creates, never commits it, and
  removes only folders whose `IN-USE` file names itself. The maintainer's Mac removes
  merged-looking worktrees by itself and spares one with an untracked file. A folder
  with another name in it, or with no marker, is someone else's: leave it and list it in
  the report. Never build by hand inside `~/.wenlan-dev/pr/`, which
  `scripts/dev-channel.sh` owns and cleans; use `dev-channel.sh try <PR>` or a folder of
  your own.

## CI time budget

The goal is a PR merged within 30 minutes of its last push. Do not add a native
(desktop app, Windows, macOS) check to every PR, and do not raise a limit to get a PR
through: `.github/ci-time-budget.txt` waits for the maintainer's yes. One finished push,
not several: test and review locally first, and put small changes on one subject in one
PR. We get 20 machines; 45 PRs in seven hours (2027-01-01) slowed every merge. The rest
is in `docs/test-layers.md`.

## Writing changes

- When the maintainer settles or corrects how the product behaves, whoever hears it writes
  the requirement and its check into `docs/ux/spec.md` in the same turn, before building and
  unasked (`docs/how-we-check.md`, "Settled decisions"). Done means that check passed.
- Everything a person or AI does through an AI tool (MCP) or the CLI works fully without
  the app or web UI. The app may offer the same step, but it is never the only way;
  person-only confirms appear inside the AI tool where it can prove the person answered.
- A rare case the change cannot handle safely (a crash mid-write, an unusual permission,
  a concurrent edit) is refused with a clear reason and left untouched, with one test for
  the refusal. Add handling for it only when real use shows people hit it.
- Do not add compatibility code for state that no release ever produced; refuse it and
  say how to start over.
- Simple design, five rules (sources: `docs/decisions.md`, 2026-12-31):
  - Build only what is needed today: a guessed need costs building, carrying and often
    repair. This never cuts tests or work that keeps the code easy to change.
  - Pick the simplest thing that works: it passes the tests, shows its intent, says each
    fact once and has the fewest parts, in that order.
  - Code that only looks alike is not the same fact: do not join it or generalize before
    the third case, because two cases do not show what they share.
  - Use something proven before writing our own, and prefer deleting to adding: proven
    tools fail in known ways, and every line or dependency we add is ours to maintain.
  - One home for every fact or rule; other places link to it. Two copies drift, and a
    reader cannot tell which one is right.
- A code comment says why, never restates the code.
- Put setup that tests repeat (a fake home, tool folders, a scratch daemon) in a shared
  helper. Reuse or extend the helper instead of copying setup into a new test.

## Repository invariants

- `wenlan-core` stays framework-agnostic: no Tauri or Axum (`deny.toml`; CI refuses them).
- `wenlan-types` stays lightweight: its production dependencies are only `anyhow`,
  `serde`, and `serde_json`. Shared wire shapes live there; do not add `chrono`,
  `tokio`, or other heavy dependencies.
- `wenlan-server` owns HTTP framing and the single database writer. Business logic
  belongs in `wenlan-core`; the app and CLI use daemon APIs.
- MCP wrappers typed-deserialize daemon responses; do not pass arbitrary
  `serde_json::Value` envelopes through the boundary.
- Clippy refuses a `tokio::sync::RwLock` guard held across `.await` (`clippy.toml`);
  snapshot state and drop the guard first.
- Canonical write-time enrichment routing: see `crates/wenlan-core/AGENTS.md` ("Core
  invariants").
- Preserve cross-platform behavior on macOS arm64, Linux x86_64/aarch64, and Windows
  x86_64. Read `docs/cross-platform.md` before changing platform conditionals or release
  matrices. For platform bugs, check the equivalent Windows, macOS, and Linux paths in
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
final head, named under "Independent review" in the PR by that reviewer itself, never
by the author (the queue checks the line; `docs/how-we-check.md` says who reviews). This
covers fixes, polish, and building features or designs the maintainer already
approved; the screen-review rule above still applies to visible changes. The
maintainer judges the result on the live dev build, not by reading the PR. Product direction, new features, and big design changes are decided by the
maintainer before work starts (a sketch first, then the maintainer's OK); without
that OK, do not build or enqueue them. Only these wait for the maintainer's explicit
yes at merge: the Release PR, deleting the maintainer's data, security changes
(saved keys, sign-in, team access), and anything posted outside the project. The `Maintainer gate` check decides
this from `.github/maintainer-gate.txt`, not from judgment: red means wait. Our logins
can merge around the checks and the queue as an admin: never do, unless the maintainer
says yes to that one merge. The
independent reviewer adds the `needs-maintainer` label when a PR changes direction or
adds an unapproved feature; only after the maintainer's yes does the agent add
`maintainer-ok`. Never edit the rule file to get a PR through. Keep PRs small; split one that still has findings after 2 review rounds; 3 at most (`docs/how-we-check.md`). Finished,
reviewed UI lands switched on; only half-done work hides behind an off switch.
Revert or fix a merged change the maintainer calls wrong the same day.

Before enqueueing, run `gh api repos/wenlan-app/wenlan/labels/merge-hold --jq .description`.
"Held until <time>", not yet passed: the last part of a release is running; enqueue
after it, unless the release thread named your PR. If reads keep failing, enqueue and say so.

When you stop a PR's test run on purpose, make the PR a draft in the same step: the
maintainer's list shows a stopped run as "Checks failed". Mark it ready once a new run is green.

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
