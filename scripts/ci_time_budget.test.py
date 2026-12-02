#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Unit tests for scripts/ci_time_budget.py and the shipped budget file."""
import importlib.util
import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SPEC = importlib.util.spec_from_file_location("ci_time_budget", ROOT / "scripts/ci_time_budget.py")
budget = importlib.util.module_from_spec(SPEC)
sys.modules["ci_time_budget"] = budget
SPEC.loader.exec_module(budget)

WORKFLOW = """name: CI
jobs:
  build:
    name: build archive
    runs-on: ubuntu-24.04
  test:
    name: test (${{ matrix.part }})
    runs-on: ubuntu-24.04
  lint:
    runs-on: ubuntu-24.04
"""
TOTALS = "total run 20\ntotal main 40\ntotal merge 30\ntotal reruns 5\n"
LIMITS = TOTALS + "job build 5\njob test 10\njob lint 2\n"


def run(minutes, jobs, event="pull_request", conclusion="success"):
    return {
        "event": event, "conclusion": conclusion, "run_attempt": 1,
        "run_started_at": "2026-12-01T00:00:00Z",
        "updated_at": f"2026-12-01T00:{minutes:02d}:00Z",
        "jobs": [{"name": name, "conclusion": "success",
                  "started_at": "2026-12-01T00:00:00Z",
                  "completed_at": f"2026-12-01T00:{took:02d}:00Z"} for name, took in jobs],
    }


def measured(runs, pulls=()):
    return budget.measure(budget.parse_budget(LIMITS), budget.workflow_jobs(WORKFLOW), runs, list(pulls))


class CiTimeBudget(unittest.TestCase):
    def test_shipped_file_lists_every_job_and_nothing_else(self):
        shipped = budget.parse_budget((ROOT / budget.BUDGET).read_text())
        jobs = budget.workflow_jobs((ROOT / budget.WORKFLOW).read_text())
        self.assertEqual(budget.check_jobs(shipped, jobs), [])

    def test_a_job_without_a_limit_is_refused(self):
        jobs = budget.workflow_jobs(WORKFLOW + "  slow-new-check:\n    runs-on: ubuntu-24.04\n")
        problems = budget.check_jobs(budget.parse_budget(LIMITS), jobs)
        self.assertEqual(len(problems), 1)
        self.assertIn("slow-new-check has no time limit", problems[0])

    def test_a_limit_for_a_removed_job_is_refused(self):
        problems = budget.check_jobs(budget.parse_budget(LIMITS + "job gone 3\n"), budget.workflow_jobs(WORKFLOW))
        self.assertIn("job gone", problems[0])

    def test_a_file_without_the_totals_is_refused(self):
        with self.assertRaises(budget.BudgetError):
            budget.parse_budget("job lint 2\n")

    def test_runs_inside_the_limits_pass(self):
        runs = [run(18, [("build archive", 4), ("test (1/2)", 9), ("test (2/2)", 8), ("lint", 1)])] * 6
        rows, over = measured(runs, [{"minutes": 25}] * 6)
        self.assertEqual(over, [])
        self.assertIn(("job test", 9.0, 10, 6), rows)

    def test_a_split_job_counts_as_its_slowest_part(self):
        runs = [run(18, [("test (1/2)", 3), ("test (2/2)", 12)])] * 6
        self.assertEqual(measured(runs)[1], ["job test: 12 min, limit 10"])

    def test_one_slow_run_does_not_fail_the_budget(self):
        runs = [run(18, [("lint", 1)])] * 6 + [run(55, [("lint", 9)])]
        self.assertEqual(measured(runs)[1], [])

    def test_slow_runs_and_slow_merges_fail_the_budget(self):
        over = measured([run(25, [("lint", 1)])] * 6, [{"minutes": 90}] * 6)[1]
        self.assertEqual(over, ["total run: 25 min, limit 20", "total merge: 90 min, limit 30"])

    def test_too_many_failed_queue_runs_fail_the_budget(self):
        queue = [run(18, [], event="merge_group")] * 8 + [run(18, [], "merge_group", "cancelled")] * 2
        self.assertEqual(measured(queue)[1], ["total reruns: 20% of queue runs did not pass, limit 5%"])

    def test_a_matrix_job_without_a_name_is_matched(self):
        jobs = budget.workflow_jobs(WORKFLOW)
        self.assertTrue(jobs["lint"].fullmatch("lint (ubuntu-24.04)"))
        self.assertTrue(jobs["lint"].fullmatch("lint"))
        self.assertFalse(jobs["lint"].fullmatch("lint-extra"))

    def test_main_runs_are_measured_apart_from_pr_runs(self):
        runs = [run(18, [("lint", 1)])] * 6 + [run(55, [("lint", 1)], event="push")] * 6
        self.assertEqual(measured(runs)[1], ["total main: 55 min, limit 40"])

    def test_too_few_runs_is_not_a_verdict(self):
        rows, over = measured([run(50, [("lint", 9)])] * 2)
        self.assertEqual(over, [])
        self.assertIn(("job lint", None, 2, 2), rows)


if __name__ == "__main__":
    unittest.main()
