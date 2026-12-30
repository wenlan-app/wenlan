#!/usr/bin/env python3
"""Fail a pull request that edits files release-please owns.

`.claude/hooks/block-release-please-files.sh` blocks these edits in local
Claude Code sessions, but cloud project threads do not run repository hooks,
and most PRs now come from them. CI's `conclusion` job runs this on every
non-release pull request with the PR's file list from the API.

Owned: CHANGELOG.md, and Cargo.toml lines marked `x-release-please-version`
(the same files the hook guards; scripts that mention the marker are fine).

Usage: release_files_check.py <files.json> <base> <head>   (gh api --paginate --slurp .../pulls/N/files,
a list of pages; a single page is read too)
"""
import json
import re
import subprocess
import sys
from pathlib import Path

MARKER = "x-release-please-version"


def returned(base, head):
    """Whether head brings a version back from its release branch: it moves `last-release-sha`,
    which the first return adds, to an older commit of base. A changed config waits for the
    maintainer's yes (.github/maintainer-gate.txt)."""
    def git(*args):
        return subprocess.check_output(["git", *args], stderr=subprocess.DEVNULL, text=True).strip()

    try:
        old, new = (json.loads(git("show", f"{ref}:release-please-config.json")).get("last-release-sha")
                    for ref in (base, head))
        if not re.fullmatch(r"[0-9a-f]{40}", new or "") or new == (old or "").lower():
            return False
        git("merge-base", "--is-ancestor", new, base)
        return git("cat-file", "-t", new) == "commit"
    except (OSError, subprocess.CalledProcessError, ValueError, TypeError, AttributeError):
        return False


def problems(files, is_returned=False):
    out = []
    for f in files:
        name = f.get("filename", "")
        if (name == "CHANGELOG.md" and not is_returned) or name.endswith("/CHANGELOG.md"):
            out.append(f"{name} is written by release-please; drop this change.")
            continue
        if not (name == "Cargo.toml" or name.endswith("/Cargo.toml")):
            continue
        patch = f.get("patch")
        if patch is None and f.get("changes", 0):
            out.append(f"{name}: GitHub sent no diff, so its version line could not be checked; split the change.")
            continue
        for line in (patch or "").splitlines():
            if line[:1] in "+-" and not line.startswith(("+++", "---")) and MARKER in line and not is_returned:
                out.append(f"{name} changes a release-please version line; versions move only in the Release PR.")
                break
    return out


def main(argv):
    data = json.loads(Path(argv[1]).read_text())
    files = [f for page in data for f in page] if data and isinstance(data[0], list) else data
    found = problems(files, len(argv) == 4 and returned(argv[2], argv[3]))
    for p in found:
        print(p)
    if found:
        return 1
    print("No release-please files changed.")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
