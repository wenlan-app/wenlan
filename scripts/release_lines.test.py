#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Which branches a release may be made from."""

import unittest
from pathlib import Path

from release_lines import LINES, is_release_pr, line_of, pr_branch


class ReleaseLinesTests(unittest.TestCase):
    def test_only_main_and_release_can_release(self) -> None:
        self.assertEqual(LINES, ("main", "release"))
        self.assertEqual(pr_branch("main"), "release-please--branches--main")
        self.assertEqual(pr_branch("release"), "release-please--branches--release")
        for branch in ("topic", "release/0.25", "refs/heads/release", ""):
            with self.assertRaises(ValueError):
                pr_branch(branch)

    def test_a_release_pr_merges_only_into_its_own_line(self) -> None:
        for base in (*LINES, "topic", None):
            for line in LINES:
                self.assertEqual(is_release_pr(base, pr_branch(line)), base == line)
            self.assertFalse(is_release_pr(base, "topic"))
            self.assertFalse(is_release_pr(base, None))

    def test_a_branch_names_its_line(self) -> None:
        for line in LINES:
            self.assertEqual(line_of(pr_branch(line)), line)
        for branch in ("release-please--branches--topic", "main", "release", None):
            self.assertIsNone(line_of(branch))


class WorkflowTests(unittest.TestCase):
    def test_every_release_step_knows_its_line(self):
        """A step that forgets the line asks for main's proof, or tests nothing on `release`."""
        workflows = Path(__file__).resolve().parent.parent / ".github" / "workflows"
        for name, count, text in [
            ("ci.yml", 2, "    branches: [main, release]\n"),
            ("ci.yml", 1, "cancel-in-progress: ${{ github.ref != 'refs/heads/main' && github.ref != 'refs/heads/release' }}"),
            ("ci.yml", 1, "(github.ref == 'refs/heads/main' || github.ref == 'refs/heads/release')"),
            ("ci.yml", 1, '            --line "$GITHUB_REF_NAME" \\\n'),
            ("ci.yml", 2, "          BASE_REF: ${{ github.event.pull_request.base.ref }}\n"),
            ("ci.yml", 1, '          --line "$BASE_REF"\n'),
            ("ci.yml", 1, '            --base-ref "$BASE_REF" \\\n'),
            ("release-please.yml", 1, "    branches: [main, release]\n"),
            ("release-please.yml", 1, '.head_branch == $line and ($line == "main" or $line == "release") and'),
            ("release-please.yml", 1, "  group: release-please-${{ github.event.workflow_run.head_branch }}\n"),
            ("release-please.yml", 2, "          OBSERVED_LINE: ${{ github.event.workflow_run.head_branch }}\n"),
            ("release-please.yml", 1, '--line "$OBSERVED_LINE"'),
            ("release-pr-maintenance.yml", 2, '            --line "$GITHUB_REF_NAME" \\\n'),
            ("release.yml", 2, '              --line "$line" \\\n'),
            ("release.yml", 1, '!= "chore(release): release "* ]] || line=release\n'),
            ("release.yml", 1, '(.base.ref == "main" or .base.ref == "release")'
             ' and .head.ref == "release-please--branches--" + .base.ref and .merged_at != null'),
        ]:
            with self.subTest(workflow=name, text=text):
                self.assertEqual((workflows / name).read_text(encoding="utf-8").count(text), count)

if __name__ == "__main__":
    unittest.main(verbosity=2)
