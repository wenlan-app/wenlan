#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Try Qi-Xuan's product intent the way a person would, and say how true it is.

    python3 scripts/product_check.py run --env <copy>/scratch.env --setup NAME --out DIR
    python3 scripts/product_check.py page --out DIR [--catches FILE]

`run` drives the `wenlan` CLI and `wenlan-mcp` (as Claude Code and Codex)
against one scratch setup (a fresh one, or a copy of the real one made by
scripts/real-data-copy.sh) and writes DIR/<NAME>.json: one row per intent line.
It changes that setup (probe skills, rule lines and memories), so never point it
at real data. With --member-env (fresh runs only) it also starts a loopback
scratch team on the setup and joins that second scratch setup to it. Questions
for the person that an AI tool receives are recorded, never answered. `page` merges every DIR/*.json into DIR/scorecard.md and
DIR/scorecard.json.

A row is `true`, `partly`, `not yet`, or `unchecked`. Unchecked is never a
pass: it names what could not be tried and why. Pass or fail comes only from
files, the CLI's JSON and its exit codes; nothing here asks a model.

What the product promises lives in one place, "Wenlan on one page" in
docs/ux/spec.md. PROMISES and STORIES repeat its ids, because the nightly runs
from a copy of the scripts alone; product_check.test.py fails when they differ.
Each line below names the promise it proves.

Runs under the macOS system Python 3.9: standard library only.
"""

import argparse
import datetime
import glob
import hashlib
import http.server
import json
import os
import re
import shlex
import subprocess
import sys
import threading
import time
import urllib.request

TRUE, PARTLY, NOT_YET, UNCHECKED = "true", "partly", "not yet", "unchecked"
ORDER = [NOT_YET, PARTLY, UNCHECKED, TRUE]

PROMISES = [
    {"promise": "tell-one", "text": "Tell one agent, and the others know it."},
    {"promise": "remembers", "text": "It remembers your decisions."},
    {"promise": "pages-current", "text": "Pages stay current with their sources."},
    {"promise": "weak-marked", "text": "Weak sources are marked."},
    {"promise": "set-once", "text": "Set a rule or skill once, and your other connected tools have it."},
    {"promise": "go-back", "text": "You decide what AI may change, and you can go back."},
    {"promise": "your-library",
     "text": "Your library lives on your computer, and goes only where you choose to share it."},
    {"promise": "team-brain", "text": "Your team shares one brain, and what's private stays private."},
    {"promise": "by-itself", "text": "It works by itself, and rarely asks you."},
]

# The page's user stories, and the lines below that try each one.
STORIES = [
    {"story": "first-day", "text": "A new user goes back to chatting, and both tools know what they knew.",
     "lines": ["first-day", "every-tool"]},
    {"story": "two-tools", "text": "A decision told to one tool is used by the other.",
     "lines": ["memory-private", "real-answers", "other-computer"]},
    {"story": "laptop-closed", "text": "A closed laptop does not keep the library from your other devices and tools.",
     "lines": ["asleep"]},
    {"story": "only-decided", "text": "An idea that was dropped is never treated as decided.",
     "lines": ["idea-stays"]},
    {"story": "changed-decision", "text": "A decision changes, and the pages catch up.",
     "lines": ["page-catches-up", "weak-source"]},
    {"story": "rule-once", "text": "A rule told to one tool is followed by the others.",
     "lines": ["every-tool", "spreads", "asks-rarely"]},
    {"story": "undo", "text": "A bad change is seen, undone and kept from happening again.",
     "lines": ["layer-who", "page-back"]},
    {"story": "team", "text": "A teammate's AI tool finds what was shared, and nothing private.",
     "lines": ["team-reach", "team-page", "memory-private"]},
]

# Intent lines, in the page's order. `promise` is the one it proves. `checks` are the journeys below that try
# the line; a line with none is reported unchecked with `why`.
LINES = [
    {"id": "every-tool", "promise": "set-once",
     "text": "Every rule and skill works in every tool, and nobody presses anything.",
     "checks": ["every_tool"]},
    {"id": "spreads", "promise": "set-once",
     "text": "Add or change one in any tool and it shows up everywhere; a shared rule line changed by hand asks once.",
     "checks": ["add_rule", "add_skill", "edit_rule"]},
    {"id": "newest-wins", "promise": "set-once",
     "text": "If two copies differ, the newest wins, and you are told once with Undo.",
     "checks": ["differ_skill"]},
    {"id": "asks-rarely", "promise": "by-itself",
     "text": "Wenlan asks only when it truly can't decide (almost never).",
     "checks": ["asks", "need_you", "one_card_per_skill", "skill_two_names"]},
    {"id": "layer-who", "promise": "go-back",
     "text": "Each item shows its layer and who set it.",
     "checks": ["who_set_it"]},
    {"id": "your-words", "promise": "go-back",
     "text": "Rules come only from your own words; what Wenlan notices becomes memories, not rules.",
     "checks": ["rules_from_you"]},
    {"id": "project", "promise": "set-once",
     "text": "A project's own AGENTS.md applies to that place, for personal and team use.",
     "checks": ["project"]},
    {"id": "team-reach", "promise": "team-brain",
     "text": "Team rules and skills reach every teammate's tools by themselves; a member's own line wins.",
     "checks": ["team_reach"]},
    {"id": "team-lock", "promise": "team-brain",
     "text": "Only admins lock, and only for safety or permissions; members offer, the owner accepts.",
     "checks": ["team_lock"]},
    {"id": "keys", "promise": "your-library",
     "text": "MCP keys stay in one place; tools point to them by name; keys are never copied.",
     "checks": ["keys"]},
    {"id": "memory-private", "promise": "tell-one",
     "text": "What one tool learns every tool can use, privately; never shared with a team unless you say so.",
     "checks": ["memory_private"]},
    {"id": "confirm-in-tool", "promise": "by-itself",
     "text": "Person-only confirms appear inside the AI tool; nothing needs the app or the terminal.",
     "checks": ["confirm_in_tool"]},
    {"id": "first-day", "promise": "tell-one",
     "text": "On a new install, Codex knows what Claude Code already remembered, with nothing switched on.",
     "checks": ["first_day"]},
    {"id": "real-answers", "promise": "remembers",
     "text": "Real questions in plain words bring back the right saved item.",
     "checks": ["real_answers"]},
    {"id": "idea-stays", "promise": "remembers",
     "text": "A dropped idea is not given back as decided, and a memory saved wrong can be taken back.",
     "checks": [], "why": "No check yet."},
    {"id": "other-computer", "promise": "tell-one",
     "text": "With library sync on, a decision reaches your other computer.",
     "checks": [], "why": "No check yet."},
    {"id": "asleep", "promise": "tell-one",
     "text": "While one computer sleeps, your other devices and web AI tools find and change what it saved.",
     "checks": [], "why": "Planned, not built (UX-ANYWHERE-1)."},
    {"id": "page-catches-up", "promise": "pages-current",
     "text": "When a decision changes, a page that cites it is updated or flagged.",
     "checks": ["page_catches_up"]},
    {"id": "background-page", "promise": "by-itself",
     "text": "Related notes become a page in the background, with nobody asking.",
     "checks": ["background_page"]},
    {"id": "weak-source", "promise": "weak-marked",
     "text": "A sentence its source does not support is marked.",
     "checks": ["weak_source"]},
    {"id": "page-back", "promise": "go-back",
     "text": "An earlier version of a page comes back, and a locked page waits for your OK.",
     "checks": ["page_back"]},
    {"id": "team-page", "promise": "team-brain",
     "text": "A teammate's AI tool finds a page you shared.",
     "checks": [], "why": "No check yet."},
    {"id": "opens-again", "promise": "your-library",
     "text": "Your library opens again after a restart, also when the search model could not load.",
     "checks": ["opens_again"]},
    {"id": "ways-out", "promise": "your-library",
     "text": "Nothing leaves the computer except in the ways the privacy page lists.",
     "checks": [], "why": "No check yet."},
]

PROBE = "pc-probe"

# Settings that send AI tools' folders somewhere other than HOME. Left set, a
# scratch run would read and write the real folders they name.
OUTSIDE_HOME_VARS = ("XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_STATE_HOME", "XDG_CACHE_HOME",
                     "COPILOT_HOME", "CLAUDE_CONFIG_DIR", "CODEX_HOME", "GEMINI_HOME", "CURSOR_HOME")


class Setup(object):
    """One scratch setup: the env from its scratch.env, and the CLI."""

    def __init__(self, env_file):
        self.env = dict(os.environ)
        for k in list(self.env):
            if k.startswith(("WENLAN_", "GIT_")) or k in OUTSIDE_HOME_VARS:
                del self.env[k]
        with open(env_file) as f:
            for line in f:
                line = line.strip()
                if line.startswith("export ") and "=" in line:
                    k, v = line[len("export "):].split("=", 1)
                    self.env[k] = shlex.split(v)[0] if v else ""
                elif line.startswith("unset "):
                    self.env.pop(line.split()[1], None)
        self.home = self.env["HOME"]
        # The copy's own folder: everything the journeys write must stay inside it.
        self.root = os.path.realpath(os.path.dirname(os.path.abspath(env_file)))
        bindir = self.env.get("WENLAN_BIN", "")
        self.cli = os.path.join(bindir, "wenlan") if bindir else "wenlan"
        if not (self.home and os.path.isdir(self.home)):
            raise SystemExit("no HOME in %s" % env_file)
        real = os.path.realpath(os.path.expanduser("~"))
        if os.path.realpath(self.home) == real:
            raise SystemExit("refusing: %s is the real home folder" % self.home)

    def guard(self, path):
        """Refuses a write whose real place, links followed, is outside the copy."""
        real = os.path.realpath(path)
        if not (real == self.root or real.startswith(self.root + os.sep)):
            raise RuntimeError("refused to write %s: it leads outside the copy, to %s"
                               % (os.path.relpath(path, self.home), real))
        return path

    def cli_json(self, *args, **kw):
        for wait in (60, 0):
            out = subprocess.run([self.cli] + list(args) + ["--format", "json"], env=self.env,
                                 cwd=kw.get("cwd", self.home), stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                 universal_newlines=True, timeout=300)
            # A loaded computer answers so; do once what a person is told to do.
            if out.returncode == 0 or not wait or "Try again in a minute; nothing changed" not in out.stderr:
                break
            time.sleep(wait)
        if out.returncode != 0:
            raise RuntimeError("wenlan %s failed: %s" % (" ".join(args), out.stderr.strip()[-300:]))
        return json.loads(out.stdout or "null"), out.stderr

    def cli_text(self, *args, **kw):
        out = subprocess.run([self.cli] + list(args), env=self.env, cwd=kw.get("cwd", self.home),
                             stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                             universal_newlines=True, timeout=120)
        return out.stdout

    def search_by_meaning(self):
        """False when the search model did not load: search is by exact words then."""
        with urllib.request.urlopen(self.env["WENLAN_HOST"] + "/api/status", timeout=30) as got:
            return json.load(got)["embedding_model"]["state"] == "ready"

    def holds(self, item):
        """Whether this library has the memory or page with that id."""
        show = ["pages", "read"] if item.startswith("page_") else ["memories", "show"]
        try:
            self.cli_json(*(show + [item]))
        except RuntimeError as e:
            if "with that id" in str(e):
                return False
            raise RuntimeError("an expected answer could not be looked up")
        return True

    def status(self, sync=False):
        args = ["rules", "status"] + (["--sync"] if sync else [])
        data, err = self.cli_json(*args)
        return data, err

    def managed(self, status):
        return [t for t in status.get("tools", []) if t.get("state") != "not_managed"]

    def review_items(self):
        data, _ = self.cli_json("rules", "review")
        return data.get("items", []) if isinstance(data, dict) else []


# ---------------------------------------------------------------- journeys
# Each takes a Setup and returns (status, summary, proof lines). The summary
# is one plain sentence for Qi-Xuan; proof is what was run and seen.

def tool_names(tools):
    return ", ".join(t["name"] for t in tools)


# rules status names the agent. skills list uses PersonalTarget.id instead
# (rulesync_personal.rs). Kimi receives the plugin bundle only.
PERSONAL_TARGETS = {
    "claude-code": "claudecode", "codex": "codexcli", "gemini-cli": "geminicli",
    "antigravity": "antigravity-ide", "copilot-cli": "copilotcli", "cursor": "cursor",
    "opencode": "opencode", "muse-code": "musecode",
}


def skill_delivery(s, tools):
    """Compare held names only at their intended destinations. A failed read is unchecked by run()."""
    scan, _ = s.cli_json("skills", "scan")
    data, _ = s.cli_json("skills", "list")
    if not isinstance((scan or {}).get("skills"), list) or not isinstance((data or {}).get("skills"), list):
        return None
    targets = data.get("tools")
    expected = {PERSONAL_TARGETS.get(t["id"]) for t in tools}
    if (not isinstance(targets, list) or len(set(targets)) != len(targets) or None in expected
            or len(expected) != len(tools) or set(targets) - {"kimi_code", "kimi_desktop"} != expected):
        return None
    checked = {}
    for skill in data["skills"]:
        if not isinstance(skill.get("held"), bool):
            return None
        if not skill["held"] or skill.get("store") == "builtin":
            continue
        scope = skill["heldScope"]
        if scope["kind"] == "space" or skill.get("withheld"):
            continue
        if scope["kind"] == "every":
            chosen = expected
        elif scope["kind"] == "tools" and isinstance(scope.get("tools"), list):
            chosen = expected.intersection(scope["tools"])
            if not chosen:
                continue
        else:
            return None
        name = skill["name"]
        actual, left_out = skill.get("delivered"), skill.get("leftOut", [])
        if (not name or name in checked
                or not isinstance(actual, list) or not isinstance(left_out, list)
                or not set(actual + left_out) <= set(targets) or set(actual).intersection(left_out)):
            return None
        # Only unexcused gaps fail. The add-skill probe also checks that
        # it reached every original target, even if its scope was narrowed.
        checked[name] = (chosen.difference(actual, left_out), expected.difference(actual))
    # One over the size limit stays in its tool by design, and its tile says so.
    return {row["name"] for row in scan["skills"] if not row.get("tooLarge")}, checked


def every_tool(s):
    st, _ = s.status()
    tools = s.managed(st)
    if len(tools) < 2:
        return UNCHECKED, "Fewer than two AI tools are set up here, so sharing can't be seen.", []
    proof = ["%s: %d rules, %d skills" % (t["name"], t["counts"]["rules"], t["counts"]["skills"])
             for t in tools]
    evidence = skill_delivery(s, tools)
    if evidence is None:
        return UNCHECKED, "The skill list and tool status could not be compared.", proof
    alone, checked = evidence
    missing = sum(len(gap) for gap, _ in checked.values())
    proof.append("%d skills checked by name, %d missing deliveries, %d local skills outside Wenlan."
                 % (len(checked), missing, len(alone)))
    if alone or missing:
        return NOT_YET, "Some skills are outside Wenlan or missing from their intended tools.", proof
    if not checked:
        return UNCHECKED, "No skills have a delivery to check.", proof
    # Counts can differ when the person keeps a rule or skill in one tool.
    if any(t["state"] != "up_to_date" for t in tools):
        return PARTLY, "The checked skills reached their tools. Tool setup still needs review.", proof
    return TRUE, "Tool status is current and the checked skills reached their intended tools.", proof


def first_tool_with(tools, key):
    for t in tools:
        if t["id"] == key:
            return t
    return None


CLAUDE_RULES = ".claude/CLAUDE.md"
CLAUDE_SKILLS = ".claude/skills"


# Where each tool reads its everywhere rules, by the id `rules status` gives it.
RULE_FILES = {
    "claude-code": ".claude/CLAUDE.md", "codex": ".codex/AGENTS.md", "gemini-cli": ".gemini/GEMINI.md",
    "cursor": ".cursor/rules/wenlan.mdc", "opencode": ".config/opencode/AGENTS.md",
    "copilot-cli": ".copilot/copilot-instructions.md", "antigravity": ".gemini/config/GEMINI.md",
    "muse-code": ".config/muse/AGENTS.md",
}


def spreads(s, stale, seconds=270):
    """Waits (Wenlan looks every two minutes, and may need a second look) for a change to spread with nobody asking; `stale` lists where it has not
    arrived. Only then asks for a sync, to tell "slow or stuck" from "never":
    (still missing, whether the sync was needed)."""
    if wait_until(lambda: not stale(), seconds):
        return [], False
    s.status(sync=True)
    return stale(), True


def add_rule(s):
    st, _ = s.status()
    tools = s.managed(st)
    if not first_tool_with(tools, "claude-code") or len(tools) < 2:
        return UNCHECKED, "Needs Claude Code and one more tool set up.", []
    path = os.path.join(s.home, CLAUDE_RULES)
    line = "- %s rule %d: say which file a fact came from." % (PROBE, int(time.time()))
    others = [t for t in tools if t["id"] in RULE_FILES and t["id"] != "claude-code"]
    unread = [t for t in tools if t["id"] not in RULE_FILES]
    if not others:
        return UNCHECKED, "No other tool here keeps its rules in a file this check can read.", []

    def stale():
        out = []
        for t in others:
            p = os.path.join(s.home, RULE_FILES[t["id"]])
            if not os.path.isfile(p) or line[2:] not in open(p).read():
                out.append(t)
        return out
    asks_before = len(s.review_items())
    with open(s.guard(path), "a") as f:
        f.write("\n" + line + "\n")
    missed, pushed = spreads(s, stale)
    asks = len(s.review_items()) - asks_before
    proof = ["added to Claude Code's rules: `%s`" % line,
             "looked for that line in the rules file of: " + tool_names(others)]
    if unread:
        proof.append("not looked at, its rules are not in a file: " + tool_names(unread))
    s.probe_rule = line
    if missed:
        return NOT_YET, "A rule line added in Claude Code did not reach %s." % tool_names(missed), proof
    if pushed:
        return PARTLY, "A rule line added in Claude Code reached the other tools only after a sync was asked for.", proof
    if asks > 0:
        return PARTLY, "A rule line added in Claude Code spread, but Wenlan also asked a question.", proof
    return TRUE, ("A rule line added in Claude Code reached %s, with nothing pressed." % tool_names(others)), proof


def add_skill(s):
    st, _ = s.status()
    tools = s.managed(st)
    if not first_tool_with(tools, "claude-code") or len(tools) < 2:
        return UNCHECKED, "Needs Claude Code and one more tool set up.", []
    name = "%s-%d" % (PROBE, int(time.time()))
    folder = os.path.join(s.home, CLAUDE_SKILLS, name)
    s.guard(os.path.dirname(folder))
    os.makedirs(folder)
    with open(s.guard(os.path.join(folder, "SKILL.md")), "w") as f:
        f.write("---\nname: %s\ndescription: Probe skill. Use only when asked for %s.\n---\n"
                "Say that the probe skill ran.\n" % (name, name))

    def stale():
        evidence = skill_delivery(s, s.managed(s.status()[0]))
        return [] if evidence and name in evidence[1] and not evidence[1][name][0] else [name]
    _, pushed = spreads(s, stale)
    current = s.managed(s.status()[0])
    proof = ["added skill `%s` to Claude Code's skills folder" % name,
             "after: " + ", ".join("%s %d skills" % (t["name"], t["counts"]["skills"]) for t in current)]
    s.probe_skill = name
    if {t["id"] for t in current} != {t["id"] for t in tools}:
        return UNCHECKED, "The list of tools changed during the check.", proof
    evidence = skill_delivery(s, current)
    if evidence is None:
        return UNCHECKED, "The added skill's delivery could not be checked.", proof
    alone, checked = evidence
    if name in alone:
        return NOT_YET, "Wenlan does not hold the added skill.", proof
    if name not in checked:
        return UNCHECKED, "Wenlan did not list delivery details for the added skill.", proof
    if checked[name][0]:
        return NOT_YET, "The added skill did not reach every intended tool.", proof
    if checked[name][1]:
        return PARTLY, "The added skill was left out of some tools.", proof
    if pushed:
        return PARTLY, "The added skill reached every tool only after a sync was asked for.", proof
    return TRUE, "The added skill reached every tool.", proof


def rule_files(s):
    out = []
    for rel in RULE_FILES.values():
        p = os.path.join(s.home, rel)
        if os.path.isfile(p):
            out.append(p)
    return out


def edit_rule(s):
    """A shared line changed by hand in one tool's file asks one question (UX-SKILL-10): which
    tools the new wording is for is the person's call. Until then the others keep the old one."""
    line = getattr(s, "probe_rule", None)
    if not line:
        return UNCHECKED, "Skipped: the add-a-rule step did not run first.", []
    holders = [p for p in rule_files(s) if line in open(p).read()]
    if len(holders) < 2:
        return UNCHECKED, "Skipped: the probe rule line is not in two tools, so an edit can't spread.", []
    path = os.path.join(s.home, CLAUDE_RULES)
    new = line.replace("say which file", "always say which file")
    text = open(path).read()
    asks_before = {i.get("id") for i in s.review_items()}
    with open(s.guard(path), "w") as f:
        f.write(text.replace(line, new))
    others = [p for p in holders if not p.endswith(CLAUDE_RULES)]

    def asked():
        return [i for i in s.review_items() if i.get("id") not in asks_before]
    wait_until(lambda: asked() or all(line not in open(p).read() for p in others), 270)
    asks = asked()
    s.edit_asks = {i.get("id") for i in asks}
    proof = ["edited the shared probe line in Claude Code"]
    for i in asks:
        card = i.get("card") or {}
        proof.append("new question: %s (%s)" % (card.get("reason", i.get("kind")), card.get("reason_code", "")))
    if not asks:
        changed = [os.path.relpath(p, s.home) for p in others if line not in open(p).read()]
        return NOT_YET, ("Changing a shared rule line in Claude Code asked nothing; %s."
                         % ("it was sent to %s" % ", ".join(changed) if changed else "the other tools have the old one")), proof
    card = asks[0].get("card") or {}
    if len(asks) > 1 or new not in card.get("diff", "") or "all_tools" not in asks[0].get("answers", ()):
        return NOT_YET, "Changing one shared rule line made %d question(s), not one that shows the new line and offers every tool." % len(asks), proof
    lost = [os.path.relpath(p, s.home) for p in others if line not in open(p).read()]
    if lost or new not in open(path).read():
        return NOT_YET, "While Wenlan asks about a changed rule line, %s changed." % (", ".join(lost) or CLAUDE_RULES), proof
    return TRUE, "Changing a shared rule line in one tool asked once whether every tool should have it.", proof


def skill_copies(s):
    """Skills by name -> list of SKILL.md paths, across the tools' skill folders."""
    found = {}
    for pattern in (".claude/skills/*/SKILL.md", ".agents/skills/*/SKILL.md", ".codex/skills/*/SKILL.md",
                    ".gemini/skills/*/SKILL.md", ".cursor/skills/*/SKILL.md", ".copilot/skills/*/SKILL.md",
                    ".config/opencode/skill/*/SKILL.md", ".muse/skills/*/SKILL.md"):
        for p in glob.glob(os.path.join(s.home, pattern)):
            if os.path.islink(os.path.dirname(p)):
                continue
            found.setdefault(os.path.basename(os.path.dirname(p)), []).append(p)
    return found


