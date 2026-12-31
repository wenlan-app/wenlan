#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Say which findings of our own checks are stuck, so an old one never goes quiet.

Every check (nightly, daily, weekly, an outside review, the maintainer) puts what
it finds in one list, kept outside this public repository
(docs/how-we-check.md, "From a finding to a closed one"). This reads that list
and names each finding with no owner, past its time, or closed without the test
that holds it. It checks that the lines are filled in, not that they are true:
the weekly review reads the closed ones.

  python3 scripts/findings.py findings.json             exit 1 while anything is stuck
  python3 scripts/findings.py findings.json --nightly   also: each line the last night
                                                        called broken has a finding
"""
import argparse
import json
import re
import subprocess
import sys
from datetime import date, datetime, timedelta, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
REPO = "wenlan-app/wenlan"
STAGES = ("open", "fixed", "closed", "accepted")
FOUND_BY = ("maintainer", "nightly", "daily", "weekly", "review", "thread")
# Chosen, not measured: most fixes so far were merged within two days.
DAYS = {("open", "serious"): 3, ("open", "small"): 14, ("fixed", "serious"): 7, ("fixed", "small"): 14}
# Passing it on through the coordinator is how findings lost their owner in December.
NOBODY = re.compile(r"^(via|unowned)\b|coordinator (will|is|has|to|should)\b", re.I)
WAIT = 31  # days a finding may wait before someone looks again; a guess too
PR = r"(?:#|/pull/|\bPR )[1-9]\d*(?!\d)"
BUILD = re.compile(r"(?<!\d)(?<!\d\.)v?\d+\.\d+\.\d+(?!\.?\d)|" + PR)
FIX = re.compile(PR + r"|^outside the repository: *\S")


# What people write in a field they mean to fill in later.
LATER = re.compile(r"[\W_]*(todo|tbd|none|nobody|unknown|n/?a)?[\W_]*", re.I)


def text(row, key):
    """What the field says, or nothing when it is still to be filled in."""
    value = (row.get(key) or "").strip()
    return "" if LATER.fullmatch(value) else value


def misshapen(row):
    """Fields that hold a number or a list where a sentence belongs."""
    bad = [k for k, v in row.items() if k not in ("lines", "number") and not isinstance(v, (str, type(None)))]
    lines = row.get("lines") or []
    return bad + ([] if isinstance(lines, list) and all(isinstance(x, str) for x in lines) else ["lines"])


def day(row, key):
    try:
        return date.fromisoformat(row.get(key) or "")
    except (TypeError, ValueError):
        return None


def stuck(row, today, holds):
    """What keeps this finding from moving. `holds(name)` says whether a test or check of that name exists."""
    stage, weight = row.get("stage"), row.get("weight")
    if stage not in STAGES or weight not in ("serious", "small") or row.get("by") not in FOUND_BY or not day(row, "found") or not text(row, "title"):
        return ["needs id, title, found (YYYY-MM-DD), by, weight (serious or small) and stage"]
    # A day's room, because the cloud is ahead of the maintainer's computer.
    ahead = [k for k in ("found", "fixed_on", "closed_on") if (day(row, k) or today) > today + timedelta(days=1)]
    if ahead:
        return [f"{', '.join(ahead)} is in the future"]
    out = []
    if not text(row, "owner") or (stage in ("open", "fixed") and NOBODY.search(text(row, "owner"))):
        out.append("no thread owns it")
    if stage in ("open", "fixed"):
        since = day(row, "found" if stage == "open" else "fixed_on")
        if stage == "fixed" and not (FIX.search(text(row, "fix")) and since):
            return out + ["fixed needs fix (the PR, or outside the repository: what changed) and fixed_on"]
        # Waiting is fine when it says for what, and until when someone looks again.
        until = day(row, "wait_until")
        if until and text(row, "waits_for"):
            if until > today + timedelta(days=WAIT):
                out.append(f"waits until {until}: look again within {WAIT} days")
            elif today >= until:
                out.append(f"waited for {row['waits_for']} until {until}; look again")
        elif today >= since + timedelta(days=DAYS[stage, weight]):
            late = (today - since).days
            out.append(f"open for {late} days with no fix" if stage == "open" else f"fixed {late} days ago and never closed")
    elif stage == "closed":
        held, tried = text(row, "held_by"), text(row, "tried")
        if not day(row, "closed_on"):
            out.append("closed needs closed_on")
        if not FIX.search(text(row, "fix")):
            out.append("closed without a fix (the PR, or outside the repository: what changed)")
        if held.lower().startswith("none:") and LATER.fullmatch(held[5:]):
            held = ""
        if held.lower().startswith("none:"):
            if weight == "serious":
                out.append("serious, closed with no test or check that would catch it coming back")
        elif not held:
            out.append("closed, but no test or check is named that would catch it coming back")
        elif not holds(held):
            out.append(f"closed, but nothing called {held} exists")
        if weight == "serious" and not BUILD.search(tried):
            out.append("serious, closed and tried names no version or PR (tried: where, which one, what came back)")
    else:
        again = day(row, "look_again")
        if not text(row, "why") or not again:
            out.append("accepted needs why and look_again")
        elif today >= again:
            out.append(f"accepted until {again}; look again")
    return out


def in_repo(name):
    """The name as written, or the last part of a path to it, such as Class.test_x or tests::x_y."""
    last = re.split(r"::|\.", name)[-1]
    return named(name) or (not re.search(r"\s", name) and "_" in last and named(last))


def named(name):
    """A test name, a test title or a nightly check id, anywhere in the tracked files but the prose."""
    found = subprocess.run(["git", "-C", str(ROOT), "grep", "-qF", "-e", name, "--", ":!*.md", ":!scripts/findings*"])
    if found.returncode > 1:
        raise RuntimeError("git grep failed")
    # This script's own tests are full of made-up names, so there only a test's real name counts.
    own = (ROOT / "scripts/findings.test.py").read_text()
    return found.returncode == 0 or f"    def {name}(self)" in own


def last_night():
    """The lines the newest nightly run called broken."""
    def api(path):
        return json.loads(subprocess.run(["gh", "api", path], check=True, capture_output=True, text=True).stdout)
    # A night can test an older commit than another night did, so the newest mark wins, not the newest commit.
    marks = [s for commit in api(f"repos/{REPO}/commits?sha=main&per_page=100")
             for s in api(f"repos/{REPO}/commits/{commit['sha']}/statuses?per_page=100") if s["context"] == "product-check/found"]
    if not marks:
        raise RuntimeError("no nightly result on main's last 100 commits")
    last = max(marks, key=lambda s: s["created_at"])
    return broken(last["description"], last["created_at"])


def broken(description, at=None, now=None):
    now = now or datetime.now(timezone.utc)
    if at and now - datetime.fromisoformat(at.replace("Z", "+00:00")) > timedelta(hours=36):
        raise RuntimeError(f"the last nightly result is from {at}")
    # A status holds 140 characters, so a longer list was cut off.
    description = description or ""
    if len(description) >= 140:
        raise RuntimeError("the nightly result was cut off: read the Nightly product check page")
    m = re.search(r"\bbroken:\s*([a-z][\w, -]*)", description)
    if not m and "nothing broken" not in description:
        raise RuntimeError(f"cannot read the nightly result: {description!r}")
    return [x.strip() for x in m[1].split(",") if x.strip()] if m else []


def report(rows, today, holds, red=()):
    """(lines to print, how many are stuck)"""
    lines, seen, count = [], set(), 0
    for row in rows:
        bad = misshapen(row)
        if bad:
            count += 1
            lines.append(f"{row.get('id')}: {row.get('title')}\n  - not written as text: {', '.join(bad)}")
            continue
        problems = stuck(row, today, holds)
        if text(row, "id") in seen or not text(row, "id"):
            problems.append("its id is missing or used twice")
        seen.add(text(row, "id"))
        if problems:
            count += 1
            lines.append(f"{row.get('id')} ({row.get('weight')}, {row.get('owner') or 'no owner'}): {row.get('title')}")
            lines += [f"  - {p}" for p in problems]
    alive = {line for r in rows if r.get("stage") != "closed" and not misshapen(r) for line in r.get("lines") or []}
    for line in red:
        if line not in alive:
            count += 1
            lines.append(f"Nightly line {line} is broken and no finding that is still open names it")
    week = today - timedelta(days=7)
    of = lambda stage: sum(r.get("stage") == stage for r in rows)
    lines.append(f"{of('open')} open, {of('fixed')} fixed but not closed, {count} stuck, "
                 f"{sum((day(r, 'closed_on') or date.min) > week for r in rows)} closed and "
                 f"{sum((day(r, 'found') or date.min) > week for r in rows)} found in seven days")
    return lines, count


def main(argv):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("file", type=Path)
    parser.add_argument("--nightly", action="store_true")
    args = parser.parse_args(argv[1:])
    try:
        rows = json.loads(args.file.read_text())
        if not isinstance(rows, list) or not rows or not all(isinstance(r, dict) for r in rows):
            raise ValueError("the list is empty or is not a list of findings")
        red, unread = (), None
        if args.nightly:
            try:
                red = last_night()
            except (OSError, ValueError, RuntimeError, subprocess.CalledProcessError) as error:
                unread = error  # the rest of the list still has to be told
        lines, count = report(rows, date.today(), in_repo, red)
    except (OSError, ValueError, RuntimeError, subprocess.CalledProcessError) as error:
        print(f"Not checked: {error}")
        return 2
    print("\n".join(lines).encode("utf-8", "replace").decode())
    if unread:
        print(f"The night was not checked: {unread}")
        return 2
    return 1 if count else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
