#!/usr/bin/env python3
"""Planted cases for tools/hygiene_weakened.py: each runs on a new Git repository."""

from __future__ import annotations

import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import hygiene_weakened  # noqa: E402

LEDGER = """TARGET_BASELINES: dict[str, int] = {{
    "x86_64-unknown-linux-gnu": {size},{tail}
}}
"""


class LoadTest(unittest.TestCase):
    def test_the_test_suite_module_is_registered_under_its_name(self) -> None:
        suite = hygiene_weakened.testsuite
        self.assertIs(sys.modules.get(suite.__name__), suite)


class WeakenedChecksTest(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.root = Path(self.tmp.name)
        self.git("init", "-q", "-b", "main")
        self.write("crates/demo/src/lib.rs", '#[test]\n#[ignore = "slow, LIM-1"]\nfn old() {}\n')
        self.write("tools/measure/size_ledger.py", LEDGER.format(size="100", tail=""))
        self.write("tools/pandoc-testsuite/exclusions.json", '{"exclusions": []}\n')
        self.commit("base")
        self.git("checkout", "-q", "-b", "topic")

    def tearDown(self) -> None:
        self.tmp.cleanup()

    def git(self, *argv: str) -> None:
        subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@example.com", *argv],
                       cwd=self.root, check=True, capture_output=True)

    def write(self, rel: str, text: str) -> None:
        path = self.root / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")

    def commit(self, message: str) -> None:
        self.git("add", "-A")
        self.git("commit", "-q", "-m", message)

    def findings(self) -> list[str]:
        return hygiene_weakened.check_weakened(self.root, "main")

    def test_new_ignore_with_no_id_fails(self) -> None:
        self.write("crates/demo/src/lib.rs",
                   '#[test]\n#[ignore = "slow, LIM-1"]\nfn old() {}\n#[test]\n#[ignore]\nfn new() {}\n')
        self.assertEqual(
            self.findings(),
            ["crates/demo/src/lib.rs:5: new ignore mark with no register or issue id: #[ignore]"],
        )

    def test_new_ignore_with_a_register_id_passes(self) -> None:
        self.write("crates/demo/src/lib.rs",
                   '#[test]\n#[ignore = "slow, LIM-1"]\nfn old() {}\n#[test]\n#[ignore = "LIM-281"]\nfn new() {}\n')
        self.assertEqual(self.findings(), [])

    def test_new_ignore_with_the_id_on_the_next_line_passes(self) -> None:
        self.write("crates/demo/src/lib.rs",
                   '#[test]\n#[ignore = "slow, LIM-1"]\nfn old() {}\n#[test]\n#[ignore =\n    "see I-MDW-13"]\nfn new() {}\n')
        self.assertEqual(self.findings(), [])

    def test_a_new_ignore_that_needs_the_oracle_passes_with_no_id(self) -> None:
        self.write("crates/demo/src/lib.rs",
                   '#[test]\n#[ignore = "slow, LIM-1"]\nfn old() {}\n#[test]\n#[ignore = "needs WEAVON_ORACLE_PANDOC"]\nfn new() {}\n')
        self.assertEqual(self.findings(), [])

    def test_a_new_ignore_that_fails_against_the_oracle_needs_an_id(self) -> None:
        self.write("crates/demo/src/lib.rs",
                   '#[test]\n#[ignore = "slow, LIM-1"]\nfn old() {}\n#[test]\n#[ignore = "fails, 2 inputs differ from the oracle"]\nfn new() {}\n')
        self.assertEqual(
            self.findings(),
            ['crates/demo/src/lib.rs:5: new ignore mark with no register or issue id: #[ignore = "fails, 2 inputs differ from the oracle"]'],
        )

    def test_a_new_reason_that_keeps_its_id_passes(self) -> None:
        self.write("crates/demo/src/lib.rs", '#[test]\n#[ignore = "slower now, LIM-1"]\nfn old() {}\n')
        self.assertEqual(self.findings(), [])

    def test_a_mark_with_an_id_swapped_for_a_bare_mark_fails(self) -> None:
        self.write("crates/demo/src/lib.rs", '#[test]\nfn old() {}\n#[test]\n#[ignore]\nfn new() {}\n')
        self.assertEqual(
            self.findings(),
            ["crates/demo/src/lib.rs:4: new ignore mark with no register or issue id: #[ignore]"],
        )

    def test_a_new_windows_skip_with_no_id_fails(self) -> None:
        self.write("crates/demo/src/lib.rs",
                   '#[test]\n#[ignore = "slow, LIM-1"]\nfn old() {}\nfn f(xs: &[u8]) {\n'
                   '    for _ in xs {\n        if cfg!(windows) {\n            continue;\n        }\n    }\n}\n')
        self.assertEqual(
            self.findings(),
            ["crates/demo/src/lib.rs:6: new skip mark with no register or issue id: if cfg!(windows) {"],
        )

    def test_platform_code_that_returns_in_a_later_block_is_no_skip(self) -> None:
        self.write("crates/demo/src/lib.rs",
                   '#[test]\n#[ignore = "slow, LIM-1"]\nfn old() {}\nfn f(p: &str) -> &str {\n'
                   '    if cfg!(windows) {\n        if let Some(r) = p.strip_prefix("x") {\n'
                   '            return r;\n        }\n    }\n    p\n}\n')
        self.assertEqual(self.findings(), [])

    def test_a_test_that_returns_early_on_a_platform_is_a_skip(self) -> None:
        self.write("crates/demo/src/lib.rs",
                   '#[test]\n#[ignore = "slow, LIM-1"]\nfn old() {}\n#[test]\nfn new() {\n'
                   '    if cfg!(windows) {\n        return;\n    }\n}\n')
        self.assertEqual(
            self.findings(),
            ["crates/demo/src/lib.rs:6: new skip mark with no register or issue id: if cfg!(windows) {"],
        )

    def test_platform_code_that_returns_a_value_is_no_skip(self) -> None:
        self.write("crates/demo/src/lib.rs",
                   '#[test]\n#[ignore = "slow, LIM-1"]\nfn old() {}\nfn f(name: &str) -> Option<&str> {\n'
                   '    if cfg!(windows) && name == "NUL" {\n        return None;\n    }\n    Some(name)\n}\n')
        self.assertEqual(self.findings(), [])

    def test_a_raised_baseline_number_fails(self) -> None:
        self.write("tools/measure/size_ledger.py", LEDGER.format(size="105", tail=""))
        self.assertEqual(
            self.findings(),
            ["tools/measure/size_ledger.py:1: 'x86_64-unknown-linux-gnu' got weaker (100 to 105) "
             "with no register or issue id in its line or entry"],
        )

    def test_a_raised_baseline_number_with_an_id_passes(self) -> None:
        self.write("tools/measure/size_ledger.py", LEDGER.format(size="105,  # LIM-282", tail="").replace(",,", ","))
        self.assertEqual(self.findings(), [])

    def test_a_lower_baseline_number_and_a_new_target_pass(self) -> None:
        self.write("tools/measure/size_ledger.py",
                   LEDGER.format(size="95", tail='\n    "aarch64-apple-darwin": 90,'))
        self.assertEqual(self.findings(), [])

    def test_a_folder_group_split_into_file_groups_is_weaker_only_when_the_sum_grows(self) -> None:
        base = '{"checks": {"pandoc-version": {"site/": {"count": 3, "reason": "r"}}}}\n'
        self.write("tools/repo-hygiene-baseline.json", base)
        self.commit("hygiene baseline")
        self.git("checkout", "-q", "-b", "split")
        split = ('{"checks": {"pandoc-version": {"site/a.html": {"count": 2, "reason": "r"}, '
                 '"site/b.html": {"count": %d, "reason": "r"}}}}\n')
        self.write("tools/repo-hygiene-baseline.json", split % 1)
        self.commit("split")
        self.assertEqual(hygiene_weakened.check_weakened(self.root, "topic"), [])
        self.write("tools/repo-hygiene-baseline.json", split % 2)
        self.assertEqual(
            hygiene_weakened.check_weakened(self.root, "topic"),
            ["tools/repo-hygiene-baseline.json:1: 'pandoc-version:site/' got weaker (3 to 4) "
             "with no register or issue id in its line or entry"],
        )

    def test_a_new_exclusion_needs_an_id_in_its_entry(self) -> None:
        self.write("tools/pandoc-testsuite/exclusions.json",
                   '{"exclusions": [{"id": "command/00000000000000a1", "reason": "oracle fails"},'
                   ' {"id": "command/00000000000000b1", "reason": "oracle fails, LIM-283"}]}\n')
        self.assertEqual(
            self.findings(),
            ["tools/pandoc-testsuite/exclusions.json:1: 'command/00000000000000a1' got weaker (0 to 1) "
             "with no register or issue id in its line or entry"],
        )

    def test_an_exclusion_that_moves_from_its_title_to_its_hash_is_the_same_exclusion(self) -> None:
        self.git("checkout", "-q", "main")
        self.write("tools/pandoc-testsuite/exclusions.json",
                   '{"exclusions": [{"id": "old/fmt/writer/basic", "reason": "oracle fails"}]}\n')
        self.commit("title id")
        self.git("checkout", "-q", "topic")
        self.git("merge", "-q", "main")
        stored = hygiene_weakened.testsuite.stored_id("old/fmt/writer/basic")
        self.assertRegex(stored, r"^old/[0-9a-f]{16}$")
        self.write("tools/pandoc-testsuite/exclusions.json",
                   '{"exclusions": [{"id": "%s", "reason": "oracle fails"}]}\n' % stored)
        self.assertEqual(self.findings(), [])

    def test_on_the_base_branch_the_last_commit_is_checked(self) -> None:
        self.git("checkout", "-q", "main")
        self.write("tools/measure/size_ledger.py", LEDGER.format(size="105", tail=""))
        self.commit("raise")
        self.assertEqual(len(self.findings()), 1)


class OracleIgnoreMarksTest(unittest.TestCase):
    def test_the_count_of_oracle_ignore_marks_is_pinned(self) -> None:
        root = Path(__file__).resolve().parents[1]
        self.assertEqual(
            hygiene_weakened.count_oracle_ignore_marks(root), hygiene_weakened.ORACLE_IGNORE_MARK_COUNT,
            "set ORACLE_IGNORE_MARK_COUNT in tools/hygiene_weakened.py to the new count in the same commit",
        )


if __name__ == "__main__":
    unittest.main()
