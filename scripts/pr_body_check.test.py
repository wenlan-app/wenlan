#!/usr/bin/env python3
"""Unit tests for scripts/pr_body_check.py against the shipped PR template."""
import importlib.util
import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SPEC = importlib.util.spec_from_file_location("pr_body_check", ROOT / "scripts/pr_body_check.py")
check = importlib.util.module_from_spec(SPEC)
sys.modules["pr_body_check"] = check
SPEC.loader.exec_module(check)
IDS = check.intent_ids()
TEMPLATE = (ROOT / ".github/pull_request_template.md").read_text()


def filled(intent, verified):
    return TEMPLATE.replace("## Intent served\n", "## Intent served\n" + intent + "\n").replace(
        "## How verified\n", "## How verified\n" + verified + "\n")


class PrBodyCheck(unittest.TestCase):
    def test_ids_come_from_the_product_check(self):
        self.assertIn("every-tool", IDS)
        self.assertIn("asks-rarely", IDS)

    def test_untouched_template_fails_both(self):
        self.assertEqual(len(check.problems(TEMPLATE, IDS)), 2)

    def test_filled_template_passes(self):
        self.assertEqual(check.problems(filled("asks-rarely, spreads", "Ran product-check.sh --fresh: asks true."), IDS), [])

    def test_none_is_a_fine_answer(self):
        self.assertEqual(check.problems(filled("none (CI only)", "None: no behaviour change."), IDS), [])

    def test_a_spec_rule_in_words_passes(self):
        self.assertEqual(check.problems(filled("Keep private citations out of shared views (UX-TEAM-MEMBER-2).", "ran it"), IDS), [])

    def test_only_one_empty_section_fails_once(self):
        out = check.problems(filled("spreads", ""), IDS)
        self.assertEqual(len(out), 1)
        self.assertIn("How verified", out[0])

    def test_heading_with_trailing_text_counts(self):
        body = "## Intent served (ids)\nspreads\n## How verified\nran it\n"
        self.assertEqual(check.problems(body, IDS), [])

    def test_missing_sections_fail(self):
        self.assertEqual(len(check.problems("## What this PR does\nstuff\n", IDS)), 2)

    def test_must_name(self):
        body = filled("none", "ran it")
        for text, numbers, count in [
            ("#1997", ["1997"], 0), ("none", ["1997"], 1),
            ("#1997", ["199"], 1), ("<!-- #1997 -->", ["1997"], 1),
            ("other/repo#1997", ["1997"], 1), ("(#1997)", ["1997"], 0),
            ("none", [], 0),
        ]:
            with self.subTest(text=text, numbers=numbers):
                self.assertEqual(len(check.problems(body.replace("## Overlaps checked", "## Overlaps checked\n" + text), IDS, numbers)), count)

    def test_a_fix_says_where_else_its_cause_was_looked_for(self):
        good = "Same cause: searched `open(`; also in a.rs and b.rs; both fixed here."
        for text, count in [(good, 0), ("- " + good, 0), ("1. " + good, 0), (good.replace("Same cause:", "**Same cause**:"), 0),
                            ("- **Same cause:** searched every caller of `save`; also in none", 0),
                            ("None", 1), ("Same cause:\n- None", 1), ("Same cause:\nsearched x; also in y", 1), ("Same cause: x", 1),
                            ("Same cause: searched <what>; also in <each place, or none>", 1), (f"<!-- {good} -->", 1)]:
            with self.subTest(text=text):
                body = filled("none", "ran it").replace("## Overlaps checked", "## Overlaps checked\n" + text)
                self.assertEqual(len(check.problems(body, IDS, fix=True)), count)
                self.assertEqual(check.problems(body, IDS), [])


if __name__ == "__main__":
    unittest.main()
