#!/usr/bin/env python3

import json
import sys
import unittest
from pathlib import Path
from unittest import mock

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "scripts"))

import ci_runner_retry  # noqa: E402
from ci_runner_retry import RETRIED_EVENTS, UNREADABLE, classify, is_starved, max_retries  # noqa: E402


def job(job_id, name, conclusion, *, runner="GitHub Actions 1", steps=3, start="T19:07:00Z", end="T19:10:00Z"):
    return {
        "id": job_id,
        "name": name,
        "conclusion": conclusion,
        "runner_name": runner,
        "steps": [{}] * steps,
        "started_at": "2026-11-18" + start,
        "completed_at": "2026-11-18" + end,
    }


def starved(job_id, name, *, start="T19:07:15Z", end="T19:22:16Z"):
    return job(job_id, name, "cancelled", runner=None, steps=0, start=start, end=end)


class StarvedTests(unittest.TestCase):
    def test_no_runner_and_long_wait_is_starved(self):
        self.assertTrue(is_starved(starved(1, "mac"), []))

    def test_annotation_alone_is_enough(self):
        quick = starved(1, "mac", start="T19:07:15Z", end="T19:08:00Z")
        self.assertFalse(is_starved(quick, []))
        self.assertTrue(
            is_starved(
                quick,
                ["The job was not acquired by Runner of type hosted even after multiple attempts"],
            )
        )

    def test_a_job_that_ran_is_never_starved(self):
        self.assertFalse(is_starved(job(1, "mac", "failure", start="T19:00:00Z", end="T19:30:00Z"), []))
        self.assertFalse(
            is_starved(job(1, "mac", "cancelled", runner=None, steps=2, end="T19:30:00Z"), [])
        )
        self.assertFalse(is_starved(starved(1, "mac") | {"conclusion": "success"}, []))


LOST = "The hosted runner lost communication with the server. Anything in your workflow that terminates the runner process, starves it for CPU/Memory, or blocks its network access can cause this error."


def lost(job_id, name, *, start="T05:49:19Z", end="T06:38:19Z"):
    # Run 46817231562: the build step never finished and no step failed.
    dead = job(job_id, name, "failure", start=start, end=end)
    dead["steps"] = [
        {"name": "Set up job", "conclusion": "success"},
        {"name": "Build workspace-lib nextest archive", "status": "in_progress", "conclusion": None},
        {"name": "Publish workspace-lib nextest archive", "status": "pending", "conclusion": None},
    ]
    return dead


class LostRunnerTests(unittest.TestCase):
    def test_a_runner_that_died_mid_step_counts_as_starved(self):
        self.assertTrue(is_starved(lost(1, "linux-nextest archive"), [LOST]))

    def test_without_the_annotation_a_failed_job_is_a_real_failure(self):
        self.assertFalse(is_starved(lost(1, "linux-nextest archive"), []))
        self.assertFalse(is_starved(lost(1, "linux-nextest archive"), ["Process completed with exit code 1."]))

    def test_a_step_that_failed_on_its_own_blocks_it(self):
        dead = lost(1, "linux-nextest archive")
        dead["steps"][1] = {"name": "Build workspace-lib nextest archive", "conclusion": "failure"}
        self.assertFalse(is_starved(dead, [LOST]))
        dead["steps"][1] = {"name": "Build workspace-lib nextest archive", "conclusion": "timed_out"}
        self.assertFalse(is_starved(dead, [LOST]))

    def test_a_runner_shut_down_mid_step_counts_even_though_the_step_failed(self):
        # Run 46871075330: the build was killed (exit 143), so the step failed.
        dead = lost(1, "linux-nextest archive", start="T11:27:48Z", end="T11:33:00Z")
        dead["steps"][1] = {"name": "Build workspace-lib nextest archive", "conclusion": "failure"}
        shutdown = "2026-12-02T11:32:59.1331206Z ##[error]The runner has received a shutdown signal. This can happen when the runner service is stopped, or a manually started runner is canceled."
        self.assertTrue(is_starved(dead, ["Process completed with exit code 143.", shutdown]))
        self.assertFalse(is_starved(dead, ["Process completed with exit code 143."]))

    def test_merge_queue_drop_from_2026_12_02_is_retried(self):
        jobs = [
            job(1, "merge-group-fail-fast", "success", start="T05:30:52Z", end="T06:38:24Z"),
            lost(2, "linux-nextest archive"),
            job(3, "linux integration tests", "success", start="T06:02:53Z", end="T06:16:58Z"),
            job(4, "linux-nextest (${{ matrix.partition }})", "skipped", runner=None, steps=0,
                start="T06:38:20Z", end="T06:38:19Z"),
            job(5, "conclusion", "failure", start="T06:38:26Z", end="T06:38:28Z"),
        ]
        retry, reason = classify(jobs, {2: [LOST]})
        self.assertTrue(retry, reason)
        self.assertIn("linux-nextest archive", reason)

    def test_a_lost_runner_beside_a_real_failure_is_not_retried(self):
        jobs = [
            lost(1, "linux-nextest archive"),
            job(2, "lint", "failure", start="T05:35:31Z", end="T05:38:59Z"),
            job(3, "conclusion", "failure", start="T06:38:26Z", end="T06:38:28Z"),
        ]
        retry, reason = classify(jobs, {1: [LOST]})
        self.assertFalse(retry)
        self.assertIn("lint", reason)


