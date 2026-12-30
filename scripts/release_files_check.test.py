#!/usr/bin/env python3
"""Unit tests for scripts/release_files_check.py."""
import importlib.util
import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SPEC = importlib.util.spec_from_file_location("release_files_check", ROOT / "scripts/release_files_check.py")
check = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(check)

VERSION_BUMP = '@@ -24,7 +24,7 @@\n-version = "0.23.5"   # x-release-please-version\n+version = "0.24.0"   # x-release-please-version\n'
DEP_EDIT = '@@ -40,3 +40,3 @@\n version = "0.23.5"   # x-release-please-version\n-serde = "1.0.1"\n+serde = "1.0.2"\n'


class ReleaseFilesCheck(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.addCleanup(os.chdir, os.getcwd())
        os.chdir(folder.name)
        self.git("init", "-q")
        self.git("-c", "user.name=t", "-c", "user.email=t@t", "commit", "--allow-empty", "-qm", "start")
        self.source = self.git("rev-parse", "HEAD")

    def git(self, *args):
        return subprocess.run(["git", *args], check=True, capture_output=True, text=True).stdout.strip()

    def commit_config(self, value):
        Path("release-please-config.json").write_text(value)
        self.git("add", "release-please-config.json")
        self.git("-c", "user.name=t", "-c", "user.email=t@t", "commit", "--allow-empty", "-qm", "config")
        return self.git("rev-parse", "HEAD")

    def test_return_uses_top_level_json_values(self):
        missing = self.commit_config('{"packages":{".":{}}}')
        base = self.commit_config(json.dumps({"packages": {".": {}}, "last-release-sha": "f" * 40}))
        nested = self.commit_config(json.dumps({"packages": {".": {"last-release-sha": self.source}}}))
        head = self.commit_config(json.dumps({"packages": {".": {}}, "last-release-sha": self.source}))
        reformatted = self.commit_config(json.dumps({"packages": {".": {}}, "last-release-sha": self.source}, indent=2))
        self.assertFalse(check.returned(base, nested))
        self.assertTrue(check.returned(base, head))
        self.assertTrue(check.returned(missing, head))
        self.assertFalse(check.returned(missing, missing))
        upper = self.commit_config(json.dumps({"last-release-sha": self.source.upper()}))
        self.assertFalse(check.returned(base, upper))
        self.assertFalse(check.returned(upper, head))
        self.assertFalse(check.returned(head, reformatted))
        self.assertFalse(check.returned("missing", head))

    def test_return_requires_existing_ancestor_commit(self):
        base = self.commit_config(json.dumps({"last-release-sha": "e" * 40}))
        for sha in ("0" * 40, "f" * 40, base):
            head = self.commit_config(json.dumps({"last-release-sha": sha}))
            self.assertEqual(check.returned(base, head), sha == base)
        later = self.git("rev-parse", "HEAD")
        head = self.commit_config(json.dumps({"last-release-sha": later}))
        self.assertFalse(check.returned(base, head))
        self.git("-c", "user.name=t", "-c", "user.email=t@t", "tag", "-am", "tag", "marker", self.source)
        tag = self.git("rev-parse", "marker")
        head = self.commit_config(json.dumps({"last-release-sha": tag}))
        self.assertFalse(check.returned(base, head))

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
