#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Tests for scripts/product_check.py's page and scripts/product_check_alarm.py.

The journeys themselves run against a real scratch daemon (scripts/product-check.sh
--fresh); these tests cover what decides the page and the alarm.
"""

import json
import os
import sys
import tempfile
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import product_check as pc  # noqa: E402
import product_check_alarm as alarm  # noqa: E402


def write_run(out, setup, **statuses):
    journeys = {k: {"status": v, "summary": "%s is %s" % (k, v), "proof": []} for k, v in statuses.items()}
    with open(os.path.join(out, "%s.json" % setup), "w") as f:
        json.dump({"setup": setup, "at": "2026-12-11T03:00:00Z", "journeys": journeys}, f)


class WorstTest(unittest.TestCase):
    def test_merge(self):
        self.assertEqual(pc.worst([pc.TRUE, pc.TRUE]), pc.TRUE)
        self.assertEqual(pc.worst([pc.TRUE, pc.NOT_YET]), pc.PARTLY)
        self.assertEqual(pc.worst([pc.NOT_YET, pc.UNCHECKED]), pc.NOT_YET)
        self.assertEqual(pc.worst([pc.UNCHECKED, pc.UNCHECKED]), pc.UNCHECKED)
        # A pass on one setup and no run on the other is never a full pass.
        self.assertEqual(pc.worst([pc.TRUE, pc.UNCHECKED]), pc.PARTLY)
        self.assertEqual(pc.worst([]), pc.UNCHECKED)


class PageTest(unittest.TestCase):
    def page(self, out, expect="", catches=None):
        cpath = None
        if catches is not None:
            cpath = os.path.join(out, "catches.txt")
            with open(cpath, "w") as f:
                json.dump(catches, f)
        pc.main(["page", "--out", out, "--expect", expect, "--date", "2026-12-11"]
                + (["--catches", cpath] if cpath else []))
        with open(os.path.join(out, "scorecard.md")) as f:
            md = f.read()
        with open(os.path.join(out, "scorecard.json")) as f:
            return md, json.load(f)

    def test_missing_setup_is_named(self):
        with tempfile.TemporaryDirectory() as out:
            write_run(out, "fresh", every_tool=pc.TRUE)
            md, data = self.page(out, expect="fresh,your-setup")
            self.assertIn("**Could not run on: your-setup.**", md)
            self.assertEqual(data["missing_setups"], ["your-setup"])
            # A line that passed on the setup that ran is not a full pass.
            self.assertEqual({r["id"]: r["status"] for r in data["lines"]}["every-tool"], pc.PARTLY)

    def test_setup_that_tried_nothing_counts_as_not_run(self):
        with tempfile.TemporaryDirectory() as out:
            write_run(out, "fresh", every_tool=pc.TRUE)
            write_run(out, "your-setup", every_tool=pc.UNCHECKED, keys=pc.UNCHECKED)
            md, data = self.page(out, expect="fresh,your-setup")
            self.assertEqual(data["missing_setups"], ["your-setup"])
            self.assertIn("**Could not run on: your-setup.**", md)

    def test_every_line_is_on_the_page_and_unrun_ones_are_unchecked(self):
        with tempfile.TemporaryDirectory() as out:
            write_run(out, "fresh", every_tool=pc.NOT_YET)
            md, data = self.page(out, expect="fresh")
            self.assertEqual(len(data["lines"]), len(pc.LINES))
            by_id = {r["id"]: r["status"] for r in data["lines"]}
            self.assertEqual(by_id["every-tool"], pc.NOT_YET)
            self.assertEqual(by_id["team-lock"], pc.UNCHECKED)
            self.assertEqual(by_id["keys"], pc.UNCHECKED)
            self.assertIn("every_tool is not yet", md)
            # Worst first: the not-yet line comes before any true or unchecked one.
            first = [l for l in md.splitlines() if l.startswith("- **")][0]
            self.assertIn("Not yet", first)

    def test_catches_without_a_check_are_listed(self):
        with tempfile.TemporaryDirectory() as out:
            write_run(out, "fresh")
            md, data = self.page(out, catches=[
                {"date": "2026-12-08", "catch": "Two back arrows", "check": None},
                {"date": "2026-12-09", "catch": "3 of 38 skills shared", "check": "every_tool"}])
            self.assertIn("Your catches with a permanent check: 1 of 2.", md)
            self.assertIn("- No check yet: Two back arrows (2026-12-08)", md)
            self.assertEqual(data["catches_unchecked"], 1)

    def test_a_catch_that_still_happens_is_named(self):
        with tempfile.TemporaryDirectory() as out:
            write_run(out, "fresh", every_tool=pc.NOT_YET)
            md, _ = self.page(out, catches=[
                {"date": "2026-12-09", "catch": "3 of 38 skills shared", "check": "every_tool"}])
            self.assertIn("- Still happens: 3 of 38 skills shared (2026-12-09)", md)

    def test_catches_file_names_only_real_checks(self):
        path = os.path.join(os.path.dirname(os.path.abspath(__file__)), "product_check_catches.json")
        with open(path) as f:
            catches = json.load(f)
        for c in catches:
            self.assertTrue(c["date"] and c["catch"])
            if c.get("check"):
                self.assertIn(c["check"], pc.JOURNEYS)

    def test_every_line_names_known_journeys(self):
        for line in pc.LINES:
            for c in line["checks"]:
                self.assertIn(c, pc.JOURNEYS)
            if not line["checks"]:
                self.assertTrue(line.get("why"))
        self.assertEqual(sorted(pc.RUN_ORDER), sorted(pc.JOURNEYS))


class CopySafetyTest(unittest.TestCase):
    """A copy of the real setup may hold links to real files: nothing may write there."""

    def make(self, tmp):
        real = os.path.join(tmp, "real")
        os.makedirs(os.path.join(real, "skills", "one"))
        with open(os.path.join(real, "CLAUDE.md"), "w") as f:
            f.write("- a real rule\n")
        with open(os.path.join(real, "skills", "one", "SKILL.md"), "w") as f:
            f.write("real skill\n")
        copy = os.path.join(tmp, "copy")
        home = os.path.join(copy, "ai-tools", "home")
        os.makedirs(os.path.join(home, ".claude"))
        os.symlink(os.path.join(real, "CLAUDE.md"), os.path.join(home, ".claude", "CLAUDE.md"))
        os.symlink(os.path.join(real, "skills"), os.path.join(home, ".claude", "skills"))
        os.symlink(os.path.join(tmp, "gone"), os.path.join(home, ".claude", "dead"))
        os.makedirs(os.path.join(copy, "data", "pages"))
        os.symlink(real, os.path.join(copy, "data", "pages", "linked"))
        with open(os.path.join(copy, "scratch.env"), "w") as f:
            f.write("export HOME=%s\n" % home)
        return real, copy, home

    def test_guard_refuses_a_write_through_a_link(self):
        with tempfile.TemporaryDirectory() as tmp:
            real, copy, home = self.make(tmp)
            s = pc.Setup(os.path.join(copy, "scratch.env"))
            with self.assertRaises(RuntimeError):
                s.guard(os.path.join(home, ".claude", "CLAUDE.md"))
            with self.assertRaises(RuntimeError):
                s.guard(os.path.join(home, ".claude", "skills", "new"))
            self.assertTrue(s.guard(os.path.join(home, ".claude", "AGENTS.md")))

    def test_settings_pointing_at_real_folders_are_dropped(self):
        with tempfile.TemporaryDirectory() as tmp:
            real, copy, home = self.make(tmp)
            saved = dict(os.environ)
            try:
                os.environ["XDG_CONFIG_HOME"] = real
                os.environ["COPILOT_HOME"] = real
                s = pc.Setup(os.path.join(copy, "scratch.env"))
            finally:
                os.environ.clear()
                os.environ.update(saved)
            self.assertNotIn("XDG_CONFIG_HOME", s.env)
            self.assertNotIn("COPILOT_HOME", s.env)
            self.assertEqual(s.env["HOME"], home)

    def test_run_tries_nothing_while_links_lead_out(self):
        with tempfile.TemporaryDirectory() as tmp:
            real, copy, home = self.make(tmp)
            out = os.path.join(tmp, "out")
            pc.main(["run", "--env", os.path.join(copy, "scratch.env"), "--setup", "your-setup", "--out", out])
            with open(os.path.join(out, "your-setup.json")) as f:
                got = json.load(f)["journeys"]
            self.assertEqual({j["status"] for j in got.values()}, {pc.UNCHECKED})
            with open(os.path.join(real, "CLAUDE.md")) as f:
                self.assertEqual(f.read(), "- a real rule\n")

    def test_contain_copies_link_targets_in_and_leaves_the_real_files(self):
        with tempfile.TemporaryDirectory() as tmp:
            real, copy, home = self.make(tmp)
            self.assertEqual(pc.main(["contain", "--root", copy]), 0)
            self.assertEqual(pc.links_outside(copy, copy), [])
            rule = os.path.join(home, ".claude", "CLAUDE.md")
            self.assertFalse(os.path.islink(rule))
            with open(rule, "a") as f:
                f.write("- probe\n")
            with open(os.path.join(real, "CLAUDE.md")) as f:
                self.assertEqual(f.read(), "- a real rule\n")
            self.assertTrue(os.path.isfile(os.path.join(home, ".claude", "skills", "one", "SKILL.md")))
            self.assertFalse(os.path.lexists(os.path.join(home, ".claude", "dead")))
            self.assertFalse(os.path.islink(os.path.join(copy, "data", "pages", "linked")))


class AlarmTest(unittest.TestCase):
    NOW = 1796950000  # 2026-12-11

    def status(self, hours_ago, desc="2 true, 1 partly, 3 not yet, 5 unchecked"):
        t = self.NOW - hours_ago * 3600
        return {"context": alarm.CONTEXT, "created_at": alarm.iso(t), "description": desc}

    def test_recent_run_is_fine(self):
        ok, msg = alarm.decide([self.status(10)], self.NOW)
        self.assertTrue(ok)
        self.assertIn("3 not yet", msg)

    def test_old_run_alarms(self):
        ok, msg = alarm.decide([self.status(40)], self.NOW)
        self.assertFalse(ok)
        self.assertIn("did not run", msg)

    def test_no_run_alarms(self):
        ok, msg = alarm.decide([{"context": "ci/other", "created_at": alarm.iso(self.NOW), "description": ""}],
                               self.NOW)
        self.assertFalse(ok)
        self.assertIn("no result was ever posted", msg)

    def test_run_that_could_not_reach_your_setup_alarms(self):
        ok, msg = alarm.decide([self.status(5, "1 true, 0 partly, 3 not yet, 7 unchecked; not run: your-setup")],
                               self.NOW)
        self.assertFalse(ok)
        self.assertIn("your-setup", msg)

    def test_run_that_checked_nothing_alarms(self):
        ok, msg = alarm.decide([self.status(5, "0 true, 0 partly, 0 not yet, 11 unchecked; nothing was checked")],
                               self.NOW)
        self.assertFalse(ok)


if __name__ == "__main__":
    unittest.main()
