#!/usr/bin/env python3
"""Unit tests for open PR overlaps."""
import importlib.util
import unittest
from pathlib import Path

SPEC = importlib.util.spec_from_file_location('overlaps', Path(__file__).with_name('pr_open_overlaps.py'))
check = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(check)


class OpenOverlaps(unittest.TestCase):
    def test_overlaps(self):
        prs = [
            {'number': 1, 'title': 'first', 'headRefName': 'fix', 'files': [{'path': 'a'}]},
            {'number': 2, 'title': 'other', 'headRefName': 'fix2', 'files': [{'path': 'b'}]},
            {'number': 3, 'title': 'release', 'headRefName': 'release-please--x', 'files': [{'path': 'a'}]},
            {'number': 4, 'title': 'bot', 'headRefName': 'dependabot/x', 'files': [{'path': 'a'}]},
            {'number': 5, 'title': 'new', 'headRefName': 'fix3', 'files': [{'path': 'a'}]},
        ]
        self.assertEqual(check.overlaps(['a'], prs), [(1, 'first', ['a']), (5, 'new', ['a'])])
        self.assertEqual(check.overlaps(['z'], prs), [])
        self.assertEqual(check.overlaps(['a'], prs, 5), [(1, 'first', ['a'])])
        self.assertEqual(check.overlaps(['a'], prs, 1), [])


if __name__ == '__main__':
    unittest.main()
