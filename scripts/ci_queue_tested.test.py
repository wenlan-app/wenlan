#!/usr/bin/env python3
"""Tests for scripts/ci_queue_tested.py and its wiring in ci.yml."""

from __future__ import annotations

import io
import json
import os
import re
import sys
import tempfile
import unittest
from contextlib import redirect_stdout
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))

import ci_queue_tested  # noqa: E402
from ci_queue_tested import LANES, decide, find_queue_run, passed_lanes  # noqa: E402

REPO = "wenlan-app/wenlan"
SHA = "a" * 40
BEFORE = "b" * 40
WORKFLOW = (Path(__file__).resolve().parents[1] / ".github/workflows/ci.yml").read_text(encoding="utf-8")


def queue_run(**overrides) -> dict:
    run = {
        "id": 100,
        "event": "merge_group",
        "head_sha": SHA,
        "head_branch": f"gh-readonly-queue/main/pr-1473-{BEFORE}",
        "path": ".github/workflows/ci.yml",
        "repository": {"full_name": REPO},
        "status": "completed",
        "conclusion": "success",
    }
    run.update(overrides)
    return run


def job(name: str, conclusion: str = "success", status: str = "completed") -> dict:
    return {"name": name, "status": status, "conclusion": conclusion}


def full_queue_jobs() -> list[dict]:
    names = [
        "detect-changes", "merge-group-fail-fast", "fmt", "lint", "linux-nextest archive",
        "linux integration tests", "contract integration", "docs provenance",
        "canonical-acceptance (ubuntu)", "app-frontend", "relay-check", "rulesync real renderer",
        "plugin Rust contracts", "runtime image smoke", "plugin", "npm",
        "native-platform-contracts (ubuntu-24.04)", "release-preflight (x86_64-unknown-linux-gnu)",
        "conclusion",
    ]
    names += [f"linux-nextest (slice:{n}/5)" for n in range(1, 6)]
    names += [f"app-e2e (shard {n}/4)" for n in range(1, 5)]
    return [job(name) for name in names]


class FakeApi:
    def __init__(self, runs: list[dict] | list[list[dict]], jobs: list[dict], page_size: int = 100, total: int | None = None):
        # A list of lists is one runs response per poll.
        self.polls = runs if runs and isinstance(runs[0], list) else [runs]
        self.jobs = jobs
        self.page_size = page_size
        self.total = len(jobs) if total is None else total
        self.paths: list[str] = []

    def __call__(self, path: str) -> dict:
        self.paths.append(path)
        if "/actions/workflows/ci.yml/runs?" in path:
            index = min(sum("/workflows/" in p for p in self.paths) - 1, len(self.polls) - 1)
            return {"workflow_runs": self.polls[index]}
        match = re.search(r"/actions/runs/(\d+)/jobs\?filter=latest&per_page=100&page=(\d+)$", path)
        if match:
            page = int(match.group(2))
            start = (page - 1) * self.page_size
            return {"total_count": self.total, "jobs": self.jobs[start:start + self.page_size]}
        raise AssertionError(f"unexpected API path {path}")


class FindQueueRunTests(unittest.TestCase):
    def test_accepts_the_queue_run_built_on_the_previous_main(self):
        self.assertEqual(find_queue_run([queue_run()], REPO, SHA, BEFORE)["id"], 100)

    def test_rejects_every_other_run(self):
        for overrides in (
            {"event": "push"},
            {"event": "pull_request"},
            {"head_sha": "c" * 40},
            {"path": ".github/workflows/coverage.yml"},
            {"repository": {"full_name": "someone/fork"}},
            {"repository": None},
            # Built on another base: its plan covered a different diff.
            {"head_branch": f"gh-readonly-queue/main/pr-1473-{'c' * 40}"},
            {"head_branch": f"gh-readonly-queue/main/pr-1473-{BEFORE}-extra"},
            {"head_branch": f"gh-readonly-queue/other/pr-1473-{BEFORE}"},
            {"head_branch": None},
            {"id": "100"},
        ):
            with self.subTest(overrides=overrides):
                self.assertIsNone(find_queue_run([queue_run(**overrides)], REPO, SHA, BEFORE))

    def test_newest_matching_run_wins(self):
        runs = [queue_run(id=5, conclusion="failure"), queue_run(id=9), queue_run(id=7, conclusion="failure")]
        self.assertEqual(find_queue_run(runs, REPO, SHA, BEFORE)["id"], 9)
        runs = [queue_run(id=5), queue_run(id=9, conclusion="failure")]
        self.assertEqual(find_queue_run(runs, REPO, SHA, BEFORE)["id"], 9)


