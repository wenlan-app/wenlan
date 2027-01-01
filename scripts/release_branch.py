#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Make a release from its own short-lived branch, so other changes keep merging (docs/RELEASING.md).

  python3 scripts/release_branch.py cut [--at SHA]   start `release` at a main commit whose CI passed
  python3 scripts/release_branch.py check            every fix made on `release` is on main too
  python3 scripts/release_branch.py return           once published: a local branch that gives main
                                                     the new version, ready for a pull request

`cut` is the only one that changes GitHub. Without --at it takes main's newest commit with green CI.
"""

import argparse
import json
import os
import re
import subprocess
import sys
from pathlib import Path

REPO = os.environ.get("GITHUB_REPOSITORY", "wenlan-app/wenlan")
RELEASE = re.compile(r"chore\(release\): release (\d+\.\d+\.\d+) \(#\d+\)")
CHECKS = {"conclusion", "maintainer gate"}
VERSION_FILES = ("version.txt", ".release-please-manifest.json", "CHANGELOG.md", "Cargo.toml",
                 "Cargo.lock", "crates/wenlan-mcp/npm/package.json", "crates/wenlan-mcp/npm/package-lock.json",
                 "crates/wenlan-cli/npm/package.json", "crates/wenlan-cli/npm/package-lock.json",
                 "plugin/.claude-plugin/plugin.json", "plugin-codex/.codex-plugin/plugin.json",
                 "plugin/scripts/wenlan-mcp-runner.sh", "plugin/skills/setup/SKILL.md",
                 "plugin-codex/skills/wenlan/references/setup.md", "plugin-codex/overlay.json",
                 "app/Cargo.toml", "app/tauri.conf.json", "package.json", "release-please-config.json")


class Refused(Exception):
    """The step is not safe now. The message says what to do."""


def run(*command, stdin=None):
    done = subprocess.run(command, input=stdin, capture_output=True, text=True)
    if done.returncode:
        raise Refused(f"{' '.join(command[:3])} failed: {(done.stderr or done.stdout).strip()}")
    return done.stdout.strip()


def git(*args, stdin=None):
    return run("git", *args, stdin=stdin)


def gh(path, *args):
    return json.loads(run("gh", "api", f"repos/{REPO}/{path}", *args) or "null")


def guarded(rules):
    """The branch lands changes only through the merge queue, with both checks required."""
    checks = {check["context"] for rule in rules if rule["type"] == "required_status_checks"
              for check in rule["parameters"]["required_status_checks"]}
    return any(rule["type"] == "merge_queue" for rule in rules) and checks >= CHECKS


def pick(runs, at=None):
    """The commit to cut: main's newest with green CI, or `at` when its CI is green."""
    green = [run["head_sha"] for run in sorted(runs, key=lambda run: run["created_at"], reverse=True)
             if run["event"] == "push" and run["head_branch"] == "main" and run["conclusion"] == "success"]
    if at is None and green:
        return green[0]
    if at in green:
        return at
    raise Refused(f"main's CI is not green at {at or 'any recent commit'}. "
                  "Pick another commit, or rerun main's CI there and wait")


def cut(at):
    if any(ref["ref"] == "refs/heads/release" for ref in gh("git/matching-refs/heads/release")):
        raise Refused("a release branch exists already. Finish that release and delete the branch first")
    if not guarded(gh("rules/branches/release")):
        raise Refused("GitHub has no merge queue with both checks for the branch `release`")
    query = "event=push&branch=main&status=success&per_page=100" + (f"&head_sha={at}" if at else "")
    sha = pick(gh(f"actions/workflows/ci.yml/runs?{query}")["workflow_runs"], at)
    git("cat-file", "-e", f"{sha}:scripts/release_branch.py")
    gh("git/refs", "-f", "ref=refs/heads/release", "-f", f"sha={sha}")
    later = git("log", "--format=  %h %s", f"{sha}..origin/main")
    print(f"release starts at {sha}\nNot in it, merged later:\n{later or '  nothing'}")


def commits(span):
    found = []
    for line in git("log", "--no-merges", "--format=%H %s", span).splitlines():
        sha, _, subject = line.partition(" ")
        patch = git("patch-id", "--stable", stdin=git("show", sha) + "\n").split(" ")[0]
        found.append((sha, subject, patch, git("show", "-s", "--format=%B", sha)))
    return found