def skill_homes(s, name):
    """(tool, SKILL.md path) for each tool folder holding the skill."""
    out = []
    for p in skill_copies(s).get(name, []):
        rel = os.path.relpath(p, s.home)
        top = rel.split(os.sep)[0]
        out.append(({".claude": "claude", ".agents": "codex", ".codex": "codex"}.get(top, top.lstrip(".")), p))
    return out


def differ_skill(s):
    # One over the size limit stays in its own tool by design, so it can't show this.
    # `scan` looks at one tool's copy of each name, `list` at every copy.
    large = {row.get("name") for look in ("scan", "list")
             for row in (s.cli_json("skills", look)[0] or {}).get("skills") or [] if row.get("tooLarge")}
    copies = {n: ps for n, ps in skill_copies(s).items() if len(ps) >= 2 and n not in large}
    same = {}
    for n, ps in sorted(copies.items()):
        texts = {open(p).read() for p in ps}
        if len(texts) == 1:
            same[n] = ps
    if not same:
        return UNCHECKED, "No skill is held the same way by two tools here, so a newer copy can't be tried.", []
    name = sorted(same)[0]
    target = sorted(same[name])[0]
    asks_before = {i.get("id") for i in s.review_items()}
    with open(s.guard(target), "a") as f:
        f.write("\nOne more line added by the product check.\n")
    others = [p for p in same[name] if p != target]
    stale, pushed = spreads(s, lambda: [os.path.relpath(p, s.home) for p in others
                                        if "added by the product check" not in open(p).read()])
    new_asks = [i for i in s.review_items() if i.get("id") not in asks_before]
    proof = ["skill `%s` held by: %s" % (name, ", ".join(os.path.relpath(p, s.home) for p in same[name])),
             "edited the copy in %s" % os.path.relpath(target, s.home)]
    for i in new_asks:
        card = i.get("card") or {}
        proof.append("new question: %s (%s)" % (card.get("reason", i.get("kind")), card.get("reason_code", "")))
    if stale and new_asks:
        return NOT_YET, "A newer copy of a skill did not replace the others; Wenlan asked instead.", proof
    if stale:
        return NOT_YET, "A newer copy of a skill did not reach %s." % ", ".join(stale), proof
    if pushed:
        return PARTLY, "A newer copy of a skill reached the other tools only after a sync was asked for.", proof
    if new_asks:
        return PARTLY, "The newer copy spread, but Wenlan also asked a question.", proof
    return TRUE, "The newest copy of a skill replaced the others, with nothing pressed.", proof


def asks(s):
    # A shared line changed by hand asks on purpose (edit_rule).
    items = [i for i in s.review_items() if i.get("id") not in getattr(s, "edit_asks", ())]
    kinds = {}
    for i in items:
        card = i.get("card") or {}
        k = card.get("reason_code") or card.get("kind") or i.get("kind") or "other"
        kinds[k] = kinds.get(k, 0) + 1
    proof = ["`wenlan rules review`: %d waiting" % len(items)]
    proof += ["  %s: %d" % (k, n) for k, n in sorted(kinds.items())]
    if not items:
        return TRUE, "Nothing waits for you.", proof
    return PARTLY, "%d question(s) wait for you after the journeys ran." % len(items), proof


def read_shared_rules(s):
    """read_personal_rules' answer. When Wenlan changed rules by itself, a prose
    list of those changes follows the JSON, and the CLI wraps both in "text"."""
    data, _ = s.cli_json("tool", "call", "read_personal_rules", "layer=shared")
    if isinstance(data, dict) and set(data) == {"text"} and isinstance(data["text"], str):
        try:
            return json.JSONDecoder().raw_decode(data["text"])[0]
        except ValueError:
            return None
    return data


def shared_rule_lines(data):
    """(physical lines, indexes of lines that carry a rule) of read_personal_rules' text."""
    # Origins follow physical lines, including blank lines and headings. Follow
    # rule_line_layers::rule_line for which of those actually carry a rule.
    text = data["text"]
    lines = text.split("\n") if text else []
    if text.endswith("\n"):
        lines.pop()
    return lines, [i for i, line in enumerate(lines) if line.strip() and not re.match(r"^#+(?:\s|$)", line.strip())]


def from_person(origin):
    """The person's own mark on a rule line: they wrote it, there or on a page
    that also holds it, or said yes to it. A page's own confirmer does not
    count: Wenlan writes "person" there when it links a line by itself."""
    return origin.get("confirmer") == "person" or any(
        mark.get("author") == "person" for mark in [origin] + (origin.get("pages") or []))


def rules_from_you(s):
    """Rules come only from the person's words, never from Wenlan's own pages. A line an
    AI tool proposed goes on with Undo and names the tool, but whether it is their
    words can't be seen here, so this never says more than partly."""
    data = read_shared_rules(s)
    if not isinstance((data or {}).get("text"), str):
        return UNCHECKED, "Rule information is unavailable.", []
    lines, rules = shared_rule_lines(data)
    origins = data.get("origins") or []
    if not isinstance(origins, list) or len(origins) != len(lines):
        return UNCHECKED, "Wenlan gave no origin for each rule line.", []
    if not rules:
        return UNCHECKED, "There are no shared rule lines here to check.", []
    unmarked = [i for i in rules if not from_person(origins[i] or {})]
    from_pages = [i for i in unmarked if (origins[i] or {}).get("proposer") == "Wenlan pages"]
    s.score = -len(from_pages)
    if from_pages:
        return NOT_YET, "%d of %d shared rule lines were made from Wenlan's own pages, not from your words." % (
            len(from_pages), len(rules)), ["  " + lines[i].strip()[:80] for i in from_pages[:5]]
    if unmarked:
        proof = ["  %s (proposed by %s)" % (lines[i].strip()[:80], (origins[i] or {}).get("proposer") or "unknown")
                 for i in unmarked[:5]]
        return PARTLY, "None came from Wenlan's own pages; for %d of %d shared rule lines, who said them can't be seen." % (
            len(unmarked), len(rules)), proof
    return PARTLY, "You wrote or confirmed every shared rule line; rules read only when needed were not checked.", []


def who_set_it(s):
    data = read_shared_rules(s)
    held, _ = s.cli_json("skills", "list")
    if not isinstance((data or {}).get("text"), str) or not isinstance((held or {}).get("skills"), list):
        return UNCHECKED, "Rule or skill information is unavailable.", []
    lines, rules = shared_rule_lines(data)
    origins = data.get("origins") or []

    def named(value):
        return isinstance(value, str) and bool(value.strip())

    def rule_known(i):
        if not isinstance(origins, list) or len(origins) != len(lines):
            return False
        origin = origins[i] or {}
        return (origin.get("layer") == {"kind": "shared"} and
                (named(origin.get("author")) or named(origin.get("proposer"))))

    def skill_known(skill):
        who = skill.get("setBy") or {}
        kind = who.get("kind")
        return (kind in ("saved", "wenlan") or
                (kind == "person_in_tool" and named(who.get("tool"))) or
                (kind == "installed" and named(who.get("source"))))

    if any(not isinstance(row.get("held"), bool) for row in held["skills"]):
        return UNCHECKED, "Wenlan could not identify which skills it holds.", []
    skills = [row for row in held["skills"] if row["held"]]
    unknown = sum(not rule_known(i) for i in rules)
    no_who = sum(not skill_known(row) for row in skills)
    s.score = -(unknown + no_who)
    proof = ["%d shared rule lines, %d with unknown origin." % (len(rules), unknown),
             "%d held skills, %d with unknown origin." % (len(skills), no_who)]
    gaps = []
    if unknown:
        gaps.append("%d of %d shared rule lines" % (unknown, len(rules)))
    if no_who:
        gaps.append("%d of %d skills" % (no_who, len(skills)))
    if gaps:
        return NOT_YET, "Wenlan has no confirmed origin for %s." % " and ".join(gaps), proof
    if not rules and not skills:
        return UNCHECKED, "There are no shared rule lines or skills here to check.", proof
    if not rules or not skills:
        return PARTLY, "Only rules or only skills were available to check.", proof
    return TRUE, "Every shared rule line and skill says who set it.", proof


SECRET_NAME = re.compile(r"(key|token|secret|password|auth)", re.I)
REFERENCE = re.compile(r"^\$\{?[A-Za-z_][A-Za-z0-9_]*\}?$|^\{env:|^env:")


def mcp_values(path):
    """(server, field) -> value for fields that look like secrets, from JSON configs."""
    try:
        data = json.load(open(path))
    except (ValueError, OSError):
        return {}
    servers = {}
    for key in ("mcpServers", "servers", "mcp"):
        if isinstance(data.get(key), dict):
            servers.update(data[key])
    out = {}
    for name, cfg in servers.items():
        if not isinstance(cfg, dict):
            continue
        for block in ("env", "headers", "environment"):
            for field, value in (cfg.get(block) or {}).items():
                if isinstance(value, str) and SECRET_NAME.search(field) and value and not REFERENCE.match(value):
                    out[(name, field)] = value
    return out


