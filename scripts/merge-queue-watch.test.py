#!/usr/bin/env python3
"""Run the merge queue watcher's step against a stand-in `gh`."""

from __future__ import annotations

import os
import re
import subprocess
import tempfile
import textwrap
import time
import unittest
from pathlib import Path

NOW = int(time.time())
WORKFLOW = Path(__file__).resolve().parents[1] / ".github/workflows/merge-queue-watch.yml"

# Answers from files in $FAKE: `runs` is one listing per look (blank line
# between looks, nothing left = no runs), `jobs-<id>` and `ref-<branch>` as
# named. A missing jobs file is an API error; a missing ref file is a 200.
FAKE_GH = r"""#!/bin/bash
all="$*"
case "$all" in
  *"/cancel"*) id="${all%/cancel*}"; echo "${id##*/}" >>"$FAKE/cancelled" ;;
  *"/workflows/ci.yml/runs"*)
    look=$(cat "$FAKE/look" 2>/dev/null || echo 1)
    echo $((look + 1)) >"$FAKE/look"
    if [ -f "$FAKE/error-$look" ]; then exit 1; fi
    cat "$FAKE/runs-$look" 2>/dev/null || true ;;
  *"/comments"*) id="${all%%/comments*}"; echo "${id##*/}" >>"$FAKE/told" ;;
  *"/jobs?"*) id="${all#*/runs/}"; cat "$FAKE/jobs-${id%%/*}" 2>/dev/null ;;
  *"/git/ref/heads/"*)
    status=$(cat "$FAKE/ref-${all##*/}" 2>/dev/null || echo 200)
    echo "HTTP/2.0 $status X"
    [ "$status" = 200 ] ;;
  *) echo "unexpected: $all" >&2; exit 2 ;;
esac
"""


class WatcherTests(unittest.TestCase):
    def watch(self, files: dict[str, str], log: str = "cancelled") -> list[str]:
        workflow = WORKFLOW.read_text(encoding="utf-8")
        script = textwrap.dedent(workflow.split("        run: |\n", 1)[1])
        with tempfile.TemporaryDirectory() as raw:
            root = Path(raw)
            for name, text in files.items():
                (root / name).write_text(text, encoding="utf-8")
            for name, text in {"gh": FAKE_GH, "sleep": "#!/bin/bash\n"}.items():
                (root / name).write_text(text, encoding="utf-8")
                (root / name).chmod(0o755)
            subprocess.run(
                ["bash", "-e", "-c", script],
                env={**os.environ, "PATH": f"{root}:{os.environ['PATH']}", "FAKE": raw, "REPO": "o/r"},
                check=True,
                timeout=60,
                capture_output=True,
            )
            written = root / log
            return written.read_text(encoding="utf-8").split() if written.exists() else []

    def test_each_run_is_judged_on_its_own(self):
        runs = "".join(f"{n}\tgh-readonly-queue/main/pr-{n}\t{NOW}\n" for n in range(1, 8))
        cancelled = self.watch({
            "runs-1": runs,
            "jobs-1": "lint\tsuccess\napp-e2e\t\n",
            "jobs-2": "lint\tfailure\napp-e2e\t\n",
            "jobs-3": "lint\ttimed_out\nconclusion\t\n",  # reporting already
            "jobs-4": "lint\t\n",
            "ref-pr-4": "404",
            "jobs-5": "lint\t\n",
            "ref-pr-5": "502",
            "jobs-6": "conclusion\tsuccess\n",  # landed, branch deleted
            "ref-pr-6": "404",
            # 7 has no jobs answer: could not tell.
        })
        self.assertEqual(cancelled, ["2", "4"])

    def test_keeps_looking_through_errors_and_empty_lists_and_sees_new_runs(self):
        cancelled = self.watch({
            "error-1": "",
            "runs-4": f"8\tgh-readonly-queue/main/pr-8\t{NOW}\n",
            "jobs-8": "fmt\tcancelled\n",
        })
        self.assertEqual(cancelled, ["8"])

    def test_a_run_over_an_hour_old_is_told_once(self):
        runs = (
            f"1\tgh-readonly-queue/main/pr-51-abc\t{NOW - 61 * 60}\n"
            f"2\tgh-readonly-queue/main/pr-52-abc\t{NOW - 50 * 60}\n"
        )
        files = {"runs-1": runs, "runs-2": runs, "jobs-1": "lint\t\n", "jobs-2": "lint\t\n"}
        self.assertEqual(self.watch(files, log="told"), ["51"])

    def test_one_watcher_at_a_time_and_none_inside_ci(self):
        text = WORKFLOW.read_text(encoding="utf-8")
        self.assertRegex(text, r"(?m)^concurrency:\n  group: merge-queue-watch\n  cancel-in-progress: false$")
        self.assertNotIn("actions/checkout", text)
        loop = int(re.search(r'"\$SECONDS" -lt (\d+)', text).group(1))
        limit = int(re.search(r"timeout-minutes: (\d+)", text).group(1)) * 60
        self.assertLess(loop, limit)


if __name__ == "__main__":
    unittest.main()
