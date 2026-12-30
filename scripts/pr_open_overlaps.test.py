#!/usr/bin/env python3
"""Unit tests for open PR overlaps."""
import importlib.util
import unittest
from pathlib import Path

SPEC = importlib.util.spec_from_file_location('overlaps', Path(__file__).with_name('pr_open_overlaps.py'))
check = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(check)


class OpenOverlaps(unittest.TestCase):
    def test_overlaps(self):
        prs = [
            {'number': 1, 'title': 'first', 'files': ['a', 'old']},
            {'number': 2, 'title': 'other', 'files': ['b']},
            {'number': 5, 'title': 'new', 'files': ['a']},
        ]
        self.assertEqual(check.overlaps(['a'], prs), [(1, 'first', ['a']), (5, 'new', ['a'])])
        self.assertEqual(check.overlaps(['z'], prs), [])
        self.assertEqual(check.overlaps(['a'], prs, 5), [(1, 'first', ['a'])])
        self.assertEqual(check.overlaps(['a'], prs, 1), [])
        self.assertEqual(check.overlaps(['old'], prs, 5), [(1, 'first', ['old'])])

    def test_rules_changed_names_the_rule_a_line_belongs_to(self):
        text = '# Saving\n- **UX-SAVE-1** `shipped` Saves.\n  More.\n- **UX-SAVE-2** `shipped` Back.\n  New.\n  End.\n# Next\nfree\n'
        self.assertEqual(check.rules_changed('@@ -4,2 +4,3 @@ x\n - **UX-SAVE-2** `shipped` Back.\n+  New.\n   End.', text), {'UX-SAVE-2'})
        self.assertEqual(check.rules_changed('@@ -7,1 +7,2 @@\n # Next\n+free', text), set())
        self.assertEqual(check.rules_changed('@@ -1,2 +1,1 @@\n # Saving\n-- **UX-SAVE-9** `shipped` Gone.', text), {'UX-SAVE-9'})

    def test_same_place_needs_the_same_rule_or_the_same_lines(self):
        here = '@@ -10,3 +10,4 @@ fn a\n let first_line = one();\n+    added\n let second_line = two();'
        far = '@@ -90,3 +91,4 @@ fn b\n let other_line = one();\n+    added\n let another_line = two();'
        def pr(rules, **patches):
            return {'rules': set(rules), 'patches': {name.replace('_', '/'): patch for name, patch in patches.items()}}
        self.assertEqual(check.same_place(pr(['UX-A-1', 'UX-A-2']), pr(['UX-A-2'])), ['UX-A-2'])
        self.assertEqual(check.same_place(pr([], src_a=here), pr([], src_a=here)), ['src/a'])
        self.assertEqual(check.same_place(pr([], src_a=here), pr([], src_a=far)), [])
        self.assertEqual(check.same_place(pr([], ui_i18n_x=here), pr([], ui_i18n_x=here)), [])

    def test_a_meeting_is_told_once(self):
        sent = []
        check.pages = lambda path: [{'body': '<!-- same-place: 7 -->'}]
        check.run = lambda *args: sent.append(args[-1])
        check.comment('r', 9, [(7, 't', ['a'])])
        self.assertEqual(sent, [])
        check.comment('r', 9, [(7, 't', ['a']), (8, 't', ['UX-A-1'])])
        self.assertEqual(len(sent), 1)
        self.assertIn('- #8: `UX-A-1`', sent[0])
        self.assertNotIn('#7', sent[0])


if __name__ == '__main__':
    unittest.main()