def keys(s):
    proof = []
    status = TRUE
    summary = []
    help_text = s.cli_text("rules", "share", "--help")
    if "--include-keys" in help_text:
        status = NOT_YET
        summary.append("Sharing can still copy a server's key into other tools (`wenlan rules share --include-keys`)")
        proof.append("`wenlan rules share --help` offers --include-keys")
    seen = {}
    for rel in (".claude.json", ".cursor/mcp.json", ".gemini/settings.json", ".copilot/mcp-config.json",
                ".config/opencode/opencode.json"):
        p = os.path.join(s.home, rel)
        if os.path.isfile(p):
            for (server, field), value in mcp_values(p).items():
                seen.setdefault(value, set()).add((rel, server, field))
    copied = [v for v in seen.values() if len({r for r, _, _ in v}) >= 2]
    # Each extra copy counts, so a key that spreads further is worse again.
    s.score = -sum(len({r for r, _, _ in v}) - 1 for v in copied) - ("--include-keys" in help_text)
    proof.append("MCP configs checked for the same literal key in two tools: %d found" % len(copied))
    for c in copied[:5]:
        proof.append("  same key in: " + ", ".join("%s (%s)" % (r, srv) for r, srv, _ in sorted(c)))
    if copied:
        status = NOT_YET
        summary.append("%d key(s) sit as copies in more than one tool's settings" % len(copied))
    if status == TRUE:
        return TRUE, "No key is copied between tools, and sharing can't copy one.", proof
    return status, "; ".join(summary) + ".", proof


def skill_body(text):
    """A SKILL.md without its frontmatter, so a copy under another name compares equal."""
    text = (text or "").replace("\r\n", "\n")
    m = re.match(r"^---\n.*?\n---\n?", text, re.S)
    return (text[m.end():] if m else text).strip()


def send_skill(s, name, body):
    """Sends a skill the way an AI tool does (`save_skill`)."""
    s.cli_json("tool", "call", "save_skill", "--json", json.dumps({
        "name": name, "description": "Probe skill. Use only when asked for %s." % name,
        "body": body, "scope": {"kind": "shared"}}))


def skill_cards(s):
    """Waiting skill cards: name -> card ids, and SKILL.md text (no frontmatter) -> names."""
    cards, bodies = {}, {}
    for i in s.review_items():
        p = i.get("proposal") or i.get("update") or {}
        if i.get("kind") not in ("skill_proposal", "skill_update") or not p.get("name"):
            continue
        cards.setdefault(p["name"], []).append(i.get("id"))
        md = [f.get("text", "") for f in p.get("files") or [] if f.get("path") == "SKILL.md"]
        if md and skill_body(md[0]):
            bodies.setdefault(skill_body(md[0]), set()).add(p["name"])
    return cards, bodies


def one_card_per_skill(s):
    """An AI tool sending the same skill again, or a newer version of it, leaves
    one card; no skill is listed twice."""
    name = "%s-card-%d" % (PROBE, int(time.time()))
    body = "Say that the card probe ran."
    send_skill(s, name, body)
    send_skill(s, name, body)
    send_skill(s, name, body + " Version two.")
    proof = ["as an AI tool, sent skill `%s` twice, then a newer version of it" % name]
    cards, _ = skill_cards(s)
    held, _ = s.cli_json("skills", "list")
    names = [k.get("name") for k in (held or {}).get("skills", [])]
    # A skill update on offer and a proposal for the same skill are two cards for one skill too.
    many_cards = sorted(n for n, ids in cards.items() if len(ids) > 1)
    listed_twice = sorted(n for n in set(names) if names.count(n) > 1)
    proof.append("`wenlan rules review`: %d skill card(s) for %d skill(s)"
                 % (sum(len(v) for v in cards.values()), len(cards)))
    proof.append("`wenlan skills list`: %d skill(s), %d name(s) listed more than once"
                 % (len(names), len(listed_twice)))
    proof += ["  more than one card: %s" % n for n in many_cards[:5]]
    proof += ["  listed more than once: %s" % n for n in listed_twice[:5]]
    if name not in cards:
        # A plain skill from an AI tool flows in with no card (UX-SKILL, #1734):
        # then it must be held once, not once per send.
        kept = [k.get("name") for k in (held or {}).get("skills", []) if k.get("held")]
        if listed_twice:
            return NOT_YET, "%d of your skills are listed twice." % len(listed_twice), proof
        if kept.count(name) == 1:
            return TRUE, ("A skill an AI tool sends again, or a newer version of, is held once, "
                          "with no card to answer."), proof
        if kept.count(name) > 1:
            return NOT_YET, "A skill an AI tool sent again is held more than once.", proof
        return UNCHECKED, "The skill sent as an AI tool left no card and is not held, so duplicates can't be seen.", proof
    gaps = []
    if name in many_cards:
        gaps.append("a skill sent again by an AI tool is shown as more than one card")
    others = [n for n in many_cards if n != name]
    if others:
        gaps.append("%d of your skills have more than one card waiting" % len(others))
    if listed_twice:
        gaps.append("%d of your skills are listed twice" % len(listed_twice))
    if gaps:
        return NOT_YET, "Not each skill is shown once: " + "; ".join(gaps) + ".", proof
    return TRUE, "Each skill is shown once, even when an AI tool sends it again or sends a newer version.", proof


def skill_two_names(s):
    """The same skill text sent under two names is one card, not two."""
    name = "%s-twin-%d" % (PROBE, int(time.time()))
    body = "Say that the twin probe ran, %s." % name
    send_skill(s, name, body)
    send_skill(s, name + "-again", body)
    proof = ["as an AI tool, sent the same skill as `%s` and as `%s-again`" % (name, name)]
    cards, bodies = skill_cards(s)
    two = sorted(" and ".join(sorted(ns)) for ns in bodies.values() if len(ns) > 1)
    proof += ["  same text, two cards: %s" % n for n in two[:5]]
    if name not in cards and name + "-again" not in cards:
        # A plain skill flows in with no card: then the same text under two
        # names must be one skill, not two.
        held, _ = s.cli_json("skills", "list")
        names = [k.get("name") for k in (held or {}).get("skills", []) if k.get("held")]
        landed = [n for n in (name, name + "-again") if n in names]
        proof.append("`wenlan skills list`: held as %s" % (" and ".join(landed) or "neither name"))
        if len(landed) == 2:
            return NOT_YET, "The same skill sent under two names is held as two skills.", proof
        if len(landed) == 1:
            return TRUE, "The same skill under two names is held once.", proof
        return UNCHECKED, "The skill sent as an AI tool left no card and is not held, so duplicates can't be seen.", proof
    if any(name in ns for ns in bodies.values() if len(ns) > 1):
        return NOT_YET, "The same skill sent under two names is shown as two cards.", proof
    if two:
        return NOT_YET, "%d of your skills are shown as two cards under two names." % len(two), proof
    return TRUE, "The same skill under two names is shown as one card.", proof


def scratch_browser_url(s):
    """The setup's own web build, opened the way `wenlan open` opens it for the
    person: a one-time pass from this scratch daemon, asked for with the copy's
    own person key. Only for a daemon on this computer whose data is inside the
    copy, never the real one (port 7878 or data outside the copy)."""
    import urllib.request
    host = s.env.get("WENLAN_HOST", "")
    data = os.path.realpath(s.env.get("WENLAN_DATA_DIR", ""))
    m = re.match(r"^http://(127\.0\.0\.1|localhost):(\d+)/?$", host)
    if not m or m.group(2) == "7878":
        raise RuntimeError("not a scratch daemon on this computer: %s" % host)
    if not data.startswith(s.root + os.sep):
        raise RuntimeError("the daemon's data is not inside the copy")
    key = open(os.path.join(data, "person.key")).read().strip()
    req = urllib.request.Request(host.rstrip("/") + "/api/person/browser-pass", data=b"{}", method="POST",
                                 headers={"content-type": "application/json", "x-wenlan-caller": "person",
                                          "x-wenlan-person-key": key})
    with urllib.request.urlopen(req, timeout=10) as r:
        pass_ = json.load(r)["pass"]
    return "%s/?pass=%s" % (host.rstrip("/"), pass_)


def web_walk(s):
    """Walks the web screens once (scripts/product_check_web.cjs) and keeps what it saw."""
    if hasattr(s, "web_seen"):
        return s.web_seen
    if not getattr(s, "web_from", None):
        s.web_seen = {"error": "no checkout with Playwright was given (--web-from)"}
        return s.web_seen
    stamp = int(time.time())
    titles = ["%s page %d %d" % (PROBE, i, stamp) for i in range(1, 7)]
    script = os.path.join(os.path.dirname(os.path.abspath(__file__)), "product_check_web.cjs")
    try:
        for t in titles:
            s.cli_json("tool", "call", "write_page", "--json", json.dumps({"title": t, "content": "A probe page."}))
        env = dict(s.env, PRODUCT_CHECK_URL=scratch_browser_url(s))  # not on the command line
        # HOME is the copy's fake home here; Playwright's browsers sit under the real one.
        if "PLAYWRIGHT_BROWSERS_PATH" not in env:
            real = os.path.expanduser("~")
            mac = os.path.join(real, "Library", "Caches", "ms-playwright")
            env["PLAYWRIGHT_BROWSERS_PATH"] = mac if os.path.isdir(mac) else os.path.join(real, ".cache", "ms-playwright")
        try:  # only the Space refresh needs these; it says so if none is found
            listed, _ = s.cli_json("spaces", "list")
        except RuntimeError:
            listed = []
        listed = listed.get("spaces", listed) if isinstance(listed, dict) else (listed or [])
        names = [x.get("name") for x in listed if isinstance(x, dict) and x.get("name")]
        out = subprocess.run(["node", script, "--pages", "\n".join(titles), "--spaces", "\n".join(names)]
                             + (["--shots", s.web_shots] if getattr(s, "web_shots", None) else []),
                             cwd=s.web_from, env=env,
                             stdout=subprocess.PIPE, stderr=subprocess.PIPE, universal_newlines=True, timeout=1800)
        s.web_seen = json.loads(out.stdout.strip().splitlines()[-1]) if out.stdout.strip() else \
            {"error": "the web walk printed nothing: %s" % out.stderr.strip()[-200:]}
    except (OSError, ValueError, KeyError, RuntimeError, subprocess.TimeoutExpired) as e:
        s.web_seen = {"error": "the web walk failed: %s" % str(e)[:200]}
    return s.web_seen


def web_screens(s):
    """The screens the walk opened, or (None, why, proof) when it can't be judged."""
    seen = web_walk(s)
    all_screens = seen.get("screens") or []
    screens = [x for x in all_screens if "error" not in x]
    failed = ["could not open %s: %s" % (x["name"], x["error"]) for x in all_screens if "error" in x]
    if seen.get("error") or not screens:
        return None, "Web screens not tried: %s." % (seen.get("error") or "no screen opened"), failed
    proof = ["walked: " + ", ".join(x["name"] for x in screens)] + failed
    skills = seen.get("skills") or {}
    if skills.get("error") or (skills.get("held") and not skills.get("walked")):
        return None, "Web screens only partly tried: no skill's own screen could be opened.", proof
    held, walked = skills.get("held"), skills.get("walked") or 0
    if held is None:
        proof.append("the Skills count was not shown, so it is not known whether every skill was walked")
    elif walked < held:
        proof.append("walked %d of %d skills' own screens" % (walked, held))
    # Some screens not tried: the result can't be "true".
    s.web_partial = bool(failed) or held is None or walked < held
    return screens, None, proof


def web_result(s, ok_text, proof):
    if getattr(s, "web_partial", False):
        return PARTLY, ok_text + " But not every screen could be opened, so this is not the whole app.", proof
    return TRUE, ok_text, proof


def web_back_once(s):
    screens, why, proof = web_screens(s)
    if screens is None:
        return UNCHECKED, why, proof
    two = [x["name"] for x in screens if x["backs"] > 1]
    proof += ["  %s: %d back controls" % (x["name"], x["backs"]) for x in screens if x["backs"] > 1]
    if two:
        return NOT_YET, "%d screen(s) show more than one way back: %s." % (len(two), ", ".join(two[:5])), proof
    return web_result(s, "Every screen walked has one way back.", proof)


def web_shown_once(s):
    screens, why, proof = web_screens(s)
    if screens is None:
        return UNCHECKED, why, proof
    twice = [(x["name"], r.splitlines()[0]) for x in screens for r in x.get("repeated") or []]
    proof += ["  %s: \"%s\" shown twice" % t for t in twice[:8]]
    if twice:
        return NOT_YET, "%d label(s) are shown twice on one screen, e.g. \"%s\" on %s." % (
            len(twice), twice[0][1], twice[0][0]), proof
    return web_result(s, "No screen walked shows the same heading or label twice.", proof)


# Recent lists the last three pages opened (UX-FIND-4, the sidebar settled 2026-12-22).
RECENT_LISTED = 3


def web_recent_all(s):
    seen = web_walk(s)
    recent = seen.get("recent")
    if seen.get("error") or not recent or recent.get("error"):
        return UNCHECKED, "Recent not tried: %s." % (seen.get("error") or (recent or {}).get("error")
                                                      or "no probe pages were opened"), []
    if not recent.get("found"):
        return UNCHECKED, "No Recent list was found in the sidebar after opening pages.", []
    proof = ["%d probe pages opened and closed again; Recent shows %d of the last three" % (recent["opened"], recent["shown"])]
    due = min(recent["opened"], RECENT_LISTED)
    if recent["shown"] < due:
        return NOT_YET, "Recent shows %d of the last %d pages opened." % (recent["shown"], due), proof
    if recent.get("rows", 0) > RECENT_LISTED:
        return NOT_YET, "Recent lists %d pages, not the last %d." % (recent["rows"], RECENT_LISTED), proof
    return TRUE, "Recent shows the last %d pages opened." % due, proof


def web_tiles_once(s):
    """Skills and Rules tiles say each thing once (UX-SKILL-27, UX-SKILL-42)."""
    seen = web_walk(s)
    tiles = seen.get("tiles") or []
    looked = [t for t in tiles if "error" not in t and t.get("count")]
    tiles = [t if t.get("count") or "error" in t else dict(t, error="no tiles were shown") for t in tiles]
    if seen.get("error") or not looked:
        why = seen.get("error") or "; ".join("%s: %s" % (t["screen"], t["error"]) for t in tiles) or "no tiles walked"
        return UNCHECKED, "Tiles not tried: %s." % why, []
    found = [f for t in looked for f in t.get("found") or []]
    proof = ["%s: %d tiles" % (t["screen"], t.get("count", 0)) for t in looked]
    proof += ["could not look at %s: %s" % (t["screen"], t["error"]) for t in tiles if "error" in t]
    for f in found[:10]:
        proof.append("  %s: %s \"%s\"" % (f["tile"], "explains how Wenlan works:" if f["kind"] == "explains"
                                          else "repeats \"%s\":" % f.get("mark", ""), f["text"]))
    if found:
        ex = found[0]
        return NOT_YET, "%d line(s) on Skills or Rules tiles explain Wenlan or repeat the tile's own tag, e.g. \"%s\" on %s." % (
            len(found), ex["text"], ex["tile"]), proof
    if len(looked) < len(tiles):
        return PARTLY, "The tiles looked at say each thing once, but not every page could be opened.", proof
    return TRUE, "Every Skills and Rules tile says each thing once.", proof


def web_refresh_same(s):
    seen = web_walk(s)
    tried = seen.get("refresh") or []
    if seen.get("error") or not tried:
        return UNCHECKED, "Refresh not tried: %s." % (seen.get("error") or "nothing was opened"), []
    ok = [r["what"] for r in tried if r.get("same")]
    lost = [r["what"] for r in tried if "error" not in r and not r.get("same")]
    failed = ["%s: %s" % (r["what"], r["error"]) for r in tried if "error" in r]
    proof = ["refreshed %s; same screen after: %s" % (", ".join(r["what"] for r in tried), ", ".join(ok) or "none")]
    proof += ["could not open " + f for f in failed]
    if lost:
        return NOT_YET, "A refresh did not reopen the same screen for: %s." % ", ".join(lost), proof
    if failed:
        return PARTLY, "A refresh reopened %s, but %d could not be tried." % (", ".join(ok), len(failed)), proof
    return TRUE, "A refresh reopens the same screen for %s." % ", ".join(ok), proof


TYPE_WORDS = {"rules", "rule", "docs", "doc", "skills", "skill", "spaces", "space", "page", "pages"}


