#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
import re
import sys
import unittest
from datetime import datetime, timedelta, timezone
from pathlib import Path
from unittest import mock

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "scripts"))

import mac_tests_proof  # noqa: E402
from mac_tests_proof import MAC_JOBS, MAC_PATH, decide, mac_changes, verdict  # noqa: E402

NOW = datetime(2027, 1, 10, 18, 0, tzinfo=timezone.utc)


SHORT = {"slice1": "macos-nextest (slice:1/3)", "app": "app-check"}


def jobs(attempt=1, **changed):
    """Every macOS job green, except: "no mac", "gone", None (running) or a conclusion."""
    out = {name: "success" for name in MAC_JOBS} | {SHORT[key]: value for key, value in changed.items()}
    return [{"name": name, "run_attempt": attempt, "runner_id": 0 if c == "no mac" else 7,
             "conclusion": "cancelled" if c == "no mac" else c}
            for name, c in out.items() if c != "gone"]


def ask(*nights, outside=(), changed=()):
    """Each night: (hours ago, jobs)."""
    runs = [{"id": i, "head_sha": "%040d" % i, "html_url": "run/%d" % i,
             "created_at": (NOW - timedelta(hours=hours)).strftime("%Y-%m-%dT%H:%M:%SZ")}
            for i, (hours, _) in enumerate(nights)]
    return decide(runs, lambda run: nights[run["id"]][1], lambda sha: int(sha) not in outside,
                  lambda sha: list(changed), NOW)


class MacTestsProof(unittest.TestCase):
    def test_runs_on_the_release_branch_are_read_too(self):
        asked = []
        with mock.patch.object(mac_tests_proof, "gh", lambda path, query: asked.append(path) or []):
            self.assertEqual(mac_tests_proof.main(["--base", "HEAD"]), 1)
        self.assertEqual([re.search(r"branch=(\w+)", path)[1] for path in asked], ["main", "release"])

    def test_a_recent_green_night_is_enough(self):
        self.assertTrue(ask((14, jobs()))[0])

    def test_a_job_without_a_mac_never_counts_as_passed(self):
        for state in ("no mac", "gone", None):
            ok, why = ask((14, jobs(slice1=state)))
            self.assertFalse(ok, state)
            self.assertIn("has no result for macos-nextest (slice:1/3)", why)

    def test_the_night_before_counts_when_last_night_had_no_mac(self):
        self.assertTrue(ask((14, jobs(slice1="no mac")), (38, jobs()))[0])

    def test_a_restart_that_got_a_mac_counts(self):
        self.assertTrue(ask((14, jobs(slice1="no mac") + jobs(attempt=2)))[0])

    def test_a_failure_is_not_covered_by_an_older_green_night(self):
        for state in ("failure", "timed_out", "cancelled"):
            ok, why = ask((14, jobs(app=state)), (38, jobs()))
            self.assertFalse(ok, state)
            self.assertIn("did not pass", why)

    def test_a_restart_without_a_mac_does_not_hide_the_failure(self):
        for state in ("no mac", None):
            self.assertEqual(verdict(jobs(app="failure") + jobs(attempt=2, app=state))[0], "red")

    def test_a_later_green_run_clears_the_failure(self):
        self.assertTrue(ask((2, jobs()), (14, jobs(app="failure")))[0])

    def test_an_old_green_night_does_not_count(self):
        self.assertFalse(ask((49, jobs()))[0])

    def test_a_run_of_another_commit_is_no_proof(self):
        self.assertFalse(ask((14, jobs()), outside=(0,))[0])

    def test_macos_code_merged_after_the_night_needs_a_new_run(self):
        ok, why = ask((14, jobs()), changed=("app/src/lib.rs",))
        self.assertFalse(ok)
        self.assertIn("app/src/lib.rs", why)

    def test_which_changes_are_macos_code(self):
        def diff(path, line):
            return "diff --git a/%s b/%s\n--- a/%s\n+++ b/%s\n@@ -1 +1 @@\n+%s\n" % ((path,) * 4 + (line,))
        text = (diff("crates/a/src/lib.rs", "let x = 1;")
                + diff("crates/a/src/b.rs", '#[cfg(target_os = "macos")]')
                + diff("crates/wenlan-cli/src/commands/service.rs", "let x = 1;")
                + diff("scripts/first-run/macos-app.sh", "launchctl print x")
                + diff("app/icons/x.md", "macos"))
        self.assertEqual(mac_changes(text), ["crates/a/src/b.rs", "crates/wenlan-cli/src/commands/service.rs"])

    def test_files_compiled_only_on_macos_are_known_by_path(self):
        gate = re.compile(r'#\[cfg\((?:all\()?target_os = "macos"[^\n]*\]\n(?:pub(?:\([a-z]+\))? )?mod (\w+);')
        found = []
        for source in [*ROOT.glob("crates/*/src/**/*.rs"), *ROOT.glob("app/src/**/*.rs")]:
            home = source.parent if source.name in ("lib.rs", "main.rs", "mod.rs") else source.with_suffix("")
            for name in gate.findall(source.read_text()):
                for file in (home / (name + ".rs"), home / name / "mod.rs"):
                    if file.exists():
                        found.append(file.relative_to(ROOT).as_posix())
        self.assertIn("app/src/handover.rs", found)
        self.assertEqual([path for path in found if not MAC_PATH.search(path)], [])

    def test_the_names_are_the_macos_jobs_of_ci(self):
        ci = (ROOT / ".github/workflows/ci.yml").read_text()
        blocks = re.split(r"\n(?=  [a-z][a-z0-9-]*:\n)", ci)
        found = set()
        for block in blocks:
            name = re.search(r"\n    name: (.+)", block)
            if "\n    runs-on: macos-15\n" in block:
                parts = re.search(r"partition: \[(.+)\]", block)
                for part in ([p.strip(" '\"") for p in parts.group(1).split(",")] if parts else [""]):
                    found.add(name.group(1).replace("${{ matrix.partition }}", part))
            elif "outputs.mcp-platform-os) }}" in block or "outputs.native-contracts-os) }}" in block:
                label = name.group(1) if name else block.strip().split(":")[0] + " (${{ matrix.os }})"
                found.add(label.replace("${{ matrix.os }}", "macos-15"))
        found.add("release-preflight (aarch64-apple-darwin)")
        self.assertEqual(found, set(MAC_JOBS))


if __name__ == "__main__":
    unittest.main()
