#!/usr/bin/env python3
"""Tell the main push which Linux lanes the merge queue already passed.

The merge queue tests a commit, then main is fast-forwarded to that same
commit and CI runs again on the push. The macOS and Windows lanes are why the
main push exists (the queue skips them). The Linux lanes would only repeat
work the queue just did on the same tree, so `ci.yml` skips each Linux lane
named in `queue-passed-jobs`. Jobs that write a cache only main may save
(`lint`'s rust-cache, the `linux-nextest archive` sccache) are never lanes:
skipping them would leave those caches stale and every PR would build cold.

A lane is named only when all of this holds; anything else names nothing:

- a `CI` run for this exact commit, event `merge_group`, from this
  repository's `.github/workflows/ci.yml`, finished with conclusion
  `success`;
- that queue entry was built on the commit the push moved main from, so the
  queue run planned the same diff as this push;
- every job of the lane in that run (each matrix leg, the nextest archive
  with every slice) finished with conclusion `success`. A lane the queue
  skipped keeps running on main. The Linux Rust test lanes always do: the
  queue does not run them (scripts/ci_test_plan.py, QUEUE_SKIPPED_GATES).

Any API error, a missing run, or an unexpected shape writes
`queue-tested=false` and `queue-passed-jobs=[]`: the push then runs every lane.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import sys
import time
import urllib.error
import urllib.request
from typing import Callable

WORKFLOW_PATH = ".github/workflows/ci.yml"
API = "https://api.github.com"

# Lane id (the token `ci.yml` looks for) -> display-name patterns of every
# job that makes up the lane in a queue run. Each pattern must match at least
# one job and every matching job must have succeeded. A pattern with `(\d+)/
# (\d+)` must also see every leg from 1 to the total.
# scripts/ci_queue_tested.test.py checks this table against ci.yml.
LANES: dict[str, tuple[str, ...]] = {
    "fmt": (r"fmt",),
    # The slices of the compile-once archive. The archive job itself always
    # runs on main (it writes the sccache PRs read), so only the slices skip;
    # they still require the queue's archive to have passed.
    "linux-nextest": (r"linux-nextest archive", r"linux-nextest \(slice:(\d+)/(\d+)\)"),
    "canonical-acceptance": (r"canonical-acceptance \(ubuntu\)",),
    "linux-integration": (r"linux integration tests",),
    "contract-integration": (r"contract integration",),
    "rulesync-real-renderer": (r"rulesync real renderer",),
    "plugin-rust-contract": (r"plugin Rust contracts",),
    "docs": (r"docs provenance",),
    "runtime-image": (r"runtime image smoke",),
    "plugin": (r"plugin",),
    "npm": (r"npm",),
    "relay-check": (r"relay-check",),
    "app-frontend": (r"app-frontend",),
    "app-e2e": (r"app-e2e \(shard (\d+)/(\d+)\)",),
}

Fetch = Callable[[str], dict]


def _queue_branch(before: str) -> re.Pattern[str]:
    return re.compile(r"^gh-readonly-queue/main/pr-[0-9]+-" + re.escape(before) + r"$")


def find_queue_run(runs: list[dict], repository: str, sha: str, before: str) -> dict | None:
    """The newest queue run of this workflow for `sha`, built on `before`."""

    branch = _queue_branch(before)
    matches = [
        run
        for run in runs
        if run.get("event") == "merge_group"
        and run.get("head_sha") == sha
        and run.get("path") == WORKFLOW_PATH
        and (run.get("repository") or {}).get("full_name") == repository
        and isinstance(run.get("head_branch"), str)
        and branch.match(run["head_branch"])
        and isinstance(run.get("id"), int)
    ]
    return max(matches, key=lambda run: run["id"]) if matches else None


def passed_lanes(jobs: list[dict]) -> list[str]:
    passed = []
    for lane, patterns in LANES.items():
        if all(_pattern_passed(pattern, jobs) for pattern in patterns):
            passed.append(lane)
    return sorted(passed)


def _pattern_passed(pattern: str, jobs: list[dict]) -> bool:
    compiled = re.compile(pattern)
    matched = []
    for job in jobs:
        name = job.get("name")
        if not isinstance(name, str):
            return False
        hit = compiled.fullmatch(name)
        if hit:
            matched.append((job, hit))
    if not matched:
        return False
    if any(job.get("status") != "completed" or job.get("conclusion") != "success" for job, _ in matched):
        return False
    if compiled.groups == 2:
        totals = {int(hit.group(2)) for _, hit in matched}
        legs = sorted(int(hit.group(1)) for _, hit in matched)
        if len(totals) != 1 or legs != list(range(1, totals.pop() + 1)):
            return False
    return True


def _list_jobs(fetch: Fetch, repository: str, run_id: int) -> list[dict]:
    jobs: list[dict] = []
    page = 1
    while True:
        body = fetch(f"/repos/{repository}/actions/runs/{run_id}/jobs?filter=latest&per_page=100&page={page}")
        batch = body["jobs"]
        total = body["total_count"]
        if not isinstance(batch, list) or not isinstance(total, int):
            raise ValueError("unexpected jobs response")
        jobs.extend(batch)
        if len(jobs) >= total or not batch:
            break
        page += 1
        if page > 20:
            raise ValueError("too many job pages")
    if len(jobs) != total:
        raise ValueError(f"listed {len(jobs)} jobs, expected {total}")
    return jobs


def decide(
    fetch: Fetch,
    repository: str,
    sha: str,
    before: str,
    wait_seconds: int = 0,
    sleep: Callable[[float], None] = time.sleep,
) -> tuple[bool, list[str], str]:
    """(queue-tested, passed lanes, reason). Never raises."""

    if not re.fullmatch(r"[0-9a-f]{40}", sha) or not re.fullmatch(r"[0-9a-f]{40}", before):
        return False, [], "sha or before is not a full commit id"
    deadline = wait_seconds
    try:
        while True:
            body = fetch(
                f"/repos/{repository}/actions/workflows/ci.yml/runs"
                f"?event=merge_group&head_sha={sha}&per_page=100"
            )
            runs = body["workflow_runs"]
            if not isinstance(runs, list):
                raise ValueError("unexpected runs response")
            run = find_queue_run(runs, repository, sha, before)
            if run is None:
                return False, [], "no merge-queue CI run for this commit built on the previous main"
            if run.get("status") == "completed" or deadline <= 0:
                break
            sleep(10)
            deadline -= 10
        if run.get("status") != "completed" or run.get("conclusion") != "success":
            return False, [], f"merge-queue run {run['id']} is {run.get('status')}/{run.get('conclusion')}"
        jobs = _list_jobs(fetch, repository, run["id"])
    except Exception as error:  # fail closed on anything unexpected
        return False, [], f"could not read the merge-queue run: {error}"
    lanes = passed_lanes(jobs)
    return True, lanes, f"merge-queue run {run['id']} passed"


def _github_fetch(token: str) -> Fetch:
    def fetch(path: str) -> dict:
        request = urllib.request.Request(
            API + path,
            headers={
                "Accept": "application/vnd.github+json",
                "Authorization": f"Bearer {token}",
                "X-GitHub-Api-Version": "2022-11-28",
            },
        )
        with urllib.request.urlopen(request, timeout=30) as response:
            return json.load(response)

    return fetch


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--repository", required=True)
    parser.add_argument("--sha", required=True)
    parser.add_argument("--before", required=True)
    parser.add_argument("--github-output", required=True)
    parser.add_argument("--wait-seconds", type=int, default=120)
    args = parser.parse_args(argv)

    tested, lanes, reason = False, [], "no GITHUB_TOKEN"
    token = os.environ.get("GITHUB_TOKEN", "")
    if token:
        tested, lanes, reason = decide(
            _github_fetch(token), args.repository, args.sha, args.before, args.wait_seconds
        )
    if not tested:
        lanes = []
    print(f"queue-tested={str(tested).lower()} ({reason})")
    print(f"queue-passed-jobs={json.dumps(lanes)}")
    with open(args.github_output, "a", encoding="utf-8") as output:
        output.write(f"queue-tested={str(tested).lower()}\n")
        output.write(f"queue-passed-jobs={json.dumps(lanes, separators=(',', ':'))}\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())