class ClassifyTests(unittest.TestCase):
    def test_merge_queue_drop_from_2026_11_18_is_retried(self):
        # Run 44376916467: one macOS leg never got a runner, fail-fast then
        # cancelled the rest, and `conclusion` failed.
        jobs = [
            job(1, "merge-group-fail-fast", "cancelled", end="T19:22:35Z"),
            job(2, "test (windows-2022)", "cancelled", steps=29, end="T19:22:51Z"),
            job(3, "linux-nextest (slice:1/5)", "cancelled", steps=11, end="T19:22:40Z"),
            starved(4, "native-platform-contracts (macos-15)"),
            job(5, "macos-nextest (${{ matrix.partition }})", "cancelled", runner=None, steps=0,
                start="T19:23:04Z", end="T19:23:03Z"),
            job(6, "conclusion", "failure", end="T19:23:10Z"),
            job(7, "fmt", "success"),
            job(8, "docs", "skipped"),
        ]
        retry, reason = classify(jobs, {})
        self.assertTrue(retry, reason)
        self.assertIn("native-platform-contracts (macos-15)", reason)

    def test_a_real_failure_is_never_retried(self):
        jobs = [
            starved(1, "macos-nextest (slice:1/3)"),
            job(2, "linux-nextest (slice:2/5)", "failure", end="T19:20:00Z"),
            job(3, "conclusion", "failure"),
        ]
        retry, reason = classify(jobs, {})
        self.assertFalse(retry)
        self.assertIn("linux-nextest (slice:2/5)", reason)

    def test_a_job_cancelled_before_the_starved_one_finished_blocks(self):
        # Cancelled with steps before any runner shortage showed: its own
        # timeout, not the fail-fast cascade.
        jobs = [
            starved(1, "app-check"),
            job(2, "app-e2e (shard 1/4)", "cancelled", steps=9, end="T19:15:00Z"),
        ]
        self.assertFalse(classify(jobs, {})[0])

    def test_a_job_that_hit_its_own_time_limit_blocks(self):
        # GitHub reports a timeout as cancelled, like the cascade.
        jobs = [starved(1, "app-check"), job(2, "macos-nextest (slice:1/3)", "cancelled", end="T20:10:00Z")]
        self.assertTrue(classify(jobs, {})[0])
        limit = "The job has exceeded the maximum execution time of 1h0m0s"
        self.assertFalse(classify(jobs, {2: [limit]})[0])
        self.assertFalse(classify(jobs, {2: [UNREADABLE]})[0])
        self.assertTrue(classify(jobs, {1: [UNREADABLE]})[0])

    def test_nothing_starved_means_no_retry(self):
        jobs = [job(1, "fmt", "failure"), job(2, "conclusion", "failure")]
        self.assertEqual(classify(jobs, {}), (False, "no job was starved of a runner"))

    def test_annotation_marks_a_quick_failure_as_starved(self):
        jobs = [
            job(9, "test (macos-15)", "failure", runner=None, steps=0, start="T19:07:00Z", end="T19:08:00Z"),
            job(10, "conclusion", "failure"),
        ]
        self.assertFalse(classify(jobs, {})[0])
        self.assertTrue(classify(jobs, {9: ["was not acquired by Runner of type hosted"]})[0])


