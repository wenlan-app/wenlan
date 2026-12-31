#!/usr/bin/env python3
"""Unit tests for scripts/findings.py. Each case is a way a finding went quiet in December 2026."""
import contextlib
import io
import json
import sys
import tempfile
import unittest
from datetime import date, datetime, timezone
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))
import findings  # noqa: E402

TODAY = date(2026, 12, 30)


def row(**more):
    return {"id": "D1", "title": "A page loses its last sentence", "found": "2026-12-29", "by": "daily",
            "weight": "serious", "stage": "open", "owner": "Pages thread", **more}


def said(**more):
    return " ".join(findings.stuck(row(**more), TODAY, lambda name: name == "a_real_test"))


class Findings(unittest.TestCase):
    def test_a_young_finding_with_an_owner_is_fine(self):
        self.assertEqual(said(), "")

    def test_one_nobody_owns_is_named(self):
        for owner in ("", None, " TBD", "___", "nobody", "unassigned", "via coordinator 14 Dec", "unowned", "The coordinator will pass it on", "the coordinator is passing it on"):
            self.assertIn("no thread owns it", said(owner=owner), owner)
        self.assertEqual(said(owner="Coordinator") + said(owner="Release coordinator"), "")

    def test_an_old_one_is_never_quiet(self):
        self.assertIn("open for 15 days", said(found="2026-12-15"))
        self.assertIn("open for 16 days", said(found="2026-12-14", weight="small"))
        self.assertEqual(said(found="2026-12-20", weight="small"), "")
        self.assertIn("open for 3 days", said(found="2026-12-27"))

    def test_a_merged_fix_has_to_be_closed(self):
        self.assertIn("fixed needs", said(stage="fixed", fix="#1"))
        self.assertIn("fixed needs", said(stage="fixed", fix=" ", fixed_on="2026-12-28"))
        self.assertEqual(said(stage="fixed", fix="#1", fixed_on="2026-12-28"), "")
        self.assertIn("never closed", said(stage="fixed", fix="#1", fixed_on="2026-12-20"))

    def test_waiting_ends(self):
        self.assertEqual(said(found="2026-12-01", waits_for="the next release", wait_until="2027-01-05"), "")
        self.assertIn("look again", said(found="2026-12-01", waits_for="the next release", wait_until="2026-12-30"))
        self.assertEqual(said(found="2026-12-01", waits_for="CI", wait_until="2026-12-31"), "")
        self.assertIn("look again within", said(waits_for="the next release", wait_until="2030-01-01"))
        self.assertIn("open for", said(found="2026-12-01", wait_until="2027-01-05"))

    def test_closed_names_a_fix_a_test_that_exists_and_a_try(self):
        tried = "published 0.24.8 on Linux, the sentence stayed"
        done = dict(stage="closed", closed_on="2026-12-30", fix="#7", held_by="a_real_test", tried=tried)
        self.assertEqual(said(**done), "")
        for change, says in [
            ({"fix": ""}, "without a fix"), ({"fix": "No fix has been made"}, "without a fix"), ({"held_by": " "}, "no test or check is named"), ({"fix": "#0"}, "without a fix"), ({"fix": "outside the repository: TBD"}, "without a fix"),
            ({"held_by": "gone"}, "nothing called gone exists"), ({"tried": ""}, "no version or PR"),
            ({"tried": "Nobody has tried this yet at all"}, "no version or PR"),
            ({"tried": "Read the log on 20261230"}, "no version or PR"),
            ({"tried": "ran the tests on 127.0.0.1 today"}, "no version or PR"),
            ({"closed_on": ""}, "needs closed_on"), ({"owner": " "}, "no thread owns it"),
            ({"held_by": "TODO"}, "no test or check is named"),
            ({"held_by": "none: no check has been written"}, "serious, closed with no test"),
            ({"held_by": "none: ", "weight": "small"}, "no test or check is named"),
            ({"held_by": "none: TBD", "weight": "small"}, "no test or check is named"),
        ]:
            with self.subTest(change=change):
                self.assertIn(says, said(**{**done, **change}))
        url = "https://github.com/wenlan-app/wenlan/pull/2311"
        self.assertEqual(said(**{**done, "fix": url, "tried": f"Linux at {url} preserved edits"}), "")
        self.assertEqual(findings.text({"held_by": "never sends a fixture"}, "held_by"), "never sends a fixture")
        for result in ("Linux #2311 0 duplicates", "Linux #2311 重複頁面為零", "web #2311 1 row", "Tested Wenlan v.1.2.3", "Tested PR 2311", "已測試PR 2311", "Never saw duplicate pages on web 0.24.8", "網頁版0.24.8沒有重複頁", "網頁版#2311沒有重複頁"):
            self.assertEqual(said(**{**done, "tried": result}), "")
        self.assertEqual(said(**{**done, "weight": "small", "tried": "", "held_by": "none: typo only"}), "")
        self.assertEqual(said(**{**done, "fix": "outside the repository: /etc/hosts was corrected"}), "")
        self.assertEqual(said(**{**done, "weight": "small", "tried": "", "held_by": "none: only wording changed on that page"}), "")

    def test_accepted_comes_back(self):
        why = "two equal sentences on one page are rare"
        self.assertEqual(said(stage="accepted", why=why, look_again="2027-01-30"), "")
        self.assertIn("needs why", said(stage="accepted", why=why))
        self.assertIn("no thread owns it", said(stage="accepted", why=why, look_again="2027-01-30", owner=""))
        self.assertIn("look again", said(stage="accepted", why=why, look_again="2026-12-30"))

    def test_a_broken_nightly_line_needs_an_open_finding(self):
        red = findings.broken("broken: asks-rarely, layer-who")
        self.assertEqual(red, ["asks-rarely", "layer-who"])
        self.assertEqual(findings.broken("nothing broken"), [])
        self.assertEqual(findings.broken("worse: keys; broken: web_back_once, web_counts_once"), ["web_back_once", "web_counts_once"])
        now = datetime(2026, 12, 30, 12, tzinfo=timezone.utc)
        self.assertEqual(findings.broken("broken: keys", "2026-12-30T10:40:00Z", now), ["keys"])
        for text, at in [("broken: keys", "2026-12-27T10:40:00Z"), ("", "2026-12-30T10:40:00Z"), (None, "2026-12-30T10:40:00Z"), ("broken:", "2026-12-30T10:40:00Z"), (("broken: " + "keys, " * 40)[:140], "2026-12-30T10:40:00Z")]:
            with self.assertRaises(RuntimeError):
                findings.broken(text, at, now)
        rows = [row(lines=["asks-rarely"]), row(id="D3", lines=None), row(id="D2", lines=["layer-who"], stage="closed", closed_on="2026-12-30", held_by="none: it was only seen that one night", weight="small", fix="#7")]
        lines, count = findings.report(rows, TODAY, lambda n: True, red)
        self.assertEqual(count, 1)
        self.assertIn("Nightly line layer-who is broken", " ".join(lines))

    def test_an_unreadable_or_empty_list_is_not_checked(self):
        with tempfile.TemporaryDirectory() as folder:
            file = Path(folder, "f.json")
            for text in ("[]", "{", '["x"]'):
                file.write_text(text)
                self.assertEqual(findings.main(["x", str(file)]), 2)
            self.assertEqual(findings.main(["x", str(Path(folder, "missing"))]), 2)

    def test_a_night_that_cannot_be_read_does_not_hide_the_list(self):
        with tempfile.TemporaryDirectory() as folder:
            file, out = Path(folder, "f.json"), io.StringIO()
            file.write_text(json.dumps([row(owner="", title="cut \ud83d")]))
            with mock.patch.object(findings, "last_night", side_effect=RuntimeError("cut off")), contextlib.redirect_stdout(out):
                self.assertEqual(findings.main(["x", str(file), "--nightly"]), 2)
        self.assertIn("no thread owns it", out.getvalue())
        self.assertIn("cut off", out.getvalue())

    def test_a_half_written_row_and_a_repeated_id_are_named(self):
        self.assertIn("needs id", said(weight="big"))
        self.assertIn("found is in the future", said(found="9999-12-31"))
        self.assertIn("fixed_on is in the future", said(stage="fixed", fix="#1", fixed_on="2072-12-30"))
        self.assertEqual(findings.report([row(), row()], TODAY, lambda n: True)[1], 1)
        self.assertEqual(findings.report([row(id=" ")], TODAY, lambda n: True)[1], 1)
        for wrong in (dict(fix=2311), dict(held_by=["keys"]), dict(id=["D1"]), dict(lines=3), dict(owner=7)):
            lines, count = findings.report([row(stage="closed", **wrong), row(id="D9")], TODAY, lambda n: True, ["keys"])
            self.assertEqual(count, 2, wrong)
            self.assertIn("not written as text: " + next(iter(wrong)), lines[0])

    def test_a_name_in_the_repository_is_found(self):
        self.assertTrue(findings.in_repo("test_the_commit_that_lands_was_reviewed"))
        self.assertTrue(findings.in_repo("test_a_name_in_the_repository_is_found"))
        self.assertFalse(findings.in_repo("a_real_test"), "its own samples prove nothing")
        self.assertTrue(findings.in_repo("health-refused-is-a-negative"), "PowerShell")
        self.assertTrue(findings.in_repo("PrBodyCheck.test_the_commit_that_lands_was_reviewed"))
        self.assertFalse(findings.in_repo("PrBodyCheck.test_no_such" + "_thing"))
        self.assertFalse(findings.in_repo("no_such" + "_test_anywhere"))


if __name__ == "__main__":
    unittest.main()