class PassedLanesTests(unittest.TestCase):
    def test_every_lane_that_passed_is_listed(self):
        self.assertEqual(passed_lanes(full_queue_jobs()), sorted(LANES))

    def test_a_skipped_or_missing_lane_is_not_listed(self):
        jobs = [j for j in full_queue_jobs() if j["name"] != "npm"]
        for index, item in enumerate(jobs):
            if item["name"] == "plugin":
                jobs[index] = job("plugin", conclusion="skipped")
        lanes = passed_lanes(jobs)
        self.assertNotIn("npm", lanes)
        self.assertNotIn("plugin", lanes)
        self.assertIn("plugin-rust-contract", lanes)

    def test_any_leg_not_successful_drops_the_lane(self):
        for bad in (
            job("app-e2e (shard 3/4)", conclusion="failure"),
            job("app-e2e (shard 3/4)", conclusion="cancelled"),
            job("app-e2e (shard 3/4)", conclusion="skipped"),
            job("app-e2e (shard 3/4)", status="in_progress", conclusion=None),
        ):
            with self.subTest(bad=bad):
                jobs = [j for j in full_queue_jobs() if j["name"] != "app-e2e (shard 3/4)"] + [bad]
                self.assertNotIn("app-e2e", passed_lanes(jobs))

    def test_a_missing_matrix_leg_drops_the_lane(self):
        jobs = [j for j in full_queue_jobs() if j["name"] != "app-e2e (shard 4/4)"]
        self.assertNotIn("app-e2e", passed_lanes(jobs))
        jobs = [j for j in full_queue_jobs() if j["name"] != "linux-nextest (slice:2/5)"]
        self.assertNotIn("linux-nextest", passed_lanes(jobs))
        jobs = full_queue_jobs() + [job("linux-nextest (slice:1/6)")]
        self.assertNotIn("linux-nextest", passed_lanes(jobs))

    def test_main_cache_writers_are_never_lanes(self):
        passed = passed_lanes(full_queue_jobs())
        self.assertNotIn("lint", passed)
        self.assertIn("linux-nextest", passed)  # the slices; the archive job is not gated

    def test_nextest_needs_the_archive_and_its_slices(self):
        no_archive = [j for j in full_queue_jobs() if j["name"] != "linux-nextest archive"]
        self.assertNotIn("linux-nextest", passed_lanes(no_archive))
        no_slices = [j for j in full_queue_jobs() if not j["name"].startswith("linux-nextest (")]
        self.assertNotIn("linux-nextest", passed_lanes(no_slices))

    def test_a_job_without_a_name_lists_nothing_it_could_hide(self):
        self.assertEqual(passed_lanes(full_queue_jobs() + [{"status": "completed"}]), [])