def app_build(job_id, system, failed_step):
    """A desktop app job of the Release run that failed at FAILED_STEP."""

    built = job(job_id, f"Build {system} desktop app bundle", "failure")
    names = ["Set up job", "Checkout", built["name"], "Notarize and staple the DMG", "Upload the artifact"]
    at = names.index(failed_step)
    built["steps"] = [
        {"name": name, "conclusion": "success" if i < at else "failure" if i == at else "skipped"}
        for i, name in enumerate(names)
    ]
    return built


class ReleaseBuildTests(unittest.TestCase):
    linux = "Build Linux desktop app bundle"

    def test_the_first_try_of_0_24_4_is_retried(self):
        # Run 52016290462: two jobs got no Mac, and the Linux packages failed on a 503.
        jobs = [
            starved(1, "Build macOS desktop app bundle"),
            starved(2, "Update Homebrew tap"),
            app_build(3, "Linux", self.linux),
            job(4, "Publish to npm", "success"),
            job(5, "Promote the prerelease", "skipped", runner=None, steps=0),
        ]
        self.assertTrue(classify(jobs, {}, release_try=1)[0])
        self.assertFalse(classify(jobs, {})[0])

    def test_a_build_failure_alone_is_retried(self):
        self.assertTrue(classify([app_build(1, "Linux", self.linux)], {}, release_try=1)[0])
        self.assertTrue(classify([app_build(1, "macOS", "Checkout")], {}, release_try=1)[0])

    def test_nothing_after_the_build_is_retried(self):
        # A second submission would queue behind the first one at Apple.
        jobs = [app_build(1, "macOS", "Notarize and staple the DMG")]
        self.assertFalse(classify(jobs, {}, release_try=1)[0])

    def test_a_cancelled_job_that_had_a_machine_blocks_it(self):
        notarizing = job(2, "Build macOS desktop app bundle", "cancelled", end="T19:40:00Z")
        jobs = [starved(1, "Update Homebrew tap"), notarizing]
        self.assertFalse(classify(jobs, {}, release_try=1)[0])
        self.assertTrue(classify(jobs, {})[0])

    def test_a_failed_publishing_job_blocks_it(self):
        jobs = [app_build(1, "Linux", self.linux), job(2, "Publish to npm", "failure")]
        self.assertFalse(classify(jobs, {}, release_try=1)[0])
        self.assertFalse(classify(jobs[1:], {}, release_try=1)[0])

    def test_a_machine_that_died_is_retried_only_while_building(self):
        for name, step, retried in [
            ("Build macOS desktop app bundle", "Build macOS desktop app bundle", True),
            ("Build macOS desktop app bundle", "Notarize and staple the DMG", False),
            ("Promote the prerelease", "Promote", False),
        ]:
            dead = job(1, name, "failure")
            before = [] if step == name else [{"name": name, "conclusion": "success"}]
            dead["steps"] = [*before, {"name": step, "status": "in_progress", "conclusion": None}]
            for attempt in (1, 3):
                self.assertEqual(classify([dead], {1: [LOST]}, release_try=attempt)[0], retried, (step, attempt))
            other = [dead, app_build(2, "Linux", self.linux), starved(3, "Update Homebrew tap")]
            self.assertEqual(classify(other, {1: [LOST]}, release_try=1)[0], retried, step)

    def test_the_build_step_has_the_name_of_its_job(self):
        release = (ROOT / ".github/workflows/release.yml").read_text(encoding="utf-8")
        for name in ci_runner_retry.BUILD_JOBS:
            self.assertEqual(release.count(f"\n    name: {name}\n"), 1, name)
            self.assertEqual(release.count(f"\n      - name: {name}\n"), 1, name)

    def test_only_the_first_try_of_a_release_run(self):
        for path, attempt, retried in [
            (".github/workflows/release.yml", 1, True),
            (".github/workflows/release.yml", 2, False),
            (".github/workflows/ci.yml", 1, False),
        ]:
            run = {"event": "push", "head_branch": "v0.24.4", "conclusion": "failure",
                   "run_attempt": attempt, "path": path}
            calls = []

            def gh(*args):
                calls.append(args)
                return json.dumps(run)

            with (
                mock.patch.object(ci_runner_retry, "_gh", gh),
                mock.patch.object(ci_runner_retry, "_run_jobs", return_value=[app_build(1, "Linux", self.linux)]),
                mock.patch.object(ci_runner_retry, "_annotations", return_value=[]),
            ):
                ci_runner_retry._main(["--repo", "o/r", "--run-id", "5"])
            self.assertEqual(any("POST" in call for call in calls), retried, (path, attempt))


