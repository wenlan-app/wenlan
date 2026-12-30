#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Which branches a release may be made from."""

import unittest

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


if __name__ == "__main__":
    unittest.main(verbosity=2)
