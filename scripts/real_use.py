#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Say whether merged work was checked in real use, or only merged.

Tests and reviews end at the merge. Whether the change works in the real AI
tools, and keeps the rule it was built for, is written after the merge in the
PR description under "Real use" (docs/how-we-check.md, "After the merge").
This reads that record. It cannot tell whether a line is true: the independent
checker named there judges that.

  python3 scripts/real_use.py 2198 2201          exit 1 while any of them is not checked
  python3 scripts/real_use.py --since 2026-12-29  every feature merged since then
"""
import argparse
import json
import re
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from datetime import date

from person_agent_check import COPY, NOT_SHIPPED, RULE, SPEC_LINE, kind
from pr_body_check import section

REPO = "wenlan-app/wenlan"
AI_TOOLS = ("Claude Code", "Claude desktop app", "Codex", "ChatGPT desktop app")
OPEN = "merged, not yet checked in real use"
WEB_TOOLS = ("claude.ai", "chatgpt.com")
SCREENS = ("Wenlan web", "Wenlan app")
# A PR that says one of these touches what an AI tool does, whatever files it changed.
TOOL_LINES = re.compile(r"\b(every-tool|spreads)\b")
SAID = r"\s*(?::|,|\s-|–|—)\s*(passed|failed|not yet|could not try|couldn't try|could not be tried|not needed)\b"
RESULT = re.compile(r"^([^:,]+?)" + SAID + r"[\W_]*(.*)$", re.I)
COMMA = re.compile(r"^[^:]+?,[^:]*?" + SAID, re.I)
LESS = re.compile(r"n't\b|\b(?:not|never|no longer|only|partly|mostly|almost)\b", re.I)
# "kept with one gap" and "kept, except when ..." are not kept; "kept with no gaps" is.
SHORT = r"(\s+only|[\s,(–—-]+(?:except|apart from|but not)\b|[\s,(–—-]+with\s+(?!no\b|zero\b)[\w ]{0,20}?\b(?:gap|exception|problem)s?\b(?!\s+(?:closed|fixed|gone)))"
CHECKED = re.compile(r"^Checked by\s*:\s*(.*)$", re.I)
SAME = re.compile(r"^Same try as\s*:\s*#(\d+)", re.I)
NOBODY = re.compile(r"^Nobody sees this\s*[:,]\s*(.+)$", re.I)
BUILD = re.compile(r"\bv?\d+\.\d+\.\d+\b|\b(?=[0-9a-f]*\d)[0-9a-f]{7,40}\b")


def rules(body):
    lines = SPEC_LINE.findall(section(body, "Intent served") or "")
    return sorted({r for line in lines for r in RULE.findall(re.split(r"\bchecked by\b", line, flags=re.I)[0])})


def surfaces(body, names):
    """The groups of places a person meets this change."""
    kinds = {kind(n) for n in names}
    out = []
    if "agent" in kinds or TOOL_LINES.search(section(body, "Intent served") or ""):
        out.append(AI_TOOLS)
    if "cli" in kinds:
        out.append(("Wenlan CLI",))
    if "ui" in kinds or any(COPY.search(n) and not NOT_SHIPPED.search(n) for n in names):
        out.append(SCREENS)
    return out


def record(body):
    """The bullets under "Real use", each as one line, however it was wrapped."""
    text = re.sub(r"\n(?!\s*[-*]\s|\s*\n)\s*", " ", section(body, "Real use") or "")
    out = {"places": {}, "checked": [], "same": None, "nobody": None, "unread": []}
    for line in text.splitlines():
        line = re.sub(r"^\s*[-*]\s+|\*\*", "", line).strip()
        if not line:
            continue
        if m := CHECKED.match(line):
            out["checked"].append(m[1])
        elif m := SAME.match(line):
            out["same"] = int(m[1])
        elif m := NOBODY.match(line):
            out["nobody"] = m[1]
        elif m := RESULT.match(line):
            result = m[2].lower()
            # "Codex (Mac)" and "Codex (Windows)" each count; only a line for the same name is replaced.
            name = m[1].replace("`", "").strip()
            out["places"][name.lower()] = (name, "could not try" if result.startswith("could") else result, m[3].strip())
        else:
            out["unread"].append(line)
    return out


def unread(line):
    """What to change in a line that could not be read."""
    if COMMA.match(line):
        return f'line not understood: {line} (a name can\'t hold a comma: write "Codex (on the Mac)", and one line for each place)'
    return f'line not understood: {line} (write "place: result, details", and put notes inside such a line)'


def tool(name):
    return re.sub(r"\s*\(.*?\)", "", name).strip().lower()


def verdicts(name, checked):
    """True for each "kept" said of this rule or the goal, False for anything less."""
    said = " ; ".join(checked)
    start = r"(?<![\w-])" + re.escape(name) + r"(?![\w-])`?"
    word = r"(kept|met|broken|missed|failed|violated)\b"
    out = []
    for before, verdict, only in re.findall(start + r"\s*:?\s*((?:(?:is|was|isn't|wasn't|not|no longer|still|now|only|partly)\s+)*)" + word + r"" + SHORT + "?", said, re.I):
        less = bool(LESS.search(before))
        if verdict.lower() in ("kept", "met"):
            out.append(not less and not only)
        elif not less:  # "not broken" is no answer: it does not say kept
            out.append(False)
    # "`UX-A-1` there not kept": other words in between can only make it a no, never a yes.
    for between, verdict in re.findall(start + r"((?:(?!goal\b|UX-)[^;,.:()]){1,40}?)" + word, said, re.I):
        if verdict.lower() in ("kept", "met") and LESS.search(between):
            out.append(False)
    return out


def judge(body, names, title="feat", other=None):
    """(status, what is missing, what stays untried). `other` is the body "Same try as" names."""
    groups, ids, rec = surfaces(body, names), rules(body), record(body)
    if not groups and not ids:
        # The files can't tell for the daemon, the core and the native app, so the PR says it.
        if not re.match(r"(feat|fix|perf)\b", title) or len(re.findall(r"\w+", rec["nobody"] or "")) >= 3:
            return "nothing a person sees", [], []
    # Its own lines win: a shared try can still have failed for this one.
    places = {**(record(other)["places"] if other else {}), **rec["places"]}
    if not places and not rec["checked"] and not rec["unread"]:
        wanted = [n for g in groups for n in g] or ["each place it reaches"]
        nobody = "" if groups or ids else ', or "Nobody sees this: why"'
        return OPEN, ["nothing written under Real use; it needs a line for " + ", ".join(wanted) + " and Checked by" + nobody], []
    missing, untried = [unread(line) for line in rec["unread"]], []
    for name, result, detail in places.values():
        words = len(re.findall(r"\w+", detail))
        if result == "failed":
            missing.append(f"{name} failed: {detail}")
        elif result == "not yet":
            missing.append(f"{name}: not tried yet")
        elif result == "passed" and not (BUILD.search(detail) and words >= 6):
            missing.append(f"{name}: passed, but not on which build or what was seen")
        elif result == "not needed" and tool(name) in [n.lower() for n in AI_TOOLS]:
            missing.append(f"{name}: each AI tool is tried by itself; one never stands for another")
        elif result in ("could not try", "not needed"):
            if words < 3:
                missing.append(f"{name}: {result}, but not why")
            else:
                untried.append(f"{name}: {result}, {detail}")
    named = {tool(name) for name, _, _ in places.values()}
    passed = {tool(name) for name, result, _ in places.values() if result == "passed"}
    for group in groups:
        missing += [f"{name}: no line" for name in group if name.lower() not in named]
        results = {result for name, result, _ in places.values() if tool(name) in [n.lower() for n in group]}
        # A screen can be left out with a reason. Nothing else can: that would be the change itself untried.
        if group is SCREENS and results == {"not needed"}:
            continue
        if "passed" not in results:
            missing.append(f"none of {', '.join(group)} passed")
    # A pass counts only for a place this change reaches: green unit tests are not one.
    reached = {n.lower() for g in (groups or [AI_TOOLS, WEB_TOOLS, SCREENS, ("Wenlan CLI",)]) for n in g}
    if not passed & reached:
        missing.append("nothing was tried and passed")
    bad = []
    if not any(re.match(r"(?!`?UX-|(?:the )?goal\b)\w", who, re.I) for who in rec["checked"]):
        missing.append("no Checked by line saying who, not the builder, compared the result with the requirement and the goal")
    else:
        for name in [*ids, "goal"]:
            said = verdicts(name, rec["checked"])
            if not said:
                missing.append(f"Checked by does not say whether {name} is kept")
            elif not all(said):
                bad.append(f"{name} is not fully kept")
        # A rule the checker names counts too, even if the PR never listed it.
        for name in sorted({*RULE.findall(" ".join(rec["checked"]))} - {*ids}):
            if not all(verdicts(name, rec["checked"])):
                bad.append(f"{name} is not fully kept")
    if bad or any(result == "failed" for _, result, _ in places.values()):
        return "failed in real use", missing + bad, untried
    if missing:
        return OPEN, missing, untried
    skipped = any(result == "could not try" for _, result, _ in places.values())
    return "checked in real use, except what could not be tried" if skipped else "done", [], untried


def api(path):
    return json.loads(subprocess.run(["gh", "api", path], check=True, capture_output=True, text=True).stdout)


def names_of(number):
    out, page = [], 1
    while True:
        files = api(f"repos/{REPO}/pulls/{number}/files?per_page=100&page={page}")
        out += [f["filename"] for f in files if f.get("status") != "removed"]
        if len(files) < 100:
            return out
        page += 1


def look(number):
    pr = api(f"repos/{REPO}/pulls/{number}")
    body = pr["body"] or ""
    title = f"#{number} {pr['title']}"
    if not pr["merged_at"]:
        return title, "not merged", [], []
    same = record(body)["same"]
    other = api(f"repos/{REPO}/pulls/{same}") if same else None
    if other and not other["merged_at"]:
        return title, OPEN, [f"Same try as #{same}, which is not merged"], []
    return (title, *judge(body, names_of(number), pr["title"], other and (other["body"] or "")))


def features_since(day):
    out, page = [], 1
    while True:
        prs = api(f"repos/{REPO}/pulls?state=closed&base=main&sort=updated&direction=desc&per_page=100&page={page}")
        out += [p["number"] for p in prs if (p["merged_at"] or "") >= day and p["title"].startswith("feat")]
        if len(prs) < 100 or prs[-1]["updated_at"] < day:
            return sorted(out)
        page += 1


def main(argv):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("prs", nargs="*", type=int)
    parser.add_argument("--since", metavar="YYYY-MM-DD", type=lambda s: date.fromisoformat(s).isoformat())
    args = parser.parse_args(argv[1:])
    if bool(args.prs) == bool(args.since):
        parser.error("name the PRs, or give --since")
    numbers = args.prs or features_since(args.since)
    with ThreadPoolExecutor(8) as pool:
        results = list(pool.map(look, numbers))
    open_ = 0
    for title, status, missing, untried in results:
        print(f"{status.upper()}: {title}")
        for m in missing:
            print(f"  - {m}")
        if untried:
            print("  Left out, with the reason given:")
        for u in untried:
            print(f"    - {u}")
        open_ += bool(missing) or status == "not merged"
    print(f"{open_} of {len(results)} not finished.")
    if open_:
        print('Do not call these done or close their thread: docs/how-we-check.md, "After the merge".')
    return 1 if open_ else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
