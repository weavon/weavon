"""Unit tests for crates/weavon-highlight/tools/oracle-tokens.py."""

from __future__ import annotations

import importlib.util
import tempfile
import unittest
from pathlib import Path

TOOL_PATH = Path(__file__).resolve().parent / "oracle-tokens.py"
SPEC = importlib.util.spec_from_file_location("oracle_tokens", TOOL_PATH)
assert SPEC is not None and SPEC.loader is not None
oracle_tokens = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(oracle_tokens)

VALID_CASE = "@@ case\tbash/demo\tbash\nx --f\n@@ tokens\nex:x\t--: \tat:--f\n"


class OracleTokensValidationTests(unittest.TestCase):
    def write_case(self, tmp: str, content: str) -> Path:
        path = Path(tmp) / "cases.txt"
        path.write_text(content, encoding="utf-8")
        return path

    def test_rejects_non_header_prefix_before_first_marker(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            path = self.write_case(tmp, f"garbage\n{VALID_CASE}")
            with self.assertRaises(ValueError):
                oracle_tokens.cases(path)

    def test_rejects_unknown_flag(self) -> None:
        bad = "@@ case\tbash/demo\tbash\tINVALID\necho 1\n@@ tokens\nbu:echo\t--: \tdv:1\n"
        with tempfile.TemporaryDirectory() as tmp:
            path = self.write_case(tmp, bad)
            with self.assertRaises(ValueError):
                oracle_tokens.cases(path)

    def test_rejects_duplicate_case_identity_but_allows_distinct_code(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            dup = self.write_case(tmp, VALID_CASE + VALID_CASE)
            with self.assertRaises(ValueError):
                oracle_tokens.cases(dup)

            distinct = self.write_case(
                tmp,
                VALID_CASE + "@@ case\tbash/demo\tbash\necho 2\n@@ tokens\nbu:echo\t--: \tdv:2\n",
            )
            self.assertEqual(len(oracle_tokens.cases(distinct)), 2)

    def test_preserves_trailing_token_whitespace_in_comparison(self) -> None:
        self.assertTrue(oracle_tokens.compare_tokens("bu:echo\t--: \tdv:1\n", "bu:echo\t--: \tdv:1\n"))
        self.assertFalse(oracle_tokens.compare_tokens("bu:echo\t--: \tdv:1\n", "bu:echo\t--: \tdv:1 \n"))


if __name__ == "__main__":
    unittest.main()
