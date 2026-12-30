#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""The branches a release may be made from.

`main` is the usual line. `release` is short-lived: cut from a commit of main so a
release can be tested while other changes keep merging (docs/RELEASING.md). Every
release script takes the line from here, so no other branch can ever release.
"""

LINES = ("main", "release")


def pr_branch(line: str) -> str:
    """The branch release-please keeps the Release PR of `line` on."""
    if line not in LINES:
        raise ValueError(f"no release is made from branch {line!r}")
    return f"release-please--branches--{line}"


def line_of(branch: object) -> str | None:
    """The line whose Release PR lives on `branch`, or None for any other branch."""
    return next((line for line in LINES if pr_branch(line) == branch), None)


def is_release_pr(base_ref: object, head_ref: object) -> bool:
    """A Release PR merges into the line it was made for, never into the other one."""
    line = line_of(head_ref)
    return line is not None and base_ref == line
