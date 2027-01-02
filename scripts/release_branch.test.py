#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Tests for scripts/release_branch.py: python3 scripts/release_branch.test.py"""

import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest import mock

import release_branch as rb

COMMIT_MSG_HOOK = Path(__file__).resolve().parent.parent / ".githooks/commit-msg"

RULES = [
    {"type": "merge_queue"},
    {"type": "required_status_checks", "parameters": {
        "required_status_checks": [{"context": "conclusion"}, {"context": "maintainer gate"}]}},
]


def ci(sha, minute, **changed):
    return {"head_sha": sha, "created_at": f"2027-01-01T00:{minute:02}:00Z", "event": "push",
            "head_branch": "main", "conclusion": "success", **changed}


class PickTests(unittest.TestCase):
    def test_only_a_commit_with_green_ci_on_main_is_cut(self):
        runs = [ci("old", 1), ci("new", 2), ci("red", 3, conclusion="failure"),
                ci("other", 4, head_branch="release"), ci("queued", 5, event="merge_group")]
        self.assertEqual(rb.pick(runs), "new")
        self.assertEqual(rb.pick(runs, "old"), "old")
        for at in ("red", "other", "queued", "unknown"):
            with self.assertRaisesRegex(rb.Refused, "not green"):
                rb.pick(runs, at)
        with self.assertRaisesRegex(rb.Refused, "not green"):
            rb.pick(runs[2:])

    def test_a_branch_without_the_queue_or_a_required_check_is_not_guarded(self):
        self.assertTrue(rb.guarded(RULES))
        one = json.loads(json.dumps(RULES))
        one[1]["parameters"]["required_status_checks"].pop()
        for rules in ([], RULES[:1], RULES[1:], one):
            self.assertFalse(rb.guarded(rules))


