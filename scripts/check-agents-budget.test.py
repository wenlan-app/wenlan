#!/usr/bin/env python3
"""Unit tests for scripts/check-agents-budget.py."""

from __future__ import annotations

import importlib.util
import unittest
from pathlib import Path

SCRIPT = Path(__file__).with_name("check-agents-budget.py")
SPEC = importlib.util.spec_from_file_location("check_agents_budget", SCRIPT)
assert SPEC is not None
module = importlib.util.module_from_spec(SPEC)
assert SPEC.loader is not None
SPEC.loader.exec_module(module)

# The same numbers as the Rust test
# `agents_instruction_chain_calculation_excludes_siblings_and_bites`.
FILES = {
    "AGENTS.md": 100,
    "crates/wenlan-core/AGENTS.md": 200,
    "crates/wenlan-core/src/eval/AGENTS.md": 300,
    "app/AGENTS.md": 400,
}


class CheckAgentsBudgetTests(unittest.TestCase):
    def test_chain_counts_ancestors_and_not_siblings(self) -> None:
        self.assertEqual(
            module.chain_bytes(FILES, "crates/wenlan-core/src/eval/AGENTS.md"), 604
        )
        self.assertEqual(module.chain_bytes(FILES, "app/AGENTS.md"), 502)
        self.assertEqual(module.chain_bytes(FILES, "AGENTS.md"), 100)

    def test_only_the_chain_over_the_limit_is_reported(self) -> None:
        self.assertEqual(
            module.oversized_chains(FILES, 600),
            ["crates/wenlan-core/src/eval/AGENTS.md: 604 bytes, 4 over"],
        )
        self.assertEqual(module.oversized_chains(FILES, 604), [])

    def test_limit_is_the_codex_default(self) -> None:
        self.assertEqual(module.BUDGET, 32768)


if __name__ == "__main__":
    unittest.main()
