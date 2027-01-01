#!/usr/bin/env python3
"""Check that a pull request accounts for each step it leaves to a person.

docs/DESIGN.md, "Person and agent", says a person sets the intent, judges, and
OKs what deletes, publishes or gives access; everything else is the agent's.
This finds new questions, form fields and buttons in the diff and asks the PR
description to name each file with one of the allowed reasons. It cannot tell
whether a reason is true, or whether one line covers all a file adds: the independent reviewer judges that
(docs/before-a-person-sees-it.md).

It also asks a change a person can see to name the requirement in docs/ux/spec.md it
serves and the check that proves it, or to change that requirement in the same PR, so
the spec is written before the build.
Whether the requirement fits the change is the reviewer's to judge too, and so is a
change in the daemon, the core or the native app: most of those nobody sees.

Usage: person_agent_check.py <body.md> <files.json> [docs]
(files.json: gh api --paginate --slurp .../pulls/N/files. Without the docs
folder the requirement is not asked for: older PRs keep their descriptions.)
"""
import json
import re
import sys
from pathlib import Path

from pr_body_check import section
from product_check import LINES

REASONS = ("intent", "judge", "permission", "look", "moved")
UI = re.compile(r"^app/ui/(?!i18n/).*\.tsx?$")
AGENT = re.compile(r"^crates/wenlan-mcp/src/.*\.(?:rs|html)$|(^|/)skills/.*SKILL\.md$|^plugin(-codex)?/hooks/")
CLI = re.compile(r"^crates/wenlan-cli/src/.*\.rs$")
NOT_SHIPPED = re.compile(r"\.test\.|(^|/)(tests?|__tests__)/|_tests?\.rs$|/test[_-]|^\.claude/")
RUST_TESTS = re.compile(r"@@.*\bmod \w*tests?\b")

# Words and looks a person sees, which hold no question of their own.
COPY = re.compile(r"^app/ui/(i18n/.*\.tsx?|.*\.css)$")
RULE = re.compile(r"\bUX-[A-Z]+(?:-[A-Z]+)*-\d+\b")
# To the next blank line or list item, since a long line is often wrapped.
SPEC_LINE = re.compile(r"^\W*Spec\W*:\W*(.*(?:\n(?!\s*$|\s*[-*] |\W*Spec\W*:).+)*)", re.M | re.I)

# What puts a question or a field in front of a person.
ASKS = {
    "ui": {
        "a question": re.compile(r"\bconfirmAction\(|\bwindow\.confirm\(|<(?:ConfirmActionButton|ConfirmDialog|InlineConfirm)\b"),
        "a field": re.compile(r"<(?:input|textarea|select|Input|Select|TextArea|InlineTextField|Toggle)\b"),
        # A button that starts work Wenlan could start itself is an ask too: #1766
        # added one to sort memories, and #1769 took it out again.
        "a button": re.compile(r"<(?:button|Button)\b"),
    },
    "rust": {
        "a question": re.compile(
            r"(?<!fn )\b(?:confirm|prompt_\w+|ask(?:_\w+)?|read_line|read_secret|create_elicitation\w*)\("),
    },
}


def kind(name):
    if NOT_SHIPPED.search(name):
        return None
    if UI.search(name):
        return "ui"
    if AGENT.search(name):
        return "agent"
    if CLI.search(name):
        return "cli"
    return None


def new_asks(f):
    """What this file's diff adds, net of what it removes, so an edited line is not new."""
    surface = kind(f["filename"])
    patterns = ASKS["ui"] if surface == "ui" or f["filename"].endswith(".html") else ASKS["rust"] if f["filename"].endswith(".rs") else {}
    if patterns and f.get("patch") is None and f.get("changes", 0):
        return ["a change GitHub sent no diff for"]
    out = []
    for label, pattern in patterns.items():
        net, in_tests = 0, False
        for line in (f.get("patch") or "").splitlines():
            if line.startswith("@@"):
                in_tests = bool(RUST_TESTS.search(line))
            elif in_tests:
                continue
            elif line[:1] in "+-" and not re.match(r"[+-]\s*(//|\*|\{/\*)", line):
                net += len(pattern.findall(line[1:])) * (1 if line[0] == "+" else -1)
        if net > 0:
            out.append(label)
    return out


def problems(body, files):
    shown = [f for f in files if kind(f["filename"]) and f.get("status") != "removed"]
    if not shown:
        return []
    text = section(body, "Person and agent")
    if not text:
        return ["Person and agent is missing or empty: this changes a screen, the CLI, an AI tool or a skill. "
                "Say what it newly leaves to a person and why that is theirs, or that it leaves nothing."]
    out = []
    lines = text.splitlines()
    reason = re.compile(r"\((?:" + "|".join(REASONS) + r")\)", re.I)
    for f in shown:
        asks = new_asks(f)
        base = f["filename"].rsplit("/", 1)[-1]
        named = re.compile(r"(?<![\w.-])" + re.escape(base) + r"(?![\w-])")
        if asks and not any(named.search(line) and reason.search(line) for line in lines):
            out.append(f"{f['filename']} adds {' and '.join(asks)} for a person, and Person and agent has no line naming "
                       f"{base} with a reason: ({'), ('.join(REASONS)}). No reason fits? Then the step is the agent's: "
                       "take it out.")
    if any(kind(f["filename"]) == "agent" for f in shown) and not re.search(r"^\W*Agent[^\w\n]*:[^\w\n]*\w", text, re.M | re.I):
        out.append('Person and agent has no "Agent:" line: this changes what an AI tool gets. Say what the agent gets in '
                   "one call and what it records untold, or that neither changes.")
    return out


