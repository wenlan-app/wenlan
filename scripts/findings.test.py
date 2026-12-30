#!/usr/bin/env python3
"""Unit tests for scripts/findings.py. Each case is a way a finding went quiet in December 2026."""
import sys
import tempfile
import unittest
from datetime import date
from pathlib import Path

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
        for owner in ("", None, "via coordinator 14 Dec", "unowned"):
            self.assertIn("no thread owns it", said(owner=owner), owner)

    def test_an_old_one_is_never_quiet(self):
        self.assertIn("open for 15 days", said(found="2026-12-15"))
        self.assertIn("open for 16 days", said(found="2026-12-14", weight="small"))
        self.assertEqual(said(found="2026-12-20", weight="small"), "")

    def test_a_merged_fix_has_to_be_closed(self):
        self.assertIn("fixed needs", said(stage="fixed", fix="#1"))
        self.assertEqual(said(stage="fixed", fix="#1", fixed_on="2026-12-28"), "")
        self.assertIn("never closed", said(stage="fixed", fix="#1", fixed_on="2026-12-20"))

    def test_waiting_ends(self):
        self.assertEqual(said(found="2026-12-01", waits_for="the next release", wait_until="2027-01-05"), "")
        self.assertIn("look again", said(found="2026-12-01", waits_for="the next release", wait_until="2026-12-29"))
        self.assertIn("open for", said(found="2026-12-01", wait_until="2027-01-05"))

    def test_closed_names_a_test_that_exists_and_a_try(self):
        tried = "published 0.24.8 on Linux, the sentence stayed"
        self.assertEqual(said(stage="closed", held_by="a_real_test", tried=tried), "")
        self.assertIn("no test or check is named", said(stage="closed", tried=tried))
        self.assertIn("nothing called gone exists", said(stage="closed", held_by="gone", tried=tried))
        self.assertIn("without a real try", said(stage="closed", held_by="a_real_test"))
        self.assertEqual(said(stage="closed", held_by="a_real_test", weight="small"), "")
        self.assertIn("not why", said(stage="closed", held_by="none: hard", weight="small"))

    def test_accepted_comes_back(self):
        why = "two equal sentences on one page are rare"
        self.assertEqual(said(stage="accepted", why=why, look_again="2027-01-30"), "")
        self.assertIn("needs why", said(stage="accepted", why=why))
        self.assertIn("look again", said(stage="accepted", why=why, look_again="2026-12-29"))

    def test_a_broken_nightly_line_needs_an_open_finding(self):
        red = findings.broken("broken: asks-rarely, layer-who")
        self.assertEqual(red, ["asks-rarely", "layer-who"])
        self.assertEqual(findings.broken("nothing broken"), [])
        rows = [row(lines=["asks-rarely"]), row(id="D2", lines=["layer-who"], stage="closed", held_by="none: it was only seen that one night", weight="small")]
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

    def test_a_half_written_row_and_a_repeated_id_are_named(self):
        self.assertIn("needs id", said(weight="big"))
        self.assertEqual(findings.report([row(), row()], TODAY, lambda n: True)[1], 1)

    def test_a_name_in_the_repository_is_found(self):
        self.assertTrue(findings.in_repo("test_a_name_in_the_repository_is_found"))
        self.assertFalse(findings.in_repo("no_such" + "_test_anywhere"))


if __name__ == "__main__":
    unittest.main()
