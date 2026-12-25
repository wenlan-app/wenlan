#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Daily alarm for the nightly product check (scripts/product-check.sh).

The maintainer's Mac posts a `product-check/nightly` status on main's commit
after each nightly run. This looks at main's recent commits: no such status in
the last 24 hours, or a run that could not reach the copy of the real setup,
fails (exit 1) with one line saying so. A silent night must never look like a
good night. A line that got worse (`product-check/found`) on any night since this
alarm last ran fails too (exit 3): it ran, and found something new.

  python3 scripts/product_check_alarm.py --repo OWNER/NAME [--hours 24]
"""

import argparse
import calendar
import json
import os
import subprocess
import sys
import time

CONTEXT = "product-check/nightly"
FOUND = "product-check/found"
LOOK = "Look for last night's result"  # this alarm's step in product-check.yml


def iso(t):
    return time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime(t))


def parse(s):
    return calendar.timegm(time.strptime(s, "%Y-%m-%dT%H:%M:%SZ"))


def decide(statuses, now, hours=24):
    """statuses: GitHub commit statuses from main's recent commits, any order."""
    ours = sorted((s for s in statuses if s.get("context") == CONTEXT),
                  key=lambda s: s["created_at"], reverse=True)
    if not ours:
        return False, "The nightly product check did not run: no result was ever posted on main's recent commits."
    last = ours[0]
    age = (now - parse(last["created_at"])) / 3600.0
    desc = last.get("description") or ""
    if age > hours:
        return False, ("The nightly product check did not run: the last result is %.0f hours old (%s: %s)."
                       % (age, last["created_at"], desc))
    if "not run:" in desc or "nothing was checked" in desc or last.get("state") == "failure":
        return False, "The nightly product check ran but could not check everything (%s)." % desc
    return True, "The nightly product check ran %.0f hours ago: %s." % (age, desc)


def newly_broken(statuses, since):
    """What each night posted after `since` says got worse; else None. GitHub starts
    this alarm hours late some days, so a fixed window would skip or repeat a night."""
    found = sorted((s["created_at"], s.get("description") or "") for s in statuses
                   if s.get("context") == FOUND and s["created_at"] > since)
    return " / ".join(d for _, d in found if d.startswith("worse:")) or None


def gh(path):
    out = subprocess.run(["gh", "api", "-X", "GET", path], check=True, capture_output=True, text=True).stdout
    return json.loads(out)


def last_look(repo):
    """When the last alarm that got to read the results started: one that crashed told nobody."""
    runs = gh("repos/%s/actions/workflows/product-check.yml/runs?event=schedule&per_page=10" % repo)
    for r in runs["workflow_runs"]:
        if str(r["id"]) == os.environ.get("GITHUB_RUN_ID"):
            continue
        jobs = gh("repos/%s/actions/runs/%s/jobs" % (repo, r["id"]))["jobs"]
        if any(x["name"] == LOOK and x["conclusion"] == "success" for j in jobs for x in j.get("steps") or []):
            return r["created_at"]
    return ""


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--repo", required=True)
    ap.add_argument("--hours", type=float, default=24)
    args = ap.parse_args(argv)
    commits = gh("repos/%s/commits?sha=main&per_page=100" % args.repo)
    statuses = []
    for c in commits:
        statuses += gh("repos/%s/commits/%s/statuses?per_page=100" % (args.repo, c["sha"]))
    ok, msg = decide(statuses, time.time(), args.hours)
    print(msg)
    worse = newly_broken(statuses, last_look(args.repo))
    if worse:
        print("Something got worse (%s)." % worse)
    return 1 if not ok else 3 if worse else 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except Exception as e:  # not 1: that says a night was missed
        print("The alarm could not read GitHub: %s" % e)
        sys.exit(2)
