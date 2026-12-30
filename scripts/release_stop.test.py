#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Tests for scripts/release_stop.py: python3 scripts/release_stop.test.py"""

import base64
import importlib.util
import os
import subprocess
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location("release_stop", os.path.join(HERE, "release_stop.py"))
rs = importlib.util.module_from_spec(spec)
spec.loader.exec_module(rs)

LAST = "v1.0.0"
GOOD = "nothing worse since " + LAST
BAD = "1 worse: keys since " + LAST


def mark(state, text, at="2026-01-01T00:00:00Z", context=rs.MARK):
    return {"context": context, "state": state, "description": text, "created_at": at}


class ReleaseStop(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.addCleanup(os.chdir, os.getcwd())
        os.chdir(tmp.name)
        self.sh("git", "init", "-q", "-b", "main")
        self.marks = {}
        self.commit("version.txt")
        self.code = self.commit("crates/core/src/lib.rs")

    def sh(self, *args, **kw):
        return subprocess.run(args, check=True, capture_output=True, **kw).stdout

    def commit(self, path):
        os.makedirs(os.path.dirname(path) or ".", exist_ok=True)
        with open(path, "a") as f:
            f.write("x\n")
        self.sh("git", "add", path)
        self.sh("git", "-c", "user.name=t", "-c", "user.email=t@t", "-c", "core.hooksPath=/dev/null",
                "commit", "-qm", path)
        return rs.git("rev-parse", "HEAD")

    def decide(self, version="1.0.1", key=None):
        found = rs.find("HEAD", LAST, lambda sha: self.marks.get(sha, []))
        return rs.decide(version, LAST, found, key)

    def test_only_a_green_mark_on_this_product_passes(self):
        self.assertFalse(self.decide()[0])
        self.marks[self.code] = [mark("success", GOOD)]
        self.assertTrue(self.decide()[0])
        self.commit("docs/a.md")
        self.commit("crates/core/AGENTS.md")
        self.assertTrue(self.decide()[0])
        # A plugin's skill file is the product, although it is Markdown.
        self.commit("plugin/skills/a/SKILL.md")
        ok, why = self.decide()
        self.assertFalse(ok)
        self.assertIn(rs.NOT_RUN, why)

    def test_a_product_file_moved_into_the_docs_is_a_change(self):
        self.marks[self.code] = [mark("success", GOOD)]
        os.makedirs("docs")
        self.sh("git", "mv", "crates/core/src/lib.rs", "docs/lib.rs")
        self.commit("docs/a.md")
        self.assertFalse(self.decide()[0])

    def test_the_merge_queue_steps_fail_when_their_script_says_no(self):
        with open(os.path.join(HERE, "..", ".github", "workflows", "maintainer-gate.yml")) as f:
            gate = f.read()
        for name, script in (("Stop a release that breaks a promise", "scripts/release_stop.py"),
                             ("Stop a release without recent macOS tests", "scripts/mac_tests_proof.py")):
            step = gate.split(name)[1].split("run: |\n")[1].split("\n      #")[0].split("\n      - ")[0]
            # GitHub's default shell, which has no pipefail. The script that runs is main's.
            for body, code in (("import sys; sys.exit(1)", 1), ("print()", 0)):
                os.makedirs("scripts", exist_ok=True)
                with open(script, "w") as f:
                    f.write(body + "  # ")
                with open("release-please-config.json", "w") as f:
                    f.write('{"last-release-sha": "' + "b" * 40 + '"}')
                self.sh("git", "add", "release-please-config.json")
                base = self.commit(script)
                head = self.commit("version.txt")
                env = dict(os.environ, BASE=base, HEAD=head, RUNNER_TEMP=os.getcwd(), GITHUB_STEP_SUMMARY="summary")
                os.makedirs("bin", exist_ok=True)
                env["PATH"] = os.path.abspath("bin") + os.pathsep + os.environ["PATH"]
                # Both stops may skip only a stable release returning with a new marker.
                for published, marker, expected in ((False, False, code), (True, False, code),
                                                     (False, True, code), (True, True, 0)):
                    with open("bin/gh", "w") as f:
                        f.write("#!/bin/sh\necho %s\n" % str(published).lower())
                    os.chmod("bin/gh", 0o755)
                    with open("release-please-config.json", "w") as f:
                        f.write('{"last-release-sha": "' + ("a" if marker else "b") * 40 + '"}')
                    self.sh("git", "add", "release-please-config.json")
                    self.sh("git", "-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "marker", "--allow-empty")
                    env["HEAD"] = rs.git("rev-parse", "HEAD")
                    got = subprocess.run(["bash", "-e", "-c", step], env=env, capture_output=True)
                    self.assertEqual(got.returncode, expected, (name, published, marker, got.stderr))

    def test_the_newest_mark_decides_and_an_older_versions_does_not_count(self):
        self.marks[self.code] = [mark("success", GOOD), mark("failure", BAD, "2026-01-02T00:00:00Z")]
        ok, why = self.decide()
        self.assertFalse(ok)
        self.assertIn(BAD, why)
        self.marks[self.code] = [mark("success", "nothing worse since v0.9.0")]
        self.assertFalse(self.decide()[0])

    def test_only_the_maintainers_signature_for_exactly_this_passes(self):
        for name in ("own", "other"):
            self.sh("openssl", "ecparam", "-name", "prime256v1", "-genkey", "-noout", "-out", name)
            self.sh("openssl", "ec", "-in", name, "-pubout", "-out", name + ".pem")

        def yes(text, key="own"):
            sig = self.sh("openssl", "dgst", "-sha256", "-sign", key, input=text.encode())
            line = base64.b64encode(sig).decode()
            self.assertLessEqual(len(line), 140)  # what GitHub keeps of a description
            return mark("success", line, context=rs.YES)

        bad = mark("failure", BAD)
        self.marks[self.code] = [bad, yes(rs.covered("1.0.1", self.code, BAD))]
        self.assertTrue(self.decide(key="own.pem")[0])
        self.assertFalse(self.decide()[0], "no key in main: nobody can sign")
        self.assertFalse(self.decide(key="other.pem")[0])
        self.assertFalse(self.decide(version="1.0.2", key="own.pem")[0])
        for line in (yes(rs.covered("1.0.1", self.code, "2 worse: keys, asks since " + LAST)),
                     yes(rs.covered("1.0.1", "0" * 40, BAD)), mark("success", "maintainer says yes", context=rs.YES)):
            self.marks[self.code] = [bad, line]
            self.assertFalse(self.decide(key="own.pem")[0])
        # A check that never ran can be signed for too.
        self.marks[self.code] = [yes(rs.covered("1.0.1", self.code, rs.NOT_RUN))]
        self.assertTrue(self.decide(key="own.pem")[0])


if __name__ == "__main__":
    unittest.main()
