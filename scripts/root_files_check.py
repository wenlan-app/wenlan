#!/usr/bin/env python3
"""Fail a pull request that adds something new to the repository root.

The root is the first thing a visitor sees, and it fills up one file at a time.
CI's `conclusion` job runs this on every pull request.

Usage: git ls-tree --name-only HEAD | root_files_check.py
"""
import sys

# Every allowed root entry, grouped by why it is there. Add one only when a tool
# looks for it in the root by name, or it is a new top-level source folder.
ALLOWED = {
    "GitHub and git read it here": """
        .gitattributes .githooks .github .gitignore LICENSE THIRD_PARTY_NOTICES
        README.md README.es-ES.md README.zh-Hans.md README.zh-Hant.md""",
    "contributors and AI tools read it here": """
        .agents .claude .claude-plugin AGENTS.md ARCHITECTURE.md CLAUDE.md glama.json""",
    "the release reads it here": """
        .release-please-manifest.json CHANGELOG.md install.sh release-please-config.json
        version.txt""",
    "a Rust tool reads it here": """
        .cargo .config Cargo.lock Cargo.toml clippy.toml rust-toolchain.toml""",
    "a web tool reads it here": """
        index.html package.json playwright.config.ts pnpm-lock.yaml public tsconfig.json
        tsconfig.tools.json vite.config.ts vitest.config.ts""",
    "people's AI tools install from it, or it is built from the one they do": """
        plugin plugin-agents plugin-codex plugin-contract.json plugin-directory""",
    "source folder": """
        app crates docker docs e2e preview relay review scripts src tooling vendor""",
}
ALLOWED_NAMES = frozenset(name for names in ALLOWED.values() for name in names.split())


def unexpected(names):
    return sorted(set(names) - ALLOWED_NAMES)


def main():
    names = sys.stdin.read().splitlines()
    if not names:
        print("No root entries were given, so nothing was checked.")
        return 1
    found = unexpected(names)
    for name in found:
        print(
            f"{name} is new in the repository root. Put a document in docs/, a script in "
            "scripts/ and a web tool's config in tooling/. If a tool needs it in the root, "
            "add it to scripts/root_files_check.py under its reason."
        )
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main())