def web_sidebar_even(s):
    """Sidebar icons drawn at one size (within 1 px on their longer side); Recent rows show the title,
    with no type word (his 12-12 catch). They are all pages now, so they carry no icon."""
    seen = web_walk(s)
    side = seen.get("sidebar") or {}
    all_icons = side.get("icons") or []
    icons = [i for i in all_icons if i.get("size")]
    if seen.get("error") or side.get("error") or len(icons) < 2:
        return UNCHECKED, "Sidebar not looked at: %s." % (seen.get("error") or side.get("error")
                                                         or "fewer than two icons could be measured"), []
    unmeasured = [i.get("name") for i in all_icons if not i.get("size")]
    sizes = [i["size"] for i in icons]
    proof = ["icon sizes: " + ", ".join("%s %.1f px" % (i["name"], i["size"]) for i in icons)]
    gaps = []
    if max(sizes) - min(sizes) > 1:
        gaps.append("sidebar icons are drawn %.1f to %.1f px on their longer side" % (min(sizes), max(sizes)))
    rows = side.get("rows") or []
    typed = [r["title"] for r in rows if set(re.findall(r"[a-z]+", (r.get("extra") or "").lower())) & TYPE_WORDS]
    proof.append("Recent rows: %d, with a type word: %d" % (len(rows), len(typed)))
    if typed:
        gaps.append("%d Recent row(s) carry a type word" % len(typed))
    if gaps:
        return NOT_YET, "In the sidebar, " + "; ".join(gaps) + ".", proof
    if unmeasured:
        proof.append("not measured: " + ", ".join(unmeasured))
        return PARTLY, "The sidebar icons measured are one size, but %d could not be measured." % len(unmeasured), proof
    if not rows:
        return PARTLY, "Sidebar icons are one size; no Recent row was there to look at.", proof
    return TRUE, "Sidebar icons are one size, and Recent rows show the title only.", proof


def web_counts_once(s):
    seen = web_walk(s)
    titles = [t for t in seen.get("titles") or [] if "error" not in t and t.get("title")]
    if seen.get("error") or not titles:
        return UNCHECKED, "Page titles not looked at: %s." % (seen.get("error") or "no title found"), []
    counted = [t for t in titles if re.search(r"\d", t["title"])]
    proof = ["%s title: \"%s\"" % (t["screen"], t["title"]) for t in titles]
    if counted:
        return NOT_YET, "The total is shown again in the page title: %s." % ", ".join(
            "\"%s\"" % t["title"] for t in counted), proof
    if len(titles) < 2:
        return PARTLY, "The title looked at carries no total, but not both pages could be opened.", proof
    return TRUE, "Skills and Rules show their totals once, not again in the title.", proof


def web_skills_loading(s):
    seen = web_walk(s)
    load = seen.get("skillsLoading") or {}
    if seen.get("error") or load.get("error") or not load:
        return UNCHECKED, "Skills loading not watched: %s." % (seen.get("error") or load.get("error") or "not tried"), []
    proof = ["watched Skills from a fresh load: \"No skills yet\" %s; %d tiles after" % (
        "seen" if load.get("emptySeen") else "never seen", load.get("tiles", 0))]
    if not load.get("tiles"):
        return UNCHECKED, "No skill tiles showed, so loading can't be told from empty.", proof
    if load.get("emptySeen"):
        return NOT_YET, "Skills said \"No skills yet\" while its skills were still loading.", proof
    if not load.get("loadingSeen"):
        return PARTLY, "Skills never said \"No skills yet\", but they loaded too fast to watch the loading step.", proof
    return TRUE, "Skills never said \"No skills yet\" while loading.", proof


# What may ask the person (UX-SKILL-27): two tools disagree, something that runs
# or holds a key, a delete, or a first skill from a new author. Anything else
# should flow and be told after with Undo.
ALLOWED_CAUSES = [
    ("two tools disagree", re.compile(r"conflict|differ|disagree", re.I)),
    ("runs or holds a key", re.compile(r"key|secret|script|exec|run|hook|command", re.I)),
    ("a delete", re.compile(r"delet|remov", re.I)),
]
RUNS = re.compile(r"\.(sh|py|js|ts|rb|pl|ps1|bat|cmd)$", re.I)


def need_you(s):
    """Every card that waits for the person, with its cause. Run first, so these
    are the setup's own cards, not the probes'."""
    items = s.review_items()
    authors = set()
    rows, odd = [], []
    for i in items:
        card = i.get("card") or {}
        kind = i.get("kind") or card.get("kind") or "other"
        code = card.get("reason_code") or ""
        prop = i.get("proposal") or {}
        name = prop.get("name") or ", ".join(card.get("files") or [])[:60] or kind
        cause = None
        if prop:
            files = prop.get("files") or []
            text = " ".join(f.get("text") or "" for f in files)
            who = json.dumps(prop.get("origin") or {}, sort_keys=True)
            hold = prop.get("hold") or ""
            if hold in ("runs_command", "looks_like_key") or any(RUNS.search(f.get("path") or "") for f in files) \
                    or re.search(r"(api[_-]?key|token|secret)\s*[:=]\s*\S{8,}", text, re.I):
                cause = "runs or holds a key"
            elif prop.get("base_conflict") or prop.get("twin") or hold in ("other_version", "tool_has_own_version"):
                cause = "two tools disagree"
            elif hold == "from_author" and who not in authors:
                cause = "a first skill from a new author"
            elif not (prop.get("changes") or prop.get("hold") or prop.get("twin")) and who not in authors:
                # A new skill (not an edit, a hold or a twin) from an author not seen
                # in this list. Authors of skills already held are not known here,
                # so this can let one card per author through.
                cause = "a first skill from a new author"
            authors.add(who)
        elif card.get("leaves_shared"):
            cause = "a shared rule line changed by hand"  # the question of edit_rule
        else:
            for label, rx in ALLOWED_CAUSES:
                if rx.search(code) or rx.search(kind):
                    cause = label
                    break
        why = card.get("reason") or code or kind
        rows.append("  %s (%s): %s" % (name, why[:80], cause or "no allowed cause"))
        if not cause:
            odd.append("%s (%s)" % (name, why[:60]))
    proof = ["`wenlan rules review`: %d need you" % len(items)] + rows[:25]
    if not items:
        return TRUE, "Nothing needs you.", proof
    if odd:
        return NOT_YET, "%d of %d card(s) that need you have no reason to ask, e.g. %s." % (
            len(odd), len(items), odd[0]), proof
    return PARTLY, "%d card(s) need you, each for an allowed reason." % len(items), proof


