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

from person_agent_check import COPY, NOT_SHIPPED, RULE, SPEC_LINE, kind
from pr_body_check import section

REPO = "wenlan-app/wenlan"
AI_TOOLS = ("Claude Code", "Claude desktop app", "Codex", "ChatGPT desktop app")
SCREENS = ("Wenlan web", "Wenlan app")
# A PR that says one of these touches what an AI tool does, whatever files it changed.
TOOL_LINES = re.compile(r"\b(every-tool|spreads)\b")
RESULT = re.compile(r"^\s*[-*]\s*([^:\n]+):\s*(passed|failed|not yet|could not try|not needed)\b[,.:;]?\s*(.*)$", re.I)
CHECKED = re.compile(r"^\s*[-*]\s*Checked by:\s*(.+)$", re.I | re.M)
SAME = re.compile(r"^\s*[-*]\s*Same try as:\s*#(\d+)", re.I | re.M)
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


def judge(body, names):
    """(status, what is missing, what stays untried)."""
    groups, ids = surfaces(body, names), rules(body)
    if not groups and not ids:
        return "nothing a person sees", [], []
    # A comment is a note to the writer, never a result.
    text = section(body, "Real use") or ""
    if not text:
        return "merged, not yet checked in real use", ["nothing written under Real use; it needs a line for " + ", ".join([n for g in groups for n in g] or ["each place it reaches"])
                                                              + " and Checked by"], []
    found, missing, untried = {}, [], []
    for line in text.splitlines():
        m = RESULT.match(line)
        if m:
            found[m[1].strip().strip("`*").lower()] = (m[1].strip(), m[2].lower(), m[3].strip())
    for name, result, detail in found.values():
        words = len(re.findall(r"\w+", detail))
        if result == "failed":
            missing.append(f"{name} failed: {detail}")
        elif result == "not yet":
            missing.append(f"{name}: not tried yet")
        elif result == "passed" and not (BUILD.search(detail) and words >= 6):
            missing.append(f"{name}: passed, but not on which build or what was seen")
        elif result in ("could not try", "not needed") and words < 3:
            missing.append(f"{name}: {result}, but not why")
        elif result == "could not try":
            untried.append(f"{name} ({detail})")
    for group in groups:
        missing += [f"{name}: no line" for name in group if name.lower() not in found]
        if not any(found.get(name.lower(), ("", ""))[1] == "passed" for name in group):
            missing.append(f"none of {', '.join(group)} passed")
    if not groups and not any(result == "passed" for _, result, _ in found.values()):
        missing.append("nothing was tried and passed")
    checked = CHECKED.search(text)
    if not checked:
        missing.append("no Checked by line: someone who did not build it compares the result with the rule and the goal")
    else:
        for name in [*ids, "goal"]:
            verdict = re.search(r"(?<![\w-])" + re.escape(name) + r"(?![\w-])`?\s+(not kept|kept)\b", checked[1], re.I)
            if not verdict:
                missing.append(f"Checked by does not say whether {name} is kept")
            elif verdict[1].lower() == "not kept":
                missing.append(f"{name} is not kept")
    if missing:
        failed = any(result == "failed" for _, result, _ in found.values()) or any(m.endswith("is not kept") for m in missing)
        return "failed in real use" if failed else "merged, not yet checked in real use", missing, untried
    return ("checked in real use, except what could not be tried" if untried else "done"), [], untried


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
    same = SAME.search(section(body, "Real use") or "")
    if not same:
        return (title, *judge(body, names_of(number)))
    # The other PR's try has to cover this one's places and rules too.
    other = api(f"repos/{REPO}/pulls/{same[1]}")
    body = re.sub(r"^##\s+Real use\b.*?(?=^##\s|\Z)", "", body, flags=re.M | re.S | re.I)
    body += "\n## Real use\n" + (section(other["body"] or "", "Real use") or "")
    return (title, *judge(body, names_of(number)))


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
    parser.add_argument("--since", metavar="YYYY-MM-DD")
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
        for u in untried:
            print(f"  - could not try: {u}")
        open_ += bool(missing) or status == "not merged"
    print(f"{open_} of {len(results)} not finished.")
    if open_:
        print('Do not call these done or close their thread: docs/how-we-check.md, "After the merge".')
    return 1 if open_ else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
