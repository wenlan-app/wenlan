#!/usr/bin/env python3
"""Check that a PR description says which intent line it serves and how it was verified.

The PR template (.github/pull_request_template.md) asks for both. Half of the
lead PRs in the week of 2026-12-07 left them empty, so the nightly product
check could not tell which line a change was meant to hold. CI's `conclusion`
job runs this on pull requests and reads the description fresh from the API,
so editing the description and re-running that one job is enough.

Usage: pr_body_check.py <body-file>   (exit 1 with what to fix)
"""
import argparse
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


# One line, filled in: "Same cause: searched <what>; also in <each place, or none>; ..."
SAME_CAUSE = re.compile(r"^[ \t>*\-\d.]*Same cause\**:\**[ \t]*searched[ \t]+[^\s<][^\n]*\balso in:?[ \t]+[^\s<]", re.M | re.I)


def intent_ids():
    text = (ROOT / "scripts/product_check.py").read_text()
    return set(re.findall(r'\{"id": "([a-z-]+)"', text))


def section(body, heading):
    """Text under `## heading` up to the next `## `, without HTML comments."""
    body = re.sub(r"<!--.*?-->", "", body, flags=re.S)
    m = re.search(r"^##\s+" + re.escape(heading) + r"\b[^\n]*$(.*?)(?=^##\s|\Z)", body, flags=re.M | re.S | re.I)
    return None if m is None else m.group(1).strip()


def problems(body, ids, must_name=(), fix=False):
    out = []
    intent = section(body, "Intent served")
    if not intent:
        out.append("Intent served is missing or empty: name the intent line id(s) this serves "
                   "(" + ", ".join(sorted(ids)) + ") or the spec rule id, or write none for internal work.")
    if not section(body, "How verified"):
        out.append("How verified is missing or empty: say what you ran and what it showed, or none and why.")
    overlap = section(body, "Overlaps checked") or ""
    for number in must_name:
        if not re.search(r"(?<![\w/])#" + re.escape(str(number)) + r"(?![0-9])", overlap):
            out.append(f"Overlaps checked does not name open PR #{number}, which changes some of the same files: say in a line whether both changes can land.")
    if fix and not SAME_CAUSE.search(overlap):
        out.append('Overlaps checked does not say where else this fix\'s cause can be: add "Same cause: searched <what>; '
                   'also in <each place, or none>; <fixed here, or why not>".')
    return out


def main(argv):
    parser = argparse.ArgumentParser()
    parser.add_argument("body_file", nargs="?")
    parser.add_argument("--must-name", default="")
    parser.add_argument("--fix", action="store_true", help="a fix also says where else its cause was looked for")
    args = parser.parse_args(argv[1:])
    body = Path(args.body_file).read_text() if args.body_file else sys.stdin.read()
    found = problems(body, intent_ids(), filter(None, args.must_name.split(",")), args.fix)
    for p in found:
        print(p)
    if found:
        print("Fix: edit the PR description (template: .github/pull_request_template.md), "
              "then re-run the failed conclusion job. No push is needed.")
        return 1
    print("PR description names its intent line and how it was verified.")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
