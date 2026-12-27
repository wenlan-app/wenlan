#!/usr/bin/env python3
"""Unit tests for scripts/person_agent_check.py."""
import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "scripts"))
import person_agent_check as check  # noqa: E402

FORM = {"filename": "app/ui/components/NewMaterial.tsx", "status": "added", "changes": 3,
        "patch": '@@ -0,0 +1,3 @@\n+<input name="licence" />\n+<select name="kind" />\n+<Button onClick={save}>Save</Button>'}
QUIET = {"filename": "app/ui/components/Materials.tsx", "status": "modified", "changes": 2,
         "patch": '@@ -1 +1 @@\n-<button onClick={a}>Open</button>\n+<button onClick={b}>Open</button>'}
TOOL = {"filename": "crates/wenlan-mcp/src/tools.rs", "status": "modified", "changes": 1, "patch": "@@ -1 +1 @@\n+let x = 1;"}


def body(text):
    return "## What this PR does\nx\n\n## Person and agent\n" + text + "\n\n## How verified\nran it\n"


class PersonAgentCheck(unittest.TestCase):
    def test_a_form_nobody_accounts_for_fails(self):
        out = check.problems(body("Nothing new to ask."), [FORM])
        self.assertEqual(len(out), 1)
        self.assertIn("a field and a button", out[0])

    def test_a_reason_must_be_an_allowed_one_on_the_line_naming_the_file(self):
        for text, count in [
            ("- `NewMaterial.tsx`: picks which one is best (judge)", 0),
            ("- `NewMaterial.tsx`: the agent may get it wrong (safety)", 1),
            ("- `NewMaterial.tsx`: a form\n- something else (judge)", 1),
            ("- `OldNewMaterial.tsx`: picks (judge)", 1),
        ]:
            with self.subTest(text=text):
                self.assertEqual(len(check.problems(body(text), [FORM])), count)

    def test_an_edited_control_is_not_a_new_one(self):
        self.assertEqual(check.problems(body("Nothing new to ask."), [QUIET]), [])

    def test_a_visible_change_needs_the_section(self):
        template = (ROOT / ".github/pull_request_template.md").read_text()
        for text in ["## What this PR does\nx\n", template]:
            self.assertEqual(len(check.problems(text, [QUIET])), 1)

    def test_an_ai_tool_change_says_what_the_agent_gets(self):
        self.assertEqual(len(check.problems(body("Nothing new to ask."), [TOOL])), 1)
        self.assertEqual(len(check.problems(body("Agent:\n\nsomething else"), [TOOL])), 1)
        self.assertEqual(check.problems(body("- Agent: the card and past picks in one read."), [TOOL]), [])

    def test_a_terminal_question_counts_and_its_definition_does_not(self):
        cli = {"filename": "crates/wenlan-cli/src/commands/a.rs", "changes": 1}
        self.assertEqual(check.new_asks({**cli, "patch": '+    let y = prompt_line("Kind? ")?;'}), ["a question"])
        self.assertEqual(check.new_asks({**cli, "patch": '+    if ask("Track it?")? {'}), ["a question"])
        self.assertEqual(check.new_asks({**cli, "patch": "+fn prompt_line(p: &str) {}"}), [])
        self.assertEqual(check.new_asks({**cli, "patch": "@@ -9,1 +9,2 @@ mod share_tests {\n+  ask_to_change(x);"}), [])

    def test_the_apps_own_question_and_field_components_count(self):
        ui = {"filename": "app/ui/components/A.tsx", "changes": 1}
        for tag, label in [("ConfirmDialog", "a question"), ("InlineConfirm", "a question"),
                           ("ConfirmActionButton", "a question"), ("InlineTextField", "a field")]:
            with self.subTest(tag=tag):
                self.assertEqual(check.new_asks({**ui, "patch": f"+<{tag} x={{1}} />"}), [label])

    def test_a_change_without_a_diff_is_not_waved_through(self):
        big = {"filename": "app/ui/components/Big.tsx", "status": "modified", "changes": 9000}
        self.assertEqual(len(check.problems(body("Nothing new to ask."), [big])), 1)

    def test_changes_nobody_sees_need_nothing(self):
        files = [{"filename": n, "changes": 1, "patch": "+<input />"} for n in
                 ["docs/DESIGN.md", "app/ui/a.test.tsx", "crates/wenlan-core/src/lib.rs", ".claude/skills/x/SKILL.md"]]
        self.assertEqual(check.problems("", files), [])


if __name__ == "__main__":
    unittest.main()
