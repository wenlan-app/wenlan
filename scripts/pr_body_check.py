#!/usr/bin/env python3
"""Check that a PR description says which intent line it serves and how it was verified.

The PR template (.github/pull_request_template.md) asks for both. Half of the
lead PRs in the week of 2026-12-07 left them empty, so the nightly product
check could not tell which line a change was meant to hold. CI's `conclusion`
job runs this on pull requests and reads the description fresh from the API,
so editing the description and re-running that one job is enough.

In the merge queue, `--reviewed <head sha>` asks for one thing instead: a review
by someone who did not write the change, of the commit that is about to land.

Usage: pr_body_check.py <body-file>   (exit 1 with what to fix)
"""
import argparse
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


# One line, filled in: "Same cause: searched <what>; also in <each place, or none>; ..."
SAME_CAUSE = re.compile(r"^(?![^\n]*(?:<what>|<each place, or none>|<fixed here, or why not>))[ \t>*+\-\d.]*Same cause\**:\**[ \t]*searched[ \t]+[^\s<][^\n]*\balso in:?[ \t]+[^\s<]", re.M | re.I)


# Which AI did most of the building, so who builds what is counted, not guessed.
BUILT_BY = re.compile(r"^[ \t>*+-]*Built by:?\**:?[ \t]+\**(?:Claude\**[ \t]*,[ \t]*(?![^\n]*[<>])(?:[^\W_]+\b[^\w\n]*){2}[^\W_]+\b|(?:Terra|Muse|Luna|a person|automation)\b(?!\**[ \t]*(?:or\b|/)))", re.M | re.I)


def intent_ids():
    text = (ROOT / "scripts/product_check.py").read_text()
    return set(re.findall(r'\{"id": "([a-z-]+)"', text))


def section(body, heading):
    """Text under `## heading` up to the next `## `, without HTML comments."""
    body = re.sub(r"<!--.*?-->", "", body, flags=re.S)
    m = re.search(r"^##\s+" + re.escape(heading) + r"\b[^\n]*$(.*?)(?=^##\s|\Z)", body, flags=re.M | re.S | re.I)
    return None if m is None else m.group(1).strip()


def problems(body, ids, must_name=(), fix=False, built=False):
    out = []
    intent = section(body, "Intent served")
    if not intent:
        out.append("Intent served is missing or empty: name the intent line id(s) this serves "
                   "(" + ", ".join(sorted(ids)) + ") or the spec requirement id, or write none for internal work.")
    if not section(body, "How verified"):
        out.append("How verified is missing or empty: say what you ran and what it showed, or none and why.")
    # A name inside a code block is an example, not an answer.
    says = re.sub(r"^[ \t]*(```|~~~).*?(?:^[ \t]*\1|\Z)", "", section(body, "What this PR does") or "", flags=re.M | re.S)
    if built and not BUILT_BY.search(says):
        out.append('"What this PR does" has no line that says who built this: add "Built by: Terra", "Built by: Muse", "Built by: Luna", "Built by: a person", "Built by: automation" or "Built by: Claude, <reason of at least three words>". Sonnet, Opus, Haiku and Fable count as Claude.')
    overlap = section(body, "Overlaps checked") or ""
    for number in must_name:
        if not re.search(r"(?<![\w/])#" + re.escape(str(number)) + r"(?!\w)", overlap):
            out.append(f"Overlaps checked does not name open PR #{number}, which changes some of the same files: say in a line whether both changes can land.")
    if fix and not SAME_CAUSE.search(overlap):
        out.append('Overlaps checked does not say where else this fix\'s cause can be: add "Same cause: searched <what>; '
                   'also in <each place, or none>; <fixed here, or why not>".')
    return out


def review_problem(body, head):
    """None when the last `Reviewed by: <who>, at <commit>: nothing open` is about the commit
    about to land. The reviewer writes that line itself, never the author (docs/how-we-check.md).
    This stops a forgotten, an old or an open review. It cannot tell who reviewed, who wrote
    the line, or whether anyone did."""
    body = re.sub(r"<!--.*?-->", "", body, flags=re.S)
    text = re.split(r"^ {0,3}#\s", section(body, "Independent review") or "", flags=re.M)[0].strip()
    how = ('Independent review needs, as its last line and in plain text, "- Reviewed by: <who, not the builder, no colon>, at '
           f'{head[:9]}: nothing open". The reviewer writes it, not the author (docs/how-we-check.md).')
    # One form only, in plain text: every looser one let an unreviewed commit through.
    last = re.fullmatch(r"- Reviewed by: (?!.*&#?\w+;)([^:<>]*\w[^:<>]*), at ([0-9a-f]{7,40}): (.*)", (text.splitlines() or [""])[-1].strip())
    if not last or len(re.findall(r"^\s*##\s+Independent review\b", body, re.M | re.I)) > 1:
        return how
    who, sha, said = last.groups()
    if not head.startswith(sha.lower()):
        return f"The last review was of {sha[:9]}, and {head[:9]} is about to land: have the newer commits looked at. " + how
    if re.fullmatch(r"[\W_]*(todo|tbd|none|nobody|unknown|pending|unassigned|n/a)?[\W_]*", who, re.I) or ", at " in who:
        return "The last review does not say who did it. " + how
    if said not in ("nothing open", "nothing open."):
        return "The last review does not end in nothing open. " + how
    return None


def main(argv):
    parser = argparse.ArgumentParser()
    parser.add_argument("body_file", nargs="?")
    parser.add_argument("--must-name", default="")
    parser.add_argument("--fix", action="store_true", help="a fix also says where else its cause was looked for")
    parser.add_argument("--built", action="store_true", help="the change says who built it")
    parser.add_argument("--reviewed", metavar="HEAD_SHA")
    args = parser.parse_args(argv[1:])
    body = Path(args.body_file).read_text() if args.body_file else sys.stdin.read()
    if args.reviewed and (args.must_name or args.fix or args.built):
        parser.error("--reviewed checks only the review; run --must-name, --fix and --built without it")
    if args.reviewed:
        problem = review_problem(body, args.reviewed)
        print(problem or "An independent review of this commit found nothing open.")
        return 1 if problem else 0
    found = problems(body, intent_ids(), filter(None, args.must_name.split(",")), args.fix, args.built)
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
