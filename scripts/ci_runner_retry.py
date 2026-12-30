#!/usr/bin/env python3
"""Retry a CI or Release run that failed only because GitHub never gave a job a runner.

Hosted runner pools (macOS arm64 most often) can be short. A queued job that
no runner picks up is cancelled after about 15 minutes with "The job was not
acquired by Runner of type hosted", and the run fails although no code ran.
`.github/workflows/ci-runner-retry.yml` calls this after every finished CI or Release run:

- PR, main-push and manual runs: re-run the failed jobs, at most twice per run.
- Release PR runs and manual runs on main (the full run before a release): the
  same, at most five times. A release waits for these, and from
  2026-12-23 to 2026-12-25 about half of the macOS jobs (150 of 288) got no
  runner, so two retries still left about one job in seven without a machine.
- Release runs (publishing, on a release tag): also at most five times. 0.24.0, 0.24.1
  and 0.24.2 each waited for someone to restart a macOS job that got no runner. What
  may run again is narrower, see below.
- Merge-queue runs are not retried. The queue has already dropped the entry,
  and a PR this workflow puts back in the queue gets no CI run: GitHub starts
  no workflow for an event made with the workflow's own token, so the entry
  sat until the queue timed it out (PR #1743, 2026-12-15 11:17Z and 17:29Z).
  Whoever queued the PR queues it again.

A run is retried only when every failed job is starved: no runner, no steps,
and either the "not acquired" annotation or at least ten minutes in the queue.
A job whose runner died mid-step counts the same: GitHub says "The hosted
runner lost communication with the server" and no step of the job reported a
failure of its own, or a step was killed (exit 143) and the job log ends with
the runner's "received a shutdown signal" line.
Any job that ran and failed, or hit its own time limit, blocks the retry. A Release
run differs in two ways, because a second try must not submit to Apple or publish again:
- A job whose runner died is retried only when it is a desktop app job that was still
  fetching or compiling. Up to there it has published and submitted nothing.
- The first try is also retried when such a job failed by itself in that part, a time
  limit included (0.24.4: the Linux packages, on a server error).
A cancelled job that never got
a runner, or that was cancelled after the first starved job finished, is the
cascade (matrix fail-fast), not a failure of its own.
A main run is left alone while a newer one waits to start: main keeps one
waiting run, so the retry would push the newer one out and test the older tree.
A retry re-runs the jobs for real, so it can never turn a failure green.
"""

from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
from datetime import datetime, timedelta

from release_lines import LINES, pr_branch

MAX_RETRIES = 2
MAX_RELEASE_RETRIES = 5
RELEASE_WORKFLOW = ".github/workflows/release.yml"
RETRIED_EVENTS = frozenset({"pull_request", "push", "workflow_dispatch"})
STARVED_MIN_WAIT = timedelta(minutes=10)
NOT_ACQUIRED = re.compile(r"not acquired by runner", re.IGNORECASE)
RUNNER_LOST = re.compile(r"runner lost communication with the server", re.IGNORECASE)
RUNNER_SHUT_DOWN = re.compile(r"##\[error\]The runner has received a shutdown signal", re.IGNORECASE)
TIMED_OUT = re.compile(r"exceeded the maximum execution time", re.IGNORECASE)
UNREADABLE = "annotations could not be read"
KILLED = re.compile(r"exit code 143\b")
# An aggregate fails because another job did.
AGGREGATE_JOBS = frozenset({"conclusion"})
# Release jobs that only build files. The step that compiles has the job's own name.
BUILD_JOBS = frozenset(f"Build {system} desktop app bundle" for system in ("macOS", "Windows", "Linux"))
OK_CONCLUSIONS = frozenset({"success", "skipped", "neutral"})


def max_retries(run: dict) -> int:
    """How often one run may be retried: more when a release waits for it."""

    release_runs = {("workflow_dispatch", line) for line in LINES} | {
        ("pull_request", pr_branch(line)) for line in LINES
    }
    waits = (run["event"], run.get("head_branch")) in release_runs or run.get("path") == RELEASE_WORKFLOW
    return MAX_RELEASE_RETRIES if waits else MAX_RETRIES