class BranchTests(unittest.TestCase):
    """A real origin with a main and a release branch; only GitHub's answers are made up."""

    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.addCleanup(os.chdir, os.getcwd())
        os.chdir(folder.name)
        quiet = {"GIT_CONFIG_GLOBAL": os.devnull, "GIT_CONFIG_SYSTEM": os.devnull}
        for who in ("AUTHOR", "COMMITTER"):
            quiet |= {f"GIT_{who}_NAME": "t", f"GIT_{who}_EMAIL": "t@example.invalid"}
        environment = mock.patch.dict(os.environ, quiet)
        environment.start()
        self.addCleanup(environment.stop)
        self.sh("git", "init", "-q", "--bare", "-b", "main", "origin.git")
        self.sh("git", "clone", "-q", "origin.git", "work")
        os.chdir("work")
        self.sh("git", "switch", "-q", "-c", "main")
        Path("scripts").mkdir()
        Path("scripts/release_branch.py").write_text("# available on release\n")
        Path("scripts/bump-version.sh").write_text('printf "version = %s\\n" "$(cat version.txt)" >Cargo.toml\n')
        Path("release-please-config.json").write_text('{"packages": {".": {}}, "$schema": "s"}\n')
        self.cut = self.commit("feat: start (#1)", {
            "version.txt": "1.0.0\n", ".release-please-manifest.json": '{".": "1.0.0"}\n',
            "CHANGELOG.md": "# Changelog\n\n## 1.0.0\n", "a.txt": "a\n"})
        self.sh("git", "push", "-q", "origin", "main", "main:release")
        self.answers = {}
        answers = mock.patch.object(rb, "gh", self.gh)
        answers.start()
        self.addCleanup(answers.stop)
        self.sent = []

    def gh(self, path, *args):
        if args:
            self.sent.append((path, args))
            return None
        return self.answers[path.partition("?")[0]]

    def sh(self, *command):
        return subprocess.run(command, check=True, capture_output=True, text=True).stdout.strip()

    def commit(self, subject, files):
        for name, text in files.items():
            Path(name).write_text(text)
        self.sh("git", "add", "-A")
        self.sh("git", "commit", "-qm", subject)
        return self.sh("git", "rev-parse", "HEAD")

    def on(self, line, subject, files):
        self.sh("git", "switch", "-q", "-C", line, f"origin/{line}")
        sha = self.commit(subject, files)
        self.sh("git", "push", "-q", "origin", line)
        return sha

    def release(self, published=True):
        sha = self.on("release", "chore(release): release 1.0.1 (#9)", {
            "version.txt": "1.0.1\n", ".release-please-manifest.json": '{".": "1.0.1"}\n',
            "CHANGELOG.md": "# Changelog\n\n## 1.0.1\n\n- fix\n\n## 1.0.0\n"})
        self.answers |= {"git/ref/tags/v1.0.1": {"object": {"sha": sha}},
                         "releases/tags/v1.0.1": {"draft": not published, "prerelease": False}}
        return sha

    def test_cut_makes_the_branch_once_and_only_behind_the_queue(self):
        self.answers = {
            "git/matching-refs/heads/release": [{"ref": "refs/heads/release-please--branches--main"}],
            "rules/branches/release": RULES,
            "actions/workflows/ci.yml/runs": {"workflow_runs": [ci(self.cut, 1)]}}
        self.assertEqual(rb.main(["cut"]), 0)
        self.assertEqual(self.sent, [("git/refs", ("-f", "ref=refs/heads/release", "-f", f"sha={self.cut}"))])
        for change in ({"rules/branches/release": RULES[:1]},
                       {"git/matching-refs/heads/release": [{"ref": "refs/heads/release"}]}):
            self.sent.clear()
            with mock.patch.dict(self.answers, change):
                self.assertEqual(rb.main(["cut"]), 1)
            self.assertEqual(self.sent, [])

    def test_cut_refuses_a_commit_missing_this_script(self):
        self.sh("git", "rm", "-q", "scripts/release_branch.py")
        self.sh("git", "commit", "-qm", "remove script")
        sha = self.sh("git", "rev-parse", "HEAD")
        self.answers = {"git/matching-refs/heads/release": [], "rules/branches/release": RULES,
                        "actions/workflows/ci.yml/runs": {"workflow_runs": [ci(sha, 1)]}}
        self.assertEqual(rb.main(["cut"]), 1)
        self.assertEqual(self.sent, [])

    def test_reverted_main_change_does_not_count(self):
        self.on("release", "fix: shared", {"a.txt": "fixed\n"})
        sha = self.on("main", "fix: same patch on main", {"a.txt": "fixed\n"})
        self.sh("git", "revert", "--no-edit", sha)
        self.sh("git", "push", "-q", "origin", "main")
        with self.assertRaisesRegex(rb.Refused, "fix: shared"):
            rb.check()

    def test_cherry_pick_reverted_before_cut_is_refused_until_revert_is_reverted(self):
        sha = self.on("main", "fix: before cut", {"a.txt": "fixed\n"})
        self.sh("git", "revert", "--no-edit", sha)
        revert = self.sh("git", "rev-parse", "HEAD")
        self.sh("git", "push", "-q", "origin", "main", "main:release")
        self.sh("git", "switch", "-q", "-C", "release", "origin/release")
        self.sh("git", "cherry-pick", "-x", sha)
        self.sh("git", "push", "-q", "origin", "release")
        with self.assertRaisesRegex(rb.Refused, "fix: before cut"):
            rb.check()
        self.sh("git", "switch", "-q", "main")
        self.sh("git", "revert", "--no-edit", revert)
        self.sh("git", "push", "-q", "origin", "main")
        rb.check()

    def test_return_refuses_existing_untracked_file_before_version_step(self):
        self.on("main", "alter version step", {"scripts/bump-version.sh": "echo overwritten >private.txt\n"})
        self.release()
        Path("private.txt").write_text("keep me\n")
        with self.assertRaisesRegex(rb.Refused, "untracked"):
            rb.bring_back()
        self.assertEqual(Path("private.txt").read_text(), "keep me\n")

    def test_return_refuses_unexpected_version_step_changes(self):
        self.on("main", "alter version step", {"scripts/bump-version.sh": "echo bad >a.txt\n"})
        self.release()
        with self.assertRaisesRegex(rb.Refused, "unexpected changed files: a.txt"):
            rb.bring_back()

    def test_a_fix_that_is_only_on_release_is_named(self):
        self.on("release", "fix: same change (#4)", {"a.txt": "fixed\n"})
        self.on("main", "fix: under another title (#3)", {"a.txt": "fixed\n"})
        self.on("release", "fix: needed other lines there (#6)", {"b.txt": "b\n"})
        main_sha = self.on("main", "fix: needed other lines there (#5)", {"b.txt": "c\n"})
        with self.assertRaisesRegex(rb.Refused, "needed other lines"):
            rb.check()
        self.sh("git", "switch", "-q", "release")
        self.sh("git", "commit", "--amend", "-qm", f"fix: needed other lines there (#6)\n\n(cherry picked from commit {main_sha})")
        self.sh("git", "push", "-q", "--force", "origin", "release")
        self.assertEqual(rb.main(["check"]), 0)
        self.on("release", "fix: forgotten (#7)", {"c.txt": "c\n"})
        with self.assertRaisesRegex(rb.Refused, r"lose them:\n  fix: forgotten \(#7\)$"):
            rb.check()

    def test_return_gives_main_the_version_and_keeps_what_main_got_meanwhile(self):
        self.on("main", "feat: later (#8)", {"later.txt": "x\n"})
        self.release()
        hook = Path(".git/hooks/commit-msg")
        hook.write_bytes(COMMIT_MSG_HOOK.read_bytes())
        hook.chmod(0o755)
        with mock.patch.dict(os.environ):
            os.environ.pop("WENLAN_ALLOW_NO_BUILDER", None)
            self.assertEqual(rb.main(["return"]), 0)
        self.assertIn("Built-by: automation", self.sh("git", "log", "-1", "--format=%B").splitlines())
        self.assertEqual(self.sh("git", "rev-parse", "HEAD^"), self.sh("git", "rev-parse", "origin/main"))
        self.assertEqual(Path("version.txt").read_text(), "1.0.1\n")
        self.assertEqual(Path("Cargo.toml").read_text(), "version = 1.0.1\n")
        self.assertIn("## 1.0.1", Path("CHANGELOG.md").read_text())
        self.assertTrue(Path("later.txt").exists())
        self.assertEqual(json.loads(Path("release-please-config.json").read_text())["last-release-sha"], self.cut)
        self.assertNotRegex(self.sh("git", "log", "-1", "--format=%s"), r"^chore\((main|release)\): release")

    def test_return_waits_for_the_published_version_and_the_fixes(self):
        self.release(published=False)
        self.assertEqual(rb.main(["return"]), 1)
        self.answers["releases/tags/v1.0.1"] = {"draft": False, "prerelease": True}
        self.assertEqual(rb.main(["return"]), 1)
        self.answers["releases/tags/v1.0.1"] = {"draft": False, "prerelease": False}
        self.answers["git/ref/tags/v1.0.1"] = {"object": {"sha": self.cut}}
        self.assertEqual(rb.main(["return"]), 1)
        self.on("release", "chore(release): release 1.0.2 (#10)", {"version.txt": "1.0.2\n"})
        with self.assertRaisesRegex(rb.Refused, "expected one version step"):
            rb.bring_back()
        self.assertEqual(self.sh("git", "branch", "--list", "release-back-*"), "")


if __name__ == "__main__":
    unittest.main(verbosity=2)
