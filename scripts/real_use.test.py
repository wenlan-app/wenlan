#!/usr/bin/env python3
"""Unit tests for scripts/real_use.py. The first case is what #2198 said when its thread was closed."""
import contextlib
import io
import sys
import unittest
from pathlib import Path
from unittest import mock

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
            ("Codex: passed,", "Codex works,", "line not understood"),
            ("Codex: passed, v0.24.8, a new chat knew the fact Claude Code saved", "Codex: not yet", "not tried yet"),
            ("Codex: passed, v0.24.8, a new chat knew the fact Claude Code saved", "Codex: passed", "which build"),
            ("passed, v0.24.8, a new chat knew", "failed, v0.24.8, a new chat never knew", "Codex failed"),
            ("could not try, agents cannot drive it on this Mac", "could not try", "not why"),
            ("`UX-YOU-1` kept, ", "", "whether UX-YOU-1"),
            ("`UX-YOU-1` kept", "`UX-YOU-1` not kept", "UX-YOU-1 is not fully kept"),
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

    def test_wrapped_lines_and_plain_wording_are_read(self):
        real = GOOD.replace("said I moved to Lisbon and", "said\n  I moved to Lisbon and").replace("Codex: passed", "Codex (CLI): passed")
        for said in ("`UX-YOU-1` kept,\n  goal is kept", "UX-YOU-1: met, the goal was kept"):
            self.assertEqual(status(real.replace("`UX-YOU-1` kept, goal kept", said))[1], [], said)

    def test_one_computers_pass_never_hides_anothers_failure(self):
        old = "- Codex: passed, v0.24.8, a new chat knew the fact Claude Code saved\n"
        two = ["- Codex (Windows): failed, v0.24.8, the fact was gone in a new chat\n", "- Codex (Mac): passed, v0.24.8, a new chat knew the fact\n"]
        for lines in (two, two[::-1]):
            self.assertEqual(status(GOOD.replace(old, "".join(lines)))[0], "failed in real use")

    def test_screens_that_did_not_change_can_be_not_needed(self):
        web = "- Wenlan web: passed, v0.24.8, typed a line, reloaded, it was still there"
        self.assertIn(web, GOOD)
        self.assertEqual(status(GOOD.replace(web, "- Wenlan web: not needed, no screen changed here"))[1], [])
        only = "## Real use\n- Wenlan web: not needed, no screen changed here\n- Wenlan app: not needed, no screen changed here\n- Checked by: a fresh agent: goal kept\n"
        got = status(only, "## Intent served\nways-out\n", ["app/ui/pages/AboutYou.tsx"])
        self.assertEqual(got[:2], (real_use.OPEN, ["nothing was tried and passed"]))

    def test_not_needed_never_hides_an_untried_change(self):
        checked = "- Checked by: a fresh agent: goal kept\n"
        for file, real in [
            ("crates/wenlan-cli/src/main.rs", "- Wenlan CLI: not needed, covered by the unit tests\n- Unit tests: passed, v0.24.8, all of them ran green in CI\n"),
            ("app/ui/pages/A.tsx", "- Wenlan web: not needed, no screen changed here\n- Wenlan app: not needed, no screen changed here\n- Wenlan CLI: passed, v0.24.8, ran wenlan status and it answered\n"),
            ("crates/wenlan-core/src/x.rs", "- Unit tests: passed, v0.24.8, all of them ran green in CI\n"),
        ]:
            got = real_use.judge("## Intent served\nways-out\n## Real use\n" + real + checked, [file])
            self.assertEqual(got[0], real_use.OPEN, file)

    def test_not_broken_is_no_answer(self):
        self.assertIn("whether goal", " ".join(status(GOOD.replace("goal kept", "goal not broken"))[1]))
        self.assertEqual(status(GOOD.replace("goal kept", "goal is not broken, goal is still kept"))[1], [])
        self.assertEqual(status(GOOD.replace("goal kept", "goal kept with no gaps in the command lines; not shown for Windows"))[1], [])
        for said in ("goal kept with zero gaps", "goal kept with the earlier gap closed", "goal kept, goal (never lose a file) kept"):
            self.assertEqual(status(GOOD.replace("goal kept", said))[1], [], said)
        self.assertIn("whether goal", " ".join(status(GOOD.replace("goal kept", "goal should be kept"))[1]))

    def test_less_than_kept_is_a_failure(self):
        for said in ("goal is not kept", "goal isn't kept", "goal not met", "goal broken", "goal kept, later found goal still broken", "goal kept, but the goal is no longer met", "goal is broken", "goal was missed", "goal partly kept", "goal kept only on Mac", "goal kept with one gap (a folder goes without the question)", "goal kept, except when a folder is deleted", "goal kept, with one small gap", "goal kept (with one gap)", "goal kept - with one gap", "goal kept at first; goal broken, but not on Mac", "goal missed with one exception", "goal kept, and Astra called the goal there not kept", "goal was not fully kept", "goal kept, goal not kept"):
            self.assertEqual(status(GOOD.replace("goal kept", said))[0], "failed in real use", said)

    def test_a_rule_only_the_checker_names_can_fail_it(self):
        self.assertEqual(status(GOOD.replace("goal kept", "`UX-FIND-4` kept with one gap, goal kept"))[0], "failed in real use")
        self.assertEqual(status(GOOD.replace("goal kept", "`UX-FIND-4` kept, goal kept"))[1], [])

    def test_no_ai_tool_stands_for_another(self):
        _, missing, _ = status(GOOD.replace("Codex: passed, v0.24.8, a new chat", "Codex: not needed, same as Claude Code, a new chat"))
        self.assertIn("one never stands for another", " ".join(missing))

    def test_a_shared_try_keeps_this_ones_failure_and_asks_its_own_verdict(self):
        same = "## Real use\n- Same try as: #1\n"
        own = "- Checked by: a fresh agent: `UX-YOU-1` kept, goal kept\n"

        def judged(real):
            return real_use.judge(INTENT + real, FILES, other=GOOD)

        self.assertEqual(judged(same + own)[1], [])
        self.assertIn("no Checked by", " ".join(judged(same)[1]))
        self.assertEqual(judged(same + own + "- Codex: failed, v0.24.8, this part never showed up\n")[0], "failed in real use")

    def test_a_change_the_files_cannot_place_has_to_say_so(self):
        def judged(real):
            return real_use.judge("## Intent served\nnone\n" + real, ["app/src/tray_panel.rs"], "feat(tray): x")[0]

        self.assertEqual(judged(""), real_use.OPEN)
        self.assertEqual(judged("## Real use\n- Nobody sees this: only a log line moved\n"), "nothing a person sees")

    def test_an_unread_line_says_what_to_change(self):
        for name in ("Codex, on the Mac: passed", "Codex, on the Mac - passed", "Codex, CLI: couldn't try"):
            self.assertIn("can't hold a comma", " ".join(status(GOOD.replace("Codex: passed", name))[1]), name)
        intro = " ".join(status(GOOD.replace("## Real use\n", "## Real use\nTried on two computers.\n\n"))[1])
        self.assertIn('Tried on two computers. (write "place: result, details"', intro)

    def test_what_is_left_out_is_listed_apart(self):
        out = io.StringIO()
        with mock.patch.object(real_use, "look", return_value=("#1 feat: x", real_use.OPEN, ["to do"], ["left out"])), contextlib.redirect_stdout(out):
            self.assertEqual(real_use.main(["real_use.py", "1"]), 1)
        self.assertIn("  - to do\n  Left out, with the reason given:\n    - left out\n", out.getvalue())

    def test_a_bad_date_is_refused(self):
        with self.assertRaises(SystemExit):
            real_use.main(["real_use.py", "--since", "yesterday"])

    def test_work_nobody_sees_needs_no_try(self):
        self.assertEqual(real_use.judge("## Intent served\nnone\n", ["scripts/x.py"], "ci: x")[0], "nothing a person sees")


if __name__ == "__main__":
    unittest.main()
