#!/usr/bin/env python3
"""Unit tests for scripts/release_files_check.py."""
import importlib.util
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SPEC = importlib.util.spec_from_file_location("release_files_check", ROOT / "scripts/release_files_check.py")
check = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(check)

VERSION_BUMP = '@@ -24,7 +24,7 @@\n-version = "0.23.5"   # x-release-please-version\n+version = "0.24.0"   # x-release-please-version\n'
DEP_EDIT = '@@ -40,3 +40,3 @@\n version = "0.23.5"   # x-release-please-version\n-serde = "1.0.1"\n+serde = "1.0.2"\n'


class ReleaseFilesCheck(unittest.TestCase):
    def test_changelog_edit_fails(self):
        self.assertEqual(len(check.problems([{"filename": "CHANGELOG.md", "patch": "+x"}])), 1)

    def test_version_line_edit_fails(self):
        self.assertEqual(len(check.problems([{"filename": "Cargo.toml", "patch": VERSION_BUMP}])), 1)

    def test_other_edit_in_same_file_passes(self):
        self.assertEqual(check.problems([{"filename": "Cargo.toml", "patch": DEP_EDIT},
                                         {"filename": "docs/release-notes/0.24.0.md"}]), [])

    def test_marker_outside_cargo_toml_passes(self):
        self.assertEqual(check.problems([{"filename": "scripts/bump-version.sh", "patch": VERSION_BUMP}]), [])

    def test_cargo_toml_without_diff_fails(self):
        self.assertEqual(len(check.problems([{"filename": "app/Cargo.toml", "changes": 3}])), 1)


if __name__ == "__main__":
    unittest.main()