def _time(value: str | None) -> datetime | None:
    if not value:
        return None
    return datetime.fromisoformat(value.replace("Z", "+00:00"))


def lost_its_runner(job: dict, annotations: list[str]) -> bool:
    """The machine died under the job, and GitHub says so.

    A lost runner leaves no failed step. A runner shut down mid-step kills that
    step (exit 143), so the step reads as failed; the runner's own shutdown line
    at the end of the job log is what tells it from the job's own failure.
    """

    if job.get("conclusion") != "failure":
        return False
    if any(RUNNER_SHUT_DOWN.search(message) for message in annotations):
        return True
    if not any(RUNNER_LOST.search(message) for message in annotations):
        return False
    return not any(
        step.get("conclusion") in ("failure", "timed_out") for step in job.get("steps") or []
    )


def is_starved(job: dict, annotations: list[str]) -> bool:
    if job.get("conclusion") not in ("cancelled", "failure"):
        return False
    if lost_its_runner(job, annotations):
        return True
    if job.get("runner_name") or job.get("steps"):
        return False
    if any(NOT_ACQUIRED.search(message) for message in annotations):
        return True
    started, completed = _time(job.get("started_at")), _time(job.get("completed_at"))
    return started is not None and completed is not None and completed - started >= STARVED_MIN_WAIT


def stopped_while_building(job: dict) -> bool:
    """A desktop app job that ended before its compile step was done."""

    if job.get("name") not in BUILD_JOBS or job.get("conclusion") != "failure":
        return False
    compiled = [step.get("conclusion") for step in job.get("steps") or [] if step.get("name") == job["name"]]
    return bool(compiled) and compiled[0] != "success"


def classify(
    jobs: list[dict], annotations: dict[int, list[str]], *, release_try: int = 0
) -> tuple[bool, str]:
    """Return (retry, reason) for one run attempt's jobs.

    `release_try` is the attempt number of a Release run, and 0 for any other run.
    """

    starved = [job for job in jobs if is_starved(job, annotations.get(job.get("id"), []))]
    if release_try:
        never_ran = [job for job in starved if not job.get("runner_name") and not job.get("steps")]
        starved = [job for job in starved if job in never_ran or stopped_while_building(job)]
    builds = [job for job in jobs if release_try == 1 and job not in starved and stopped_while_building(job)]
    if not starved and not builds:
        return False, "no job was starved of a runner"
    first_starved = min((_time(job["completed_at"]) for job in starved), default=None)
    retried_ids = {job.get("id") for job in starved + builds}
    real = []
    for job in jobs:
        if job.get("id") in retried_ids or job.get("name") in AGGREGATE_JOBS:
            continue
        conclusion = job.get("conclusion")
        if conclusion in OK_CONCLUSIONS:
            continue
        # Unread annotations could hide a timeout, so they block as one does.
        messages = annotations.get(job.get("id"), [])
        timed_out = any(m == UNREADABLE or TIMED_OUT.search(m) for m in messages)
        if conclusion == "cancelled" and not timed_out and first_starved:
            completed = _time(job.get("completed_at"))
            never_ran = not job.get("runner_name") and not job.get("steps")
            if never_ran or (not release_try and completed is not None and completed >= first_starved):
                continue
        real.append(job.get("name", "?"))
    if real:
        return False, "jobs failed on their own: " + ", ".join(sorted(real))
    reasons = []
    for why, which in (("no runner picked up, or the runner died under", starved), ("failed while building", builds)):
        if which:
            reasons.append(f"{why}: " + ", ".join(sorted(job.get("name", "?") for job in which)))
    return True, "; ".join(reasons)


# ---------------------------------------------------------------------------
# GitHub calls (gh CLI, GH_TOKEN from the workflow).


def _gh(*args: str) -> str:
    return subprocess.run(["gh", *args], check=True, capture_output=True, text=True).stdout


def _gh_lines(*args: str) -> list[dict]:
    return [json.loads(line) for line in _gh(*args).splitlines() if line.strip()]


