#!/usr/bin/env python3
"""Unit tests for scripts/pr_body_check.py against the shipped PR template."""
import contextlib
import importlib.util
import io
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
        "## How verified\n", "## How verified\n" + verified + "\n").replace("Built by: <!--", "Built by: Terra <!--")


class PrBodyCheck(unittest.TestCase):
    def test_ids_come_from_the_product_check(self):
        self.assertIn("every-tool", IDS)
        self.assertIn("asks-rarely", IDS)

    def test_untouched_template_fails_both(self):
        self.assertEqual(len(check.problems(TEMPLATE, IDS, built=True)), 3)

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
        self.assertEqual(len(check.problems("## What this PR does\nstuff\n", IDS, built=True)), 3)

    def test_the_builder_is_named(self):
        for line, ok in (("Built by: Muse", True), ("- Built by Terra, from a brief", True), ("**Built by:** Claude, it could not wait", True),
                         ("Built by: Claude", False), ("Built by: Claude, too slow", False),
                         ("Built by: Claude, <why neither of them>", False), ("Built by: Claude, neither was available", True),
                         ("Built by: Luna", True), ("Built by: Sonnet", False), ("Built by: Opus", False),
                         ("Built by: Haiku", False), ("Built by: Fable", False), ("Built by: a person", True), ("Built by: automation", True),
                         ("Built by: ", False), ("Built by: me", False), ("Built by: Terra or Muse", False),
                         ("Built by: **Terra** or Muse", False), ("Built by: Terra/Muse", False), ("```\nBuilt by: Muse\n```", False), ("<!-- Built by: Muse -->", False)):
            with self.subTest(line=line):
                body = filled("none", "ran it").replace("Built by: Terra", line)
                self.assertEqual(check.problems(body, IDS, built=True) == [], ok)
        elsewhere = filled("none", "ran it\nBuilt by: Muse").replace("Built by: Terra", "")
        self.assertEqual(len(check.problems(elsewhere, IDS, built=True)), 1)
        self.assertIn("Sonnet, Opus, Haiku and Fable count as Claude", check.problems(elsewhere, IDS, built=True)[0])

    def test_must_name(self):
        body = filled("none", "ran it")
        for text, numbers, count in [
            ("#1997", ["1997"], 0), ("none", ["1997"], 1),
            ("#1997", ["199"], 1), ("<!-- #1997 -->", ["1997"], 1),
            ("other/repo#1997", ["1997"], 1), ("(#1997)", ["1997"], 0), ("#1997ff", ["1997"], 1),
            ("none", [], 0),
        ]:
            with self.subTest(text=text, numbers=numbers):
                self.assertEqual(len(check.problems(body.replace("## Overlaps checked", "## Overlaps checked\n" + text), IDS, numbers)), count)

    def test_a_fix_says_where_else_its_cause_was_looked_for(self):
        good = "Same cause: searched `open(`; also in a.rs and b.rs; both fixed here."
        for text, count in [(good, 0), ("- " + good, 0), ("1. " + good, 0), ("+ " + good, 0),
                            ("Same cause: searched `skills search <what your AI tools should do>`; also in none", 0),
                            ("Same cause: searched `<each place`; also in none", 0),
                            ("Same cause: searched save callers; also in cache.rs;\nfixed here.", 0), (good.replace("Same cause:", "**Same cause**:"), 0),
                            ("- **Same cause:** searched every caller of `save`; also in none", 0),
                            ("Same cause: searched save callers; also in cache.rs; <fixed here, or why not>", 1),
                            ("None", 1), ("Same cause:\n- None", 1), ("Same cause:\nsearched x; also in y", 1), ("Same cause: x", 1),
                            ("Same cause: searched <what>; also in <each place, or none>", 1), (f"<!-- {good} -->", 1)]:
            with self.subTest(text=text):
                body = filled("none", "ran it").replace("## Overlaps checked", "## Overlaps checked\n" + text)
                self.assertEqual(len(check.problems(body, IDS, fix=True)), count)
                self.assertEqual(check.problems(body, IDS), [])

    def test_the_review_check_takes_no_other_check(self):
        for other in (["--fix"], ["--must-name", "1997"]):
            with self.subTest(other=other), contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit) as stop:
                check.main(["x", str(ROOT / ".github/pull_request_template.md"), "--reviewed", "abcdef1", *other])
            self.assertEqual(stop.exception.code, 2)

    def test_the_commit_that_lands_was_reviewed(self):
        head = "abcdef1234567890abcdef1234567890abcdef12"
        for text, ok in [
            ("- Reviewed by: Astra, at abcdef1: nothing open", True),
            ("- Reviewed by: Astra (Codex, high), at abcdef123: nothing open.", True),
            ("- Reviewed by: Sol, at 1234567: two faults\n- Reviewed by: Sol, at abcdef1: nothing open", True),
            ("", False), ("<!-- Reviewed by: Astra, at abcdef1: nothing open -->", False),
            ("I looked at it and it is fine", False),
            ("- Reviewed by: , at abcdef1: nothing open", False),
            ("- Reviewed by: &nbsp;, at abcdef1: nothing open", False),
            ("- Reviewed by: Sol, at abcdef1: data loss, at abcdef1: nothing open", False),
            ("- Reviewed by: @sol, at abcdef1: nothing open", True),
            ("- Reviewed by: Sol & Astra, at abcdef1: nothing open", True),
            ("- Reviewed by: &#160;, at abcdef1: nothing open", False),
            ("# Other\n- Reviewed by: Sol, at abcdef1: nothing open", False),
            ("- Reviewed by: pending, at abcdef1: nothing open", False),
            ("- Reviewed by: TBD, at abcdef1: nothing open", False),
            ("- Reviewed by: Sol, at 1234567, at abcdef1: nothing open", False),
            ("- Reviewed by: <span>&nbsp;</span>, at abcdef1: nothing open", False),
            ("- Reviewed by: Astra, at abcdef1^: nothing open", False),
            ("- Reviewed by: Astra, at abcdef1~1: nothing open", False),
            ("- Reviewed by: Astra, at `abcdef1`^: nothing open", False),
            ("- Reviewed by: Astra, at abcdef1..1234567: nothing open", False),
            ("- **Reviewed by:** Astra, at `abcdef1`: nothing open", False),
            ("- Reviewed by: Astra, at abcdef1: nothing open\n<!--\n## Independent review\n-->", True),
            ("- Reviewed by: Astra, at abcdef1: nothing open\n## Other\n ## Independent review\ndata loss", False),
            ("- Reviewed by: Astra, at 1234567: nothing open", False),
            ("- Reviewed by: Astra, at abcdef1: one small thing", False),
            ("- Reviewed by: Astra, at abcdef1: nothing open except data loss", False),
            ("- Reviewed by: Astra, at abcdef1: nothing open\n- Reviewed by: Sol, at abcdef1: data loss", False),
            ("- Reviewed by: Astra, at abcdef1: nothing open\nBut Sol found data loss", False),
            ("- Reviewed by: Astra, at abcdef1: nothing open\n- Reviewed by: Sol, at HEAD: data loss", False),
            ("- Reviewed by: Astra, at abcdef1: nothing open\n## Independent review\n- Reviewed by: Sol, at abcdef1: data loss", False),
            ("- Reviewed by: Astra, at abcdef1: nothing open?", False),
        ]:
            with self.subTest(text=text):
                problem = check.review_problem(TEMPLATE.replace("## Independent review", "## Independent review\n" + text), head)
                self.assertEqual(problem is None, ok, problem)
        self.assertIsNotNone(check.review_problem(TEMPLATE, head))
        self.assertIn("newer commits", check.review_problem("## Independent review\r\n- Reviewed by: Astra, at 1234567: nothing open\r\n", head))


if __name__ == "__main__":
    unittest.main()