class RetryLimitTests(unittest.TestCase):
    def test_runs_a_release_waits_for_are_retried_more(self):
        release_pr = {"event": "pull_request", "head_branch": "release-please--branches--main"}
        by_hand = {"event": "workflow_dispatch", "head_branch": "main"}
        publishing = {"event": "push", "head_branch": "v0.24.2", "path": ".github/workflows/release.yml"}
        self.assertEqual([max_retries(run) for run in (release_pr, by_hand, publishing)], [5, 5, 5])
        self.assertIn("workflow_dispatch", RETRIED_EVENTS)

    def test_the_release_line_is_waited_for_too(self):
        for event, branch in (("pull_request", "release-please--branches--release"), ("workflow_dispatch", "release")):
            self.assertEqual(max_retries({"event": event, "head_branch": branch}), 5)

    def test_every_other_run_keeps_two(self):
        for event, branch in (("pull_request", "claude/fix"), ("push", "main"), ("workflow_dispatch", "claude/fix")):
            self.assertEqual(max_retries({"event": event, "head_branch": branch}), 2)

    def test_a_retry_never_pushes_out_a_newer_waiting_main_run(self):
        # 2026-12-25 09:51Z: the retry of run 51753759420 dropped 51765654897.
        run = {"event": "push", "head_branch": "main", "conclusion": "failure", "run_attempt": 1}
        for waiting, retried in (([], True), ([{"id": 4}], True), ([{"id": 6}], False)):
            calls = []

            def gh(*args):
                calls.append(args)
                return json.dumps({"workflow_runs": waiting} if "status=pending" in args[-1] else run)

            with (
                mock.patch.object(ci_runner_retry, "_gh", gh),
                mock.patch.object(ci_runner_retry, "_run_jobs", return_value=[starved(1, "macos-nextest")]),
                mock.patch.object(ci_runner_retry, "_annotations", return_value=["not acquired by Runner"]),
            ):
                ci_runner_retry._main(["--repo", "o/r", "--run-id", "5"])
            self.assertEqual(any("POST" in call for call in calls), retried)

    def test_publishing_is_retried_while_a_main_run_waits(self):
        run = {"event": "push", "head_branch": "v0.24.2", "conclusion": "failure", "run_attempt": 1,
               "path": ".github/workflows/release.yml"}
        calls = []

        def gh(*args):
            calls.append(args)
            return json.dumps({"workflow_runs": [{"id": 6}]} if "status=pending" in args[-1] else run)

        with (
            mock.patch.object(ci_runner_retry, "_gh", gh),
            mock.patch.object(ci_runner_retry, "_run_jobs", return_value=[starved(1, "Build macOS desktop app bundle")]),
            mock.patch.object(ci_runner_retry, "_annotations", return_value=["not acquired by Runner"]),
        ):
            ci_runner_retry._main(["--repo", "o/r", "--run-id", "5"])
        self.assertTrue(any("POST" in call for call in calls))


if __name__ == "__main__":
    unittest.main()