def added_lines(files, only=None):
    return "\n".join(line for f in files if only in (None, f["filename"])
                     for line in (f.get("patch") or "").splitlines() if line.startswith("+"))


def proves(check, ids, known, listed, nightly):
    """The named check exists: a nightly line, or a test the requirement lists, or one in the docs or this PR that is not another requirement's."""
    check = " ".join(check.split())
    for name in [check, *re.findall(r"\w+(?:_\w+){2,}", check)]:
        rule = re.match(r"ux_([a-z_]+)_(\d+)_", name)
        own = {f"UX-{rule[1].upper().replace('_', '-')}-{rule[2]}"} if rule else set(RULE.findall(name))
        if RULE.fullmatch(name) or (len(name) < 12 and name not in nightly) or (own and not own & set(ids) and name not in listed.replace("`", " ").replace(",", " ").split()):
            continue
        if name in nightly or re.search(r"(?<!\w)" + re.escape(name) + r"(?!\w)", known):
            return True
    return False


def spec_problems(body, files, spec, product=""):
    """A visible change names a requirement in the spec and a check that proves it."""
    copy = {f["filename"] for f in files if COPY.search(f["filename"]) and not NOT_SHIPPED.search(f["filename"])}
    seen = [f for f in files if (f["filename"] in copy or kind(f["filename"]))
            and not (f.get("status") == "renamed" and not f.get("changes"))]
    if not seen:
        return []
    how = ('Intent served needs "Spec: `UX-AREA-0`, checked by `ux_area_0_what_it_shows`". No requirement covers it? Write it in '
           "docs/ux/spec.md in this PR: what the maintainer said, in their words, or marked as proposed by you. Only if "
           'nobody can see a change: "Spec: none, <why>".')
    lines = [" ".join(line.split()) for line in SPEC_LINE.findall(section(body, "Intent served") or "")]
    if not lines and re.search(r"\bux_[a-z_]+_\d+_\w+|^\+- \*\*UX-", added_lines(files, "docs/ux/spec.md"), re.M):
        return []  # the PR writes its requirement or its check in the spec itself
    if not lines:
        return [f"No Spec line: this changes what a person or their AI tool sees ({seen[0]['filename']}). {how}"]
    out, rules = [], set(re.findall(r"^- \*\*(UX-[A-Z-]+-\d+)\*\*", spec, re.M))
    # A test still to write proves nothing.
    known, rule_text = ("".join(re.split(r"Test to write: `[^`]*`", " ".join(re.sub(r"\n\+?", " ", text).split())))
                        for text in ("\n".join([spec, product, added_lines(files)]), spec))
    nightly = {line["id"] for line in LINES if line["checks"]}
    moved = [line for line in (section(body, "Person and agent") or "").splitlines() if "(moved)" in line.lower()]
    for line in lines:
        ids = RULE.findall(re.split(r"\bchecked by\b", line, flags=re.I)[0])
        if not ids:
            shown = [f["filename"] for f in seen
                     if (f["filename"] in copy and (added_lines([f]) or f.get("patch") is None))
                     or (new_asks(f) and not any(f["filename"].rsplit("/", 1)[-1] in m for m in moved))]
            if not re.match(r"none\b\W+\w+\W+\w+", line, re.I):
                out.append(f"The Spec line names no requirement. {how}")
            elif shown:
                out.append(f"The Spec line says none, but {shown[0]} changes words, looks or controls a person sees. {how}")
            continue
        out += [f"{i} is not a requirement in docs/ux/spec.md. {how}" for i in ids if i not in rules]
        checks = re.findall(r"`([^`]+)`", re.split(r"\bchecked by\b", line + " checked by ", maxsplit=1, flags=re.I)[1])
        own = "".join(part for part in re.split(r"(?=- \*\*UX-)", rule_text) if RULE.search(part) and RULE.search(part)[0] in ids)
        if not any(proves(c, ids, known, own, nightly) for c in checks):
            out.append(f"The Spec line for {ids[0]} names no check that is there: a test named in that requirement or added in this "
                       f"PR, or a nightly line. An older test? Add its name to the requirement. {how}")
    return out


def main(argv):
    body = Path(argv[1]).read_text()
    data = json.loads(Path(argv[2]).read_text())
    files = [f for page in data for f in page] if data and isinstance(data[0], list) else data
    found = problems(body, files)
    if len(argv) > 3:
        docs = Path(argv[3])
        product = "\n".join(p.read_text() for p in sorted(docs.glob("product/*.md")))
        found += spec_problems(body, files, (docs / "ux/spec.md").read_text(), product)
    for p in found:
        print(p)
    if found:
        print('Fix: docs/DESIGN.md, "Person and agent", says what is a person\'s to do, and docs/ux/spec.md how the product '
              "behaves. Change the design, the spec or the PR description, then re-run the failed conclusion job. An "
              "edited description needs no push.")
        return 1
    print("Each step this leaves to a person has a reason" + (", and a visible change its requirement and check." if len(argv) > 3 else "."))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