class DecideTests(unittest.TestCase):
    def test_passing_queue_run(self):
        api = FakeApi([queue_run()], full_queue_jobs())
        tested, lanes, _ = decide(api, REPO, SHA, BEFORE)
        self.assertTrue(tested)
        self.assertEqual(lanes, sorted(LANES))
        self.assertIn(f"event=merge_group&head_sha={SHA}", api.paths[0])

    def test_paginates_jobs(self):
        api = FakeApi([queue_run()], full_queue_jobs(), page_size=6)
        tested, lanes, _ = decide(api, REPO, SHA, BEFORE)
        self.assertTrue(tested)
        self.assertEqual(lanes, sorted(LANES))
        self.assertTrue(any(p.endswith("page=5") for p in api.paths))

    def test_fails_closed(self):
        cases = {
            "no run": FakeApi([], []),
            "failed run": FakeApi([queue_run(conclusion="failure")], full_queue_jobs()),
            "cancelled run": FakeApi([queue_run(conclusion="cancelled")], full_queue_jobs()),
            "unfinished run": FakeApi([queue_run(status="in_progress", conclusion=None)], full_queue_jobs()),
            "fewer jobs than total": FakeApi([queue_run()], full_queue_jobs(), total=99),
        }
        for label, api in cases.items():
            with self.subTest(label):
                self.assertEqual(decide(api, REPO, SHA, BEFORE)[:2], (False, []))

    def test_api_errors_fail_closed(self):
        def broken(path):
            raise OSError("HTTP 502")

        self.assertEqual(decide(broken, REPO, SHA, BEFORE)[:2], (False, []))
        self.assertEqual(decide(lambda path: {"message": "Bad credentials"}, REPO, SHA, BEFORE)[:2], (False, []))
        self.assertEqual(decide(lambda path: {"workflow_runs": "x"}, REPO, SHA, BEFORE)[:2], (False, []))

    def test_rejects_partial_commit_ids(self):
        api = FakeApi([queue_run()], full_queue_jobs())
        self.assertEqual(decide(api, REPO, SHA[:12], BEFORE)[:2], (False, []))
        self.assertEqual(decide(api, REPO, SHA, "0" * 39)[:2], (False, []))
        self.assertEqual(api.paths, [])

    def test_waits_for_a_finishing_queue_run(self):
        api = FakeApi([[queue_run(status="in_progress", conclusion=None)], [queue_run()]], full_queue_jobs())
        sleeps = []
        tested, lanes, _ = decide(api, REPO, SHA, BEFORE, wait_seconds=60, sleep=sleeps.append)
        self.assertTrue(tested)
        self.assertEqual(sleeps, [10])

    def test_stops_waiting_at_the_deadline(self):
        api = FakeApi([queue_run(status="in_progress", conclusion=None)], full_queue_jobs())
        sleeps = []
        self.assertEqual(decide(api, REPO, SHA, BEFORE, wait_seconds=30, sleep=sleeps.append)[:2], (False, []))
        self.assertEqual(sleeps, [10, 10, 10])


class MainTests(unittest.TestCase):
    def run_main(self, env: dict, fetch=None) -> str:
        with tempfile.TemporaryDirectory() as tmp:
            output = Path(tmp) / "out"
            args = ["--repository", REPO, "--sha", SHA, "--before", BEFORE, "--github-output", str(output), "--wait-seconds", "0"]
            with mock.patch.dict(os.environ, env, clear=True), redirect_stdout(io.StringIO()):
                if fetch is not None:
                    with mock.patch.object(ci_queue_tested, "_github_fetch", return_value=fetch):
                        self.assertEqual(ci_queue_tested.main(args), 0)
                else:
                    self.assertEqual(ci_queue_tested.main(args), 0)
            return output.read_text(encoding="utf-8")

    def test_writes_compact_outputs(self):
        written = self.run_main({"GITHUB_TOKEN": "t"}, FakeApi([queue_run()], full_queue_jobs()))
        self.assertEqual(written, "queue-tested=true\nqueue-passed-jobs=" + json.dumps(sorted(LANES), separators=(",", ":")) + "\n")

    def test_without_a_token_nothing_is_skipped(self):
        self.assertEqual(self.run_main({}), "queue-tested=false\nqueue-passed-jobs=[]\n")


def job_body(name: str) -> str:
    match = re.search(r"(?ms)^  " + re.escape(name) + r":\n(.*?)(?=^  [a-z][\w-]*:\n|\Z)", WORKFLOW)
    if not match:
        raise AssertionError(f"missing job {name}")
    return match.group(1)


def job_names() -> list[str]:
    jobs = WORKFLOW.split("\njobs:\n", 1)[1]
    return re.findall(r"(?m)^  ([a-z][\w-]*):$", jobs)


def job_if(name: str) -> str:
    match = re.search(r"(?m)^    if: (.*)$", job_body(name))
    return match.group(1) if match else ""


def clause(lane: str) -> str:
    return f"!contains(needs.detect-changes.outputs.queue-passed-jobs, '\"{lane}\"')"


