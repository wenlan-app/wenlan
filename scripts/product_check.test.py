#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Tests for scripts/product_check.py's page and scripts/product_check_alarm.py.

The journeys themselves run against a real scratch daemon (scripts/product-check.sh
--fresh); these tests cover what decides the page and the alarm.
"""

import glob
import io
import json
import os
import re
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import product_check as pc  # noqa: E402
import product_check_alarm as alarm  # noqa: E402


def setUpModule():
    pc.wait_until = lambda check, seconds=180: check()  # nothing here changes by waiting


def write_run(out, setup, **statuses):
    journeys = {k: {"status": v, "summary": "%s is %s" % (k, v), "proof": []} for k, v in statuses.items()}
    with open(os.path.join(out, "%s.json" % setup), "w") as f:
        json.dump({"setup": setup, "at": "2026-12-11T03:00:00Z", "journeys": journeys}, f)


class ProductInventoryTest(unittest.TestCase):
    def setUp(self):
        self.tools = [{"id": agent, "name": agent, "state": "up_to_date", "counts": {"rules": 1, "skills": 1}}
                      for agent in ("codex", "claude-code")]
        self.targets = ["codexcli", "claudecode"]
        self.shared = {"name": "example", "held": True, "heldScope": {"kind": "every"},
                       "delivered": self.targets, "setBy": {"kind": "saved"}}
        self.data = {"skills": [self.shared], "tools": self.targets + ["kimi_code"]}

    def cli_json(self, *args):
        if args[0] == "tool":
            return self.rules, ""
        return ({"skills": getattr(self, "scan", [])} if args[1] == "scan" else self.data), ""

    def status(self, sync=False):
        if sync:
            self.shared["name"], = os.listdir(os.path.join(self.home, ".claude", "skills"))
            for tool in self.tools:
                tool["counts"]["skills"] += 1
        return {"tools": self.tools}, ""

    managed = pc.Setup.managed
    guard = pc.Setup.guard

    def test_counts_prose_not_headings_and_only_held_skills(self):
        known = {"author": "person", "layer": {"kind": "shared"}}
        self.rules = {"text": "# Title\n\nPlain rule\n- Known\n", "origins": [None, None, None, known]}
        self.data["skills"].extend([{"held": False}, {"held": True, "setBy": {"kind": "person_in_tool"}}])
        self.assertIn("1 of 2 shared rule lines and 1 of 2 skills", pc.who_set_it(self)[1])
        self.rules["origins"].pop(0)
        self.assertIn("2 of 2 shared rule lines", pc.who_set_it(self)[1])

    def test_rules_are_read_when_a_list_of_changes_follows_them(self):
        known = {"author": "person", "layer": {"kind": "shared"}}
        answer = json.dumps({"text": "# Rules\nMine\n", "origins": [None, known]})
        self.rules = {"text": answer + "\nChanges Wenlan made:\n- 1 rule added from the person's pages"}
        self.assertEqual(pc.who_set_it(self)[0], pc.TRUE)
        self.assertIn("every shared rule line", pc.rules_from_you(self)[1])
        self.rules = {"text": "Wenlan could not read the rules."}
        self.assertEqual(pc.who_set_it(self)[0], pc.UNCHECKED)
        self.assertEqual(pc.rules_from_you(self)[0], pc.UNCHECKED)

    def test_a_rule_line_without_the_persons_mark_is_named(self):
        pages = {"proposer": "Wenlan pages", "confirmer": "wenlan"}
        wrote, confirmed = {"author": "person"}, {"proposer": "codex", "confirmer": "person"}
        on_a_page = dict(pages, pages=[{"author": "person"}])
        linked = {"kept_shared": True, "pages": [dict(pages, confirmer="person")]}
        self.rules = {"text": "# Rules\nPage line\nMine\nOld line\n", "origins": [None, pages, wrote, linked]}
        status, summary, proof = pc.rules_from_you(self)
        self.assertEqual(status, pc.NOT_YET)
        self.assertIn("1 of 3 shared rule lines were made from Wenlan's own pages", summary)
        self.assertEqual(proof, ["  Page line"])
        self.rules["origins"][1] = {"proposer": "codex", "confirmer": "wenlan"}
        status, summary, proof = pc.rules_from_you(self)
        self.assertEqual(status, pc.PARTLY)
        self.assertIn("2 of 3 shared rule lines", summary)
        self.assertEqual(proof, ["  Page line (proposed by codex)", "  Old line (proposed by unknown)"])
        self.rules = {"text": "A\nB\nC\n", "origins": [wrote, confirmed, on_a_page]}
        self.assertIn("every shared rule line", pc.rules_from_you(self)[1])
        self.rules["origins"].pop()
        self.assertEqual(pc.rules_from_you(self)[0], pc.UNCHECKED)

    def test_delivery_honors_selected_tools_and_requires_complete_evidence(self):
        scoped = {"held": True, "heldScope": {"kind": "tools", "tools": ["codexcli"]},
                  "name": "codex-only", "delivered": []}
        self.data["skills"].extend([scoped, {"held": False}, {"held": True, "store": "builtin"}])
        self.assertEqual(pc.every_tool(self)[0], pc.NOT_YET)
        scoped["delivered"] = ["codexcli"]
        self.tools[0]["counts"]["skills"] += 1
        self.assertEqual(pc.every_tool(self)[0], pc.TRUE)
        self.shared.update(delivered=["codexcli"], leftOut=["claudecode"])
        self.assertEqual(pc.every_tool(self)[0], pc.TRUE)
        for size, status in (({"tooLarge": True}, pc.TRUE), ({}, pc.NOT_YET)):  # too large to share, by design
            self.scan = [dict(size, name="big")]
            self.assertEqual(pc.every_tool(self)[0], status)
        self.data["tools"].remove("claudecode")
        self.assertEqual(pc.every_tool(self)[0], pc.UNCHECKED)

    def test_a_newer_copy_is_tried_on_a_skill_wenlan_can_hold(self):
        with tempfile.TemporaryDirectory() as home:
            self.home, self.root, self.review_items = home, os.path.realpath(home), lambda: []
            for name in ("a-large-one", "small-one"):
                for tool in (".claude", ".agents"):
                    os.makedirs(os.path.join(home, tool, "skills", name))
                    with open(os.path.join(home, tool, "skills", name, "SKILL.md"), "w") as f:
                        f.write("Same words.\n")
            self.scan = [{"name": "a-large-one", "tooLarge": True}, {"name": "small-one", "tooLarge": False}]
            with mock.patch.object(pc, "spreads", lambda s, stale: ([], False)):
                status, _, proof = pc.differ_skill(self)
            self.assertEqual(status, pc.TRUE)
            self.assertIn("skill `small-one`", proof[0])
            with open(os.path.join(home, ".agents", "skills", "a-large-one", "SKILL.md")) as f:
                self.assertEqual(f.read(), "Same words.\n")

    def test_equal_or_rising_counts_can_hide_the_wrong_skills(self):
        self.shared["delivered"] = ["codexcli"]
        self.data["skills"].append(dict(self.shared, name="other", delivered=["claudecode"]))
        self.assertEqual(pc.every_tool(self)[0], pc.NOT_YET)
        with tempfile.TemporaryDirectory() as home:
            self.home = self.root = os.path.realpath(home)
            self.assertEqual(pc.add_skill(self)[0], pc.NOT_YET)


class WorstTest(unittest.TestCase):
    def test_merge(self):
        self.assertEqual(pc.worst([pc.TRUE, pc.TRUE]), pc.TRUE)
        self.assertEqual(pc.worst([pc.TRUE, pc.NOT_YET]), pc.PARTLY)
        self.assertEqual(pc.worst([pc.NOT_YET, pc.UNCHECKED]), pc.NOT_YET)
        self.assertEqual(pc.worst([pc.UNCHECKED, pc.UNCHECKED]), pc.UNCHECKED)
        # A pass on one setup and no run on the other is never a full pass.
        self.assertEqual(pc.worst([pc.TRUE, pc.UNCHECKED]), pc.PARTLY)
        self.assertEqual(pc.worst([]), pc.UNCHECKED)


class TypedYesTest(unittest.TestCase):
    def test_refused_outside_the_fresh_setups_scratch_team(self):
        class S(object):
            pass
        copy = S()
        copy.setup_name = "your-setup"
        copy.team_mate = S()
        with self.assertRaises(RuntimeError):
            pc.typed_yes(copy, copy, "team", "rules", "share", "--rule", "x")
        fresh = S()
        fresh.setup_name = "fresh"  # no scratch team made
        with self.assertRaises(RuntimeError):
            pc.typed_yes(fresh, fresh, "team", "rules", "share", "--rule", "x")


class PageTest(unittest.TestCase):
    def page(self, out, expect="", catches=None, posted=False):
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
            data = json.load(f)
        if posted:
            open(os.path.join(out, "posted"), "w").close()
        return md, data

    def test_missing_setup_is_named(self):
        with tempfile.TemporaryDirectory() as out:
            write_run(out, "fresh", every_tool=pc.TRUE)
            md, data = self.page(out, expect="fresh,your-setup")
            self.assertIn("**Could not run on: your-setup.**", md)
            self.assertEqual(data["missing_setups"], ["your-setup"])
            # A line that passed on the setup that ran is not a full pass.
            self.assertEqual({r["id"]: r["status"] for r in data["lines"]}["every-tool"], pc.PARTLY)

    def test_setup_that_tried_nothing_counts_as_not_run(self):
        with tempfile.TemporaryDirectory() as out:
            write_run(out, "fresh", every_tool=pc.TRUE)
            write_run(out, "your-setup", every_tool=pc.UNCHECKED, keys=pc.UNCHECKED)
            md, data = self.page(out, expect="fresh,your-setup")
            self.assertEqual(data["missing_setups"], ["your-setup"])
            self.assertIn("**Could not run on: your-setup.**", md)

    def test_broken_on_one_setup_is_broken_and_a_private_line_decides_alone(self):
        with tempfile.TemporaryDirectory() as out:
            write_run(out, "fresh", keys=pc.TRUE, every_tool=pc.TRUE, team_reach=pc.TRUE)
            write_run(out, "your-setup", keys=pc.NOT_YET, every_tool=pc.TRUE)
            _, data = self.page(out, expect="fresh,your-setup")
            self.assertEqual({r["id"]: r["status"] for r in data["lines"]}["keys"], pc.NOT_YET)
            self.assertEqual(data["broken"], ["keys"])
        rows = [{"id": "keys", "status": pc.NOT_YET}, {"id": "every-tool", "status": pc.TRUE}]
        self.assertEqual(pc.strict(rows), pc.NOT_YET)
        self.assertEqual(pc.strict([dict(rows[0], id="spreads"), rows[1]]), pc.PARTLY)

    def test_only_what_got_worse_since_the_last_published_try_is_new(self):
        with tempfile.TemporaryDirectory() as nights:
            for night, seen in (("1", {"keys": pc.TRUE, "every_tool": pc.NOT_YET}),
                                ("2", {"keys": pc.UNCHECKED, "every_tool": pc.NOT_YET}),
                                ("2-by-hand", {"keys": pc.NOT_YET, "every_tool": pc.TRUE}),
                                ("3", {"keys": pc.NOT_YET, "every_tool": pc.NOT_YET})):
                out = os.path.join(nights, night)
                os.mkdir(out)
                write_run(out, "fresh", **seen)
                by_hand = night.endswith("hand")
                md, data = self.page(out, expect="fresh", posted=not by_hand)
                if not by_hand:
                    self.assertEqual(data["worse"], ["keys"] if night in "23" else [])
            self.assertIn("**Worse than last time:**", md)

    def test_one_broken_check_shows_through_a_line_where_another_is_fine(self):
        with tempfile.TemporaryDirectory() as nights:
            for night, edit in (("1", pc.TRUE), ("2", pc.NOT_YET)):
                out = os.path.join(nights, night)
                os.mkdir(out)
                write_run(out, "fresh", add_rule=pc.TRUE, edit_rule=edit)
                _, data = self.page(out, expect="fresh", posted=True)
            self.assertEqual((data["broken"], data["worse"]), (["spreads"], ["spreads"]))

    def test_a_check_that_stops_running_is_worse_once_and_goes_by_its_name(self):
        with tempfile.TemporaryDirectory() as nights:
            for night, status, worse in (("1", pc.TRUE, []), ("2", pc.UNCHECKED, ["web_back_once"]), ("3", pc.UNCHECKED, [])):
                out = os.path.join(nights, night)
                os.mkdir(out)
                write_run(out, "fresh", keys=pc.TRUE, web_back_once=status)
                _, data = self.page(out, expect="fresh", posted=True)
                self.assertEqual(data["worse"], worse)

    def test_a_night_too_busy_to_write_a_page_is_not_worse(self):
        with tempfile.TemporaryDirectory() as nights:
            out = os.path.join(nights, "1")
            os.mkdir(out)
            write_run(out, "fresh", background_page=pc.TRUE)
            self.page(out, expect="fresh", posted=True)
            for summary, worse in (("Not tried: the background waits while the computer is in use", []),
                                   ("The check itself failed: no daemon", ["background-page"])):
                now = {"background_page": {"status": pc.UNCHECKED, "summary": summary}}
                self.assertEqual(pc.got_worse([{"setup": "fresh", "journeys": now}], os.path.join(nights, "2")), worse)

    def test_only_a_background_that_says_it_waits_was_busy(self):
        busy = lambda grouped, gates: pc.was_busy("background_page", dict(zip(("status", "summary"), pc.no_page(grouped, gates))))
        self.assertTrue(busy(False, {1: False, 2: False}))
        self.assertTrue(busy(False, {1: False, 2: True, 3: True}))
        self.assertFalse(busy(False, {1: False, 2: True, 3: True, 4: True}))  # had its chances
        self.assertFalse(busy(False, {}))  # a scheduler that stopped says nothing
        self.assertFalse(busy(True, {1: False}))

    def test_a_busy_answer_is_tried_once_more(self):
        s = pc.Setup.__new__(pc.Setup)
        s.cli, s.env, s.home = "wenlan", {}, "/"
        busy = mock.Mock(returncode=1, stdout="", stderr="Wenlan is busy. Try again in a minute; nothing changed.")
        fine, broken = mock.Mock(returncode=0, stdout="[1]", stderr=""), mock.Mock(returncode=1, stdout="", stderr="no")
        for answers, tries, works in (([busy, fine], 2, True), ([busy, busy], 2, False), ([broken], 1, False)):
            with mock.patch.object(pc.subprocess, "run", side_effect=answers) as run, \
                    mock.patch.object(pc.time, "sleep"):
                if works:
                    self.assertEqual(s.cli_json("tool", "list")[0], [1])
                else:
                    self.assertRaises(RuntimeError, s.cli_json, "tool", "list")
                self.assertEqual(run.call_count, tries)

    def test_a_release_waits_for_what_got_worse_or_was_not_checked(self):
        checks = {c for x in pc.LINES for c in x["checks"]}

        def runs(**changed):
            out = []
            for setup in ("fresh", "your-setup"):
                mine = {c: {"status": pc.TRUE} for c in checks if pc.ONE_SETUP.get(c, setup) == setup
                        and not (c in pc.TEAM_ONLY and setup != "fresh")}
                mine.update({c: x for c, x in changed.get(setup.replace("-", "_"), {}).items()})
                out.append({"setup": setup, "journeys": mine})
            return out

        def stops(now, then, nights=None, same=None):
            return pc.since_release(now, ["fresh", "your-setup"], then, nights or {}, same)

        partly, unchecked = {"status": pc.PARTLY}, {"status": pc.UNCHECKED}
        # Lines without a check stop nothing, and a flaw the last release had is not new.
        self.assertEqual(stops(runs(), runs()), ([], []))
        self.assertEqual(stops(runs(fresh={"asks": partly}), runs(fresh={"asks": partly})), ([], []))
        self.assertEqual(stops(runs(fresh={"keys": partly}), runs()), (["keys"], []))
        self.assertEqual(stops(runs(fresh={"keys": unchecked}), runs()), ([], ["keys"]))
        nowhere = {"fresh": {"keys": unchecked}, "your_setup": {"keys": unchecked}}
        self.assertEqual(stops(runs(**nowhere), runs(**nowhere)), ([], ["keys"]))
        self.assertEqual(stops(runs(fresh={"keys": unchecked}), runs(fresh={"keys": unchecked})), ([], []))
        # A check that is gone, or a flaw with nothing to compare it with, is not a pass.
        self.assertEqual(stops([dict(r, journeys={c: j for c, j in r["journeys"].items() if c != "keys"})
                                for r in runs()], runs()), ([], ["keys"]))
        self.assertEqual(stops(runs(fresh={"keys": partly}), runs(fresh={"keys": unchecked})), ([], ["keys"]))
        self.assertIn("real-answers", stops(runs()[:1], runs())[1])
        # The last release could not open the newer library: the nights before it say how it did.
        self.assertEqual(stops(runs(your_setup={"keys": partly}), runs()[:1], {"your-setup": {"keys": partly}}), ([], []))
        self.assertEqual(stops(runs(your_setup={"keys": partly}), runs()[:1],
                               {"your-setup": {"keys": {"status": pc.TRUE}}}), (["keys"], []))
        # On one older library both builds have the same flaw: today's library has it, not the build.
        nights = {"your-setup": {c: {"status": pc.TRUE} for c in checks}}
        now, flawed = runs(your_setup={"asks": partly}), runs(your_setup={"asks": partly})[1:]
        self.assertEqual(stops(now, runs()[:1], nights), (["asks-rarely"], []))
        self.assertEqual(stops(now, runs()[:1], nights, (flawed, flawed)), ([], []))
        # There, too, a worse build and a check without a result stop it, whatever today's library says.
        self.assertEqual(stops(runs(), runs()[:1], nights, (runs()[1:], flawed)), (["asks-rarely"], []))
        gone = runs(your_setup={"asks": unchecked})[1:]
        self.assertEqual(stops(runs(), runs()[:1], nights, (runs()[1:], gone)), ([], ["asks-rarely"]))
        # No result on today's library is never a pass, and something private getting out there always stops it.
        self.assertEqual(stops(runs()[:1] + gone, runs()[:1], nights, (flawed, flawed)), ([], ["asks-rarely"]))
        leak = runs(your_setup={"keys": partly})
        self.assertEqual(stops(leak, runs()[:1], nights, (leak[1:], leak[1:])), (["keys"], []))
        fixed = runs()[1:]
        self.assertEqual(stops(leak, runs()[:1], {"your-setup": {"keys": partly}}, (fixed, fixed)), (["keys"], []))
        # A flaw that only today's library shows is still new, and a check that ran on earlier nights still counts.
        self.assertEqual(stops(now, runs()[:1], nights, (fixed, fixed)), (["asks-rarely"], []))
        self.assertEqual(stops(runs()[:1] + gone, runs()[:1], nights, (gone, gone)), ([], ["asks-rarely"]))
        # A build that could not try that library either is no comparison, and one that opens today's needs none.
        self.assertEqual(stops(now, runs()[:1], nights, ([], flawed)), (["asks-rarely"], []))
        # But this build not opening a library the last release opens is never a pass.
        self.assertIn("keys", stops(runs(), runs()[:1], nights, (fixed, []))[1])
        self.assertEqual(stops(now, runs(), nights, (flawed, flawed)), (["asks-rarely"], []))
        # The background waits while the computer is in use: no result stops nothing, a lost page does.
        busy = dict(unchecked, summary="Not tried: the background waits while the computer is in use")
        self.assertEqual(stops(runs(fresh={"background_page": busy}), runs()), ([], []))
        failed = dict(unchecked, summary="The check itself failed: no daemon")
        self.assertEqual(stops(runs(fresh={"background_page": failed}), runs()), ([], ["background-page"]))
        self.assertEqual(stops(runs(fresh={"background_page": {"status": pc.NOT_YET}}), runs()), (["background-page"], []))
        # A web-only past problem belongs to no promise.
        self.assertEqual(stops(runs(fresh={"web_back_once": partly}), runs()), ([], []))

    def test_a_library_that_was_not_tried_is_no_pass(self):
        s = mock.Mock(no_model=None)
        self.assertEqual(pc.opens_again(s)[0], pc.UNCHECKED)

    def test_only_a_library_that_does_not_open_is_broken(self):
        """The second start decides, with a stand-in for the daemon script and Wenlan."""
        for second, result in (("echo 'daemon exited during start; last log lines:'; exit 1", pc.NOT_YET),
                               ("echo 'port 17985 already answers'; exit 1", pc.UNCHECKED),
                               ("echo 'ready: kill 1'; exec sleep 60", pc.TRUE)):
            with tempfile.TemporaryDirectory() as d:
                script = os.path.join(d, "real-data-daemon.sh")
                with open(script, "w") as f:
                    f.write("if [ -e %s/again ]; then %s; fi\ntouch %s/again\necho 'ready: kill 1'\nexec sleep 60\n" % (d, second, d))
                mine = mock.Mock(env={"WENLAN_HOST": "http://127.0.0.1:0"})
                mine.search_by_meaning.return_value = False
                mine.cli_json.return_value = (["Probe Orchard"], "")
                s = mock.Mock(no_model=d, env={"WENLAN_BIN": d, "WENLAN_PORT": "17981"})
                with mock.patch.object(pc, "__file__", os.path.join(d, "x.py")), \
                        mock.patch.object(pc, "Setup", return_value=mine), \
                        mock.patch.object(pc.urllib.request, "urlopen", return_value=io.BytesIO(b'{"source_id": "m"}')):
                    self.assertEqual(pc.opens_again(s)[0], result)

    def test_a_refresh_that_was_tried_gives_a_result(self):
        with mock.patch.object(pc, "web_walk", return_value={"refresh": [{"what": "Pages", "same": True}]}):
            self.assertEqual(pc.web_refresh_same(None)[0], pc.TRUE)

    def test_the_release_mark_fits_and_tells_long_lists_apart(self):
        self.assertEqual(pc.release_mark([], [], "v1.0.0"), (True, "nothing worse since v1.0.0"))
        self.assertEqual(pc.release_mark(["keys"], ["asks"], "v1.0.0"),
                         (False, "1 worse: keys; 1 not checked: asks since v1.0.0"))
        self.assertEqual(pc.release_mark([], [], "v1.0.0", screens=False),
                         (True, "nothing worse (no screen looked at) since v1.0.0"))
        run = {"journeys": {"keys": {"status": pc.TRUE}, "web_back_once": {"status": pc.UNCHECKED}}}
        self.assertFalse(pc.screens_seen([run]))
        self.assertTrue(pc.screens_seen([run, {"journeys": {"web_back_once": {"status": pc.PARTLY}}}]))
        many = ["a-long-line-id-%d" % i for i in range(12)]
        texts = {pc.release_mark(many[:11] + [x], [], "v1.0.0")[1] for x in many[10:]}
        self.assertEqual(len(texts), 2)
        self.assertTrue(all(len(x) <= 140 and x.endswith(" since v1.0.0") for x in texts))

    def test_fewer_right_answers_is_worse(self):
        with tempfile.TemporaryDirectory() as nights:
            os.mkdir(os.path.join(nights, "0"))
            for name in ("posted", "scorecard.json"):  # a night cut off while it wrote stops no later one
                open(os.path.join(nights, "0", name), "w").close()
            for night, score, asked in (("1", 0, 8), ("2", -9, 9), ("3", -11, 14), ("4", -13, 15), ("5", 0, 3), ("6", -1, 4)):
                out = os.path.join(nights, night)
                os.mkdir(out)
                write_run(out, "your-setup", real_answers=pc.PARTLY if score else pc.TRUE)
                path = os.path.join(out, "your-setup.json")
                with open(path) as f:
                    run = json.load(f)
                run["journeys"]["real_answers"].update(score=score, asked=asked)
                with open(path, "w") as f:
                    json.dump(run, f)
                _, data = self.page(out, expect="your-setup", posted=True)
                # New questions on the third night may miss more: that is not worse.
                self.assertEqual(data["worse"], ["real-answers"] if night in "24" else [])

    def test_team_line_counts_only_the_setup_that_ran_it(self):
        # The copy of a real setup never gets a team, so it does not run the team checks.
        with tempfile.TemporaryDirectory() as out:
            write_run(out, "fresh", every_tool=pc.TRUE, team_reach=pc.TRUE)
            write_run(out, "your-setup", every_tool=pc.TRUE)
            md, data = self.page(out, expect="fresh,your-setup")
            by_id = {r["id"]: r for r in data["lines"]}
            self.assertEqual(by_id["team-reach"]["status"], pc.TRUE)
            self.assertEqual(by_id["team-lock"]["status"], pc.UNCHECKED)
            self.assertIn("No setup tonight ran its checks", " ".join(by_id["team-lock"]["notes"]))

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
                {"date": "2026-12-08", "catch": "Two back arrows", "check": None, "why": "Web only."},
                {"date": "2026-12-09", "catch": "3 of 38 skills shared", "check": "every_tool"}])
            self.assertIn("- No check yet: Two back arrows (2026-12-08). Web only.", md)
            self.assertIn("Your catches with a permanent check: 1 of 2.", md)
            self.assertEqual(data["catches_unchecked"], 1)

    def test_a_catch_that_still_happens_is_named(self):
        with tempfile.TemporaryDirectory() as out:
            write_run(out, "fresh", every_tool=pc.NOT_YET)
            md, _ = self.page(out, catches=[
                {"date": "2026-12-09", "catch": "3 of 38 skills shared", "check": "every_tool"}])
            self.assertIn("- Still happens: 3 of 38 skills shared (2026-12-09)", md)

    def test_a_catch_whose_check_could_not_run_is_named(self):
        with tempfile.TemporaryDirectory() as out:
            write_run(out, "fresh", web_back_once=pc.UNCHECKED)
            md, _ = self.page(out, catches=[{"date": "2026-12-08", "catch": "Two back arrows", "check": "web_back_once"}])
            self.assertIn("- Not tried tonight: Two back arrows (2026-12-08)", md)

    def test_catches_file_names_only_real_checks(self):
        path = os.path.join(os.path.dirname(os.path.abspath(__file__)), "product_check_catches.json")
        with open(path) as f:
            catches = json.load(f)
        for c in catches:
            self.assertTrue(c["date"] and c["catch"])
            if not c.get("check"):
                self.assertTrue(c.get("why"), c["catch"])
            if c.get("check"):
                self.assertIn(c["check"], pc.JOURNEYS)

    def test_promises_are_the_spec_ones_and_every_line_names_one(self):
        root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
        with open(os.path.join(root, "docs", "ux", "spec.md"), encoding="utf-8") as f:
            spec = f.read().split("## Wenlan on one page", 1)[1].split("\n## ", 1)[0]
        said = [(i, " ".join(t.split())) for i, t in re.findall(r"^\d+\. \[`([a-z-]+)`\]\(#[a-z-]+\) \*\*(.+?)\*\*", spec, re.M | re.S)]
        self.assertEqual(said, [(p["promise"], p["text"]) for p in pc.PROMISES])
        self.assertEqual({line["promise"] for line in pc.LINES}, {i for i, _ in said})
        self.assertEqual(re.findall(r"^- `([a-z-]+)` ", spec, re.M), [x["story"] for x in pc.STORIES])
        self.assertLessEqual({i for x in pc.STORIES for i in x["lines"]}, {line["id"] for line in pc.LINES})

    def test_each_example_of_a_requirement_names_a_check_that_exists(self):
        root = os.path.dirname(HERE)
        pages = [p for p in glob.glob(os.path.join(root, "docs", "product", "*.md")) if not p.endswith("README.md")]
        rust = "".join(open(p, encoding="utf-8").read() for p in
                       glob.glob(os.path.join(root, "crates", "**", "*.rs"), recursive=True))
        ui = "".join(open(p, encoding="utf-8").read() for p in
                     glob.glob(os.path.join(root, "app", "ui", "**", "*.test.tsx"), recursive=True))
        for page in pages:
            with open(page, encoding="utf-8") as f:
                rows = re.findall(r"^\| \d+ \|.*\| ([^|]+) \|$", f.read(), re.M)
            self.assertTrue(rows, page)
            for row in rows:
                named = re.findall(r"(nightly|test) `([\w-]+)`", row)
                self.assertTrue(named or row == "Not checked", row)
                for kind, name in named:
                    if kind == "nightly":
                        self.assertIn(name, [line["id"] for line in pc.LINES if line["checks"]])
                    else:
                        self.assertTrue("fn %s(" % name in rust or re.search(r'\bit\("[^"]*\b%s\b' % name, ui), name)

    def test_a_promise_is_kept_only_when_every_line_was_checked(self):
        with tempfile.TemporaryDirectory() as out:
            write_run(out, "fresh", keys=pc.TRUE, page_catches_up=pc.TRUE)
            md, data = self.page(out, expect="fresh")
            by_id = {p["promise"]: p["status"] for p in data["promises"]}
            self.assertEqual(by_id["pages-current"], pc.TRUE)
            self.assertEqual(by_id["your-library"], pc.PARTLY)  # "ways out" has no check
            self.assertEqual(by_id["weak-marked"], pc.UNCHECKED)
            self.assertIn("- **Not checked** Weak sources are marked.", md)

    def test_a_line_tried_on_one_setup_only_counts_that_setup(self):
        with tempfile.TemporaryDirectory() as out:
            write_run(out, "fresh", keys=pc.TRUE, first_day=pc.TRUE)
            _, data = self.page(out, expect="fresh,your-setup")
            by_id = {r["id"]: r["status"] for r in data["lines"]}
            self.assertEqual(by_id["first-day"], pc.TRUE)
            self.assertEqual(by_id["real-answers"], pc.UNCHECKED)

    def test_real_questions_are_counted_and_never_named(self):
        class S(object):
            model = True

            def search_by_meaning(self):
                return self.model

            def holds(self, item):
                return item != "gone"

        class M(object):
            def __init__(self, s, tool):
                pass

            def call(self, name, args):
                memories, pages = {"where is it": (["a", "b", "c", "right"], ["d"]),
                                   "who said so": (["x"], ["right"])}[args["query"]]
                lists = [json.dumps([{"source_id": h} for h in hits], indent=2) for hits in (memories, pages)]
                return lists[0] + "\n\nCompiled pages:\na note with [1] in it.\n" + lists[1], False

            def close(self):
                pass

        self.assertEqual(pc.real_answers(S())[0], pc.UNCHECKED)
        s = S()
        with tempfile.TemporaryDirectory() as out:
            s.questions = os.path.join(out, "q.json")
            with open(s.questions, "w") as f:
                json.dump([{"question": "where is it", "expect": ["right"]},
                           {"question": "who said so", "expect": ["right"]}], f)
            real, pc.Mcp = pc.Mcp, M
            try:
                status, summary, proof = pc.real_answers(s)
            finally:
                pc.Mcp = real
        self.assertEqual((status, proof), (pc.PARTLY, ["missed: question 1"]))
        self.assertIn("1 of 2 real questions", summary)
        self.assertEqual(self.ask(s, M, [{"question": "where is it", "expect": ["gone"]}])[0], pc.UNCHECKED)
        self.assertEqual(self.ask(s, M, [{"question": "who said so", "expect": "right"}])[0], pc.UNCHECKED)
        s.model = False
        self.assertEqual(self.ask(s, M, [{"question": "who said so", "expect": ["right"]}])[0], pc.UNCHECKED)

    def ask(self, s, mcp, asked):
        with tempfile.TemporaryDirectory() as out:
            s.questions = os.path.join(out, "q.json")
            with open(s.questions, "w") as f:
                json.dump(asked, f)
            with mock.patch.object(pc, "Mcp", mcp):
                return pc.real_answers(s)

    def test_a_new_install_is_judged_once_nothing_is_being_read(self):
        one = [{"tool": "claude-code", "memories": 1}]

        def first_day(*looks, offered=""):
            looks = [{"found": one, "ready": x.pop("ready"), "reading": x.pop("reading", False), "import": x} for x in looks]
            with tempfile.TemporaryDirectory() as home:
                s = mock.Mock(home=home, guard=lambda p: p)
                s.cli_json.side_effect = lambda *a: ((looks.pop(0) if len(looks) > 1 else looks[0]), "")
                with mock.patch.object(pc, "wait_until", lambda look, _: look() or look()), \
                        mock.patch.object(pc, "Mcp", lambda *a: mock.Mock(call=lambda *a: (offered, False))), \
                        mock.patch.object(pc, "recalled", lambda *a: [("mem", "The Probe Orchard sign is blue.")]):
                    return pc.first_day(s)[0]
        self.assertEqual(first_day({"ready": False}), pc.NOT_YET)
        self.assertEqual(first_day({"ready": False}, offered="Note: The Probe Orchard sign is blue."), pc.PARTLY)
        self.assertEqual(first_day({"ready": True, "reading": True}, {"ready": True, "brought_in": one}), pc.TRUE)
        self.assertEqual(first_day({"ready": True, "reading": True}), pc.UNCHECKED)

    def test_a_page_that_comes_back_without_its_citation_is_not_true(self):
        def page_back(restored_citations):
            cited = [{"occurrence": 1, "locator": "mem_1", "status": "verified"}]
            page = {"version": 1, "content": "Good. [1]", "citations": cited}
            s, m, locked = mock.Mock(), mock.Mock(), []

            def write(name, args):
                if locked:
                    return "gated: true", False
                page.update(version=2, content="Spoiled.", citations=[])
                return "saved", False

            def cli(area, verb, *rest):
                if verb == "restore":
                    page.update(version=3, content="Good. [1]", citations=restored_citations(cited))
                if verb == "lock":
                    locked.append(True)
                return {"page": dict(page), "history": [{"agent": "codex"}]}, ""
            m.call.side_effect, s.cli_json.side_effect = write, cli
            with mock.patch.object(pc, "Mcp", lambda *a: m), \
                    mock.patch.object(pc, "cited_page", lambda *a: ("mem_1", "page_1")):
                return pc.page_back(s)[0]
        self.assertEqual(page_back(lambda c: c), pc.TRUE)
        self.assertEqual(page_back(lambda c: []), pc.NOT_YET)

    def test_every_line_names_known_journeys(self):
        for line in pc.LINES:
            for c in line["checks"]:
                self.assertIn(c, pc.JOURNEYS)
            if not line["checks"]:
                self.assertTrue(line.get("why"))
        self.assertEqual(sorted(pc.RUN_ORDER), sorted(pc.JOURNEYS))


class FakeCards(object):
    """Stands in for a Setup: skill cards already waiting, plus what the probe's
    sends leave. `sends`: "one" keeps one card per name (newest), "each" leaves a
    card per send, "by_text" keeps one card per text, "none" leaves no card."""

    def __init__(self, cards=(), held=(), sends="one"):
        self.cards, self.held, self.sends, self.sent = list(cards), held, sends, []

    def cli_json(self, *args):
        if args[:3] == ("tool", "call", "save_skill"):
            sent = json.loads(args[4])
            self.sent.append(sent["name"])
            if self.sends == "one":
                self.cards = [c for c in self.cards if c[0] != sent["name"]]
            if self.sends == "by_text":  # a Wenlan that folds the same text into one card
                self.cards = [c for c in self.cards if c[1] != sent["body"]]
            if self.sends == "flow_each":  # a plain skill flows in, no card, once per send
                self.held = list(self.held) + [sent["name"]]
            if self.sends == "flow_once":  # ... held once by name and by text
                bodies = getattr(self, "bodies", {})
                if sent["name"] not in self.held and sent["body"] not in bodies.values():
                    self.held = list(self.held) + [sent["name"]]
                bodies.setdefault(sent["name"], sent["body"])
                self.bodies = bodies
            if self.sends not in ("none", "flow_each", "flow_once"):
                self.cards.append((sent["name"], sent["body"]))
            return {}, ""
        return {"skills": [{"name": n, "held": True} for n in self.held]}, ""

    def review_items(self):
        return [{"kind": "skill_proposal", "id": "%s-%d" % (n, i), "proposal": {
            "name": n, "files": [{"path": "SKILL.md", "text": "---\nname: %s\n---\n%s" % (n, body)}]}}
            for i, (n, body) in enumerate(self.cards)]


class SkillCardsTest(unittest.TestCase):
    def test_one_card_each_is_true(self):
        s = FakeCards([("a", "one")], held=["c"])
        self.assertEqual(pc.one_card_per_skill(s)[0], pc.TRUE)
        self.assertEqual(len(s.sent), 3)

    def test_a_resend_that_makes_a_second_card_is_not_yet(self):
        status, summary, _ = pc.one_card_per_skill(FakeCards(sends="each"))
        self.assertEqual(status, pc.NOT_YET)
        self.assertIn("sent again", summary)

    def test_your_own_duplicates_are_named_as_yours(self):
        status, summary, _ = pc.one_card_per_skill(FakeCards([("a", "one"), ("a", "two")], held=["c", "c"]))
        self.assertEqual(status, pc.NOT_YET)
        self.assertIn("1 of your skills have more than one card", summary)
        self.assertIn("1 of your skills are listed twice", summary)

    def test_no_card_for_the_probe_is_unchecked_even_with_other_cards(self):
        s = FakeCards([("a", "one"), ("b", "same"), ("b2", "same")], sends="none")
        self.assertEqual(pc.one_card_per_skill(s)[0], pc.UNCHECKED)
        self.assertEqual(pc.skill_two_names(s)[0], pc.UNCHECKED)

    def test_a_plain_skill_that_flows_in_is_checked_by_what_is_held(self):
        self.assertEqual(pc.one_card_per_skill(FakeCards(sends="flow_once"))[0], pc.TRUE)
        self.assertEqual(pc.skill_two_names(FakeCards(sends="flow_once"))[0], pc.TRUE)
        self.assertEqual(pc.one_card_per_skill(FakeCards(sends="flow_each"))[0], pc.NOT_YET)
        status, summary, _ = pc.skill_two_names(FakeCards(sends="flow_each"))
        self.assertEqual(status, pc.NOT_YET)
        self.assertIn("held as two skills", summary)

    def test_same_text_under_two_names(self):
        self.assertEqual(pc.skill_two_names(FakeCards())[0], pc.NOT_YET)
        status, summary, _ = pc.skill_two_names(FakeCards([("b", "same"), ("b2", "same")]))
        self.assertEqual(status, pc.NOT_YET)
        self.assertEqual(pc.skill_two_names(FakeCards(sends="by_text"))[0], pc.TRUE)

    def test_frontmatter_with_windows_line_endings_is_stripped(self):
        self.assertEqual(pc.skill_body("---\r\nname: a\r\n---\r\nbody\r\n"), "body")


class Seen(object):
    def __init__(self, seen):
        self.web_seen = seen


class WebTest(unittest.TestCase):
    ok = {"screens": [{"name": "Rules", "backs": 1, "repeated": []}], "skills": {"held": 0, "walked": 0},
          "recent": {"found": True, "opened": 6, "shown": 3}}

    def test_one_back_one_label_all_recent_is_true(self):
        for j in (pc.web_back_once, pc.web_shown_once, pc.web_recent_all):
            self.assertEqual(j(Seen(self.ok))[0], pc.TRUE)

    def test_two_backs_a_twice_label_and_a_short_recent_are_not_yet(self):
        seen = {"screens": [{"name": "Skills", "backs": 2, "repeated": ["My additions\nhint"]}],
                "recent": {"found": True, "opened": 6, "shown": 2}}
        self.assertEqual(pc.web_back_once(Seen(seen))[0], pc.NOT_YET)
        status, summary, _ = pc.web_shown_once(Seen(seen))
        self.assertEqual(status, pc.NOT_YET)
        self.assertIn('"My additions"', summary)
        self.assertEqual(pc.web_recent_all(Seen(seen))[0], pc.NOT_YET)
        long = {"recent": {"found": True, "opened": 6, "shown": 3, "rows": 6}}
        self.assertEqual(pc.web_recent_all(Seen(long))[0], pc.NOT_YET)

    def test_a_walk_that_could_not_run_is_unchecked(self):
        for seen in ({"error": "Playwright is not installed here"}, {"screens": [{"name": "Rules", "error": "x"}]}):
            self.assertEqual(pc.web_back_once(Seen(seen))[0], pc.UNCHECKED)
            self.assertEqual(pc.web_shown_once(Seen(seen))[0], pc.UNCHECKED)
            self.assertEqual(pc.web_recent_all(Seen(seen))[0], pc.UNCHECKED)
        no_recent = {"screens": self.ok["screens"], "recent": {"found": False}}
        self.assertEqual(pc.web_recent_all(Seen(no_recent))[0], pc.UNCHECKED)

    def test_skills_held_but_none_walked_is_unchecked(self):
        seen = dict(self.ok, skills={"held": 3, "walked": 0, "failed": ["a"]})
        self.assertEqual(pc.web_back_once(Seen(seen))[0], pc.UNCHECKED)
        self.assertEqual(pc.web_recent_all(Seen(dict(self.ok, recent={"error": "x"})))[0], pc.UNCHECKED)

    def test_a_walk_with_screens_it_could_not_open_is_only_partly(self):
        seen = {"screens": self.ok["screens"] + [{"name": "Docs", "error": "timeout"}],
                "skills": {"held": 3, "walked": 3, "failed": []}}
        self.assertEqual(pc.web_back_once(Seen(seen))[0], pc.PARTLY)
        seen = {"screens": self.ok["screens"], "skills": {"held": 38, "walked": 1, "failed": []}}
        self.assertEqual(pc.web_shown_once(Seen(seen))[0], pc.PARTLY)
        seen = {"screens": self.ok["screens"], "skills": {"held": 1, "walked": 1, "failed": []}}
        self.assertEqual(pc.web_shown_once(Seen(seen))[0], pc.TRUE)

    def test_no_web_build_is_unchecked(self):
        s = Seen(None)
        del s.web_seen
        s.web_from = None
        self.assertEqual(pc.web_back_once(s)[0], pc.UNCHECKED)


class ScreenLinesTest(unittest.TestCase):
    def test_a_screen_still_checking_or_showing_an_error_is_not_taken_as_opened(self):
        # Both passed as "opened" on the night of 2026-12-28.
        script = os.path.join(os.path.dirname(os.path.abspath(__file__)), "product_check_web.cjs")
        lines = [
            ("Checking what this changes…", True, "waiting"), ("Loading skills…", False, "waiting"),
            ("Couldn’t open this skill.", True, "failed"), ("Couldn’t check what Yes changes.", True, "failed"),
            ("Could not load recent activity.", True, "failed"), ("Pages couldn't be loaded.", True, "failed"),
            ("Spaces could not be loaded", True, "failed"),
            # The person's own text can say the same.
            ("Couldn't open the garden gate.", False, None), ("Reading the notes…", False, None),
            ("Checks each change before it lands.", True, None),
        ]
        out = subprocess.run(["node", script, "--says", json.dumps([[t, own] for t, own, _ in lines])],
                             stdout=subprocess.PIPE, check=True)
        self.assertEqual(json.loads(out.stdout.decode()), [want for _, _, want in lines])


class Waiting(object):
    def __init__(self, items):
        self.items = items

    def review_items(self):
        return self.items


def proposal(name, agent, files=(("SKILL.md", "Say hi."),)):
    return {"kind": "skill_proposal", "proposal": {"name": name, "origin": {"kind": "agent", "agent": agent},
                                                   "files": [{"path": p, "text": t} for p, t in files]}}


class NeedYouTest(unittest.TestCase):
    def test_allowed_causes_only_is_partly(self):
        items = [proposal("a", "codex"), proposal("b", "claude", [("SKILL.md", "x"), ("run.sh", "echo")]),
                 {"kind": "tool_edit", "card": {"reason_code": "delete_skill", "reason": "Removed in Codex"}}]
        self.assertEqual(pc.need_you(Waiting(items))[0], pc.PARTLY)

    def test_a_scope_edit_or_a_second_skill_from_the_same_author_is_not_yet(self):
        edit = {"kind": "tool_edit", "card": {"reason_code": "scope_edit", "reason": "Kept for this tool."}}
        self.assertEqual(pc.need_you(Waiting([edit]))[0], pc.NOT_YET)
        edit["card"]["leaves_shared"] = [".claude/CLAUDE.md"]  # a shared line changed by hand asks on purpose
        self.assertEqual(pc.need_you(Waiting([edit]))[0], pc.PARTLY)
        status, summary, _ = pc.need_you(Waiting([proposal("a", "codex"), proposal("b", "codex")]))
        self.assertEqual(status, pc.NOT_YET)
        self.assertIn("1 of 2", summary)
        self.assertEqual(pc.need_you(Waiting([]))[0], pc.TRUE)

    def test_holds_name_their_cause(self):
        held = proposal("a", "codex")
        held["proposal"].update(hold="runs_command", changes={"x": 1})
        twin = proposal("b", "codex")
        twin["proposal"]["twin"] = {"name": "a"}
        self.assertEqual(pc.need_you(Waiting([held, twin]))[0], pc.PARTLY)
        undone = proposal("c", "claude")
        undone["proposal"]["hold"] = "undone_before"
        self.assertEqual(pc.need_you(Waiting([undone]))[0], pc.NOT_YET)


class JudgeTest(unittest.TestCase):
    def setup_out(self, tmp, codex_body):
        out = os.path.join(tmp, "out")
        os.makedirs(os.path.join(out, "fresh-screens"))
        open(os.path.join(out, "fresh-screens", "docs.png"), "wb").close()
        with open(os.path.join(out, "scorecard.md"), "w") as f:
            f.write("# page\n")
        bindir = os.path.join(tmp, "bin")
        os.makedirs(bindir)
        codex = os.path.join(bindir, "codex")
        with open(codex, "w") as f:
            f.write("#!/bin/sh\n" + codex_body)
        os.chmod(codex, 0o755)
        return out, bindir

    def judge(self, out, bindir):
        saved = os.environ.get("PATH")
        os.environ["PATH"] = bindir + os.pathsep + saved
        try:
            pc.main(["judge", "--out", out, "--model", "astra-test"])
        finally:
            os.environ["PATH"] = saved
        return open(os.path.join(out, "scorecard.md")).read()

    def test_notes_are_added_under_the_model_name(self):
        with tempfile.TemporaryDirectory() as tmp:
            # The prompt must come last, right after "--", or Codex reads it as one more image.
            body = ('ans=""; prev=""; for a in "$@"; do [ "$prev" = "--output-last-message" ] && ans="$a"; '
                    'last2="$prev"; prev="$a"; done\n'
                    '[ "$last2" = "--" ] || exit 3\n'
                    # The person's connected apps (Gmail and such) and saved rules stay out of reach.
                    'for o in "--disable apps" "--disable plugins" --ignore-rules; do\n'
                    'case " $* " in *" $o "*) ;; *) exit 5 ;; esac; done\n'
                    'case "$prev" in "You are judging"*) ;; *) exit 4 ;; esac\n'
                    'echo "1. docs.png: loud border" > "$ans"\n')
            md = self.judge(*self.setup_out(tmp, body))
            self.assertIn("## Look and wording (astra-test; notes, not pass or fail)", md)
            self.assertIn("1. docs.png: loud border", md)

    def test_a_judge_that_fails_says_not_judged(self):
        with tempfile.TemporaryDirectory() as tmp:
            out, bindir = self.setup_out(tmp, "exit 1\n")
            with open(os.path.join(out, "judge.md"), "w") as f:
                f.write("yesterday's notes")
            md = self.judge(out, bindir)
            self.assertIn("Not judged: Codex stopped without an answer (exit 1).", md)
            self.assertNotIn("yesterday's notes", md)


class CopySafetyTest(unittest.TestCase):
    """A copy of the real setup may hold links to real files: nothing may write there."""

    def make(self, tmp):
        real = os.path.join(tmp, "real")
        os.makedirs(os.path.join(real, "skills", "one"))
        with open(os.path.join(real, "CLAUDE.md"), "w") as f:
            f.write("- a real rule\n")
        with open(os.path.join(real, "skills", "one", "SKILL.md"), "w") as f:
            f.write("real skill\n")
        copy = os.path.join(tmp, "copy")
        home = os.path.join(copy, "ai-tools", "home")
        os.makedirs(os.path.join(home, ".claude"))
        os.symlink(os.path.join(real, "CLAUDE.md"), os.path.join(home, ".claude", "CLAUDE.md"))
        os.symlink(os.path.join(real, "skills"), os.path.join(home, ".claude", "skills"))
        os.symlink(os.path.join(tmp, "gone"), os.path.join(home, ".claude", "dead"))
        os.makedirs(os.path.join(copy, "data", "pages"))
        os.symlink(real, os.path.join(copy, "data", "pages", "linked"))
        with open(os.path.join(copy, "scratch.env"), "w") as f:
            f.write("export HOME=%s\n" % home)
        return real, copy, home

    def test_guard_refuses_a_write_through_a_link(self):
        with tempfile.TemporaryDirectory() as tmp:
            real, copy, home = self.make(tmp)
            s = pc.Setup(os.path.join(copy, "scratch.env"))
            with self.assertRaises(RuntimeError):
                s.guard(os.path.join(home, ".claude", "CLAUDE.md"))
            with self.assertRaises(RuntimeError):
                s.guard(os.path.join(home, ".claude", "skills", "new"))
            self.assertTrue(s.guard(os.path.join(home, ".claude", "AGENTS.md")))

    def test_settings_pointing_at_real_folders_are_dropped(self):
        with tempfile.TemporaryDirectory() as tmp:
            real, copy, home = self.make(tmp)
            saved = dict(os.environ)
            try:
                os.environ["XDG_CONFIG_HOME"] = real
                os.environ["COPILOT_HOME"] = real
                s = pc.Setup(os.path.join(copy, "scratch.env"))
            finally:
                os.environ.clear()
                os.environ.update(saved)
            self.assertNotIn("XDG_CONFIG_HOME", s.env)
            self.assertNotIn("COPILOT_HOME", s.env)
            self.assertEqual(s.env["HOME"], home)

    def test_run_tries_nothing_while_links_lead_out(self):
        with tempfile.TemporaryDirectory() as tmp:
            real, copy, home = self.make(tmp)
            out = os.path.join(tmp, "out")
            pc.main(["run", "--env", os.path.join(copy, "scratch.env"), "--setup", "your-setup", "--out", out])
            with open(os.path.join(out, "your-setup.json")) as f:
                got = json.load(f)["journeys"]
            self.assertEqual({j["status"] for j in got.values()}, {pc.UNCHECKED})
            with open(os.path.join(real, "CLAUDE.md")) as f:
                self.assertEqual(f.read(), "- a real rule\n")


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

    def test_something_newly_broken_alarms_and_a_known_gap_does_not(self):
        since = alarm.iso(self.NOW - 30 * 3600)

        def found(desc):
            return alarm.newly_broken([dict(self.status(5, desc), context=alarm.FOUND)], since)
        self.assertEqual(found("worse: keys; broken: keys, spreads"), "worse: keys; broken: keys, spreads")
        self.assertIsNone(found("broken: spreads"))
        self.assertIsNone(alarm.newly_broken([self.status(5)], since))
        nights = [dict(self.status(h, d), context=alarm.FOUND) for h, d in ((29, "worse: keys"), (5, "nothing broken"))]
        self.assertEqual(alarm.newly_broken(nights, since), "worse: keys")  # an alarm that started late skips no night
        self.assertIsNone(alarm.newly_broken(nights, alarm.iso(self.NOW - 28 * 3600)))  # nor says one twice

    def test_run_that_checked_nothing_alarms(self):
        ok, msg = alarm.decide([self.status(5, "0 true, 0 partly, 0 not yet, 11 unchecked; nothing was checked")],
                               self.NOW)
        self.assertFalse(ok)


if __name__ == "__main__":
    unittest.main()
