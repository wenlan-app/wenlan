#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""No release without a recent night in which every macOS test passed.

  python3 scripts/mac_tests_proof.py --base origin/main

The macOS tests run once a night on main (nightly-full-test.yml), not in the Release PR
(docs/RELEASING.md, "The macOS tests"). This looks at the manual and nightly full runs on
main and `release` of the last MAX_AGE hours, newest first, and exits 0 when the first one with a
verdict is green:

- every macOS job passed: green;
- a macOS job got a machine and did not pass: red, and an older green night does not make
  up for it, nor does a restart that got no machine;
- a macOS job got no machine or is missing: no verdict, so the next older run is asked.
  A missing Mac never counts as passed.

The age counts from when the run was first started; a restart does not refresh it. The
tested commit must be part of what is released, and nothing merged after it may touch
lines written for macOS. Shared code merged after it is not covered: a fault in it that
shows only on a Mac can ship until the next night (maintainer's choice, 2026-12-26).
"""

import argparse
import json
import os
import re
import subprocess
import sys
import time
from datetime import datetime, timedelta, timezone

MAX_AGE = timedelta(hours=48)
RUN_IT = "Start one and wait for it: gh workflow run ci.yml --ref main (or --ref release, for a release branch)"
MAC_JOBS = (
    "macos-nextest archive",
    "macos-nextest (slice:1/3)",
    "macos-nextest (slice:2/3)",
    "macos-nextest (slice:3/3)",
    "native-platform-contracts (macos-15)",
    "platform-compile (macos-15)",
    "app-check",
    "release-preflight (aarch64-apple-darwin)",
)


# Code that differs on macOS: by path, or by a marker on or near a changed line.
MAC_PATH = re.compile(
    r"macos|darwin|\.(swift|plist|mm?|entitlements)$"
    r"|^crates/wenlan-cli/src/commands/(service|service_binding|icon)\.rs$"
    r"|^app/src/(handover|native_edit_history)\.rs$", re.I)
# Runs against a published release, never in the macOS tests or the app.
NOT_PRODUCT = "scripts/first-run/"
MAC_LINE = re.compile(r"""target_os\s*=\s*"macos"|target_vendor\s*=\s*"apple"|launchctl|launchd""", re.I)


def verdict(jobs):
    """("green" | "red" | "none", the jobs that are not green), from every attempt's jobs."""
    failed, missing = [], []
    for name in MAC_JOBS:
        tries = sorted((j for j in jobs if j["name"] == name), key=lambda j: j["run_attempt"])
        if tries and tries[-1]["conclusion"] == "success":
            continue
        # No runner id: the job never got a machine.
        ran = [j for j in tries if j["runner_id"] and j["conclusion"]]
        (failed if ran and ran[-1]["conclusion"] != "success" else missing).append(name)
    if failed:
        return "red", failed
    return ("none", missing) if missing else ("green", [])


def mac_changes(diff):
    """The files of `diff` (git diff -U3) that change code written for macOS."""
    found = []
    for part in re.split(r"^diff --git ", diff, flags=re.M)[1:]:
        path = part.split("\n", 1)[0].rsplit(" b/", 1)[-1]
        if path.startswith(NOT_PRODUCT):
            continue
        if MAC_PATH.search(path) or (path.endswith((".rs", ".toml")) and MAC_LINE.search(
                "\n".join(re.split(r"^@@", part, maxsplit=1, flags=re.M)[1:]))):
            found.append(path)
    return found


def decide(runs, jobs_of, in_release, changed_since, now):
    notes = []
    for run in sorted(runs, key=lambda r: r["created_at"], reverse=True):
        started = datetime.fromisoformat(run["created_at"].replace("Z", "+00:00"))
        if now - started > MAX_AGE:
            break
        where = "%s (%s, %s)" % (run["html_url"], run["head_sha"][:12], run["created_at"])
        if not in_release(run["head_sha"]):
            notes.append("%s tested a commit that is not in this release" % where)
            continue
        state, names = verdict(jobs_of(run))
        if state == "red":
            return False, "No release: macOS tests did not pass in %s: %s.\nFix it, then: %s" % (
                where, ", ".join(names), RUN_IT)
        if state == "none":
            notes.append("%s has no result for %s" % (where, ", ".join(names)))
            continue
        changed = changed_since(run["head_sha"])
        if changed:
            return False, "No release: macOS code changed after the last green macOS tests, %s: %s.\n%s" % (
                where, ", ".join(changed), RUN_IT)
        return True, "The macOS tests passed in %s." % where
    hours = int(MAX_AGE.total_seconds() // 3600)
    return False, "\n".join(
        ["No release: no run of the last %d hours passed every macOS test." % hours, *notes, RUN_IT])


def gh(path, query):
    for wait in (2, 10, None):  # GitHub now and then fails one call
        done = subprocess.run(["gh", "api", path, "--jq", query], capture_output=True, text=True)
        if done.returncode == 0:
            return [json.loads(line) for line in done.stdout.splitlines() if line.strip()]
        if wait is not None:
            time.sleep(wait)
    sys.exit("No answer from GitHub for %s: %s" % (path, done.stderr.strip()))


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--base", required=True, help="the commit the release is made from")
    ap.add_argument("--repo", default=os.environ.get("GITHUB_REPOSITORY", "wenlan-app/wenlan"))
    args = ap.parse_args(argv)
    api = "repos/%s/actions" % args.repo
    # The `release` branch has its own runs. in_release() drops one of another release.
    runs = [run for line in ("main", "release") for run in gh(
        api + "/workflows/ci.yml/runs?event=workflow_dispatch&branch=%s&per_page=100" % line,
        ".workflow_runs[] | {id, head_sha, created_at, html_url}")]

    def jobs_of(run):
        # GitHub answers 502 for 100 jobs at a time on a run restarted several times.
        jobs, page = [], 1
        while len(new := gh("%s/runs/%d/jobs?filter=all&per_page=50&page=%d" % (api, run["id"], page),
                            ".jobs[] | {name, conclusion, run_attempt, runner_id}")) == 50:
            jobs += new
            page += 1
        return jobs + new

    def in_release(sha):
        return subprocess.run(["git", "merge-base", "--is-ancestor", sha, args.base],
                              capture_output=True).returncode == 0

    def changed_since(sha):
        return mac_changes(subprocess.run(
            ["git", "diff", "--no-ext-diff", "--no-renames", "-U3", sha, args.base, "--", "crates", "app", "scripts"],
            check=True, capture_output=True, text=True, errors="replace").stdout)

    ok, why = decide(runs, jobs_of, in_release, changed_since, datetime.now(timezone.utc))
    print(why)
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
