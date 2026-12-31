#!/usr/bin/env python3
"""Unit tests for open PR overlaps."""
import importlib.util
import unittest
from pathlib import Path
from unittest import mock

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

    def test_rules_changed_gives_a_removed_line_to_the_rule_it_was_in(self):
        after = '- **UX-SAVE-1** Saves.\n- **UX-SAVE-2** Back.\n- **UX-TEAM-MEMBER-1** Joins.\n  End.'
        last_line = '@@ -1,3 +1,2 @@\n - **UX-SAVE-1** Saves.\n-  Gone.\n - **UX-SAVE-2** Back.'
        self.assertEqual(check.rules_changed(last_line, after), {'UX-SAVE-1'})
        whole_rule = '@@ -2,3 +2,1 @@\n-- **UX-SAVE-9** Gone.\n-  All of it.\n - **UX-SAVE-2** Back.'
        self.assertEqual(check.rules_changed(whole_rule, after), {'UX-SAVE-9'})
        no_context = '@@ -2 +1,0 @@\n-  Gone.'
        self.assertEqual(check.rules_changed(no_context, after), {'UX-SAVE-1'})
        end = '@@ -3,2 +3,2 @@\n - **UX-TEAM-MEMBER-1** Joins.\n-  Old.\n\\ No newline at end of file\n+  End.\n\\ No newline at end of file'
        self.assertEqual(check.rules_changed(end, after), {'UX-TEAM-MEMBER-1'})
        self.assertEqual(check.rules_changed('@@ -1,2 +0,0 @@\n-- **UX-SAVE-1** Saves.\n-  End.', ''), {'UX-SAVE-1'})

    def test_every_rule_of_the_spec_is_recognised(self):
        text = (Path(__file__).parents[1] / check.UX_SPEC).read_text(encoding='utf-8')
        self.assertEqual(sum(bool(check.RULE.match(line)) for line in text.split('\n')), text.count('\n- **UX-'))

    def test_a_shared_spec_counts_for_the_same_rule_or_when_its_lines_are_unknown(self):
        def pr(rules, patch='x'):
            return {'files': [check.UX_SPEC], 'rules': set(rules), 'patches': {check.UX_SPEC: patch}}
        self.assertTrue(check.spec_counts(pr(['UX-A-1']), pr(['UX-A-1'])))
        self.assertFalse(check.spec_counts(pr(['UX-A-1']), pr(['UX-A-2'])))
        self.assertTrue(check.spec_counts(pr(['UX-A-1']), pr([], '')))

    def test_a_pr_that_removes_the_spec_does_not_fail_the_check(self):
        gone = {'filename': check.UX_SPEC, 'status': 'removed', 'patch': '@@ -1 +0,0 @@\n-- **UX-SAVE-1** Saves.'}
        with mock.patch.object(check, 'pages', lambda path: [gone]), mock.patch.object(check, 'ask', side_effect=AssertionError):
            self.assertEqual(check.read('r', {'number': 1, 'head': {'sha': 's'}})['rules'], {'UX-SAVE-1'})

    def test_same_place_needs_the_same_rule_or_the_same_lines(self):
        here = '@@ -10,3 +10,4 @@ fn a\n let first_line = one();\n+    added\n let second_line = two();'
        far = '@@ -90,3 +91,4 @@ fn b\n let other_line = one();\n+    added\n let another_line = two();'
        def pr(rules, **patches):
            return {'rules': set(rules), 'patches': {name.replace('_', '/'): patch for name, patch in patches.items()}}
        self.assertEqual(check.same_place(pr(['UX-A-1', 'UX-A-2']), pr(['UX-A-2'])), ['UX-A-2'])
        self.assertEqual(check.same_place(pr([], src_a=here), pr([], src_a=here)), ['src/a'])
        self.assertEqual(check.same_place(pr([], src_a=here), pr([], src_a=far)), [])
        self.assertEqual(check.same_place(pr([], ui_i18n_x=here), pr([], ui_i18n_x=here)), [])

    def test_the_last_line_that_fits_names_the_owner(self):
        parts = [('src/*', 'One'), ('src/open.rs', 'shared'), ('UX-A-', 'Two'), ('UX-A-B-', 'One')]
        for place, lane in [('src/x.rs', 'One'), ('src/open.rs', None), ('UX-A-1', 'Two'), ('UX-A-B-1', 'One'), ('docs/x', None)]:
            self.assertEqual(check.owner(place, parts), lane, place)

    def test_every_line_of_the_owner_list_names_a_lane(self):
        # A part that was renamed or a new kind of requirement only loses its owner here: it must not
        # turn an unrelated PR red, so the weekly review looks for those.
        parts = check.owned_parts()
        self.assertTrue(parts)
        self.assertEqual({lane.strip() for _, lane in parts},
                         {'Still right', 'Found, for less', 'Your yes', 'Connected', 'Screens', 'Checks and releases', 'shared'})

    def test_a_meeting_is_told_once(self):
        sent = []
        with mock.patch.object(check, 'pages', lambda path: [{'body': '<!-- same-place: 7 -->'}]), \
                mock.patch.object(check, 'run', lambda *args: sent.append(args[-1])):
            check.comment('r', 9, [(7, 't', ['a'])])
            self.assertEqual(sent, [])
            check.comment('r', 9, [(7, 't', ['a']), (8, 't', ['UX-SAVE-1'])])
        self.assertEqual(len(sent), 1)
        self.assertIn('- #8: `UX-SAVE-1` (owner: Screens)', sent[0])
        self.assertNotIn('#7', sent[0])


if __name__ == '__main__':
    unittest.main()