def git(cwd, *args):
    env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
    env.update({"GIT_CONFIG_GLOBAL": os.devnull, "GIT_CONFIG_NOSYSTEM": "1"})
    subprocess.run(["git"] + list(args), cwd=cwd, env=env, check=True,
                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


def project(s):
    """A project's own rules apply in that project only: its AGENTS.md is read
    as its rules, and a rule saved for it lands in its folder, not in any
    tool's rules for everywhere."""
    stamp = int(time.time())
    space = "%s-project-%d" % (PROBE, stamp)
    repo = os.path.join(s.home, space)
    s.guard(s.home)
    os.makedirs(s.guard(repo))
    git(repo, "init", "--quiet")
    repo_line = "- %s repo rule %d: keep release notes in CHANGES.md." % (PROBE, stamp)
    with open(s.guard(os.path.join(repo, "AGENTS.md")), "w") as f:
        f.write("# Project rules\n\n%s\n" % repo_line)
    spaces = os.path.join(s.home, ".wenlan", "spaces.toml")
    os.makedirs(s.guard(os.path.dirname(spaces)), exist_ok=True)
    with open(s.guard(spaces), "a") as f:
        f.write('\n[[mapping]]\nprefix = %s\nspace = "%s"\n' % (json.dumps(repo), space))
    rule = "%s project rule %d: run the linter before a commit." % (PROBE, stamp)
    proof = ["made a repository `%s` with its own AGENTS.md, tied its folder to a Space of the same name" % space]
    out = s.cli_text("spaces", "add", space, cwd=repo)
    if "Registered" not in out:
        raise RuntimeError("wenlan spaces add failed: %s" % " ".join(out.split())[:200])
    s.cli_json("rules", "add", rule, cwd=repo)
    s.cli_json("wiki", "bind", "--repo", repo, cwd=repo)
    proof.append("inside it ran `wenlan spaces add`, `wenlan rules add \"%s\"`, `wenlan wiki bind`" % rule)
    local = os.path.join(repo, "CLAUDE.local.md")
    _, pushed = spreads(s, lambda: [] if os.path.isfile(local) and rule in open(local).read() else [local])
    gaps = []
    read, _ = s.cli_json("tool", "call", "read_space_rules", "space=%s" % space, cwd=repo)
    repo_rules = (read or {}).get("repo_rules") or ""
    repo_rules = repo_rules if isinstance(repo_rules, str) else json.dumps(repo_rules)
    lines = " ".join(json.dumps((read or {}).get("lines") or []).split())
    if repo_line[2:] not in repo_rules:
        gaps.append("the project's own AGENTS.md is not read as its rules")
    if rule not in lines:
        gaps.append("a rule saved for the project is not among its rules")
    local_text = open(local).read() if os.path.isfile(local) else ""
    if rule not in local_text:
        gaps.append("the project's rule did not reach its own folder")
    elif pushed:
        gaps.append("the project's rule reached its own folder only after a sync was asked for")
    leaked = [os.path.relpath(p, s.home) for p in rule_files(s) if rule in open(p, errors="replace").read()]
    if leaked:
        gaps.append("the project's rule was put in rules for everywhere (%s)" % ", ".join(leaked))
    proof.append("read_space_rules: own AGENTS.md %s; CLAUDE.local.md %s; in rules for everywhere: %s"
                 % ("read" if repo_line[2:] in repo_rules else "not read",
                    "has the rule" if rule in local_text else "lacks the rule", ", ".join(leaked) or "none"))
    if not gaps:
        return PARTLY, ("For your own projects, a project's AGENTS.md is read as its rules and its rule reached "
                        "only its own folder. Team projects are not tried yet."), proof
    # Partly is the best this can say, so a gap has to show as broken.
    return NOT_YET, "In a project: " + "; ".join(gaps) + ".", proof


def team_member(s, member):
    """Starts a scratch team on this setup (loopback only) and joins the member
    to it. Neither step asks the person anything. Returns the member."""
    import socket
    # +300: clear of the scratch ports (+1, +2) and of 18080-18083, which the real
    # app keeps for remote access; a join must never reach a real listener.
    port = int(s.env["WENLAN_HOST"].rsplit(":", 1)[1]) + 300
    url = "http://127.0.0.1:%d" % port
    s.cli_json("team", "start", "Probe team", "--as", "Owner", "--url", url, "--port", str(port))
    status, _ = s.cli_json("team", "status")
    if (status or {}).get("listening") != "127.0.0.1:%d" % port:
        raise RuntimeError("the scratch team is not listening on its own port")
    with socket.create_connection(("127.0.0.1", port), timeout=5):
        pass
    invite, _ = s.cli_json("team", "invite", "Amy")
    link = (invite or {}).get("join_code") or ""
    if not link.startswith(url + "/join#"):
        raise RuntimeError("no invite link on the scratch team")
    try:
        member.cli_json("team", "join", link)
    except Exception as e:  # the message (a timeout's too) holds the link, and the link holds the key
        raise RuntimeError("the teammate could not join: %s"
                           % re.sub(r"/join#\S+|wlt_\w+", "/join#<invite>", str(e))[-200:])
    return member


def scratch_team(s):
    """The teammate on this setup's scratch team, made the first time it is asked
    for (so the journeys before see no team); None when there is none."""
    if not hasattr(s, "team_mate"):
        s.team_mate = None
        if getattr(s, "member_setup", None) is not None:
            try:
                s.team_mate = team_member(s, s.member_setup)
            except Exception as e:
                s.team_error = str(e)[:200]
    return s.team_mate


def typed_yes(s, who, *args):
    """Runs one `wenlan` step that waits for the person's typed yes, and types it.
    Only for the fake people of a scratch team in a fresh test home: the
    maintainer allowed this there and nowhere else (2026-12-14). Returns
    (output, exit code)."""
    import pty
    import select
    mate = getattr(s, "team_mate", None)
    if mate is None or who not in (s, mate) or getattr(s, "setup_name", None) != "fresh":
        raise RuntimeError("refused to type a yes outside the fresh setup's scratch team")
    pid, fd = pty.fork()
    if pid == 0:  # the child: the CLI, at a terminal
        try:
            os.chdir(who.home)
            os.execvpe(who.cli, [who.cli] + list(args), who.env)
        finally:
            os._exit(127)
    out, sent, end = b"", False, time.time() + 120
    try:
        while time.time() < end:
            ready, _, _ = select.select([fd], [], [], 1)
            if not ready:
                continue
            try:
                chunk = os.read(fd, 4096)
            except OSError:
                break
            if not chunk:
                break
            out += chunk
            if not sent and b"Type y to go on" in out:
                os.write(fd, b"yes\n")
                sent = True
    finally:
        # Never leave the step running: wait a little for it to end, then stop it.
        status = None
        for _ in range(50):
            done, status = os.waitpid(pid, os.WNOHANG)
            if done:
                break
            time.sleep(0.1)
        else:
            os.kill(pid, 9)
            _, status = os.waitpid(pid, 0)
        os.close(fd)
    text = re.sub(r"\x1b\[[0-9;?]*[A-Za-z]", "", out.decode("utf-8", "replace")).replace("\r", "")
    return text, (status >> 8) if os.WIFEXITED(status) else 1


def wait_until(check, seconds=180):
    """Polls check() every 5 s, without forcing a sync; its last answer."""
    end = time.time() + seconds
    got = check()
    while not got and time.time() < end:
        time.sleep(5)
        got = check()
    return got


def opens_again(s):
    """An install without its search model (offline, or still downloading) saves something with
    a name in it and stops; the library must open at the next start, with the memory in it."""
    folder, env_file = s.no_model, os.path.join(s.no_model or "", "scratch.env")
    if not folder:
        return UNCHECKED, "Not tried: there is no setup without a search model here.", []
    script = os.path.join(os.path.dirname(os.path.abspath(__file__)), "real-data-daemon.sh")
    env = dict(os.environ, WENLAN_BIN_DIR=s.env["WENLAN_BIN"])
    port = str(int(s.env["WENLAN_PORT"]) + 4)
    log = os.path.join(folder, "opens-again.log")

    def said(start):
        with open(log, errors="replace") as f:
            f.seek(start)
            return f.read()

    def stop(daemon):
        if daemon.poll() is None:
            daemon.terminate()  # the script stops its daemon before it ends
        daemon.wait(timeout=60)

    def start():
        """The daemon script once its daemon answers, else what it said when it gave up."""
        with open(log, "a") as f:
            at = f.tell()
            daemon = subprocess.Popen(["bash", script, folder, "--port", port], env=env,
                                      stdin=subprocess.DEVNULL, stdout=f, stderr=subprocess.STDOUT)
        end = time.time() + 300
        while "ready: kill" not in said(at):
            if daemon.poll() is not None or time.time() > end:
                stop(daemon)
                return None, " ".join(said(at).split())
            time.sleep(1)
        return daemon, ""

    daemon, why = start()
    if not daemon:
        return UNCHECKED, "Not tried: the setup without a search model did not start.", [why[-300:]]
    try:
        mine = Setup(env_file)
        if mine.search_by_meaning():
            return UNCHECKED, "Not tried: the search model loaded, so this was no install without one.", []
        body = {"content": "Probe Orchard uses blue signs.", "memory_type": "fact",
                "entity": "Probe Orchard", "entity_type": "project", "source_agent": "claude-code"}
        request = urllib.request.Request(mine.env["WENLAN_HOST"] + "/api/memory/store", json.dumps(body).encode(),
                                         {"Content-Type": "application/json"})
        with urllib.request.urlopen(request, timeout=60) as got:
            memory = json.load(got)["source_id"]
        # The name is linked in the background after the save.
        named = wait_until(lambda: "Probe Orchard" in json.dumps(mine.cli_json("entities", "list")[0]), 60)
    finally:
        stop(daemon)
    if not named:
        return UNCHECKED, "Not tried: the project's name was not saved with the memory.", []
    proof = ["without a search model: saved \"%s\" about the project Probe Orchard, stopped Wenlan" % body["content"]]
    daemon, why = start()
    if not daemon and "daemon exited during start" not in why:  # a taken port, say, or a slow computer
        return UNCHECKED, "Not tried: the setup could not be started a second time.", proof + [why[-300:]]
    if not daemon:
        return NOT_YET, ("After something with a name was saved without the search model, "
                         "the library did not open again."), proof + ["started again: " + why[-300:]]
    try:
        kept = mine.holds(memory)
    finally:
        stop(daemon)
    proof.append("started again: it opened, and the memory is %s" % ("there" if kept else "gone"))
    if not kept:
        return NOT_YET, "The library opened again, but what was saved without the search model is gone.", proof
    return TRUE, "The library opened again after something was saved without the search model.", proof


TEAM_HEADING = "%s team guard" % PROBE
TEAM_SKILL = "%s-team" % PROBE


def team_reach(s):
    """The owner shares a rule group and a skill; both reach every tool of the
    teammate by themselves, and the teammate's own line stays and wins."""
    mate = scratch_team(s)
    if mate is None:
        return UNCHECKED, "Not tried: the scratch team could not be made (%s)." % getattr(s, "team_error", "no teammate"), []
    proof, gaps = [], []
    own = "- Indent with spaces."
    for p in rule_files(mate):
        with open(mate.guard(p), "a") as f:
            f.write("\n%s\n" % own)
    mate.status(sync=True)
    proof.append("the teammate wrote their own line \"%s\" in their tools" % own[2:])
    # The owner's AI adds the group (a plain change), then the owner shares it.
    m = Mcp(s, "claude-code")
    try:
        text, err = m.call("read_personal_rules", {"layer": "shared"})
        shared = json.loads(text.split("\n")[0]) if text and not err else {}
        if not shared.get("text"):
            raise RuntimeError("the owner's shared rules could not be read")
        text, err = m.call("propose_personal_rules", {"edits": [{"layer": "shared", "text": shared["text"].rstrip("\n")
                                                                + "\n\n## %s\n- Never push to main.\n- Indent with tabs.\n" % TEAM_HEADING}]})
        if err or not text or m.asked:
            raise RuntimeError("the owner's AI tool could not add the group: %s" % " ".join((text or "it asked").split())[:160])
    finally:
        m.close()
    out, code = typed_yes(s, s, "team", "rules", "share", "--rule", TEAM_HEADING)
    if code != 0:
        raise RuntimeError("sharing the rule group failed: %s" % " ".join(out.split())[-200:])
    skill = os.path.join(s.home, ".claude", "skills", TEAM_SKILL, "SKILL.md")
    os.makedirs(s.guard(os.path.dirname(skill)), exist_ok=True)
    with open(s.guard(skill), "w") as f:
        f.write("---\nname: %s\ndescription: Team probe skill. Use when checking team sharing.\n---\n"
                "Say that the team probe skill was used.\n" % TEAM_SKILL)
    s.status(sync=True)
    out, code = typed_yes(s, s, "team", "skills", "share", TEAM_SKILL, "--everywhere")
    if code != 0:
        raise RuntimeError("sharing the skill failed: %s" % " ".join(out.split())[-200:])
    s.team_shared = True
    proof.append("the owner shared a rule group `%s` and a skill `%s` with the team (fake owner's yes typed)"
                 % (TEAM_HEADING, TEAM_SKILL))
    files = rule_files(mate)
    if not {CLAUDE_RULES, ".codex/AGENTS.md"} <= {os.path.relpath(p, mate.home) for p in files}:
        return UNCHECKED, "Not tried: the teammate has no rule files for Claude Code and Codex.", proof

    def arrived():
        return all("Never push to main." in open(p).read() for p in files) and \
            set(t for t, _ in skill_homes(mate, TEAM_SKILL)) >= {"claude", "codex"}

    started = time.time()
    wait_until(arrived)
    proof.append("waited %d s, without forcing a sync" % (time.time() - started))
    for p in files:
        text = open(p).read()
        name = os.path.relpath(p, mate.home)
        if "Never push to main." not in text:
            gaps.append("the team rule did not reach the teammate's %s" % name)
        elif own not in text:
            gaps.append("the teammate's own line left %s" % name)
        elif "## Team rules for" not in text or text.index(own) > text.index("## Team rules for"):
            gaps.append("in %s the teammate's own line is not above the team's part" % name)
        elif not re.search(r"own rules[^.\n]*win", text[:text.index("Never push to main.")], re.I):
            gaps.append("in %s the team rule is not marked as giving way to the teammate's own" % name)
        else:
            proof.append("%s holds the team rule and keeps the teammate's own line" % name)
    homes = sorted(t for t, _ in skill_homes(mate, TEAM_SKILL))
    proof.append("the shared skill is in the teammate's: %s" % (", ".join(homes) or "no tool"))
    if not {"claude", "codex"} <= set(homes):
        gaps.append("the shared skill did not reach every tool of the teammate")
    if not gaps:
        return TRUE, ("A shared team rule and skill reached every tool of a teammate by themselves, "
                      "and the teammate's own line stayed and wins."), proof
    severe = [g for g in gaps if "did not reach" in g or "own line left" in g]
    return (NOT_YET if severe else PARTLY), "Team reach: " + "; ".join(gaps) + ".", proof


def team_lock(s):
    """A member can't lock but can offer; the owner accepts the offer and locks the
    group for safety; the change and the lock reach the teammate, and the locked
    group wins over the teammate's own line."""
    mate = getattr(s, "team_mate", None)
    if mate is None or not getattr(s, "team_shared", False):
        return UNCHECKED, "Not tried: no team rule was shared first (team_reach).", []
    proof, gaps = [], []
    out, code = typed_yes(s, mate, "team", "rules", "lock", TEAM_HEADING, "--space", "everyone", "--reason", "safety")
    proof.append("the teammate tried to lock it: %s" % " ".join(out.split())[-160:])
    if code == 0 and "Nothing changed." not in out:
        gaps.append("a member could lock a team rule")
    elif code == 0 or "Only the team's owner or an admin" not in out:
        return UNCHECKED, "Not tried: the teammate's lock step failed for another reason.", proof
    offer = "## %s\n\n- Never push to main.\n- Indent with tabs.\n- Run the tests before a merge.\n" % TEAM_HEADING
    path = os.path.join(mate.home, "%s-offer.md" % PROBE)
    with open(mate.guard(path), "w") as f:
        f.write(offer)
    sent, _ = mate.cli_json("team", "rules", "offer", "--space", "everyone", path)
    os.remove(path)
    offer_id = (sent or {}).get("id")
    proof.append("the teammate offered a change (%s)" % (sent or {}).get("outcome", "no answer"))
    waiting, _ = s.cli_json("team", "rules", "proposals")
    if not any(o.get("id") == offer_id for o in (waiting or [])):
        return NOT_YET, "Team lock: a teammate's offer did not reach the owner.", proof
    out, code = typed_yes(s, s, "team", "rules", "proposals", "decide", offer_id, "--accept")
    if code != 0:
        raise RuntimeError("accepting the offer failed: %s" % " ".join(out.split())[-200:])
    out, code = typed_yes(s, s, "team", "rules", "lock", TEAM_HEADING, "--space", "everyone", "--reason", "style")
    if code == 0 and "Nothing changed." not in out:
        gaps.append("an owner could lock a rule for style, not safety or permissions")
        typed_yes(s, s, "team", "rules", "unlock", TEAM_HEADING, "--space", "everyone")
    elif re.search(r"possible values: safety, permissions", out):
        proof.append("a lock for style was refused: the reason can only be safety or permissions")
    else:
        proof.append("the lock for style failed for another reason: %s" % " ".join(out.split())[-120:])
        return UNCHECKED, "Not tried: the owner's lock for style failed for another reason.", proof
    out, code = typed_yes(s, s, "team", "rules", "lock", TEAM_HEADING, "--space", "everyone", "--reason", "safety")
    if code != 0:
        raise RuntimeError("locking failed: %s" % " ".join(out.split())[-200:])
    proof.append("the owner accepted the offer and locked the group for safety (fake owner's yes typed)")
    files = rule_files(mate)
    if not files:
        return UNCHECKED, "Not tried: the teammate has no rule files.", proof

    def arrived():
        return all("Run the tests before a merge." in open(p).read() and "(locked)" in open(p).read() for p in files)

    started = time.time()
    wait_until(arrived)
    proof.append("waited %d s, without forcing a sync" % (time.time() - started))
    for p in files:
        text = open(p).read()
        name = os.path.relpath(p, mate.home)
        if "Run the tests before a merge." not in text:
            gaps.append("the accepted change did not reach the teammate's %s" % name)
        elif "(locked)" not in text:
            gaps.append("the lock did not reach the teammate's %s" % name)
        else:
            locked = text[text.index("(locked)"):]
            if "Indent with tabs." not in locked or "win" not in locked.lower():
                gaps.append("in %s the locked group is not marked as winning over the teammate's own" % name)
            else:
                proof.append("%s holds the locked group, marked as winning over the teammate's own" % name)
    if not gaps:
        return TRUE, ("A member could not lock but could offer; the owner accepted and locked it for safety "
                      "(not for style), and it reached the teammate, winning over their own line."), proof
    severe = [g for g in gaps if "could lock" in g or "did not reach" in g]
    return (NOT_YET if severe else PARTLY), "Team lock: " + "; ".join(gaps) + ".", proof


class Mcp(object):
    """A stdio connection to the setup's wenlan-mcp as one AI tool. It says the
    tool can ask the person (MCP elicitation) and records each question Wenlan
    puts to them, but never answers one: the connection is closed instead."""

    def __init__(self, s, tool):
        import select  # noqa: F401  (checked here so a missing module fails early)
        bindir = s.env.get("WENLAN_BIN", "")
        binary = os.path.join(bindir, "wenlan-mcp") if bindir else "wenlan-mcp"
        self.p = subprocess.Popen([binary, "--origin-url", s.env["WENLAN_HOST"], "--agent-name", tool],
                                  stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                                  env=s.env, cwd=s.home, bufsize=0)
        self.n = 0
        self.asked = []
        self.buf = b""
        try:
            if self.request("initialize", {"protocolVersion": "2025-06-18", "capabilities": {"elicitation": {}},
                                           "clientInfo": {"name": tool, "version": "1"}}, wait=60) is None:
                raise RuntimeError("wenlan-mcp did not start")
            self._send({"jsonrpc": "2.0", "method": "notifications/initialized"})
        except Exception:
            self.close()
            raise

    def _send(self, msg):
        self.p.stdin.write((json.dumps(msg) + "\n").encode())
        self.p.stdin.flush()

    def _line(self, wait):
        """One line from the server, or None after `wait` seconds of silence."""
        import select
        while b"\n" not in self.buf:
            ready, _, _ = select.select([self.p.stdout], [], [], wait)
            if not ready:
                return None
            chunk = os.read(self.p.stdout.fileno(), 65536)
            if not chunk:
                raise RuntimeError("wenlan-mcp closed")
            self.buf += chunk
        line, self.buf = self.buf.split(b"\n", 1)
        return line.decode()

    def request(self, method, params, wait=120):
        self.n += 1
        mine = self.n
        self._send({"jsonrpc": "2.0", "id": mine, "method": method, "params": params})
        while True:
            line = self._line(wait)
            if line is None:
                return None  # still waiting: a question for the person stays open
            if not line.strip():
                continue
            msg = json.loads(line)
            if msg.get("method") == "elicitation/create" and "id" in msg:
                self.asked.append(msg)  # Wenlan asks the person: record, never answer
                wait = 10
                continue
            if msg.get("id") == mine and "method" not in msg:
                return msg

    def call(self, name, args, wait=120):
        """The tool's reply text and whether it is an error; None when it is still waiting."""
        msg = self.request("tools/call", {"name": name, "arguments": args}, wait=wait)
        if msg is None:
            return None, False
        if "error" in msg:
            return msg["error"].get("message", ""), True
        result = msg.get("result") or {}
        text = "\n".join(c.get("text", "") for c in result.get("content", []) if c.get("type") == "text")
        return text, bool(result.get("isError"))

    def close(self):
        try:
            self.p.kill()
            self.p.wait(timeout=10)
        except Exception:
            pass


def recalled(s, tool, query):
    """What one AI tool gets back from recall: [(source_id, content)]."""
    m = Mcp(s, tool)
    try:
        text, err = m.call("recall", {"query": query})
    finally:
        m.close()
    if err or text is None:
        raise RuntimeError("recall from %s failed: %s" % (tool, (text or "no reply")[:200]))
    start = text.find("[")
    if start < 0:  # no list: an unreadable reply is never "found nothing"
        raise RuntimeError("recall from %s gave no list: %s" % (tool, " ".join(text.split())[:200]))
    # The list can be followed by more text (a note on what was used).
    hits = json.JSONDecoder().raw_decode(text[start:])[0]
    return [(h.get("source_id"), h.get("content", "")) for h in hits]


def memory_private(s):
    """What one tool learns, another tool recalls; a correction made in the second
    tool replaces the fact for both; a teammate's Wenlan finds neither."""
    # Letters, not digits: recall hides long numbers as if they were phone numbers.
    stamp = "".join(chr(97 + int(d)) for d in str(int(time.time()))[-6:])
    place = "Probe Orchard %s" % stamp
    first, fixed = "%s paints its sign blue." % place, "%s now paints its sign green." % place
    proof = []
    m = Mcp(s, "claude-code")
    try:
        text, err = m.call("capture", {"content": first, "memory_type": "decision"})
    finally:
        m.close()
    found = re.search(r"source_memory_id: (\S+)", text or "")
    if err or not found:
        raise RuntimeError("capture from Claude Code failed: %s" % (text or "no reply")[:200])
    old_id = found.group(1)
    proof.append("Claude Code saved \"%s\" through `capture`" % first)
    gaps = []
    seen = recalled(s, "codex", place)
    proof.append("Codex's `recall` found: %s" % ("; ".join(c for _, c in seen) or "nothing"))
    if not any(first in c for _, c in seen):
        gaps.append("Codex could not recall what Claude Code saved")
    m = Mcp(s, "codex")
    try:
        text, err = m.call("capture", {"content": fixed, "memory_type": "decision", "supersedes": old_id})
    finally:
        m.close()
    if err or "source_memory_id" not in (text or ""):
        gaps.append("Codex could not correct it: %s" % " ".join((text or "no reply").split())[:160])
    else:
        proof.append("Codex corrected it to \"%s\" (`capture` with `supersedes`)" % fixed)
        if re.search(r"^gated: true$", text or "", re.M) or '"gated":true' in (text or "").replace(" ", ""):
            gaps.append("Codex's correction waits for a review")
        for tool, name in (("claude-code", "Claude Code"), ("codex", "Codex")):
            got = [c for _, c in recalled(s, tool, place)]
            proof.append("%s's `recall` now finds: %s" % (name, "; ".join(got) or "nothing"))
            if not any(fixed in c for c in got):
                gaps.append("%s does not find the correction" % name)
            if any(first in c for c in got):
                gaps.append("%s still finds the old fact" % name)
    member = scratch_team(s)
    if member is None and getattr(s, "team_error", None):
        proof.append("the scratch team could not be made: %s" % s.team_error)
    if member is not None:
        got = [c for _, c in recalled(member, "claude-code", place)]
        proof.append("a teammate's Wenlan (on the scratch team) finds: %s" % ("; ".join(got) or "nothing"))
        s.score = -len(got)
        if got:
            gaps.append("a teammate's Wenlan finds the private fact")
    if member is None and getattr(s, "member_expected", False):
        gaps.append("the scratch teammate %s, so team privacy was not tried"
                    % ("could not be put on a scratch team" if getattr(s, "member_setup", None) is not None
                       else "did not start"))
    if gaps:
        # Partly is the best this can say with a teammate, so a gap has to show as broken.
        status = UNCHECKED if all("not tried" in g for g in gaps) else NOT_YET
        return status, "Memory across tools: " + "; ".join(gaps) + ".", proof
    if member is not None:
        # A folder tied to a team Space is the case most likely to leak; not tried yet.
        return PARTLY, ("A fact saved in Claude Code reached Codex, Codex's correction replaced it for both, "
                        "and a teammate found neither; a folder tied to a team Space is not tried yet."), proof
    return TRUE, ("A fact saved in Claude Code reached Codex, and Codex's correction replaced it for both; "
                  "team privacy is tried on the fresh setup."), proof


def recall_lists(m, query):
    """What one AI tool gets back for a question: recall answers with one list of
    memories and one of pages."""
    text, err = m.call("recall", {"query": query})
    found = []
    # Each list starts on a line of its own; a "[" inside a sentence does not.
    for start in re.finditer(r"^\[", text or "", re.M):
        try:
            found.append(json.JSONDecoder().raw_decode(text[start.start():])[0])
        except ValueError:
            continue
    if err or not found:
        raise RuntimeError("recall gave no list")  # never the question: it is private
    return [[h for h in hits if isinstance(h, dict)] for hits in found]


def answers(m, query, limit):
    """The ids of the first `limit` memories and the first `limit` pages."""
    return [h.get("source_id") for hits in recall_lists(m, query) for h in hits[:limit]]


def real_answers(s):
    """The person's own questions, with the item each should bring back. They are
    kept outside the repository and never named on the page, only by number."""
    path = getattr(s, "questions", None)
    if not path or not os.path.isfile(path):
        return UNCHECKED, "No file of real questions was found, so none was asked.", []
    with open(path, encoding="utf-8") as f:
        asked = json.load(f)
    if not asked or not all(q.get("question") and q.get("expect") and isinstance(q["expect"], list) for q in asked):
        return UNCHECKED, "The file of real questions is empty or has one without a list of answers.", []
    if not s.search_by_meaning():
        return UNCHECKED, "Not tried: this setup has no search model, so it searches by exact words only.", []
    # An answer deleted or merged since the file was written is the file's gap, not a miss.
    here = [(n, q) for n, q in enumerate(asked, 1) if any(s.holds(i) for i in q["expect"])]
    if not here:
        return UNCHECKED, "None of the answers in the file of real questions is in this library any more.", []
    m = Mcp(s, "codex")
    try:
        missed = [n for n, q in here if not set(q["expect"]) & set(answers(m, q["question"], 3))]
    finally:
        m.close()
    right = len(here) - len(missed)
    s.score, s.asked = -len(missed), len(here)
    proof = ["missed: " + ", ".join("question %d" % n for n in missed)] if missed else []
    status = TRUE if not missed else NOT_YET if not right else PARTLY
    summary = "%d of %d real questions had the right item among the first 3 memories or pages." % (right, len(here))
    if len(here) < len(asked):
        summary += " %d more were not asked: their answer is no longer in the library." % (len(asked) - len(here))
    return status, summary, proof


def first_day(s):
    """What Claude Code already remembers, on an install with nothing switched on."""
    folder = os.path.join(s.home, ".claude", "projects", PROBE, "memory")
    path = s.guard(os.path.join(folder, "orchard.md"))
    os.makedirs(folder, exist_ok=True)
    with open(path, "w") as f:
        f.write("---\nname: orchard\ndescription: Orchard sign\nmetadata:\n  type: project\n---\n"
                "The Probe Orchard sign is blue.\n")

    def ours(counts):
        return any(t.get("tool") == "claude-code" and t.get("memories") for t in counts or [])

    def look():
        """The tools are read in the background: settled once nothing is being read."""
        data = s.cli_json("sources", "ai-memory")[0]
        read = data.get("import") or {}
        if ours(read.get("brought_in")) or (ours(data.get("found")) and not data.get("reading")
                                            and not (data.get("ready") and ours(read.get("waiting_by_tool")))):
            return data
        return None

    data = wait_until(look, 60)
    if not data:
        if not ours(s.cli_json("sources", "ai-memory")[0].get("found")):
            return NOT_YET, "On a new install, Wenlan did not see a memory Claude Code keeps.", []
        return UNCHECKED, "Not settled: Wenlan was still reading what Claude Code remembers after a minute.", []
    read = data.get("import") or {}
    if ours(read.get("brought_in")):
        if any("Probe Orchard sign" in c for _, c in recalled(s, "codex", "Probe Orchard sign")):
            return TRUE, "On a new install, Codex found what Claude Code already remembered.", []
        return PARTLY, "On a new install, Claude Code's own memories came in, but Codex did not find one.", []
    # With no background AI, the next conversation reads them (UX-MEM-14): is it offered this one?
    m = Mcp(s, "codex")
    try:
        text, _ = m.call("ai_memory", {"action": "read_notes"})
    finally:
        m.close()
    if "Probe Orchard sign" in (text or ""):
        return PARTLY, ("On a new install, the next Codex conversation is given what Claude Code remembers to read; "
                        "no conversation was tried."), []
    why = "" if data.get("ready") else " until background AI is switched on"
    return NOT_YET, "On a new install, what Claude Code already remembers is not shared%s." % why, []


GATED = re.compile(r'^gated: true$|"gated": ?true', re.M)


def cited_page(s, name, sentences):
    """Saves a decision and a page whose sentences all cite it: (memory id, page id)."""
    m = Mcp(s, "claude-code")
    try:
        text, err = m.call("capture", {"content": "%s opens on March 3, chosen after the harvest review." % name,
                                       "memory_type": "decision"})
        mem = re.search(r"source_memory_id: (\S+)", text or "")
        if err or not mem:
            raise RuntimeError("the decision was not saved: %s" % (text or "no reply")[:200])
        text, err = m.call("write_page", {"title": "%s opening" % name, "source_memory_ids": [mem.group(1)],
                                          "content": "\n\n".join("%s [1]" % x for x in sentences)})
        page_id = re.search(r"page_[0-9a-f-]+", text or "")
        if err or not page_id:
            raise RuntimeError("the page was not saved: %s" % (text or "no reply")[:200])
    finally:
        m.close()
    return mem.group(1), page_id.group(0)


def read_answers(claim, backed, decision=""):
    """What a careful reader answers to a Steep claim's source checks: its own test
    questions by their words, ours by `backed` (sentence -> does its source say it),
    quoting the decision we saved, so a wrong source shown confirms nothing."""
    answers = []
    for check in claim.get("code_checks") or []:
        sentence, source = check["prompt"].split("SENTENCE:\n", 1)[1].split("\n\nSOURCE:\n", 1)
        source = re.sub(r"^\[saved [0-9-]+\]\n", "", source).strip()
        ours = re.sub(r"\s*\[\d+\]", "", sentence).strip()
        yes = backed.get(ours, sentence.strip() == source)
        fact = {"fact": sentence, "quote": (decision if ours in backed else source) if yes else "NONE"}
        answers.append({"n": check["n"], "answer": json.dumps({"facts": [fact], "backed": yes})})
        if not yes:
            answers.append({"n": check["n"], "answer": json.dumps({"problem": "different"})})
    return answers


def steep_reads(s, page_id, backed, decision):
    """Finds the page in Steep's list and answers its source checks: (what Steep
    said, whether it could be tried). Another run holding the page, or the page
    changing meanwhile, gets a second try."""
    m = Mcp(s, "claude-code")
    try:
        for _ in range(2):
            cursor, found = None, False
            while not found:
                args = {"action": "list", "limit": 100}
                text, err = m.call("steep", dict(args, cursor=cursor) if cursor else args)
                if err or not text:
                    return text or "no reply", False
                work = json.loads(text)
                found = any(x["page_id"] == page_id for x in work["items"])
                cursor = work.get("next_cursor")
                if not cursor:
                    break
            if not found:
                return "the page is not on Steep's list", True
            text, err = m.call("steep", {"action": "claim", "page_id": page_id})
            if not err and text:
                claim = json.loads(text)
                text, err = m.call("steep", {"action": "judge", "token": claim["token"],
                                             "answers": read_answers(claim, backed, decision)})
            if not err and text:
                return " ".join(text.split())[:200], True
            time.sleep(5)
        return text or "no reply", False
    finally:
        m.close()


def weak_source(s):
    """A page with one sentence its source backs, one it contradicts in the same
    words, and one about something else: the last two should be marked once Steep
    had an AI tool read the source. This check answers as a careful reader would, so
    it tests Wenlan, not a model. More are backed than not, or Wenlan rightly
    refuses to save the page."""
    name = "%s vineyard" % PROBE
    sentences = ["The %s opens on March 3." % name,
                 "The %s never opens on March 3 after the harvest review." % name,
                 "Zebras prefer quiet violin lessons.",
                 "The %s opening on March 3 was chosen after the harvest review." % name,
                 "The harvest review came before the %s opening was chosen." % name]
    _, page_id = cited_page(s, name, sentences)

    def marks():
        page = s.cli_json("pages", "read", page_id)[0]["page"]
        got = [c.get("status") for c in sorted(page.get("citations") or [], key=lambda c: c.get("occurrence", 0))]
        if len(got) != len(sentences):
            raise RuntimeError("the page shows %d of %d citations" % (len(got), len(sentences)))
        return got

    before = after = marks()
    proof = ["when saved, \"%s\": %s" % x for x in zip(sentences, before)]
    # "unevaluated" shows as "source not checked yet": honest until Steep has read it.
    if "unevaluated" in before:
        backed = {x: i not in (1, 2) for i, x in enumerate(sentences)}
        said, tried = steep_reads(s, page_id, backed, "%s opens on March 3, chosen after the harvest review." % name)
        if not tried:
            return UNCHECKED, "Not tried: Steep could not read the page's sources.", proof + ["Steep: %s" % said]
        after = marks()
        proof += ["Steep: %s" % said]
        proof += ["after Steep, \"%s\": %s" % x for x in zip(sentences, after)]
    gaps = []
    if "unverified" in after[:1] + after[3:]:
        gaps.append("a sentence its source backs is marked weak")
    elif "unevaluated" in after[:1] + after[3:]:
        gaps.append("a sentence its source backs is still not checked after Steep")
    if after[1] != "unverified":
        gaps.append("a sentence that says the opposite of its source is " + (
            "shown as checked" if after[1] == "verified" else "only shown as not checked yet"))
    if after[2] != "unverified":
        gaps.append("a sentence about something else is not marked")
    if gaps:
        return NOT_YET if len(gaps) > 1 else PARTLY, "Source check: " + "; ".join(gaps) + ".", proof
    return TRUE, "Two sentences their source does not support were marked, and the three it backs were not.", proof


def page_catches_up(s):
    """Another tool replaces a decision; the page that cites it must not go on
    showing the old answer unflagged."""
    name = "%s mill" % PROBE
    mem, page_id = cited_page(s, name, ["The %s opens on March 3." % name])

    def look():
        page = s.cli_json("pages", "read", page_id)[0]["page"]
        if "April 9" in page["content"] and "March 3" not in page["content"]:
            return "updated"
        return "flagged" if page.get("stale_reason") or page.get("pending_rebuild") else None

    if look():
        return UNCHECKED, "Not tried: the page was flagged before its decision changed.", []
    m = Mcp(s, "codex")
    try:
        text, err = m.call("capture", {"content": "%s opens on April 9, moved because of rain." % name,
                                       "memory_type": "decision", "supersedes": mem})
    finally:
        m.close()
    if err or "source_memory_id" not in (text or ""):
        raise RuntimeError("the new decision was not saved: %s" % (text or "no reply")[:200])
    if GATED.search(text):
        return UNCHECKED, "Not tried: the new decision waits for a review on this setup.", []
    got = wait_until(look, 20)
    proof = ["Claude Code's page cited a decision; Codex replaced the decision; the page is %s" % (got or "unchanged")]
    if got == "flagged":
        m = Mcp(s, "codex")
        try:
            hit = [h for hits in recall_lists(m, "%s opening" % name) for h in hits if h.get("source_id") == page_id]
        finally:
            m.close()
        if not hit:
            return PARTLY, "A page whose decision was replaced was flagged, but another tool's lookup did not bring it back.", proof
        if not (hit[0].get("waiting_for_update") and hit[0].get("updated")) and look() == "flagged":
            return PARTLY, "A page whose decision was replaced was flagged, but another tool's lookup did not say so with its day.", proof
        proof.append("Codex's lookup gives the page's day and says it waits for an update")
    if got:
        return TRUE, "A page whose decision was replaced from another tool was %s." % got, proof
    return NOT_YET, "A page kept the old answer, unflagged, after its decision was replaced.", proof


class StandInWriter(http.server.BaseHTTPRequestHandler):
    """Answers as a careful page writer would."""
    topic, grouped = "", False

    def log_message(self, *args):
        pass

    def do_POST(self):
        sent = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        system, asked = "\n".join(m["content"] for m in sent["messages"][:-1]), sent["messages"][-1]["content"]
        text = "{}"
        if "TOPIC:" in system and "ITEMS:" in system:
            ids = [l.split()[2] for l in asked.splitlines() if l.startswith("- id ") and self.topic in l]
            type(self).grouped |= len(ids) == 2
            text = "TOPIC: %s\nITEMS: %s" % (self.topic, ", ".join(ids))
        elif "SOURCES:" in system:
            text = "SOURCES: 1, 2"
        elif self.topic in asked and "[1]" in asked:
            said = re.findall(r"The %s [^\n]*?\." % re.escape(self.topic), asked)
            text = "\n\n".join("%s [%d]" % (x, n) for n, x in enumerate(dict.fromkeys(said), 1))
        reply = json.dumps({"id": "x", "object": "chat.completion", "model": "stand-in", "choices": [
            {"index": 0, "finish_reason": "stop", "message": {"role": "assistant", "content": text}}],
            "usage": {"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2}}).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(reply)))
        self.end_headers()
        self.wfile.write(reply)


def no_page(grouped, gates):
    """Why no page came. `gates`: sample time -> whether background work could start, from
    when the notes were due. Busy only when the background itself said so."""
    if grouped:
        return NOT_YET, "The background picked up two related notes but never saved their page."
    if sum(gates.values()) < 3 and not all(gates.values()):
        return UNCHECKED, "Not tried: the background waits while the computer is in use or busy, and it was for 20 minutes."
    return NOT_YET, "Nothing held the background back, but it never started on two related notes."


def background_page(s):
    """Two related notes and a stand-in model: once nothing is saved for ten minutes, the
    background must turn them into a page. Runs last: it changes which model Wenlan uses."""
    name = "%s kiln" % PROBE
    StandInWriter.topic, StandInWriter.grouped = name, False
    gates = {}
    model = http.server.ThreadingHTTPServer(("127.0.0.1", 0), StandInWriter)
    threading.Thread(target=model.serve_forever, daemon=True).start()
    try:
        config = {"external_llm_endpoint": "http://127.0.0.1:%d/v1" % model.server_port,
                  "external_llm_model": "stand-in", "everyday_source": "external",
                  "synthesis_source": "external", "background_ai_enabled": True}
        ask = urllib.request.Request(s.env["WENLAN_HOST"] + "/api/config", json.dumps(config).encode(),
                                     {"Content-Type": "application/json"}, method="PUT")
        urllib.request.urlopen(ask, timeout=60).close()
        m = Mcp(s, "claude-code")
        try:
            for fact in ("fires at nine hundred degrees for the first load.", "cools for a full day before it opens."):
                text, err = m.call("capture", {"content": "The %s %s" % (name, fact)})
                if err or "source_memory_id" not in (text or ""):
                    raise RuntimeError("a note was not saved: %s" % (text or "no reply")[:200])
        finally:
            m.close()

        quiet_from = time.time() + 11 * 60

        def read(path):
            with urllib.request.urlopen(s.env["WENLAN_HOST"] + path, timeout=30) as got:
                return json.load(got)

        def written():
            gate = read("/api/ambient/status")
            if (gate.get("idle_gate_sampled_at_epoch") or 0) > quiet_from:
                gates[gate["idle_gate_sampled_at_epoch"]] = gate["idle_gate_admitted"]
            return [p for p in read("/api/pages")["pages"] if p["title"] == name]

        page = wait_until(written, 20 * 60)
    finally:
        model.shutdown()
        model.server_close()
    proof = ["two related notes from Claude Code, a stand-in model, then nothing saved for up to 20 minutes"]
    if page and len(page[0].get("source_memory_ids") or []) == 2:
        return TRUE, "Two related notes became one page in the background, citing both.", proof
    if page:
        return PARTLY, "The background wrote a page, but it does not cite both notes.", proof
    return no_page(StandInWriter.grouped, gates) + (proof,)



def page_back(s):
    """An AI tool spoils a page: the change is named, the earlier version comes back
    with its source, and once locked the page keeps its text."""
    name = "%s bakery" % PROBE
    good = "The %s opens on March 3." % name
    mem, page_id = cited_page(s, name, [good])

    def read():
        return s.cli_json("pages", "read", page_id)[0]["page"]

    def spoil(m):
        text, err = m.call("write_page", {"page_id": page_id, "title": "%s opening" % name, "content": "Spoiled.",
                                          "source_memory_ids": [mem], "expected_version": read()["version"]})
        if err or text is None:
            raise RuntimeError("the page write failed: %s" % (text or "no reply")[:200])
        return text

    def text_and_links(page):
        # A restored link waits to be checked again ("unevaluated"); only a bad mark is a fault.
        return page["content"], [(c.get("occurrence"), c.get("locator"), c.get("status") == "unverified")
                                 for c in page["citations"]]

    first = read()
    if not first["citations"]:
        raise RuntimeError("the page was saved without its citation")
    gaps, proof = [], []
    m = Mcp(s, "codex")
    try:
        if GATED.search(spoil(m)) or "Spoiled." not in read()["content"]:
            return UNCHECKED, "Not tried: an AI tool's change to an unlocked page did not land on this setup.", []
        latest = s.cli_json("pages", "history", page_id)[0]["history"][0]
        proof.append("history names %s" % latest.get("agent"))
        if latest.get("agent") != "codex":
            gaps.append("the history does not say which tool changed the page")
        s.cli_json("pages", "restore", page_id, str(first["version"]))
        back = read()
        if text_and_links(back) != text_and_links(first):
            gaps.append("the earlier version did not come back with its source")
        s.cli_json("pages", "lock", page_id)
        kept = back["content"]
        waits = GATED.search(spoil(m))
        if read()["content"] != kept:
            gaps.append("an AI tool changed a locked page")
        elif not waits:
            gaps.append("a change to a locked page was dropped instead of waiting for you")
    finally:
        m.close()
    if gaps:
        return NOT_YET, "Going back: " + "; ".join(gaps) + ".", proof
    return TRUE, ("An AI tool's change to a page was named and undone, and once the page was locked "
                  "the next change waited for your OK."), proof


def asked_line(m):
    """The first question Wenlan put to the person in the tool, on one line."""
    q = (m.asked[0].get("params") or {}).get("message", "") if m.asked else ""
    return " ".join(q.split())


def confirm_in_tool(s):
    """A plain AI rule change goes on at once and says Undo; a question that only
    the person may answer is put to them inside the AI tool. Questions are never
    answered here: the connection is closed, and the question must still wait."""
    proof, gaps, linked = [], [], False
    waiting_before = s.review_items()

    def propose(m, line):
        text, err = m.call("read_personal_rules", {"layer": "shared"})
        shared = json.loads(text.split("\n")[0]) if text and not err else {}
        if not shared.get("text"):
            return None, None, False
        text, err = m.call("propose_personal_rules", {"edits": [{"layer": "shared",
                                                                "text": shared["text"].rstrip("\n") + "\n" + line + "\n"}]},
                           wait=60)
        plan = {}
        if text and not err:
            try:
                plan = json.loads(text.split("\n")[0])
            except ValueError:
                pass
        return text, plan, err

    plain = None  # how the plain change went: "applied", "asked", or None when not tried
    m = Mcp(s, "claude-code")
    try:
        text, plan, err = propose(m, "- %s in-tool: name the file you changed." % PROBE)
        if plan is None:
            proof.append("no shared rules could be read, so a plain change was not tried")
        elif m.asked:
            plain = "asked"
            proof.append("Claude Code added one line through `propose_personal_rules`; the tool asked the person: "
                         "\"%s\" (closed unanswered)" % asked_line(m)[:200])
            if not waiting_before:
                gaps.append("a plain rule change from the AI tool asked the person instead of going on")
        elif err or text is None:
            gaps.append("a plain rule change from the AI tool failed: %s" % " ".join((text or "no reply").split())[:160])
        else:
            proof.append("Claude Code added one line through `propose_personal_rules`: %s"
                         % " ".join((plan.get("told") or text).split())[:200])
            if not plan.get("applied"):
                gaps.append("a plain rule change from the AI tool waits for the person, with no question in the tool")
            else:
                plain = "applied"
                if "undo" not in (plan.get("told") or "").lower():
                    gaps.append("a plain rule change went on without offering Undo")
    finally:
        m.close()
    # A question only the person may answer: one the setup holds, or one made here
    # by editing a tool's rule file by hand (which asks today, see edit_rule).
    waiting = s.review_items()
    if not waiting:
        path = os.path.join(s.home, CLAUDE_RULES)
        if os.path.isfile(path):
            with open(s.guard(path), "a") as f:
                f.write("\n## %s guard\n- Never push to main.\n" % PROBE)
            s.status(sync=True)
            waiting = s.review_items()
            proof.append("added a `## %s guard` group to Claude Code's rule file by hand" % PROBE)
    if not waiting:
        if gaps:
            return PARTLY, "Asking inside the AI tool: " + "; ".join(gaps) + ".", proof
        if plain is None:
            return UNCHECKED, "Not tried: no shared rules to change and no question for the person.", proof
        return PARTLY, ("A plain rule change from the AI tool %s; no question only the person may answer "
                        "could be made, so asking inside the tool was not tried."
                        % ("went on at once with Undo" if plain == "applied" else "asked inside the tool")), proof
    card = waiting[0].get("card") or {}
    proof.append("%d question(s) wait for the person in `wenlan rules review`, e.g. \"%s\""
                 % (len(waiting), card.get("reason", waiting[0].get("kind", ""))))
    m = Mcp(s, "claude-code")
    try:
        text, err = m.call("ask_to_sync_rules", {}, wait=30)
        if m.asked:
            q = asked_line(m)
            proof.append("`ask_to_sync_rules` put it to the person: \"%s\" (closed unanswered)" % q[:200])
            if re.search(r"\b[0-9a-f]{16,}\b|/\.\w+/", q):
                gaps.append("the in-tool question shows ids or paths")
        elif text and not err and "This question can't be shown whole here." in text and re.search(
                r"Open http://\S+/#/rule-change/\S+", text):
            # Longer than the tool's box can show whole: by design it is never
            # asked there, and the person gets a link that opens it (UX-CHAT-25).
            linked = True
            proof.append("`ask_to_sync_rules` gave a link to it: %s" % " ".join(text.split())[:400])
        else:
            proof.append("`ask_to_sync_rules` answered: %s" % " ".join((text or "nothing within 30 s").split())[:200])
            gaps.append("%d question(s) wait in the terminal and the app, but the AI tool %s" % (
                len(waiting), "says nothing waits" if text and "No rule change is waiting" in text
                else "cannot put them to the person"))
    finally:
        m.close()  # never answers: the question is closed unanswered
    # While a question waits, an AI change must ask in the tool or say what to do.
    m = Mcp(s, "claude-code")
    try:
        text, plan, err = propose(m, "- %s while waiting." % PROBE)
        if m.asked:
            proof.append("while it waits, Claude Code's next rule change asked in the tool: \"%s\" (closed unanswered)"
                         % asked_line(m)[:200])
        elif plan is not None:
            proof.append("while it waits, Claude Code's next rule change got: %s"
                         % " ".join(((plan or {}).get("told") or text or "no reply").split())[:200])
            if err and re.search(r"daemon|did not return", text or "", re.I):
                gaps.append("while a question waits, the AI tool's rule change fails with \"%s\""
                            % " ".join(text.split())[:120])
    finally:
        m.close()
    if not ({i.get("id") for i in s.review_items()} & {i.get("id") for i in waiting}):
        gaps.append("the waiting question went away though nobody answered it")
    # A question the person can't be asked inside the tool breaks the line itself.
    severe = [g for g in gaps if "wait in the terminal and the app" in g or "went away" in g]
    if gaps:
        return (NOT_YET if severe or len(gaps) >= 2 else PARTLY), "Asking inside the AI tool: " + "; ".join(gaps) + ".", proof
    if linked:
        return PARTLY, ("A question only the person may answer is too long for the AI tool's box, so the tool "
                        "gave a link to it in Wenlan instead of asking."), proof
    if plain is None:
        return PARTLY, ("Questions only the person may answer were put to them inside the tool; "
                        "a plain rule change could not be tried."), proof
    return TRUE, ("A plain rule change from the AI tool %s, and the questions only the person may answer "
                  "were put to them inside the tool." % ("went on with Undo" if plain == "applied"
                                                         else "asked inside the tool while others waited")), proof


JOURNEYS = {
    "every_tool": every_tool, "asks": asks, "who_set_it": who_set_it, "rules_from_you": rules_from_you, "keys": keys,
    "add_rule": add_rule, "edit_rule": edit_rule, "add_skill": add_skill, "differ_skill": differ_skill,
    "one_card_per_skill": one_card_per_skill, "skill_two_names": skill_two_names,
    "web_back_once": web_back_once, "web_shown_once": web_shown_once, "web_recent_all": web_recent_all,
    "project": project, "need_you": need_you, "web_tiles_once": web_tiles_once,
    "web_refresh_same": web_refresh_same, "web_sidebar_even": web_sidebar_even,
    "web_counts_once": web_counts_once, "web_skills_loading": web_skills_loading,
    "memory_private": memory_private, "confirm_in_tool": confirm_in_tool,
    "team_reach": team_reach, "team_lock": team_lock,
    "first_day": first_day, "real_answers": real_answers, "weak_source": weak_source, "page_catches_up": page_catches_up, "background_page": background_page,
    "page_back": page_back, "opens_again": opens_again,
}
# Only on a fresh setup with a scratch teammate: a copy of a real setup never gets a team.
TEAM_ONLY = ("team_reach", "team_lock")
# Tried on one setup only: a new install, or the copy the questions belong to.
ONE_SETUP = {"first_day": "fresh", "opens_again": "fresh", "background_page": "fresh", "real_answers": "your-setup"}
# Read-only looks first, then the steps that change the setup.
def links_outside(home, root):
    """Links under home whose real place is outside root: (link, real target)."""
    root = os.path.realpath(root)
    found = []
    for dirpath, dirnames, filenames in os.walk(home):
        for name in dirnames + filenames:
            full = os.path.join(dirpath, name)
            if os.path.islink(full):
                real = os.path.realpath(full)
                if not (real == root or real.startswith(root + os.sep)):
                    found.append((full, real))
    return found


# The skill-card journeys run after asks: the cards they make on purpose are not questions the journeys raised.
RUN_ORDER = ["need_you", "first_day", "real_answers", "every_tool", "keys", "add_rule", "edit_rule", "add_skill", "differ_skill", "asks", "who_set_it",
             "rules_from_you", "one_card_per_skill", "skill_two_names", "project", "web_back_once", "web_shown_once", "web_recent_all",
             "web_tiles_once", "web_refresh_same", "web_sidebar_even", "web_counts_once",
             "web_skills_loading", "confirm_in_tool", "memory_private", "weak_source", "page_catches_up", "page_back", "opens_again", "team_reach", "team_lock", "background_page"]


def run(args):
    s = Setup(args.env)
    s.web_from = args.web_from
    s.questions = args.questions
    s.setup_name = args.setup
    s.no_model = args.no_model
    s.web_shots = os.path.join(args.out, "%s-screens" % args.setup) if args.web_from else None
    # A second scratch setup on a scratch team this setup hosts (fresh runs only).
    s.member_expected = bool(args.member_env)
    s.member_setup = None
    if args.member_env:
        try:
            s.member_setup = Setup(args.member_env)
        except (Exception, SystemExit) as e:
            print("member: the scratch teammate is not usable: %s" % str(e)[:300])
    results = {}
    outside = links_outside(s.root, s.root)
    for name in RUN_ORDER:
        if name in TEAM_ONLY and not s.member_expected:
            continue
        if ONE_SETUP.get(name, args.setup) != args.setup:
            continue
        if outside:
            results[name] = {"status": UNCHECKED, "proof": [os.path.relpath(l, s.root) for l, _ in outside[:10]],
                             "summary": "Not tried: the copy still links to %d real place(s) outside it, and "
                                        "nothing may write there." % len(outside)}
            print("%-18s %-9s %s" % (name, UNCHECKED, results[name]["summary"]))
            continue
        try:
            status, summary, proof = JOURNEYS[name](s)
        except Exception as e:  # a broken step is unchecked, never a pass
            status, summary, proof = UNCHECKED, "The check itself failed: %s" % str(e)[:300], []
        results[name] = {"status": status, "summary": summary, "proof": proof}
        if hasattr(s, "score"):
            results[name].update(score=s.score, asked=s.__dict__.pop("asked", 0))
            del s.score
        print("%-18s %-9s %s" % (name, status, summary))
    os.makedirs(args.out, exist_ok=True)
    out = {"setup": args.setup, "at": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
           "journeys": results}
    with open(os.path.join(args.out, "%s.json" % args.setup), "w") as f:
        json.dump(out, f, indent=1)


# ---------------------------------------------------------------- the page

def worst(statuses):
    statuses = [x for x in statuses if x]
    if not statuses:
        return UNCHECKED
    if all(x == TRUE for x in statuses):
        return TRUE
    if any(x == NOT_YET for x in statuses) and not any(x == TRUE for x in statuses):
        return NOT_YET
    if all(x == UNCHECKED for x in statuses):
        return UNCHECKED
    return PARTLY if any(x in (TRUE, PARTLY) for x in statuses) else NOT_YET


# Lines whose failure means something private got out, so no other result softens them.
PRIVATE = ("keys", "memory-private")


def strict(rows):
    """The worst of some lines, where a private one that broke decides alone."""
    if any(r["status"] == NOT_YET and r["id"] in PRIVATE for r in rows):
        return NOT_YET
    return worst([r["status"] for r in rows])


def right(result):
    return result.get("score", 0) + result.get("asked", 0)


def past_nights(out, until=None):
    """Per setup, each check's last real result on the posted nights before out (or before
    the folder time `until`), and the checks the last of those nights still ran."""
    last, ran = {}, {}
    for p in sorted(glob.glob(os.path.join(os.path.dirname(os.path.abspath(out)), "*", "scorecard.json"))):
        night = os.path.dirname(p)
        if night >= os.path.abspath(out) or (until and os.path.basename(night) >= until):
            continue
        # A run by hand says nothing about main, and a night whose marks never went out
        # told nobody: what it found is still news.
        if not os.path.exists(os.path.join(night, "posted")):
            continue
        try:
            with open(p) as f:
                seen_by = json.load(f).get("journeys") or {}
        except (OSError, ValueError):
            continue  # one damaged file never stops the nights after it
        for setup, seen in seen_by.items():
            last.setdefault(setup, {}).update((c, x) for c, x in seen.items() if x["status"] != UNCHECKED)
            ran[setup] = {c for c, x in seen.items() if x["status"] in (TRUE, PARTLY)}
    return last, ran


def fell(before, now):
    """Whether a real result is worse than an earlier one."""
    rank = [NOT_YET, PARTLY, TRUE]
    lower = (rank.index(now["status"]) < rank.index(before["status"])
             or now.get("score", 1) < before.get("score", now.get("score", 1)))
    # New questions may miss more: that is not worse unless fewer were right.
    if lower and now.get("asked") and before.get("asked"):
        return right(now) < right(before)
    return lower


def was_busy(check, result):
    """The background waits while someone uses the computer or it is busy: that says nothing
    about Wenlan, so it is shown, but is not worse and stops no release. A check that
    itself failed still counts."""
    return (check == "background_page" and result["status"] == UNCHECKED
            and result.get("summary", "").startswith("Not tried: the background waits"))


def got_worse(runs, out):
    """Checks that did better the last time a posted night tried them, that the night
    before still ran, or that count more misses or leaks: the ids of their lines."""
    last, ran = past_nights(out)
    worse = set()
    for r in runs:
        for c, j in r["journeys"].items():
            if was_busy(c, j):
                continue
            before = last.get(r["setup"], {}).get(c)
            if c in ran.get(r["setup"], ()) if j["status"] == UNCHECKED else before and fell(before, j):
                worse.add(c)
    return lines_of(worse)


def tried(runs, setup):
    """One setup's results, or None when nothing could be tried there."""
    for r in runs:
        if r["setup"] == setup and any(j["status"] != UNCHECKED for j in r["journeys"].values()):
            return r["journeys"]
    return None


def since_release(runs, expected, before, nights, same=None):
    """What stops a release (docs/RELEASING.md, "The release stop"): the lines of a promise
    that got worse than the last release, and those whose check has no result now or nothing
    to compare a flawed one with. `before` holds the last release's own runs of these same
    checks. A setup it could not run (an old build cannot open a newer library) goes by `same`
    (its runs, this build's runs) on one older library that both open, so that a change in the
    library is not taken for a worse build; without them, by the posted `nights` before it.
    A line with no check never stops one."""
    now = {r["setup"]: r["journeys"] for r in runs}
    then = {r["setup"]: r["journeys"] for r in before
            if any(j["status"] != UNCHECKED for j in r["journeys"].values())}
    private = {c for x in LINES if x["id"] in PRIVATE for c in x["checks"]}
    worse, not_run = set(), set()
    for setup in expected:
        old, new = then.get(setup), now.get(setup, {})
        older = not old and same and tried(same[0], setup)
        if older:  # a build that could not open that library either has no results: never a pass
            old, new = older, tried(same[1], setup) or {}
        old = old or nights.get(setup, {})
        for c in {c for x in LINES for c in x["checks"]}:
            if ONE_SETUP.get(c, setup) != setup or (c in TEAM_ONLY and setup != "fresh"):
                continue
            j = now.get(setup, {}).get(c)
            if j and was_busy(c, j):
                continue
            b, night = old.get(c), nights.get(setup, {}).get(c)
            if not j or j["status"] == UNCHECKED:
                # A setup may lack what a check needs (two AI tools, say): then the last
                # release has no result there either, and the other setup's one counts.
                elsewhere = any(x.get(c, {}).get("status", UNCHECKED) != UNCHECKED for x in now.values())
                if (b and b["status"] != UNCHECKED) or (older and night) or not elsewhere:
                    not_run.add(c)
            elif b and b["status"] != UNCHECKED:
                n = new.get(c)
                if not n or n["status"] == UNCHECKED:
                    not_run.add(c)
                elif fell(b, n):
                    worse.add(c)
                # Today's library is excused only for a flaw this build shows on the older one
                # too, and never when something private got out.
                elif older and (fell(b, j) or night and fell(night, j) if c in private
                                else fell(n, j) and fell(night or b, j)):
                    worse.add(c)
            elif j["status"] != TRUE:
                not_run.add(c)
    return lines_of(worse), lines_of(not_run)


def screens_seen(runs):
    """Whether any setup's web screens gave a result."""
    return any(c.startswith("web_") and j["status"] != UNCHECKED for r in runs for c, j in r["journeys"].items())


def release_mark(worse, not_run, since, screens=True):
    """The `product-check/release` mark: (green, text). GitHub keeps 140 characters, so ids
    that do not fit go by a fingerprint: a signature must cover all of them. No promise rests
    on the screens, so not looking at them stops nothing, but the mark says it."""
    parts = ["%d %s: %s" % (len(ids), word, ", ".join(ids))
             for word, ids in (("worse", worse), ("not checked", not_run)) if ids]
    text, tail = "; ".join(parts) or "nothing worse", " since " + since
    if not screens:
        text += " (no screen looked at)"
    if len(text + tail) > 140:
        tail = "... %s%s" % (hashlib.sha256(text.encode()).hexdigest()[:12], tail)
        text = text[:140 - len(tail)]
    return not parts, text + tail


def lines_of(journeys):
    """The ids of the lines these checks belong to; a check of a past problem has none
    and goes by its own name."""
    journeys = set(journeys)
    loose = journeys - {c for x in LINES for c in x["checks"]}
    return [x["id"] for x in LINES if journeys & set(x["checks"])] + sorted(loose)


def line_status(line, runs, missing=()):
    per = []
    for r in runs:
        got = [r["journeys"].get(c, {}).get("status") for c in line["checks"]]
        # A setup that ran none of them on purpose (team checks need a scratch team) does not count.
        skipped = not any(got) and all(c in TEAM_ONLY or c in ONE_SETUP for c in line["checks"])
        per.append(worst(got) if line["checks"] and not skipped else None)
    # A setup that should have run and did not leaves every line unchecked there.
    # (one that never tries the line does not count there either).
    per += [UNCHECKED if any(ONE_SETUP.get(c, x) == x for c in line["checks"]) else None for x in missing]
    return per


def runs_in(out):
    runs = []
    for p in sorted(glob.glob(os.path.join(out, "*.json"))):
        if os.path.basename(p) == "scorecard.json":
            continue
        runs.append(json.load(open(p)))
    return runs


def page(args):
    runs = runs_in(args.out)
    expected = [x for x in (args.expect or "").split(",") if x]
    absent = [x for x in expected if x not in [r["setup"] for r in runs]]
    # A setup that ran but could try nothing (links out, daemon gone) did not run either.
    empty = [r["setup"] for r in runs if r["journeys"] and all(
        j["status"] == UNCHECKED for j in r["journeys"].values())]
    missing = absent + empty
    catches = json.load(open(args.catches)) if args.catches and os.path.isfile(args.catches) else []
    today = args.date or datetime.date.today().isoformat()
    rows = []
    for line in LINES:
        per = line_status(line, runs, absent)
        # Broken on one setup is broken: a good result on the other does not halve it.
        overall = NOT_YET if NOT_YET in per else worst(per) if line["checks"] else UNCHECKED
        notes = []
        for r in runs:
            for c in line["checks"]:
                j = r["journeys"].get(c)
                if j and j["status"] != TRUE:
                    notes.append("%s: %s" % (r["setup"], j["summary"]))
        if not line["checks"]:
            notes.append(line.get("why", ""))
        elif runs and per and all(x is None for x in per):
            notes.append("No setup tonight ran its checks (team checks need a scratch teammate, a new user's check a fresh setup, "
                         "real questions the copy of your setup).")
        rows.append({"id": line["id"], "promise": line["promise"], "text": line["text"], "status": overall,
                     "per_setup": dict(zip([r["setup"] for r in runs] + absent, per)), "notes": notes})
    counts = dict((k, sum(1 for r in rows if r["status"] == k)) for k in ORDER)
    promises = []
    for p in PROMISES:
        mine = [r for r in rows if r["promise"] == p["promise"]]
        promises.append(dict(p, status=strict(mine), checks=len(mine),
                             unchecked=sum(1 for r in mine if r["status"] == UNCHECKED)))
    by_id = dict((r["id"], r) for r in rows)
    stories = [{"story": x["story"], "text": x["text"], "status": strict([by_id[i] for i in x["lines"]])}
               for x in STORIES]
    unmapped = [c for c in catches if not c.get("check")]
    md = ["# Nightly product check, %s" % today, ""]
    md.append("%d of %d promises kept as far as checked, %d partly, %d not yet, %d not checked."
              % tuple([sum(1 for p in promises if p["status"] == TRUE), len(promises)]
                      + [sum(1 for p in promises if p["status"] == k) for k in (PARTLY, NOT_YET, UNCHECKED)]))
    broken = lines_of(c for r in runs for c, j in r["journeys"].items() if j["status"] == NOT_YET)
    worse = got_worse(runs, args.out)
    if worse:
        said = dict((r["id"], r["text"]) for r in rows)
        md += ["", "**Worse than last time:** " + " ".join(said.get(x, x.replace("_", " ") + ".") for x in worse)]
    if missing:
        md.append("")
        md.append("**Could not run on: %s.** Those lines are not checked tonight." % ", ".join(missing))
    md.append("")
    names = {TRUE: "Kept", PARTLY: "Partly", NOT_YET: "Not yet", UNCHECKED: "Not checked"}
    for p in sorted(promises, key=lambda p: ORDER.index(p["status"])):
        md.append("- **%s** %s" % (names[p["status"]], p["text"]))
        for r in sorted((r for r in rows if r["promise"] == p["promise"]), key=lambda r: ORDER.index(r["status"])):
            md.append("  - %s: %s" % ("True" if r["status"] == TRUE else names[r["status"]], r["text"]))
            md += ["    - %s" % n for n in r["notes"] if n]
    md.append("")
    md.append("Your stories:")
    md += ["- %s: %s" % ("True" if x["status"] == TRUE else names[x["status"]], x["text"]) for x in stories]
    md.append("")
    md.append("Your catches with a permanent check: %d of %d." % (len(catches) - len(unmapped), len(catches)))
    red = sum(1 for c in catches if c.get("seen_red"))
    md.append("Seen to fail on a release that had the problem, or with it put back by hand: %d of those %d." % (red, len(catches) - len(unmapped)))
    for c in catches:
        if c.get("check"):
            got = [r["journeys"].get(c["check"], {}).get("status") for r in runs]
            if NOT_YET in got or PARTLY in got:
                md.append("- Still happens: %s (%s)" % (c["catch"], c["date"]))
            elif not got or all(x in (None, UNCHECKED) for x in got):
                md.append("- Not tried tonight: %s (%s)" % (c["catch"], c["date"]))
    for c in unmapped:
        md.append("- No check yet: %s (%s)%s" % (c["catch"], c["date"], ". " + c["why"] if c.get("why") else ""))
    md.append("")
    md.append("How each was tried: %s" % ", ".join("%s at %s" % (r["setup"], r["at"]) for r in runs))
    release = None
    if args.since:
        green, text = release_mark(*since_release(runs, expected, runs_in(args.before),
                                                  past_nights(args.out, args.since_time)[0],
                                                  [runs_in(x) for x in args.same_library] if args.same_library else None),
                                   args.since,
                                   screens_seen(runs))
        release = {"green": green, "text": text}
        md += ["", "Next release: %s." % text]
    with open(os.path.join(args.out, "scorecard.md"), "w") as f:
        f.write("\n".join(md) + "\n")
    with open(os.path.join(args.out, "scorecard.json"), "w") as f:
        json.dump({"date": today, "counts": counts, "promises": promises, "stories": stories, "lines": rows, "missing_setups": missing,
                   "broken": broken, "worse": worse, "release": release,
                   "journeys": {r["setup"]: {c: {k: j[k] for k in ("status", "score", "asked") if k in j}
                                             for c, j in r["journeys"].items()} for r in runs},
                   "catches_total": len(catches), "catches_unchecked": len(unmapped)}, f, indent=1)
    print("\n".join(md))


# ---------------------------------------------------------------- the look judge

JUDGE_PROMPT = """You are judging how Wenlan's web screens look and read, the way its maintainer
would on first sight. The screenshots attached were taken tonight on scratch copies of a
fresh setup and of his real setup. The code checks already decided pass or fail; you
only add what a code check cannot see. Look for, and name only what you actually see:
- borders or contrast louder than the screens around them;
- a number, cap or count on screen that looks invented ("at most 3", "show 4");
- internal ids, file paths, jargon, one tool's name in copy meant for any tool, "Untitled";
- English that wraps or is cut off;
- clutter: something on a screen the person does not need there;
- the same thing shown or asked twice.
Answer in plain English, at most 8 numbered lines, each "<screenshot name>: <what is wrong>".
If nothing is wrong, answer exactly: Nothing found.
"""


def find_codex():
    import shutil
    for c in (shutil.which("codex"), "/opt/homebrew/bin/codex", "/usr/local/bin/codex"):
        if c and os.path.isfile(c) and os.access(c, os.X_OK):
            return c
    return None


def codex_model():
    """The model Codex uses by default: the top-level `model` in its config, not a profile's."""
    home = os.environ.get("CODEX_HOME") or os.path.expanduser("~/.codex")
    try:
        text = open(os.path.join(home, "config.toml"), encoding="utf-8", errors="replace").read()
    except OSError:
        return ""
    top = re.split(r"^\s*\[", text, maxsplit=1, flags=re.M)[0]
    m = re.search(r'''^\s*model\s*=\s*["']([^"']+)["']''', top, re.M)
    return m.group(1) if m else ""


def judge(args):
    """Asks a model (Astra through Codex, by default) to look at tonight's screenshots
    and adds its notes to the page. Never changes a pass or fail; whatever goes wrong,
    the page says the look was not judged."""
    model = args.model or os.environ.get("PRODUCT_CHECK_JUDGE_MODEL", "")
    try:
        head = "## Look and wording (%s; notes, not pass or fail)" % (model or codex_model() or "Codex's default model")
        body = judge_body(args, model)
    except Exception:  # never leave the page without its look section
        head, body = "## Look and wording", "Not judged: the look check itself failed."
    with open(os.path.join(args.out, "scorecard.md"), "a") as f:
        f.write("\n%s\n\n%s\n" % (head, body))
    print(body)


def judge_body(args, model):
    import signal
    shots = sorted(glob.glob(os.path.join(args.out, "*-screens", "*.png")))
    codex = find_codex()
    if not shots:
        return "Not judged: no screenshots were taken tonight."
    if not codex:
        return "Not judged: Codex is not installed here."
    answer = os.path.join(args.out, "judge.md")
    if os.path.exists(answer):
        os.remove(answer)  # an earlier answer must never stand in for tonight's
    # The sandbox does not cover the apps and plugins of the person's ChatGPT account, or saved
    # rules that let a command run outside it.
    cmd = [codex, "exec", "--disable", "apps", "--disable", "plugins", "--disable", "remote_plugin",
           "--disable", "tool_suggest", "--ignore-user-config", "--ignore-rules",
           "-c", 'model_reasoning_effort="high"',
           "--sandbox", "read-only", "--skip-git-repo-check", "-C", args.out,
           "--output-last-message", answer]
    model = model or codex_model()  # their config, which names it, is not read
    if model:
        cmd += ["-m", model]
    for p in shots:
        cmd += ["-i", p]
    # `-i` takes every value up to the next flag: `--` ends it, so the prompt stays the prompt.
    cmd += ["--", JUDGE_PROMPT + "\nScreenshots: " + ", ".join(
        "%s/%s" % (os.path.basename(os.path.dirname(p)), os.path.basename(p)) for p in shots)]
    with open(os.devnull) as nul:
        proc = subprocess.Popen(cmd, stdin=nul, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                                start_new_session=True)
        try:
            code = proc.wait(timeout=args.timeout)
        except subprocess.TimeoutExpired:
            os.killpg(proc.pid, signal.SIGKILL)  # the whole group: a wrapper's child too
            proc.wait()
            return "Not judged: it took longer than %d minutes." % (args.timeout // 60)
    text = open(answer, encoding="utf-8", errors="replace").read().strip() if os.path.isfile(answer) else ""
    if code != 0 or not text:
        return "Not judged: Codex stopped without an answer (exit %d)." % code
    return text


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = ap.add_subparsers(dest="cmd")
    r = sub.add_parser("run")
    r.add_argument("--env", required=True)
    r.add_argument("--setup", required=True, help="a name for this setup, e.g. fresh or your-setup")
    r.add_argument("--out", required=True)
    r.add_argument("--member-env", help="a second scratch setup's scratch.env: it joins a scratch team this setup starts")
    r.add_argument("--no-model", help="a sealed scratch setup without a search model, for opens_again")
    r.add_argument("--questions", help="a private JSON list of {question, expect: [ids]} for real_answers")
    r.add_argument("--web-from", help="a checkout whose node_modules holds Playwright, for the web_* journeys")
    p = sub.add_parser("page")
    p.add_argument("--out", required=True)
    p.add_argument("--catches")
    p.add_argument("--expect", help="comma-separated setup names that should have run")
    p.add_argument("--date")
    p.add_argument("--since", help="the last release, e.g. v0.0.0: also says whether the next one may go out")
    p.add_argument("--before", help="with --since: the results of this check on that release's own build")
    p.add_argument("--same-library", nargs=2, metavar=("OLD", "NEW"),
                   help="with --since: both builds' results on one older library, when that release cannot open today's")
    p.add_argument("--since-time", help="with --since: when it was made, as results folders are named")
    j = sub.add_parser("judge")
    j.add_argument("--out", required=True)
    j.add_argument("--model", help="default: PRODUCT_CHECK_JUDGE_MODEL, else Codex's own default")
    j.add_argument("--timeout", type=int, default=1200)
    args = ap.parse_args(argv)
    if args.cmd == "run":
        run(args)
    elif args.cmd == "page":
        page(args)
    elif args.cmd == "judge":
        judge(args)
    else:
        ap.print_help()
        return 2
    return 0


if __name__ == "__main__":
    sys.exit(main())
