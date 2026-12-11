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


if __name__ == "__main__":
    unittest.main()