def check():
    at = git("merge-base", "origin/main", "origin/release")
    fixes = [fix for fix in commits(f"{at}..origin/release") if not RELEASE.fullmatch(fix[1])]
    main = commits(f"{at}..origin/main")
    reverted = set()
    active = []
    for sha, subject, patch, message in main:
        if sha not in reverted:
            active.append((sha, patch))
            reverted.update(re.findall(r"This reverts commit ([0-9a-f]{40})\b", message))
    patches = {patch for _, patch in active if patch}
    lost = []
    for sha, subject, patch, message in fixes:
        picked = re.findall(r"\(cherry picked from commit ([0-9a-f]{40})\)", message)
        on_main = False
        for source in picked:
            if subprocess.run(["git", "merge-base", "--is-ancestor", source, "origin/main"],
                              stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL).returncode != 0:
                continue
            source_reverted = set()
            for main_sha, _, _, main_message in commits(f"{source}..origin/main"):
                if main_sha not in source_reverted:
                    source_reverted.update(re.findall(r"This reverts commit ([0-9a-f]{40})\b", main_message))
            if source not in source_reverted:
                on_main = True
                break
        if (not patch or patch not in patches) and not on_main:
            lost.append(subject)
    if lost:
        raise Refused("on release but not on main, so the next release would lose them:\n  " + "\n  ".join(lost))
    print(f"{len(fixes)} fixes on release, all on main too")
    return at


def with_start(config, sha):
    """The release tag is not in main's history, so release-please is told where to start its next list."""
    return json.dumps({"packages": config["packages"], "last-release-sha": sha, "$schema": config["$schema"]},
                      indent=2) + "\n"


def bring_back():
    at = check()
    if git("status", "--porcelain", "--untracked-files=no"):
        raise Refused("this checkout has changes of its own")
    if git("ls-files", "--others", "--exclude-standard", "-z"):
        raise Refused("this checkout has untracked files of its own")
    releases = [(sha, RELEASE.fullmatch(subject)) for sha, _, subject in (
        line.partition(" ") for line in git("log", "--format=%H %s", f"{at}..origin/release").splitlines())]
    done = [(sha, match[1]) for sha, match in releases if match]
    if len(done) != 1:
        raise Refused(f"expected one version step on release, found {len(done)}")
    sha, version = done[0]
    release = gh(f"releases/tags/v{version}")
    if gh(f"git/ref/tags/v{version}")["object"]["sha"] != sha or release.get("draft") is not False or release.get("prerelease") is not False:
        raise Refused(f"v{version} is not published from {sha}")
    git("switch", "--no-track", "-c", f"release-back-{version}", "origin/main")
    for name in ("version.txt", ".release-please-manifest.json"):
        Path(name).write_text(git("show", f"{sha}:{name}") + "\n", encoding="utf-8")
    git("apply", "--3way", stdin=git("show", "--format=", sha, "--", "CHANGELOG.md") + "\n")
    config = Path("release-please-config.json")
    config.write_text(with_start(json.loads(config.read_text(encoding="utf-8")), at), encoding="utf-8")
    run("bash", "scripts/bump-version.sh")
    changed = (set(git("diff", "--name-only", "-z", "HEAD").split("\0")) |
               set(git("ls-files", "--others", "--exclude-standard", "-z").split("\0"))) - {""}
    unexpected = changed - set(VERSION_FILES)
    if unexpected:
        raise Refused("unexpected changed files: " + ", ".join(sorted(unexpected)))
    git("add", "--", *sorted(changed))
    git("commit", "-m", f"chore: main has version {version} after its release branch", "-m", "Built-by: automation", "--", *sorted(changed))
    print(f"branch release-back-{version} is ready. Open its pull request, then delete the branch release")


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    steps = parser.add_subparsers(dest="step", required=True)
    steps.add_parser("cut").add_argument("--at", metavar="SHA")
    steps.add_parser("check")
    steps.add_parser("return")
    args = parser.parse_args(argv)
    try:
        git("fetch", "--quiet", "--tags", "origin", "main", *([] if args.step == "cut" else ["release"]))
        if args.step == "cut":
            cut(git("rev-parse", "--verify", args.at + "^{commit}") if args.at else None)
        elif args.step == "check":
            check()
        else:
            bring_back()
    except Refused as error:
        print(f"Stopped: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
