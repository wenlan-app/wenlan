#!/usr/bin/env python3
"""Unit tests for scripts/real_use.py. The first case is what #2198 said when its thread was closed."""
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import real_use  # noqa: E402

FILES = ["crates/wenlan-mcp/src/tools.rs", "app/ui/pages/AboutYou.tsx"]
INTENT = "## Intent served\n`every-tool`\n\nSpec: `UX-YOU-1`, checked by `ux_you_1_x`\n"
GOOD = """## Real use
- Claude Code: passed, v0.24.8, said I moved to Lisbon and a new chat knew it
- Claude desktop app: could not try, agents cannot drive it on this Mac
- Codex: passed, v0.24.8, a new chat knew the fact Claude Code saved
- ChatGPT desktop app: passed, v0.24.8, it answered with the same fact
- Wenlan web: passed, v0.24.8, typed a line, reloaded, it was still there
- Wenlan app: not needed, the page is the same as on the web
- Checked by: a fresh agent that did not build it: `UX-YOU-1` kept, goal kept
"""


def status(real, intent=INTENT, files=FILES):
    return real_use.judge(intent + real, files)


class RealUse(unittest.TestCase):
    def test_the_early_close_is_not_done(self):
        said = "## How verified\nTests pass. Not tried: Windows, and the Claude and ChatGPT desktop apps.\n"
        self.assertEqual(status(said)[0], "merged, not yet checked in real use")

    def test_a_full_record_closes_and_still_names_what_was_not_tried(self):
        got, missing, untried = status(GOOD)
        self.assertEqual((got, missing), ("checked in real use, except what could not be tried", []))
        self.assertIn("Claude desktop app", untried[0])

    def test_done_only_when_everything_was_tried(self):
        self.assertEqual(status(GOOD.replace("could not try, agents cannot drive it on this Mac",
                                             "passed, v0.24.8, a new chat there knew the fact"))[0], "done")

    def test_each_gap_keeps_it_open(self):
        for old, new, says in [
            ("- Codex: passed, v0.24.8, a new chat knew the fact Claude Code saved\n", "", "Codex: no line"),
            ("Codex: passed, v0.24.8, a new chat knew the fact Claude Code saved", "Codex: not yet", "not tried yet"),
            ("Codex: passed, v0.24.8, a new chat knew the fact Claude Code saved", "Codex: passed", "which build"),
            ("passed, v0.24.8, a new chat knew", "failed, v0.24.8, a new chat never knew", "Codex failed"),
            ("could not try, agents cannot drive it on this Mac", "could not try", "not why"),
            ("`UX-YOU-1` kept, ", "", "whether UX-YOU-1"),
            ("`UX-YOU-1` kept", "`UX-YOU-1` not kept", "UX-YOU-1 is not kept"),
            (", goal kept", "", "whether goal"),
            ("- Checked by: a fresh agent that did not build it: `UX-YOU-1` kept, goal kept\n", "", "no Checked by"),
        ]:
            with self.subTest(says):
                self.assertIn(old, GOOD)
                _, missing, _ = status(GOOD.replace(old, new))
                self.assertTrue(any(says in m for m in missing), missing)

    def test_could_not_try_anywhere_is_not_checked(self):
        real = GOOD.replace("passed, v0.24.8,", "could not try, no login here,")
        self.assertIn("none of Claude Code", " ".join(status(real)[1]))

    def test_the_template_comment_is_not_a_record(self):
        template = (real_use.__file__).replace("scripts/real_use.py", ".github/pull_request_template.md")
        real = "## Real use" + Path(template).read_text().split("## Real use")[1].split("\n## ")[0]
        self.assertEqual(status(real)[0], "merged, not yet checked in real use")

    def test_only_the_places_a_change_reaches_are_asked_for(self):
        intent = INTENT.replace("every-tool", "ways-out")
        got = status("", intent, ["crates/wenlan-cli/src/main.rs"])
        self.assertEqual(real_use.surfaces(intent, ["crates/wenlan-cli/src/main.rs"]), [("Wenlan CLI",)])
        self.assertEqual(got[0], "merged, not yet checked in real use")

    def test_work_nobody_sees_needs_no_try(self):
        self.assertEqual(status("", "## Intent served\nnone\n", ["scripts/x.py"])[0], "nothing a person sees")


if __name__ == "__main__":
    unittest.main()
