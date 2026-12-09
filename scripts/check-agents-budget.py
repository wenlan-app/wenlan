#!/usr/bin/env python3
"""Fail when an AGENTS.md instruction chain is too large for Codex.

Codex joins the AGENTS.md files from the repository root down to the working
folder and stops reading at 32 KiB, so an oversized chain silently hides the
closest rules. The same limit is a Rust test
(`agents_instruction_chains_fit_codex_default_budget` in
crates/wenlan-core/src/drift_guard.rs), but a docs-only PR runs no Rust tests.
This copy runs in the docs lane so such a PR cannot land over the limit.
Keep the two calculations the same.
"""

from __future__ import annotations

import subprocess
import sys
from pathlib import Path, PurePosixPath

BUDGET = 32 * 1024
JOIN_BYTES = 2  # Codex joins instruction files with a blank line.


def chain_bytes(files: dict[str, int], leaf: str) -> int:
    leaf_dir = PurePosixPath(leaf).parent
    sizes = [
        size
        for path, size in files.items()
        if leaf_dir == PurePosixPath(path).parent
        or PurePosixPath(path).parent in leaf_dir.parents
    ]
    return sum(sizes) + max(len(sizes) - 1, 0) * JOIN_BYTES


def oversized_chains(files: dict[str, int], budget: int = BUDGET) -> list[str]:
    found = []
    for leaf in sorted(files):
        size = chain_bytes(files, leaf)
        if size > budget:
            found.append(f"{leaf}: {size} bytes, {size - budget} over")
    return found


def tracked_agents_files(root: Path) -> dict[str, int]:
    listed = subprocess.run(
        ["git", "ls-files", "*AGENTS.md"],
        cwd=root,
        check=True,
        capture_output=True,
        text=True,
    ).stdout.split("\n")
    return {
        path: (root / path).stat().st_size
        for path in listed
        if path and PurePosixPath(path).name == "AGENTS.md"
    }


def main() -> int:
    root = Path(__file__).resolve().parent.parent
    found = oversized_chains(tracked_agents_files(root))
    if not found:
        return 0
    print(
        f"AGENTS.md instruction chain(s) are over Codex's {BUDGET}-byte limit, "
        "so Codex would stop reading before the closest rules.\n"
        "Move facts, flag wiring and long rationale to the nearest REFERENCE.md "
        "or a docs/ page and link to it. Do not raise the limit.\n"
        + "\n".join(found),
        file=sys.stderr,
    )
    return 1


if __name__ == "__main__":
    raise SystemExit(main())
