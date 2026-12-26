#!/usr/bin/env python3
"""Unit tests for scripts/root_files_check.py."""
import subprocess
import sys
import unittest
from pathlib import Path

SCRIPT = Path(__file__).with_name("root_files_check.py")


def run(names):
    return subprocess.run([sys.executable, SCRIPT], input=names, capture_output=True, text=True)


class RootFilesCheck(unittest.TestCase):
    def test_a_new_root_file_fails_and_is_named(self):
        result = run("README.md\nNOTES.md\n")
        self.assertEqual(result.returncode, 1)
        self.assertIn("NOTES.md is new", result.stdout)
        self.assertNotIn("README.md is new", result.stdout)

    def test_known_entries_pass(self):
        self.assertEqual(run("README.md\ncrates\n").returncode, 0)

    def test_an_empty_listing_is_not_a_pass(self):
        self.assertEqual(run("").returncode, 1)


if __name__ == "__main__":
    unittest.main()