class WorkflowWiringTests(unittest.TestCase):
    """The lane table, the job guards and `conclusion` must agree."""

    # Jobs that save a Rust cache only main may write. They always run on
    # main: skipping them would leave the cache stale and PRs would build cold.
    MAIN_CACHE_WRITERS = {"lint", "linux-nextest-build", "app-linux-compile"}
    # Linux jobs that never repeat queue work: the routing job itself, the
    # release-candidate proof, the queue-only watcher and the aggregate.
    LINUX_KEPT = {"detect-changes", "release-base-proof", "merge-group-fail-fast", "conclusion"} | MAIN_CACHE_WRITERS

    def gated(self) -> dict[str, str]:
        gated = {}
        for name in job_names():
            found = re.findall(r"queue-passed-jobs, '\"([\w-]+)\"'", job_if(name))
            if found:
                self.assertEqual(len(found), 1, name)
                gated[name] = found[0]
        return gated

    def test_every_gated_job_is_a_linux_lane_and_every_lane_is_gated(self):
        gated = self.gated()
        self.assertEqual(set(gated.values()), set(LANES))
        for name, lane in gated.items():
            body = job_body(name)
            self.assertRegex(body, r"(?m)^    runs-on: ubuntu-24\.04$", name)
            self.assertNotIn("matrix.os", body.split("    steps:", 1)[0], name)
            self.assertTrue(job_if(name).endswith(" && " + clause(lane)), name)

    def test_every_linux_job_repeating_queue_work_is_gated(self):
        gated = self.gated()
        for name in job_names():
            if re.search(r"(?m)^    runs-on: ubuntu-24\.04$", job_body(name)):
                self.assertTrue(name in gated or name in self.LINUX_KEPT, f"{name} runs on Linux but is not gated")
            else:
                self.assertNotIn(name, gated)

    def test_jobs_that_write_main_caches_always_run_on_main(self):
        writers = {
            name
            for name in job_names()
            if "save-if: ${{ github.ref == 'refs/heads/main' }}" in job_body(name)
            or "github.ref == 'refs/heads/main' && 'READ_WRITE'" in job_body(name)
        }
        linux_writers = {n for n in writers if re.search(r"(?m)^    runs-on: ubuntu-24\.04$", job_body(n))}
        self.assertEqual(linux_writers, self.MAIN_CACHE_WRITERS)
        for name in writers:
            self.assertNotIn("queue-passed-jobs", job_if(name), name)

    def test_conclusion_names_the_queue_only_for_gated_jobs(self):
        body = job_body("conclusion")
        self.assertEqual(body.count("queue-passed-jobs"), len(self.gated()))
        self.assertIn('expect_job linux-nextest-build "$run_workspace_lib"', body)
        self.assertNotIn("queue-passed-jobs", re.search(r"(?m)^          run_workspace_lib='.*'$", body).group(0))

    def test_lane_patterns_match_the_job_display_names(self):
        render = {"${{ matrix.partition }}": "slice:1/5", "${{ matrix.shard }}": "1"}
        for name, lane in self.gated().items():
            match = re.search(r"(?m)^    name: (.*)$", job_body(name))
            display = match.group(1) if match else name
            for template, value in render.items():
                display = display.replace(template, value)
            self.assertNotIn("${{", display, name)
            self.assertTrue(
                any(re.fullmatch(pattern, display) for pattern in LANES[lane]),
                f"{name} shows as {display!r}, which no pattern of lane {lane} matches",
            )

    def test_conclusion_expects_exactly_the_job_guard(self):
        body = job_body("conclusion")
        variables = dict(re.findall(r"(?m)^          (run_\w+)='\$\{\{ (.*) \}\}'$", body))
        for name in self.gated():
            match = re.search(r"(?m)^          expect_job " + re.escape(name) + r" (\S+|'\$\{\{ .* \}\}') '\$\{\{ needs\.", body)
            self.assertIsNotNone(match, name)
            expected = match.group(1)
            if expected.startswith('"$'):
                expected = variables[expected.strip('"$')]
            else:
                expected = expected[len("'${{ "):-len(" }}'")]
            self.assertEqual(expected, job_if(name), name)

    def test_detect_changes_computes_it_on_main_pushes_only(self):
        body = job_body("detect-changes")
        self.assertIn("      queue-tested: ${{ steps.queue-tested.outputs.queue-tested }}\n", body)
        self.assertIn("      queue-passed-jobs: ${{ steps.queue-tested.outputs.queue-passed-jobs }}\n", body)
        step = body.split("        id: queue-tested\n", 1)[1].split("      - ", 1)[0]
        self.assertIn("        if: github.event_name == 'push' && github.ref == 'refs/heads/main'\n", step)
        self.assertIn("python3 scripts/ci_queue_tested.py", step)
        self.assertIn("BEFORE_SHA: ${{ github.event.before }}", step)
        self.assertNotIn("continue-on-error", step)
        self.assertRegex(body, r"(?m)^      actions: read$")
        self.assertIn("python3 scripts/ci_queue_tested.test.py", body)


if __name__ == "__main__":
    unittest.main()