def newer_waiting_main_runs(repo: str, run_id: int) -> list[int]:
    """Newer main runs held back until the current one ends (`pending`, not `queued`)."""

    path = f"repos/{repo}/actions/workflows/ci.yml/runs?event=push&branch=main&status=pending"
    waiting = json.loads(_gh("api", path))["workflow_runs"]
    return [run["id"] for run in waiting if run["id"] > run_id]


def _run_jobs(repo: str, run_id: int, attempt: int) -> list[dict]:
    return _gh_lines(
        "api",
        "--paginate",
        f"repos/{repo}/actions/runs/{run_id}/attempts/{attempt}/jobs?per_page=100",
        "--jq",
        ".jobs[]",
    )


def _annotations(repo: str, job: dict) -> list[str]:
    ran = job.get("runner_name") or job.get("steps")
    if ran and job.get("conclusion") not in ("failure", "cancelled"):
        return []
    messages: list[str] = []
    try:
        messages = [
            item.get("message", "")
            for item in _gh_lines(
                "api", f"repos/{repo}/check-runs/{job['id']}/annotations?per_page=100", "--jq", ".[]"
            )
        ]
        if any(KILLED.search(message) for message in messages):
            # A killed step: the annotation does not say who killed it, the
            # last lines of the job log do.
            tail = _gh("api", f"repos/{repo}/actions/jobs/{job['id']}/logs").splitlines()[-20:]
            messages += [line for line in tail if RUNNER_SHUT_DOWN.search(line)]
        return messages
    except subprocess.CalledProcessError as error:
        # Could not read is not "no annotation": say so. A job that ran then
        # blocks the retry, which is the safe side.
        print(f"could not read annotations of job {job.get('name', job['id'])}: {error.stderr.strip()}")
        return [*messages, UNREADABLE]


def _main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--repo", required=True)
    parser.add_argument("--run-id", type=int, required=True)
    parser.add_argument("--attempt", type=int, help="judge this attempt, not the newest one")
    parser.add_argument("--dry-run", action="store_true")
    args = parser.parse_args(argv)

    path = f"repos/{args.repo}/actions/runs/{args.run_id}"
    if args.attempt:
        path += f"/attempts/{args.attempt}"
    run = json.loads(_gh("api", path))
    event, attempt = run["event"], int(run["run_attempt"])
    if run.get("conclusion") not in ("failure", "cancelled"):
        print(f"run {args.run_id} concluded {run.get('conclusion')}; nothing to retry")
        return 0
    if event == "merge_group":
        print(
            f"merge-queue run {args.run_id} is not retried: a PR this workflow puts back "
            "in the queue gets no CI run, so whoever queued it queues it again"
        )
        return 0
    # A cancelled run was superseded or stopped by hand.
    if run["conclusion"] == "cancelled":
        print(f"{event} run {args.run_id} was cancelled; not retried")
        return 0
    if event not in RETRIED_EVENTS:
        print(f"{event} runs are not retried")
        return 0

    jobs = _run_jobs(args.repo, args.run_id, attempt)
    annotations = {job["id"]: _annotations(args.repo, job) for job in jobs}
    release_try = attempt if run.get("path") == RELEASE_WORKFLOW else 0
    retry, reason = classify(jobs, annotations, release_try=release_try)
    print(f"{event} run {args.run_id} attempt {attempt}: {reason}")
    if not retry:
        return 0

    if attempt > max_retries(run):
        print(f"already retried {attempt - 1} times; leaving it red")
        return 0
    if event == "push" and run["head_branch"] == "main" and newer_waiting_main_runs(args.repo, args.run_id):
        print("a newer main run is waiting to start; not retried")
        return 0
    if args.dry_run:
        print("dry run: would re-run the failed jobs")
        return 0
    _gh("api", "-X", "POST", f"repos/{args.repo}/actions/runs/{args.run_id}/rerun-failed-jobs")
    print(f"re-running the failed jobs (attempt {attempt + 1})")
    return 0


if __name__ == "__main__":
    raise SystemExit(_main(sys.argv[1:]))
