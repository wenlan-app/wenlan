#!/usr/bin/env python3
"""Decide whether the macOS and Windows lanes run for one CI event.

Hosted macOS runs at most five jobs at once and GitHub's arm64 pool is often
short: a queued macOS job that waits 15 minutes for a runner is cancelled
("not acquired by Runner"), and the merge queue drops the entry. So:

- Only a manual run has the macOS tests. One is started on main every night
  (nightly-full-test.yml), and a release needs a recent one that passed
  (scripts/mac_tests_proof.py). A manual run with `macos` off has none.
- PR pushes, the merge queue and main pushes never run macOS. Nothing that
  lands waits for a macOS runner.
- The Release PR builds the macOS download and checks that it starts
  (`darwin-preflight`), and runs no other macOS job.
- The main push runs every Windows job its files wake.
- Windows runs on a PR push and in the merge queue only when native code
  changed: the desktop app shell, Windows packaging and scripts, or C-family
  and build-script sources. Shared Rust, the CLI, the MCP server, the web UI
  and this workflow are proved on Linux; a Windows-only break in them shows
  on the main push and is fixed forward before the next release.

Main pushes, manual runs and release-please keep the Windows lane.
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path

# Paths that never need a macOS or Windows runner. They are covered by the
# Linux frontend, browser e2e, web build and workflow-contract jobs; the main
# push still runs the Windows lane for them after merge. The rest of tooling/ is
# NOT here: its Vite configs decide where the Tauri and Review bundles are written.
NATIVE_IRRELEVANT_DIRS = (
    "app/ui/",
    "app/e2e/",
    "app/public/",
    "tooling/preview/",
    "tooling/review/",
)
NATIVE_IRRELEVANT_FILES = frozenset(
    {
        ".github/workflows/ci.yml",
        "index.html",
        "vite.config.ts",
        "vitest.config.ts",
        "playwright.config.ts",
        "tsconfig.json",
        "tooling/tsconfig.tools.json",
    }
)


# Paths whose change can only be proved on a native runner. Everything else is
# proved on Linux for a PR, on Windows after merge and on macOS every night.
NATIVE_ONLY_DIRS = ("app/", "crates/wenlan-remote-link/", "crates/wenlan-tray/")
# The background-service code is different code on each system.
NATIVE_ONLY_FILES = frozenset(
    {
        "crates/wenlan-cli/src/commands/service.rs",
        "crates/wenlan-cli/src/commands/service_binding.rs",
        # Icon registration has distinct macOS, Unix, and Windows behavior.
        "crates/wenlan-cli/src/commands/icon.rs",
    }
)
NATIVE_ONLY_SUFFIXES = (
    ".ps1", ".nsi", ".wxs", ".c", ".cc", ".cpp", ".cxx", ".h", ".hh", ".hpp", ".hxx", ".m", ".mm",
)


def native_only(path: str) -> bool:
    if not native_relevant(path):
        return False
    name = path.rsplit("/", 1)[-1]
    return (
        path.startswith(NATIVE_ONLY_DIRS)
        or path in NATIVE_ONLY_FILES
        or "windows" in path.lower()
        or name == "build.rs"
        or name.endswith(NATIVE_ONLY_SUFFIXES)
    )


class LaneError(Exception):
    pass


def native_relevant(path: str) -> bool:
    if path in NATIVE_IRRELEVANT_FILES:
        return False
    return not path.startswith(NATIVE_IRRELEVANT_DIRS)


def lane_allowed(
    *,
    platform: str,
    event_name: str,
    head_ref: str,
    files: list[str],
    macos_input: bool = True,
) -> bool:
    if platform not in ("macos", "windows", "darwin-preflight"):
        raise LaneError(f"unknown platform {platform!r}")
    if event_name not in ("pull_request", "merge_group", "push", "workflow_dispatch"):
        raise LaneError(f"unsupported event {event_name!r}")
    release_pr = event_name == "pull_request" and head_ref.startswith("release-please--branches--")
    if platform in ("macos", "darwin-preflight"):
        if event_name == "workflow_dispatch":
            return macos_input
        return release_pr and platform == "darwin-preflight"
    if event_name in ("pull_request", "merge_group") and not release_pr:
        return any(native_only(path) for path in files)
    return True


def _load_files(raw_values: list[str]) -> list[str]:
    files: set[str] = set()
    for raw in raw_values:
        value = json.loads(raw or "[]")
        if not isinstance(value, list) or not all(isinstance(p, str) for p in value):
            raise LaneError("each --files-json must be a JSON list of paths")
        files.update(value)
    return sorted(files)


def _main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--platform", required=True)
    parser.add_argument("--event-name", required=True)
    parser.add_argument("--head-ref", default="")
    # A manual run's `macos` input: empty on every other event.
    parser.add_argument("--macos-input", choices=["true", "false", ""], default="")
    parser.add_argument("--files-json", action="append", default=[])
    parser.add_argument("--github-output")
    parser.add_argument("--output-name", default="allowed")
    args = parser.parse_args(argv)
    try:
        files = _load_files(args.files_json)
        allowed = lane_allowed(
            platform=args.platform,
            event_name=args.event_name,
            head_ref=args.head_ref,
            files=files,
            macos_input=args.macos_input != "false",
        )
    except (LaneError, json.JSONDecodeError) as error:
        print(f"ci_native_lane: {error}", file=sys.stderr)
        return 1
    if re.fullmatch(r"[A-Za-z0-9_-]+", args.output_name) is None:
        print("ci_native_lane: bad output name", file=sys.stderr)
        return 1
    line = f"{args.output_name}={'true' if allowed else 'false'}"
    native = [path for path in files if native_only(path)]
    print(f"{args.platform} lane on {args.event_name}: {line}")
    if args.event_name in ("pull_request", "merge_group"):
        print(f"native files: {native or 'none'}")
    if args.github_output:
        with Path(args.github_output).open("a", encoding="utf-8") as output:
            output.write(line + "\n")
    else:
        print(line)
    return 0


if __name__ == "__main__":
    raise SystemExit(_main(sys.argv[1:]))
