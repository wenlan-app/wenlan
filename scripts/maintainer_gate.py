#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Say whether a PR must wait for the maintainer's yes before it merges.

Reads the rules in .github/maintainer-gate.txt and the diff between two
commits. A PR waits when a rule matches, or when it carries the
`needs-maintainer` label (set by the independent reviewer for a direction,
new-feature, or big design change that was not approved first). The
`maintainer-ok` label records the maintainer's yes and clears the wait.

  maintainer_gate.py --base <sha> --head <sha> [--labels a,b] [--summary FILE]

Exit 0 when the PR may merge on its own (or has the maintainer's yes),
exit 1 when it waits, exit 2 when the diff could not be read.
"""
from __future__ import annotations

import argparse
import fnmatch
import re
import subprocess
import sys
from dataclasses import dataclass
from pathlib import Path

RULES = Path(".github/maintainer-gate.txt")
WAIT_LABEL = "needs-maintainer"
OK_LABEL = "maintainer-ok"
REASON_TEXT = {
    "release": "release or publishing",
    "security": "login, access or security",
    "data": "data format or deleting data",
    "outward": "something posted outside the project",
    "speed": "a CI time limit",
    "label": "the reviewer marked it as a direction or new-feature change",
}


@dataclass(frozen=True)
class Rule:
    kind: str
    reason: str
    glob: str
    pattern: re.Pattern[str] | None = None


def parse_rules(text: str) -> list[Rule]:
    rules = []
    for number, raw in enumerate(text.splitlines(), 1):
        line = raw.strip()
        if not line or line.startswith("#"):
            continue
        parts = line.split(None, 3)
        if parts[0] == "path" and len(parts) == 3:
            rules.append(Rule("path", parts[1], parts[2]))
        elif parts[0] in ("added", "removed") and len(parts) == 4:
            rules.append(Rule(parts[0], parts[1], parts[2], re.compile(parts[3])))
        else:
            raise ValueError(f"{RULES}:{number}: cannot read rule {raw!r}")
        if parts[1] not in REASON_TEXT:
            raise ValueError(f"{RULES}:{number}: unknown reason {parts[1]!r}")
    return rules


def is_test_file(path: str) -> bool:
    name = path.rsplit("/", 1)[-1]
    return (
        name.endswith("_test.rs")
        or "/tests/" in f"/{path}"
        or ".test." in name
    )


def matches(glob: str, path: str) -> bool:
    # `*` crosses directories: `crates/*` means anything under crates/.
    return fnmatch.fnmatchcase(path, glob)


def changed_lines(diff: str) -> dict[str, list[str]]:
    """Map each file to its changed lines, from `git diff --unified=0`.

    Each line keeps its `+` or `-` sign. A deleted file's lines are filed
    under its old path.
    """
    out: dict[str, list[str]] = {}
    old = current = None
    for line in diff.splitlines():
        if line.startswith("--- "):
            source = line[4:]
            old = source[2:] if source.startswith("a/") else None
        elif line.startswith("+++ "):
            target = line[4:]
            current = target[2:] if target.startswith("b/") else old
            if current is not None:
                out.setdefault(current, [])
        elif line.startswith(("+", "-")) and current is not None:
            out[current].append(line)
    return out


def evaluate(rules: list[Rule], files: list[str], changed: dict[str, list[str]],
             labels: set[str]) -> list[str]:
    """Return one human line per reason the PR waits; empty means it may merge."""
    hits: dict[str, list[str]] = {}
    for path in files:
        if is_test_file(path):
            continue
        for rule in rules:
            if not matches(rule.glob, path):
                continue
            if rule.kind == "path":
                hits.setdefault(rule.reason, []).append(path)
            else:
                assert rule.pattern is not None
                sign = "+" if rule.kind == "added" else "-"
                if any(text.startswith(sign) and rule.pattern.search(text[1:])
                       for text in changed.get(path, [])):
                    hits.setdefault(rule.reason, []).append(path)
    if WAIT_LABEL in labels:
        hits.setdefault("label", [])
    return [
        REASON_TEXT[reason] + (f": {', '.join(sorted(set(paths)))}" if paths else "")
        for reason, paths in sorted(hits.items())
    ]


def git(*args: str) -> str:
    return subprocess.run(["git", *args], check=True, capture_output=True, text=True, errors="replace").stdout


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--base", required=True)
    parser.add_argument("--head", required=True)
    parser.add_argument("--labels", default="")
    parser.add_argument("--summary")
    args = parser.parse_args(argv)
    labels = {label.strip() for label in args.labels.split(",") if label.strip()}
    try:
        rules = parse_rules(RULES.read_text())
        span = f"{args.base}...{args.head}"
        files = [f for f in git("diff", "--no-renames", "--name-only", span).splitlines() if f]
        changed = changed_lines(git("diff", "--no-renames", "--text", "--unified=0", span))
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        print(f"maintainer gate could not read the change: {error}", file=sys.stderr)
        return 2
    reasons = evaluate(rules, files, changed, labels)
    if not reasons:
        verdict = "Merges on its own once CI is green and the independent review is clean."
        code = 0
    elif OK_LABEL in labels:
        verdict = "Needs the maintainer, and has the maintainer's yes (maintainer-ok)."
        code = 0
    else:
        verdict = "Waits for the maintainer's yes before merging."
        code = 1
    text = "\n".join([verdict, *[f"- {reason}" for reason in reasons]]) + "\n"
    print(text, end="")
    if args.summary:
        with open(args.summary, "a", encoding="utf-8") as handle:
            handle.write("### Maintainer gate\n\n" + text)
    return code


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
