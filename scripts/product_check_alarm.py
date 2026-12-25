#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Daily alarm for the nightly product check (scripts/product-check.sh).

The maintainer's Mac posts a `product-check/nightly` status on main's commit
after each nightly run. This looks at main's recent commits: no such status in
the last 30 hours, or a run that could not reach the copy of the real setup,
fails (exit 1) with one line saying so. A silent night must never look like a
good night. A line that got worse since the last run (`product-check/found`) fails
too (exit 3): it ran, and found something new.

  python3 scripts/product_check_alarm.py --repo OWNER/NAME [--hours 30]
"""

import argparse
import calendar
import json
import subprocess
import sys
import time

CONTEXT = "product-check/nightly"
FOUND = "product-check/found"


def iso(t):
    return time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime(t))


def parse(s):
    return calendar.timegm(time.strptime(s, "%Y-%m-%dT%H:%M:%SZ"))


def decide(statuses, now, hours=30):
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


def newly_broken(statuses):
    """What the last run says got worse, or None. Known gaps alone are on the page."""
    found = sorted((s for s in statuses if s.get("context") == FOUND), key=lambda s: s["created_at"])
    desc = (found[-1].get("description") or "") if found else ""
    return desc if desc.startswith("worse:") else None


def gh(path):
    out = subprocess.run(["gh", "api", "-X", "GET", path], check=True, capture_output=True, text=True).stdout
    return json.loads(out)


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--repo", required=True)
    ap.add_argument("--hours", type=float, default=30)
    args = ap.parse_args(argv)
    commits = gh("repos/%s/commits?sha=main&per_page=40" % args.repo)
    statuses = []
    for c in commits:
        statuses += gh("repos/%s/commits/%s/statuses?per_page=100" % (args.repo, c["sha"]))
    ok, msg = decide(statuses, time.time(), args.hours)
    print(msg)
    worse = newly_broken(statuses) if ok else None
    if worse:
        print("Something got worse since the run before (%s)." % worse)
        return 3
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
