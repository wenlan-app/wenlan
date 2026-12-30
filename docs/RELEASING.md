# Releasing Wenlan (daemon side)

This document covers releases of the local runtime: `wenlan` CLI, `wenlan-server` daemon, `wenlan-mcp` connector, and shared crates (`wenlan-types`, `wenlan-core`). The desktop app (`app/` crate, AGPL-3.0-only) was folded into this monorepo on 2026-07-20; its bundle builds are the `app-bundle` (macOS), `app-bundle-windows` and `app-bundle-linux` jobs in `.github/workflows/release.yml`, alongside the daemon release. Developer ID signing and notarization are configured separately from the Tauri updater signature; see [code signing](code-signing.md). A local ad-hoc candidate is not evidence of the published bundle's signing status.

## How release-please works

Merge conventional commits to `main` through the merge queue (for example, `feat:`, `fix:`, or `chore:`; the squash commit takes the PR title). The `release-pr-maintenance` workflow opens or updates the Release PR, bumps the version, updates `CHANGELOG.md`, and merges the latest `main` into it once a day (13:00 UTC) and whenever it is run by hand. It does not run after every merge, so the Release PR's heavy checks run nightly and before a release instead of on each `main` push; between syncs the Release PR is usually behind `main`, which is expected. It sets `skip-github-release: true`: this path may maintain the PR but cannot create a tag or GitHub Release. Merging the Release PR cuts a release only after the trusted promotion gate binds that exact merge tree to the archives already built and tested by the PR. The gate then creates the exact `v*` tag, which triggers artifact-only publication in `release.yml`.

> This document is the canonical release procedure. Coding changes must preserve
> the conventional-title and synchronized-version rules in root
> [`AGENTS.md`](../AGENTS.md) "Git and release".

The `.release-please-manifest.json` is the canonical version source; check the pending version with `cat .release-please-manifest.json`. The release-please workflow syncs Cargo manifests, npm package manifests, plugin metadata, and pinned install URLs from `version.txt`. It also syncs the workspace `Cargo.toml` version on the release branch because release-please cannot reliably handle Cargo workspaces with the `simple` release type.

Standalone runtime archives are promoted without recompilation. Desktop bundles take their four sidecars from those same receipt-validated archives (`release-promotion.py download-assets`, then `scripts/stage-validated-sidecars.py`, with `WENLAN_SIDECARS_PREBUILT=1` so `prepare-sidecars.sh` refuses to compile), so the app ships the bytes the release candidate tested; only the app itself is compiled before packaging/signing. On 0.23.1 the sidecar compile was 34 of the macOS job's 58 minutes, 23 of Windows' 47 and 14 of Linux' 28. Their build steps set `TARGET_TRIPLE` to the same explicit `tauri build --target` value, which is where the hook finds the staged binaries (`target/<triple>/release`). The app's daemon therefore reports the Release PR head as its build commit, as the standalone daemon already does; its tree is the tagged tree. The offline Cargo regression in `scripts/ci-release-throughput.test.py` checks actual dependency freshness; production bundle time still requires a real release measurement.

macOS CI/preflight matrices, desktop publication, and Homebrew validation use the pinned ARM64 `macos-15` host. This replaces the retiring `macos-14` pool without changing the shipped architecture or asset inventory; see [cross-platform support](cross-platform.md) for the runner retirement source and runtime compatibility scope.

Config files:

- `release-please-config.json` — release type and version-bump behavior
- `.release-please-manifest.json` — current version
- `.github/workflows/release-pr-maintenance.yml` — maintains the Release PR nightly and on demand (`workflow_dispatch` on `main`); it has no tag, release, or lifecycle-label API path
- `.github/workflows/release-please.yml` — revalidates successful main CI and creates a tag only for a receipt-validated Release PR merge; it never touches the Release PR branch
- `.github/workflows/release.yml` — publishes the exact validated standalone archives on the receipt-derived `v*` tag; desktop app bundles still compile before signing and packaging

## Small and big releases

The maintainer agreed to this table on 2026-12-27. Every release passes the same checks, whatever its size; a big one passes more.

