#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Keep CI inside its time budget (.github/ci-time-budget.txt).

  ci_time_budget.py jobs
      Every job in .github/workflows/ci.yml has a budget line and every budget
      line names a job. Runs on each PR, so a new check cannot be added
      without a limit, and the limit file waits for the maintainer's yes.

  ci_time_budget.py measure --runs FILE [--pulls FILE] [--summary FILE]
      Compare recent green PR, merge-queue and main runs with the budget. FILE is
      JSON written by `fetch`. Exit 1 when a limit is passed.

  ci_time_budget.py fetch --repo OWNER/NAME --runs FILE --pulls FILE
      Read recent runs, their jobs and recently merged PRs with `gh api`.

A limit is compared with the median of recent runs, never with one run, so a
single slow machine does not fail anything.
"""
from __future__ import annotations

import argparse
import json
import re
import statistics
import subprocess
import sys
from datetime import datetime
from pathlib import Path

BUDGET = Path(".github/ci-time-budget.txt")
WORKFLOW = Path(".github/workflows/ci.yml")
TOTALS = ("run", "main", "merge", "reruns")
MIN_SAMPLES = 5
RUNS_WANTED = 30
PULLS_WANTED = 30


class BudgetError(Exception):
    pass


def parse_budget(text: str) -> dict[str, dict[str, int]]:
    """{"job": {job id: minutes}, "total": {run|merge|reruns: limit}}."""
    budget: dict[str, dict[str, int]] = {"job": {}, "total": {}}
    for number, raw in enumerate(text.splitlines(), 1):
        line = raw.split("#", 1)[0].strip()
        if not line:
            continue
        parts = line.split()
        if len(parts) != 3 or parts[0] not in budget or not parts[2].isdigit():
            raise BudgetError(f"{BUDGET}:{number}: cannot read {raw!r}")
        kind, name, limit = parts[0], parts[1], int(parts[2])
        if name in budget[kind]:
            raise BudgetError(f"{BUDGET}:{number}: {name} is listed twice")
        if kind == "total" and name not in TOTALS:
            raise BudgetError(f"{BUDGET}:{number}: unknown total {name!r}")
        budget[kind][name] = limit
    missing = [name for name in TOTALS if name not in budget["total"]]
    if missing:
        raise BudgetError(f"{BUDGET}: missing total {', '.join(missing)}")
    return budget


def workflow_jobs(text: str) -> dict[str, re.Pattern[str]]:
    """Job id -> pattern matching the names GitHub shows for that job."""
    jobs: dict[str, re.Pattern[str]] = {}
    in_jobs = False
    current = None
    for line in text.splitlines():
        if re.fullmatch(r"jobs:\s*", line):
            in_jobs = True
            continue
        if not in_jobs:
            continue
        if line and not line[0].isspace() and not line.startswith("#"):
            break
        key = re.fullmatch(r"  ([A-Za-z0-9_-]+):\s*(#.*)?", line)
        if key:
            current = key.group(1)
            # A matrix job without a name shows as `id (leg)`.
            jobs[current] = re.compile(re.escape(current) + r"( \(.+\))?")
            continue
        name = re.fullmatch(r"    name:\s*(.+?)\s*", line)
        if name and current:
            shown = name.group(1).strip("'\"")
            pieces = re.split(r"\$\{\{.*?\}\}", shown)
            jobs[current] = re.compile(".+".join(re.escape(piece) for piece in pieces))
    if not jobs:
        raise BudgetError(f"{WORKFLOW}: no jobs found")
    return jobs


def check_jobs(budget: dict[str, dict[str, int]], jobs: dict[str, re.Pattern[str]]) -> list[str]:
    problems = []
    for job in sorted(set(jobs) - set(budget["job"])):
        problems.append(
            f"job {job} has no time limit: add `job {job} <minutes>` to {BUDGET} "
            "(the maintainer OKs that file), or run the check after merge instead"
        )
    for job in sorted(set(budget["job"]) - set(jobs)):
        problems.append(f"{BUDGET} lists job {job}, which {WORKFLOW} no longer has")
    return problems


def _time(value: str) -> datetime:
    return datetime.strptime(value[:19], "%Y-%m-%dT%H:%M:%S")


def _minutes(start: str, end: str) -> float:
    return (_time(end) - _time(start)).total_seconds() / 60


def measure(
    budget: dict[str, dict[str, int]],
    jobs: dict[str, re.Pattern[str]],
    runs: list[dict],
    pulls: list[dict],
) -> tuple[list[tuple[str, float | None, int, int]], list[str]]:
    """Rows of (name, measured, limit, samples) and the limits that were passed."""
    rows: list[tuple[str, float | None, int, int]] = []
    over: list[str] = []

    def add(name: str, values: list[float], limit: int, unit: str) -> None:
        if len(values) < MIN_SAMPLES:
            rows.append((name, None, limit, len(values)))
            return
        measured = statistics.median(values)
        rows.append((name, measured, limit, len(values)))
        if measured > limit:
            over.append(f"{name}: {measured:.0f} {unit}, limit {limit}")

    green = [run for run in runs if run.get("conclusion") == "success" and run.get("run_attempt") == 1]

    def whole(events: tuple[str, ...]) -> list[float]:
        return [_minutes(run["run_started_at"], run["updated_at"])
                for run in green if run.get("event") in events]

    add("total run", whole(("pull_request", "merge_group")), budget["total"]["run"], "min")
    # Checks moved off the PR path still run on the main push; keep them in view.
    add("total main", whole(("push",)), budget["total"]["main"], "min")
    add("total merge", [pull["minutes"] for pull in pulls], budget["total"]["merge"], "min")
    queue = [run for run in runs if run.get("event") == "merge_group" and run.get("conclusion")]
    if len(queue) >= MIN_SAMPLES:
        failed = sum(1 for run in queue if run["conclusion"] != "success")
        percent = 100 * failed / len(queue)
        rows.append(("total reruns", percent, budget["total"]["reruns"], len(queue)))
        if percent > budget["total"]["reruns"]:
            over.append(f"total reruns: {percent:.0f}% of queue runs did not pass, "
                        f"limit {budget['total']['reruns']}%")
    else:
        rows.append(("total reruns", None, budget["total"]["reruns"], len(queue)))

    for job, limit in sorted(budget["job"].items()):
        pattern = jobs.get(job)
        values = []
        for run in green:
            # A job split into parts counts as its slowest part.
            parts = [
                _minutes(item["started_at"], item["completed_at"])
                for item in run.get("jobs", [])
                if pattern and pattern.fullmatch(item["name"]) and item.get("conclusion") == "success"
                and item.get("started_at") and item.get("completed_at")
            ]
            if parts:
                values.append(max(parts))
        add(f"job {job}", values, limit, "min")
    return rows, over


def render(rows: list[tuple[str, float | None, int, int]], over: list[str]) -> str:
    lines = ["## CI time budget", ""]
    lines.append("Over the limit:" if over else "Inside every limit.")
    lines += [f"- {item}" for item in over]
    lines += ["", "| What | Now | Limit | Runs |", "|---|---|---|---|"]
    for name, measured, limit, samples in rows:
        now = "too few runs" if measured is None else f"{measured:.0f}"
        lines.append(f"| {name} | {now} | {limit} | {samples} |")
    return "\n".join(lines) + "\n"


def _api(path: str) -> object:
    done = subprocess.run(["gh", "api", path], capture_output=True, text=True, check=False)
    if done.returncode != 0:
        raise BudgetError(f"gh api {path}: {done.stderr.strip()}")
    return json.loads(done.stdout)


def fetch(repo: str) -> tuple[list[dict], list[dict]]:
    base = f"repos/{repo}"
    runs: list[dict] = []
    for event, query in (("pull_request", ""), ("merge_group", ""), ("push", "&branch=main")):
        found: list[dict] = []
        for number in (1, 2):
            page = _api(f"{base}/actions/workflows/ci.yml/runs"
                        f"?event={event}{query}&status=completed&per_page=100&page={number}")
            found += page["workflow_runs"]
            if len(page["workflow_runs"]) < 100:
                break
        kept = [run for run in found if run["conclusion"] in ("success", "failure", "cancelled")]
        green = 0
        for run in kept:
            item = {key: run[key] for key in (
                "id", "event", "conclusion", "run_attempt", "run_started_at", "updated_at",
                "head_sha", "created_at")}
            if run["conclusion"] == "success" and green < RUNS_WANTED:
                green += 1
                jobs = []
                for number in (1, 2):
                    page = _api(f"{base}/actions/runs/{run['id']}/jobs?per_page=100&page={number}")["jobs"]
                    jobs += page
                    if len(page) < 100:
                        break
                item["jobs"] = [{key: job.get(key) for key in (
                    "name", "conclusion", "started_at", "completed_at")} for job in jobs]
            runs.append(item)
    first_run: dict[str, str] = {}
    for run in runs:
        if run["event"] == "pull_request":
            sha = run["head_sha"]
            first_run[sha] = min(first_run.get(sha, run["created_at"]), run["created_at"])
    pulls = []
    page = _api(f"{base}/pulls?state=closed&sort=updated&direction=desc&per_page=100")
    for pull in page:
        pushed = first_run.get(pull["head"]["sha"])
        if pull.get("merged_at") and pushed and len(pulls) < PULLS_WANTED:
            pulls.append({"number": pull["number"], "minutes": _minutes(pushed, pull["merged_at"])})
    return runs, pulls


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser()
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser("jobs")
    measure_parser = commands.add_parser("measure")
    measure_parser.add_argument("--runs", required=True)
    measure_parser.add_argument("--pulls")
    measure_parser.add_argument("--summary")
    fetch_parser = commands.add_parser("fetch")
    fetch_parser.add_argument("--repo", required=True)
    fetch_parser.add_argument("--runs", required=True)
    fetch_parser.add_argument("--pulls", required=True)
    arguments = parser.parse_args(argv)
    try:
        if arguments.command == "fetch":
            runs, pulls = fetch(arguments.repo)
            Path(arguments.runs).write_text(json.dumps(runs))
            Path(arguments.pulls).write_text(json.dumps(pulls))
            return 0
        budget = parse_budget(BUDGET.read_text())
        jobs = workflow_jobs(WORKFLOW.read_text())
        if arguments.command == "jobs":
            problems = check_jobs(budget, jobs)
            for problem in problems:
                print(f"ci_time_budget: {problem}", file=sys.stderr)
            return 1 if problems else 0
        runs = json.loads(Path(arguments.runs).read_text())
        pulls = json.loads(Path(arguments.pulls).read_text()) if arguments.pulls else []
        rows, over = measure(budget, jobs, runs, pulls)
        report = render(rows, over)
        print(report)
        if arguments.summary:
            with open(arguments.summary, "a", encoding="utf-8") as handle:
                handle.write(report)
        return 1 if over else 0
    except (BudgetError, OSError, ValueError, KeyError) as error:
        print(f"ci_time_budget: {error}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
