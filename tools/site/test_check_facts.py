from __future__ import annotations

import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

import check_facts  # noqa: E402
import site_data  # noqa: E402

TOKENS = check_facts.build_fact_tokens(site_data.load_repo_facts(site_data.ROOT))
RESULT = TOKENS["pandoc_testsuite_of"].value


def scope_lines(unreleased: str) -> list[int]:
    text = f"# Changelog\n\n## [Unreleased]\n\n{unreleased}\n## [0.1.0] - 2026-01-01\n\n- {RESULT} tests pass.\n"
    return [finding.line for finding in check_facts._scope_findings("CHANGELOG.md", text, TOKENS)]


class ScopeRuleTest(unittest.TestCase):
    def test_a_released_changelog_section_needs_no_tree_count(self) -> None:
        self.assertEqual(scope_lines(""), [])

    def test_the_unreleased_section_needs_the_tree_count(self) -> None:
        self.assertEqual(scope_lines(f"- {RESULT} tests pass.\n"), [5])


if __name__ == "__main__":
    unittest.main()