| | Small, such as 0.24.5 | Big, such as 0.25.0 |
|---|---|---|
| What is in it | Fixes and small improvements | One finished feature people would notice, such as GitHub sign-in and sync |
| Checks | All tests pass, [no promise got worse](#the-release-stop) than in the last version, and, once it is out, the published app installs and opens on a clean machine | The same, and an agent tries the feature start to finish on a real Mac and a real Windows PC, the maintainer tries it, and the website and release notes are ready |
| The maintainer approves | A short list of what changed | The feature after trying it, and the list |

- Ship a small release whenever it is ready. Never hold fixes for a big one: the unfinished feature stays switched off and the fixes go out.
- Agreeing to this standard approved no version. Each release still waits for the maintainer's own yes.
- A release goes up by the last number by itself. A big one needs the [version-steering](#version-steering-policy) change first.

## Before the Release PR

A release takes what is on `main`. Merging stays open while it is prepared; the time to a release is spent waiting, so do these side by side:

- **Name the list and a cutoff** when preparation starts, and send both to the other leads. A PR that is not merged by the cutoff goes in the next release; the release does not wait for it. Only a fault that must not ship moves the cutoff.
- **Write everything that needs no final build now**: the release notes, the website change, the install checks.
- **Start from what last night already tested.** Run `python3 scripts/mac_tests_proof.py --base origin/main`, read the last nightly full test (step 2 below) and the last nightly product check, and fix what they found before the cutoff, not after it.
- **Check the machines**: the maintainer's Mac needs 40 GB free to build `main`, and nothing heavy should run on it during the release stop's check.

Once the last change on the list is in, start these together: the hold, the Linux and Windows run on `main` unless one already covers it (step 2; about an hour), the release stop's check on the Mac, the real chats on that build, and the Release PR's sync and tests as soon as `main` is green (step 2). Ask the maintainer for the OK when the check and the chats have passed, without waiting for that run and the Release PR's tests: say they are still running, and that the release goes out only if they pass. Queue the Release PR when all of them are there.

## Releasing from its own branch

Approved on 2026-12-29 so that merges never wait for a release. **Not used for a real release yet**: rehearse it first, and use the steps below this section until one release went out this way. The checks are the same; only the branch differs, and there is no hold.

1. `python3 scripts/release_branch.py cut` starts `release` at `main`'s newest commit with green CI, or at `--at <sha>`. Many `main` runs are cancelled when the next PR lands; to cut at such a commit, rerun its CI first.
2. A fix goes to `main` first, then as a second PR with the same title and base `release`. The release notes file goes the same way.
3. Test that branch: `gh workflow run ci.yml --ref release` when it needs new macOS tests, and on the maintainer's Mac `dev-channel.sh release-check release`, in the background.
4. `python3 scripts/release_branch.py check`, then `gh workflow run "Release PR Maintenance" --ref release`. Queue that Release PR last, after the maintainer's yes. Its tag follows by itself.
5. Once published, `python3 scripts/release_branch.py return` makes the branch that gives `main` the new version. Open its PR, then delete `release`.

A fix that reached both branches appears again in the next changelog; take it out there by hand.

## Merging the Release PR

Hold other merges for the last part of a release only, without being asked: from when the last change on its list is in until the Release PR has landed and its `v*` tag exists. The release is built from the tag, so later merges cannot change it. The hold is the description of the `merge-hold` label, which every session, also one that never sees your messages, reads before it enqueues (`AGENTS.md`, "Git and release"). The label is never put on a PR.

- **Set** it when the last change on the list has merged, with an end time in UTC after the release should be locked, usually 3 hours ahead, or 6 when the macOS tests must run again: `gh api -X PATCH repos/wenlan-app/wenlan/labels/merge-hold -f description="Held until 2026-01-31T18:00Z for v0.0.0"`. If the release runs longer, set a later time before that one passes.
- **Clear** it once `git ls-remote --tags origin v<version>` shows the tag, or as soon as the release is called off: the same command with `description="Merging is open"`. If publishing then fails because of the product's code, the fix ships as the next patch version, with whatever merged since; first move the failed Release PR's label from `autorelease: pending` to `autorelease: tagged`, or no new Release PR opens. A fix to the release workflow alone finishes the same version ([recovery](#recovering-an-unavailable-tag-trigger-release)).
- During a hold, only the Release PR and the PRs the release thread names are enqueued. When the hold starts, the release thread tells the other leads, and asks them to start no test runs until it ends: GitHub runs 20 of our jobs at once, and the release's tests need most of them. Publishing needs those machines too, so from the tag until the release is `releases/latest`, start no manual full run and test at most two PRs at once. When a publishing job still waits for a Linux or Windows machine after two minutes, stop PR runs until it has one: 0.24.4 was finished, but its last step, one minute long, waited five minutes behind our own tests.
- **A run you stop on purpose must not look like a failure.** The maintainer's list shows a stopped run as "Checks failed", but not on a draft. Turn that PR into a draft in the same step (`gh pr ready <number> --undo`; in a cloud session, `gh api -X POST repos/wenlan-app/wenlan/pulls/<number>/ccr/convert_to_draft`), and tell its thread if the PR is not yours. After the hold, start its run again, at most two PRs at once until the release is out, and mark it ready once the run is green. Neither switch starts the tests by itself.
- A hold nobody clears ends by itself at its time. It asks sessions to wait; it does not block the queue, so in step 1 still check that the queue is empty and that no other open PR has auto-merge on.

`main` merges through GitHub's merge queue (see [Multiple merge-ready PRs](ci-flake-policy.md#multiple-merge-ready-prs)). The Release PR goes through it too, but by itself and last:

1. Land every other PR meant for this release first, and let the queue empty. Then compare that build with the last release as [How we check our work](how-we-check.md#before-a-release) says; its paid runs need the maintainer's yes. Once the maintainer's Mac runs that build, also start [the release stop](#the-release-stop)'s check there.
2. Check the tests. macOS: `python3 scripts/mac_tests_proof.py --base origin/main` must exit 0 ([the macOS tests](#the-macos-tests)). Linux and Windows must have passed on everything since the last release. Each `main` push tests only its own changes, a docs-only push tests nothing, and a later green push does not make up for a cancelled or failed one. The nightly full test (`nightly-full-test.yml`) covers everything up to the commit it ran on, so look only at the pushes after the last green one: `gh api "repos/wenlan-app/wenlan/actions/workflows/ci.yml/runs?event=workflow_dispatch&branch=main&status=success&per_page=1" --jq '.workflow_runs[0] | .head_sha, .created_at'`. If any code push since then was cancelled, failed or skipped those tests, run `gh workflow run ci.yml --ref main -f macos=false` (every Linux and Windows job, about an hour) and wait for it to pass. Do not sync the Release PR while `main`'s own CI run on its head commit is still going, even a docs-only one: the Release PR reuses that run's result only if it is already green, and otherwise repeats every Linux and Windows test itself. `GITHUB_TOKEN="$(gh auth token)" python3 scripts/release-promotion.py verify-main-ci --repository wenlan-app/wenlan --sha "$(gh api repos/wenlan-app/wenlan/commits/main --jq .sha)"` exits 0 once it is green. Then sync the Release PR with the current `main` head by hand: `gh workflow run "Release PR Maintenance" --ref main`. Then wait for its PR CI and the **Release Candidate Observer** to pass on that final head. The same manual run also opens the Release PR when none exists yet: after a release, the next Release PR appears only at the next nightly or manual run, and a nightly run that lands before `finalize-release` has moved the labels may not open it.
3. With nothing else queued, add it with `gh pr merge <number> --match-head-commit <head-sha>` or **Merge when ready**.

The Release PR's receipt binds its exact head tree. If another PR lands first or is queued ahead of it, its queue entry has a different tree, and `detect-changes` drops it from the queue before anything reaches `main`. Run the sync again and repeat step 2. The same applies if the nightly run (13:00 UTC) moves the Release PR head while a release is in progress. GitHub can delay or skip scheduled runs, so never rely on the nightly sync before a release: step 2's manual run is the one that counts.

For a release queued alone on its proven base, the read-only queue gate runs from the immutable base checkout. It revalidates the canonical release-only diff, exact queue/candidate tree, the current base's successful main CI (when the candidate skipped the base proof and ran the complete matrix itself, the base must still be green by queue time: main runs lanes a Release PR never selects; a still-running base blocks the entry until it finishes), exact successful candidate CI/check suite, and newest closed observer receipt and asset metadata. Only this complete proof permits reusing the candidate checks instead of running the ordinary matrix again. Missing, stale, expired or conflicting evidence fails the queue; ordinary PRs retain their normal matrix. A base predating the queue verifier uses the full matrix for bootstrap. The queue gate cannot create a main promotion receipt or a tag; main freshly revalidates the release after merging.

After it lands, main CI picks up the receipt, **Release Please** creates the `v*` tag, and the tag starts `release.yml`. Merging the Release PR publishes to GitHub Releases, crates.io, npm, the Homebrew tap, and GHCR, so check [Required secrets](#required-secrets) and the npm trusted publisher before queueing it.

### The macOS tests

GitHub is often short of Macs, so the macOS tests run once a night on `main` (`nightly-full-test.yml`), not after merges and not in the Release PR. The Release PR still builds the macOS download and checks that it starts, and publishing still packages the app and tries both Homebrew formulas on a Mac.

No version lands without a recent night in which every macOS test passed. The merge queue enforces it (`maintainer gate`, which runs `scripts/mac_tests_proof.py` from `main`) for any PR that changes `version.txt`:

- **Recent** means the run was first started within the last 48 hours, on a commit that is part of the release. A restart does not make it younger.
- **A job that got no Mac is not a pass.** GitHub's shortage stops such a job after about 15 minutes; `ci-runner-retry.yml` starts it again up to five times. If it still got none, that night does not count, and only an older green one that is still recent does.
- **A test that failed blocks the release**, whatever an older night says, until a newer run passes.
- **Code written for macOS that merged after that night** (`target_os = "macos"`, launchd, the background service and icon code) needs a new run. In December 2026 that was about one release day in five.

When it is red, run `gh workflow run ci.yml --ref main` and wait. That takes 2.5 to 4.5 hours by day, so read the result when preparation starts, not at the end. What stays open: shared code merged after that night that breaks only on a Mac can ship. The maintainer chose that on 2026-12-26 for shorter releases.

### The release stop

No version lands when a promise in the [one-page spec](ux/spec.md) got worse since the last release, or its check could not run, unless the maintainer says so. The merge queue enforces it (`maintainer gate`, which runs `scripts/release_stop.py` from `main`) for any PR that changes `version.txt`.

1. The nightly check on the maintainer's Mac makes this comparison every night, for the build that is live then. If `python3 scripts/release_stop.py` (step 3) already accepts that result, skip this step. Otherwise, on that Mac: `~/.wenlan-dev/dev-channel.sh swap`, and once `status` shows `main`'s last commit live, `~/.wenlan-dev/dev-channel.sh release-check` (about an hour and a half, beside the other release steps; not between midnight and 5 AM, nor while the nightly check still runs: it needs the same ports). It runs the same product check, the same day, on the last release's published build and then on `main`'s build, and posts `product-check/release` on that commit: green, or the ids of the lines that got worse or were not checked. A promise line that has no check yet never stops a release; a check that exists and gave no result on either setup does, as does one that gave a result last time and none now, or that found a fault nothing earlier can be compared with. When the last release cannot open today's library because its format is newer, both builds are also tried on the newest backup in an older format (up to an hour and a half more). A flaw both show there is not new; one that only today's library shows still counts. Without such a backup the person's setup is judged by the nights before. One exception: the background writes no page while someone uses the Mac, so `background-page` not tried for that reason never stops one.
2. The result counts while `main` holds the same product: later commits may change only `docs/`, `.github/`, root Markdown files and `AGENTS.md` files. Anything else needs a new run.
3. Before queueing the Release PR: `python3 scripts/release_stop.py --base origin/main --version <version> --key .github/release-exception.pem` says what the queue will say.

When it is red, fix the cause and run it again. Only the maintainer can release anyway: `bash scripts/release-exception.sh <version>` on their Mac shows what got worse and asks for Touch ID or the Mac's password. The signature covers that version, commit and result only. An agent may start the command after telling the maintainer what got worse, and never answers the prompt. The key is made once with `scripts/release-exception.sh --setup`; its private half cannot leave that Mac. Agents share the maintainer's GitHub sign-in, so the green mark itself is a record, not a proof: never post one by hand.

## Manual version override

For a hotfix, first release, or version correction, use the version script on a branch:

```bash
bash scripts/bump-version.sh 0.2.0
```

This updates workspace Cargo versions, npm package manifests, plugin metadata, and pinned plugin URLs. Review the diff and send it through the normal Release PR CI, observer, merge, and promotion path. Do not manually push a release tag: a tag without the exact main-promotion receipt has no validated archive identity and `release.yml` fails closed. For a normal transient publication failure, rerun only its failed jobs; do not select an artifact named "latest". `ci-runner-retry` does that by itself when the only failures are jobs GitHub gave no machine, or desktop app jobs whose machine died while they fetched or compiled: up to five times. It does it once, after the first try, when a desktop app job failed by itself in that part. Anything that stops while it signs, notarizes or publishes waits for a person.

## Recovering an unavailable tag-trigger release

If a merged Release PR has a valid closed observer receipt but its historical tag-trigger workflow cannot be rerun (for example, a GitHub REST-version regression in the old workflow), first merge the release-recovery workflow fix to `main`. Then dispatch **Release** from `main` with all four exact values from the receipt and the successful Release PR CI run:

```bash
gh workflow run Release --repo wenlan-app/wenlan --ref main \
  -f release_sha=<40-character-merged-release-sha> \
  -f release_tag=v<receipt-version> \
  -f source_run_id=<successful-release-pr-ci-run-id> \
  -f source_run_attempt=<successful-release-pr-ci-attempt>
```

The read-only resolver freshly proves the release merge, tree, version, closed-receipt artifact digest, and source run/attempt against those inputs. It requires `main` to remain the default control branch and the Release PR to still have `autorelease: pending` but not `autorelease: tagged`. Only then does a separate no-checkout job, with a dedicated `contents: write` grant and the sole tag-writing authority, create or verify the lightweight tag at `release_sha`. Every source/publish checkout uses that resolved SHA, not the tag name or the current `main` commit. The `GITHUB_TOKEN` tag does not start a second tag workflow; the dispatch run continues the existing artifact-only publication DAG. A stale, mismatched, already-tagged, or ambiguous release fails before creating or using a tag.

## Version consistency gate

Release PR CI validates that the proposed version is synchronized across `version.txt`, workspace Cargo, npm package manifests, and plugin metadata before producing archives. The observer independently verifies the strict release-managed diff and version policy. The tag workflow rechecks the receipt-derived tag, version, commit, and asset inventory before publishing; it never repairs drift or rebuilds different bytes.

## Validated release-candidate promotion

The Release PR no longer waits on main. When it is classified, the exact base main commit's push CI must already have succeeded for the candidate to omit the duplicate debug/test lanes; if that run is still pending or failed, the candidate is classified untrusted at once and runs the complete matrix on its own tree, so a slow or red main costs one full Release PR run instead of hours of waiting (12-10: the base proof waited 90 minutes and then failed on a pending main). With a green base the proof passes immediately. The proof job keeps its old bounds as a backstop: it waits at most 90 minutes, with a 95-minute job limit. This includes the main workflow's concurrency wait as well as execution: the former 40-minute window could expire while a healthy main run was still queued or running. A pending, failed or ambiguous main run never counts as a pass. This budget prevents the measured timeout race; it does not shorten the underlying main checks or guarantee against all future scheduling delays.

The exact same-repository `release-please--branches--main` PR builds and smoke-tests the six canonical final archives once during `release-preflight`. Before CI omits duplicate base-tree Rust tests, Clippy, canonical acceptance, contract integration, or platform compiles, it requires two independent proofs: the release validator's exact owner/repository/branch identity, current-`main` base, closed release-managed path set, unchanged Git modes, and canonical version-only transforms; and a read-only control-plane check that the exact base SHA's unique active `ci.yml` push run on `main` completed successfully. These proofs run from immutable base code. Any API, parse, identity, path, content, run, or workflow uncertainty fails closed; a lookalike branch never grants a skip. Release-managed plugin/npm/docs/version checks and all four shipped-target preflights remain required. The base-CI proof and preflights run in parallel, so safety does not serialize the release critical path. Those hostile-PR outputs are named by source run, producing attempt, and target. A separate default-branch `workflow_run` observer checks out trusted default-branch code, has read-only permissions, treats every downloaded byte as untrusted data, and verifies the upstream CI identity through the Actions API. GitHub can rerun only failed or selected jobs, so a successful terminal run may legitimately contain target artifacts from different attempts; the attempt jobs API also re-emits inherited jobs with the new attempt number. The observer therefore indexes the attempt-scoped artifacts first, selects each target's newest available artifact, then requires the exact matrix job on that artifact's attempt to have completed successfully and requires its embedded manifest attempt to agree. The terminal source run must itself be successful, so a genuinely failed rerun cannot fall back to an older artifact. It then reconciles the Release PR and strict version-only diff, checks the exact four-wrapper/six-asset inventory, hashes every layer, and safely inspects each archive without executing it. To tolerate the merge/observer scheduling race, it accepts either the still-open Release PR or a merged Release PR whose merge tree is byte-for-byte the candidate head tree; a closed-unmerged PR or different tree fails.

A passing observer uploads the exact six inspected files as `validated-release-assets-{source-run}-{source-attempt}-{observer-run}-{observer-attempt}` and closes a receipt over the upload action's artifact ID and SHA-256 digest. Both observer outputs are retained for 30 days. The receipt artifact name, `validated-release-receipt-{source-run}-{source-attempt}`, is deliberately only a locator. On an observer rerun, `upload-artifact` replaces this source-only locator with a new immutable artifact ID because GitHub requires artifact names to be unique within one workflow run. Consumers still distrust the name: they require the exact active observer workflow identity and newest terminal attempt, then validate the closed schema, artifact ID/digest, and source/observer identities. Semantically conflicting evidence fails the release instead of letting the consumer choose whichever one passes.

On the Release PR merge, main CI waits up to 12 minutes for this small closed receipt. The gate reuses the single commit-to-PR association snapshot that identified the release branch; it does not immediately repeat GitHub's eventually consistent association query and risk contradictory results just after a squash merge. If that index is initially empty, an exact release squash title can recover only its embedded PR number, after which the same full PR identity, merge SHA, file inventory, check, tree, and receipt proof remains mandatory. Ordinary commits without that release identity stay on the normal CI path without waiting. A release-like merge with missing, invalid, expired, or conflicting evidence fails closed; it cannot silently fall back to a full rebuild or ordinary release-please behavior. For valid evidence, the successful `detect-changes` execution emits `main-release-promotion-receipt-{main-run}-{producer-attempt}`, bound to the exact main SHA/tree, source CI run/attempt, observer run/attempt, validated-assets artifact ID/digest, PR, version, and tag. A failed-jobs-only rerun may leave that producer in an earlier attempt; the later `release-please` workflow therefore validates the terminal successful main run, locates the receipt's claimed producer attempt, proves that exact `detect-changes` job succeeded in that attempt, and freshly revalidates the receipt before it creates the exact tag. Future, failed-producer, or semantically conflicting receipts fail closed.

Release PR maintenance uses the fixed `release-pr-maintenance-main` concurrency group with `queue: max`, so a scheduled run and a manual run never write the release branch at the same time, and a newer pending run cannot replace an older one. Receipt routing and validated tagging retain the separate fixed `release-please-main` group, so ordinary maintenance cannot displace a pending tag operation. `release-please-config.json` keeps package-level `always-update: true` so the action refreshes a pending proposal whenever it has a release change, but that option alone does not move the PR for a changelog-inert commit such as `ci:`. After the action, maintenance therefore ignores its optional PR output and independently requires zero or one exact open, non-draft, owner-authored, same-repository `release-please--branches--main` PR against `main`. Zero safely skips; multiple or mismatched identities fail. A trusted default-branch synchronizer checks out the resolved immutable head SHA with `RELEASE_TOKEN`, merges the latest `origin/main` without rebasing, runs the trusted version sync, and always performs the exact normal push `HEAD:refs/heads/release-please--branches--main`. A moved or deleted branch fails before that push, and any remaining race is rejected by the non-force push. That token-authenticated update automatically triggers candidate PR CI. Running the action in its official PR-only `skip-github-release` mode, including on the first nightly run after a Release PR merge, does not create the tag or move the pending lifecycle to tagged. Those mutations remain exclusively in the successful-main receipt path and the final publication job.

The closed receipt is an internal chain-of-custody record, not a Sigstore attestation or third-party provenance statement. Its trust comes from the default-branch workflow code, exact GitHub workflow/run identities, immutable artifact IDs, and verified SHA-256 digests. This design follows GitHub's warning that `workflow_run` can receive secrets and write tokens even when its source run cannot, so the observer is kept read-only and never executes candidate bytes.

Official behavior relied on by this design:

- [GitHub `workflow_run` security and default-branch behavior](https://docs.github.com/en/actions/reference/workflows-and-actions/events-that-trigger-workflows#workflow_run)
- [GitHub rerunning failed or selected jobs and run-attempt semantics](https://docs.github.com/en/actions/how-tos/manage-workflow-runs/re-run-workflows-and-jobs)
- [GitHub REST API for the jobs in one workflow-run attempt](https://docs.github.com/en/rest/actions/workflow-runs?apiVersion=2026-03-10#get-jobs-for-a-workflow-run-attempt)
- [GitHub Actions artifact REST metadata and exact-name query](https://docs.github.com/en/rest/actions/artifacts?apiVersion=2026-03-10)
- [GitHub `push` event commit SHA semantics](https://docs.github.com/en/actions/reference/workflows-and-actions/events-that-trigger-workflows#push)
- [GitHub workflow-trigger behavior for `GITHUB_TOKEN`, GitHub Apps, and PATs](https://docs.github.com/en/actions/how-tos/write-workflows/choose-when-workflows-run/trigger-a-workflow#triggering-a-workflow-from-a-workflow)
- [GitHub concurrency groups and queued-run behavior](https://docs.github.com/en/actions/how-tos/write-workflows/choose-when-workflows-run/control-workflow-concurrency)
- [GitHub REST API for reading an exact tag ref](https://docs.github.com/en/rest/git/refs?apiVersion=2026-03-10#get-a-reference)
- [GitHub REST API permissions for creating a historical tag ref](https://docs.github.com/en/rest/git/refs?apiVersion=2026-03-10#create-a-reference)
- [GitHub REST API for filtering workflow runs by event and head SHA](https://docs.github.com/en/rest/actions/workflow-runs?apiVersion=2026-03-10#list-workflow-runs-for-a-workflow)
- [GitHub REST API for cancelling the exact duplicate workflow run](https://docs.github.com/en/rest/actions/workflow-runs?apiVersion=2026-03-10#cancel-a-workflow-run)
- [`upload-artifact` immutability, replacement semantics, artifact ID/digest outputs, and retention](https://github.com/actions/upload-artifact)
- [`upload-artifact` same-run artifact-name uniqueness](https://github.com/actions/upload-artifact#not-uploading-to-the-same-artifact)
- [Release Please's `skip-github-release` split between PR creation and tagging](https://github.com/googleapis/release-please-action#configuration)
- [Cargo publish packaging, verification, upload, and `--dry-run` semantics](https://doc.rust-lang.org/cargo/commands/cargo-publish.html)

## Release notes

The release publishes its notes itself, so nobody edits the public release page
afterwards. Before the Release PR is queued, merge the reviewed highlights for
that version to `main` as `docs/release-notes/<version>.md`, named for the
Release PR's version (for example `0.23.3.md`). Start the
file with `## Highlights` (by convention); it must not contain its own `## Install` or
`## What's Changed` heading, which the workflow refuses. Merge it before the
last Release PR Maintenance dispatch, like any other change in the release. The
maintainer's yes on the Release PR covers these notes: show them the file with
that ask. Without the file the notes are the generated changelog alone.

## What the release workflow does

The receipt-derived `v*` tag normally triggers `.github/workflows/release.yml`. A constrained `workflow_dispatch` recovery runs from current `main` but accepts only a fully specified historical release SHA, tag, and Release PR CI run identity. `resolve-promotion` is read-only and checks out its immutable control SHA (`${{ github.sha }}`); it fresh-validates the exact receipt chain before the isolated tag-binding job may create a lightweight tag. GitHub requires Workflows write when a new ref targets a historical commit whose workflow files differ from the default branch, and `GITHUB_TOKEN` cannot receive that permission, so recovery confines `RELEASE_TOKEN` to that one exact ref POST (its only other `release.yml` use is the REST-only release-as cleanup step in `finalize-release`, which needs a PR whose CI actually triggers). The PAT-created tag necessarily emits a second, legacy `push` run. Before any publication continues, recovery finds the unique run by workflow path, event, tag, and SHA, cancels it with the job's separate Actions-write `GITHUB_TOKEN`, and confirms its terminal `cancelled` result. Missing, pre-existing, or multiple matching runs fail closed. Every other source checkout is pinned to `${{ env.RELEASE_SHA }}`, never to the mutable tag name or current `main`, and every publication boundary re-reads the live tag ref and requires it still to equal that resolved SHA. `promote-assets` downloads the one receipt-bound `validated-release-assets-*` artifact by exact ID and digest, safely extracts its six archives, and verifies every archive size and SHA-256 from the closed receipt. There is no `cargo build`, toolchain setup, cache restore, or source checkout that could produce different release binaries. Short-lived artifacts used only inside this trusted workflow (`release-promotion-plan-{run}`, Homebrew inputs, Docker inputs, and per-architecture digest receipts) deliberately use stable run-scoped names with `overwrite: true`: a full rerun replaces the old immutable artifact with a new ID, while a failed-jobs-only rerun can reuse a successful producer. These names are retry locators, not trust anchors; the run's concurrency is serialized and downstream steps still strictly parse the plan, verify the closed receipt and archive hashes, or inspect the registry digests before public promotion.

`prepare-release` immediately places a new GitHub Release behind a prerelease gate, or refreshes an existing prerelease during a retry, and checks that `7xuanlu/homebrew-tap` is anonymously readable and its credential exists. An existing stable release is never incrementally filled: the workflow fails closed, because a partial public release cannot be made safe by uploading whichever assets happen to be missing. Recover a failed publication by rerunning its failed jobs while the release remains a prerelease. Package publishing and per-architecture runtime-image work can then fan out from the same verified archive directory. The Docker image copies the already validated `wenlan-server` from the matching Linux archive into a digest-pinned distroless runtime base; it does not compile or strip it. Before registry login/push, each architecture is loaded locally, checked for exact binary hash, numeric non-root user, environment and entrypoint, writable `/data`, architecture, and successful health/store/search behavior. Public GHCR manifests and `latest` remain behind the full publication barrier. Only after all channels succeed does `finalize-release` promote the GitHub prerelease and transition the Release PR label by adding `autorelease: tagged` before removing `autorelease: pending`. Before that promotion, `finalize-release` publishes `SHA256SUMS` (one `sha256sum -c` line per asset, from GitHub's recorded digests) to the release, and `install.sh` verifies against it.

1. Resolves and validates the exact main-promotion and closed candidate receipts.
2. Downloads the receipt-bound validated assets once and verifies all six archive digests and sizes.
3. Creates or refreshes the gated GitHub prerelease and release notes (reviewed highlights from `docs/release-notes/<version>.md` when present, then the generated changelog and install steps); an existing stable release fails closed.
4. Uploads the already tested standalone archives to the gated GitHub prerelease. Each of these uploads, and each desktop app upload, stops after two minutes and is tried again twice, with more time (`scripts/upload-release-asset.sh`).
5. Publishes `wenlan-types` and `wenlan-mcp` to crates.io. Each real `cargo publish` retains Cargo's package-build verification; there is no duplicate preflight `--dry-run` compilation. `scripts/publish-crate.py` first checks the exact sparse-index name and version, then performs a short bounded visibility check. If Cargo reports its documented post-upload index timeout, the helper accepts the immutable version only after that same exact index proof; otherwise it preserves Cargo's failure. A missing registry token fails unless the exact version is already present.
6. Publishes `wenlan-mcp` and `wenlan` to npm.
7. Updates the public Homebrew tap for `wenlan` and `wenlan-mcp`, then anonymously taps, installs, and runs both formula tests on macOS arm64.
8. Builds runtime-only GHCR images from the exact validated Linux server binaries, proves binary equality and runtime behavior, then publishes the multi-architecture version manifest and, for stable tags only, moves `latest`.
9. Promotes the GitHub prerelease and moves the Release PR lifecycle from pending to tagged.

Once the release is `releases/latest`, install what was published on a clean Mac: `gh workflow run first-run-gauntlet.yml --ref main -f release_tag=vX.Y.Z -f channels=macos-app` (about 3 minutes once it has a machine; leave `channels` out for every platform). It installs the app, opens the menu bar panel, edits a page and removes everything again. GitHub drops the job when no Mac came free in 15 minutes: start it again, best between 8 PM and midnight Pacific. A dropped or skipped run is not a pass.

The complete four-target Rust compilation and archive smoke happen only once, in Release PR CI. Those shipped-profile builds use `lto = "off"`: Cargo documents that `false` still performs thin local LTO, while `"off"` fully removes that unnecessary link pass; the explicit `codegen-units = 16` matches Cargo's non-incremental default. A release-sensitive main push retains only the Windows release-profile build so it can warm the one expensive target cache that CI persists; CI-only pushes skip that unrelated work, and a validated Release PR merge downloads only a small receipt. GitHub cache entries are immutable, so any shipped release-profile or target-layout change must rotate the `release-vN` shared key; the first successful release-sensitive main run then seeds the new schema. If that Windows restore is coherently cold, CI waits 25 seconds and makes one pinned restore-only retry before selecting four Cargo jobs for an exact restore, three for a fallback, or two when it remains cold; partial state fails closed. The manual P6 receipt records requested and observed cache state separately: Windows proves coherent filesystem state, while non-Windows restore-only rows report an exact key hit or the honest `fallback-or-miss` ambiguity exposed by the pinned cache action, never the requested label as measured fact. Its Linux/macOS static-ORT build remains online because `cargo fetch` cannot prefetch the native archive downloaded by `ort-sys`'s build script; Windows remains Cargo-offline after its runtime is staged explicitly. The tag workflow downloads the validated asset bundle once rather than compiling four targets again. The expected release critical path is therefore external registry publication, Homebrew installation, and runtime-image smoke—not duplicate Cargo work. Every remaining external publication job now has an explicit 10–20 minute bound (the reconciled crates.io job is 15 minutes) instead of GitHub's six-hour default. If release time regresses, inspect those job durations separately before changing test coverage or weakening artifact validation.

Release workflow changes have static mutation-tested contracts in `scripts/release-workflow-contract.test.py`, but external registries and a revised job DAG are proved end-to-end only by the next real tag. Do not cite an older successful tag as evidence for a newer workflow topology.

`wenlan-mcp` lives in this monorepo under `crates/wenlan-mcp` and shares the workspace Apache-2.0 license.

Nothing is notified when the prerelease flag clears: both Claude channels follow `main`. The Claude Code marketplace (`.claude-plugin/marketplace.json`) sources `plugin/` by `git-subdir` with no `ref` pin, and the Claude plugin directory submission follows the `claude-plugin-directory` branch, which `publish-directory-plugin.yml` refreshes from `tooling/plugin-directory/` after each merge that changes it, so each channel picks up a release on its next sync. The version-bearing files inside `plugin/` (the `plugin.json` version, the exact `npx -y wenlan-mcp@<version>` pin in `plugin/scripts/wenlan-mcp-runner.sh`, the install tag in the setup skill, and the two setup pins in `plugin-codex/overlay.json` that the Codex skill generator reads) are rewritten by `scripts/bump-version.sh` on the Release PR and checked by `scripts/validate-versions.sh`; they are the only release-time sync the plugin needs.

## Required secrets

Configure these in repository Settings → Secrets and variables → Actions:

| Secret | Purpose |
| ------ | ------- |
| `CARGO_REGISTRY_TOKEN` | Publishes `wenlan-types` and `wenlan-mcp` to crates.io. Create it under crates.io Account Settings → API Tokens. |
| `RELEASE_TOKEN` | Fine-grained PAT owned by `7xuanlu`, with resource owner `wenlan-app` and access to `wenlan-app/wenlan`. It needs contents:write and pull-requests:write; tag recovery also needs workflows:write. It updates the Release PR and creates the validated tag; unlike `GITHUB_TOKEN`, its pushes trigger downstream workflows. The release scripts accept only Release PRs authored by `7xuanlu` (`RELEASE_AUTHOR`) in a repository owned by `wenlan-app` (`RELEASE_REPO_OWNER`), so a token from another account opens a Release PR they reject. |
| `HOMEBREW_TAP_TOKEN` | Fine-grained PAT with contents:write on the public `7xuanlu/homebrew-tap` repository, which stays under the personal account. The workflow verifies anonymous clone/install separately. |
| `GITHUB_TOKEN` | Built in. Reads workflow and artifact identity, uploads GitHub release assets, and publishes `ghcr.io/wenlan-app/wenlan-server`. No setup is needed. |
| `APPLE_*`, `TAURI_SIGNING_PRIVATE_KEY*` | Developer ID signing, notarization, and the updater signature for the desktop app. See [code signing](code-signing.md). |
| `SIGNPATH_*` | Windows Authenticode signing through SignPath. Without them, Windows assets ship unsigned. Once the repository variable `SIGNPATH_ACTIVE` is `true`, missing secrets fail the release instead. Keys for a test signing go in the `signpath-test` environment as `SIGNPATH_TEST_*`, never here: `signpath-test.yml` reads them and releases cannot. |

npm needs no secret. `publish-npm` uses npm trusted publishing (OIDC, `npm publish --provenance`), so each package's trusted publisher on npmjs.com (`wenlan` and `wenlan-mcp`) must name the repository `wenlan-app/wenlan` and the workflow `release.yml`. A mismatch fails only at publish time, after crates.io may already have the new version.

Before merging a Release PR, verify the tap is public without credentials:

```bash
GIT_TERMINAL_PROMPT=0 git ls-remote https://github.com/7xuanlu/homebrew-tap.git HEAD
```

If this fails or prompts for credentials, make the tap public before cutting the tag. The release preflight stops while the GitHub release is still a prerelease and before crates.io, npm, or GHCR promotion.

## Version-steering policy

Moved out of the root `AGENTS.md` — an agent needs these only at release time.

**A deliberate minor or major is a config change, not a commit-message trick.** Add `"release-as": "0.16.0"` under `packages["."]` (or switch `versioning`), merge it to main, and let release-please open the PR. Never rewrite history to steer a version bump. The override is one-shot by intent but release-please never removes it, so after the stable release lands, `finalize-release` opens the removal PR automatically — merge it. Two guards make a forgotten or failed cleanup safe: the candidate validator rejects a `release-as` that does not advance past the released base version, and the cleanup step is rerun-safe (it skips when no override, a different version, or an existing cleanup branch is found).

**Undoing a release: edit the manifest, don't rewrite history.** In manifest mode the "last version" comes from `.release-please-manifest.json`, so a rollback is a normal PR that resets it (plus `version.txt` and the workspace `Cargo.toml`, per teeth #3) alongside deleting the tag + GitHub Release. Leave the merged release PR's `autorelease: tagged` label alone — that label is what stops release-please re-releasing it. No commit-message rewrite, no PR rename.
