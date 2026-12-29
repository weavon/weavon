#!/usr/bin/env python3

from __future__ import annotations

import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SCRIPT = ROOT / "tools/check_adrs.py"
OUTSIDE_LINK = re.compile(r"\]\((\.\./[^)#\s]+)")


class CheckAdrsTest(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory(prefix="weavon-adr-")
        self.root = Path(self.tmp.name)
        self.folder = self.root / "docs/adr"
        shutil.copytree(ROOT / "docs/adr", self.folder)
        for record in self.folder.glob("*.md"):
            for target in OUTSIDE_LINK.findall(record.read_text(encoding="utf-8")):
                placeholder = (self.folder / target).resolve()
                placeholder.parent.mkdir(parents=True, exist_ok=True)
                placeholder.touch()

    def tearDown(self) -> None:
        self.tmp.cleanup()

    def run_check(self, root: Path) -> subprocess.CompletedProcess:
        return subprocess.run(
            [sys.executable, "-B", str(SCRIPT), "--root", str(root)],
            capture_output=True,
            text=True,
            check=False,
        )

    def remove_line(self, name: str, line: str) -> None:
        path = self.folder / name
        lines = path.read_text(encoding="utf-8").splitlines(keepends=True)
        self.assertIn(line + "\n", lines)
        path.write_text("".join(item for item in lines if item != line + "\n"), encoding="utf-8")

    def assertFailsWith(self, message: str) -> None:
        result = self.run_check(self.root)
        self.assertEqual(result.returncode, 1, result.stdout)
        self.assertIn(message, result.stderr)

    def test_the_records_of_the_repository_pass(self) -> None:
        result = self.run_check(ROOT)
        self.assertEqual(result.returncode, 0, result.stderr)
        records = len(list((ROOT / "docs/adr").glob("[0-9][0-9][0-9][0-9]-*.md")))
        self.assertIn(f"{records} records are in the index", result.stdout)

    def test_the_copy_passes_before_a_fault(self) -> None:
        self.assertEqual(self.run_check(self.root).returncode, 0)

    def test_an_undated_snapshot_of_origin_main_fails(self) -> None:
        path = self.folder / "0012-revisions-and-anchors.md"
        text = path.read_text(encoding="utf-8")
        dated = "When this record was written, on 2026-12-14, Weavon on `origin/main` had no `edit` command"
        self.assertIn(dated, text)
        path.write_text(text.replace(dated, "Today, on `origin/main`, Weavon has no `edit` command"), encoding="utf-8")
        line = text[: text.index(dated)].count("\n") + 1
        self.assertFailsWith(f"0012-revisions-and-anchors.md:{line}: names origin/main with no date")

    def test_an_undated_snapshot_column_fails(self) -> None:
        path = self.folder / "0001-commands.md"
        text = path.read_text(encoding="utf-8")
        table = "\n| Command | Today, on `origin/main` | Target |\n| --- | --- | --- |\n| `check` | exists | `check` |\n"
        line = text.count("\n") + 2
        path.write_text(text + table, encoding="utf-8")
        self.assertFailsWith(f"0001-commands.md:{line}: names origin/main with no date")

    def test_an_index_link_to_a_missing_file_fails(self) -> None:
        (self.folder / "review-sheet.md").unlink()
        self.assertFailsWith("README.md names review-sheet.md, which does not exist")

    def test_a_record_link_to_a_missing_record_fails(self) -> None:
        self.replace_text("0002-locators.md", "](0003-stability.md)", "](0003-stabilty.md)")
        self.assertFailsWith("0002-locators.md names 0003-stabilty.md, which does not exist")

    def test_a_link_with_a_title_to_a_missing_record_fails(self) -> None:
        self.replace_text("0002-locators.md", "](0003-stability.md)", '](0003-stabilty.md "Stability")')
        self.assertFailsWith("0002-locators.md names 0003-stabilty.md, which does not exist")

    def test_an_angle_bracket_link_to_a_missing_file_fails(self) -> None:
        self.replace_text("0002-locators.md", "](0003-stability.md)", "](<missing file.md>)")
        self.assertFailsWith("0002-locators.md names missing file.md, which does not exist")

    def test_a_reference_link_to_a_missing_file_fails(self) -> None:
        path = self.folder / "0002-locators.md"
        path.write_text(path.read_text(encoding="utf-8") + "\nSee [the record][m].\n\n[m]: missing.md#part\n", encoding="utf-8")
        self.assertFailsWith("0002-locators.md names missing.md, which does not exist")

    def test_a_record_link_to_a_missing_file_outside_the_folder_fails(self) -> None:
        self.replace_text("0004-seams.md", "](../ADR.md", "](../ADRS.md")
        self.assertFailsWith("0004-seams.md names ../ADRS.md, which does not exist")

    def test_a_record_that_is_not_in_the_index_fails(self) -> None:
        shutil.copy(self.folder / "0009-scope-guard.md", self.folder / "0011-extra.md")
        self.assertFailsWith("0011-extra.md: not in README.md")

    def test_a_record_with_no_decision_section_fails(self) -> None:
        self.remove_line("0003-stability.md", "## Decision")
        self.assertFailsWith("0003-stability.md: no '## Decision' section")

    def test_a_record_with_no_rejected_options_section_fails(self) -> None:
        self.remove_line("0009-scope-guard.md", "## Rejected options")
        self.assertFailsWith("0009-scope-guard.md: no '## Rejected options' section")

    def test_a_missing_storage_mode_section_fails(self) -> None:
        self.remove_line("0008-storage-modes.md", "### WindowedStream")
        self.assertFailsWith("0008-storage-modes.md: no section for WindowedStream")

    def test_a_record_with_no_status_line_fails(self) -> None:
        path = self.folder / "0009-scope-guard.md"
        lines = path.read_text(encoding="utf-8").splitlines(keepends=True)
        path.write_text("".join(line for line in lines if not line.startswith("Status. ")), encoding="utf-8")
        self.assertFailsWith("0009-scope-guard.md: no 'Status.' line")

    def test_an_unknown_status_fails(self) -> None:
        path = self.folder / "0008-storage-modes.md"
        path.write_text(path.read_text(encoding="utf-8").replace("Status. Accepted.", "Status. Superseded."), encoding="utf-8")
        self.assertFailsWith("0008-storage-modes.md: status 'Superseded' is not one of Proposed, Accepted")

    def replace_text(self, name: str, old: str, new: str) -> None:
        path = self.folder / name
        text = path.read_text(encoding="utf-8")
        self.assertIn(old, text)
        path.write_text(text.replace(old, new, 1), encoding="utf-8")

    def test_a_missing_index_row_fails_when_another_section_links_the_record(self) -> None:
        self.remove_line("README.md", "| [0006. Crates and layers](0006-crates.md) | Which crate owns what, and which crate can depend on which crate? |")
        self.assertFailsWith("0006-crates.md: not in README.md")

    def test_two_missing_index_rows_fail(self) -> None:
        index = (self.folder / "README.md").read_text(encoding="utf-8").splitlines(keepends=True)
        kept = [line for line in index if not line.startswith(("| [0005.", "| [0008."))]
        (self.folder / "README.md").write_text("".join(kept), encoding="utf-8")
        result = self.run_check(self.root)
        self.assertEqual(result.returncode, 1)
        self.assertIn("0005-four-planes.md: not in README.md", result.stderr)
        self.assertIn("0008-storage-modes.md: not in README.md", result.stderr)

    def test_a_record_with_no_context_section_fails(self) -> None:
        self.remove_line("0009-scope-guard.md", "## Context")
        self.assertFailsWith("0009-scope-guard.md: no '## Context' section")

    def test_a_record_with_no_reasons_section_fails(self) -> None:
        self.remove_line("0009-scope-guard.md", "## Reasons")
        self.assertFailsWith("0009-scope-guard.md: no '## Reasons' section")

    def test_a_status_line_that_is_not_under_the_title_fails(self) -> None:
        self.replace_text("0009-scope-guard.md", "Status. Accepted.", "Draft.")
        path = self.folder / "0009-scope-guard.md"
        path.write_text(path.read_text(encoding="utf-8") + "\n```text\nStatus. Accepted.\n```\n", encoding="utf-8")
        self.assertFailsWith("0009-scope-guard.md: no 'Status.' line under the title")

    def test_a_stray_file_name_fails(self) -> None:
        shutil.copy(self.folder / "0009-scope-guard.md", self.folder / "0011_BadName.md")
        self.assertFailsWith("0011_BadName.md: not a record name, README.md or review-sheet.md")

    def test_a_locator_vector_with_two_results_fails(self) -> None:
        self.replace_text("0002-locators.md", "| `report.pdf#p12` | `report.pdf` | `p12` |  |", "| `report.pdf#p12` | `report.pdf` | `p12` | Not a page |")
        self.assertFailsWith("0002-locators.md: vector `report.pdf#p12` must have a path and a part, or an error, not both")

    def test_a_locator_vector_with_no_result_fails(self) -> None:
        self.replace_text("0002-locators.md", "| `report.pdf#p12` | `report.pdf` | `p12` |  |", "| `report.pdf#p12` |  |  |  |")
        self.assertFailsWith("0002-locators.md: vector `report.pdf#p12` must have a path and a part, or an error, not both")

    def test_a_locator_vector_given_twice_fails(self) -> None:
        self.replace_text("0002-locators.md", "| `report.pdf#p12` | `report.pdf` | `p12` |  |", "| `report.pdf#p12` | `report.pdf` | `p12` |  |\n| `report.pdf#p12` | `report.pdf` | `p12` |  |")
        self.assertFailsWith("0002-locators.md: vector `report.pdf#p12` is in the table more than once")

    def test_a_plain_path_vector_with_a_decoded_path_fails(self) -> None:
        self.replace_text("0002-locators.md", "| `note%230.pdf` | `note%230.pdf` |  |  |", "| `note%230.pdf` | `note#0.pdf` |  |  |")
        self.assertFailsWith("0002-locators.md: vector `note%230.pdf` has no `#`, so its path is the input, with no part and no error")

    def test_a_plain_path_vector_with_an_error_fails(self) -> None:
        self.replace_text("0002-locators.md", "| `note%230.pdf` | `note%230.pdf` |  |  |", "| `note%230.pdf` |  |  | Not a locator |")
        self.assertFailsWith("0002-locators.md: vector `note%230.pdf` has no `#`, so its path is the input, with no part and no error")

    def test_a_vector_with_a_raw_control_character_fails(self) -> None:
        self.replace_text("0002-locators.md", "| `a\\u0009b.pdf#p1` |", "| `a\tb.pdf#p1` |")
        self.assertFailsWith("0002-locators.md: vector 'a\\tb.pdf#p1' holds a raw control character. Write it as \\uXXXX")

    def test_a_missing_index_fails(self) -> None:
        (self.folder / "README.md").unlink()
        self.assertFailsWith("README.md: missing")

    def test_an_index_with_no_record_table_fails(self) -> None:
        self.replace_text("README.md", "| Record | Question that it answers |", "| Record | Question |")
        self.assertFailsWith("README.md: no table with the header '| Record | Question that it answers |'")

    def test_a_record_whose_first_line_is_not_a_title_fails(self) -> None:
        self.replace_text("0009-scope-guard.md", "# 0009. Scope guard", "0009. Scope guard")
        self.assertFailsWith("0009-scope-guard.md: the first line is not a title")

    def test_a_missing_record_of_storage_modes_fails(self) -> None:
        (self.folder / "0008-storage-modes.md").unlink()
        self.assertFailsWith("0008-storage-modes.md: missing")

    def test_a_missing_record_of_locators_fails(self) -> None:
        (self.folder / "0002-locators.md").unlink()
        self.assertFailsWith("0002-locators.md: missing")

    def test_a_locator_vector_with_three_cells_fails(self) -> None:
        self.replace_text("0002-locators.md", "| `report.pdf#p12` | `report.pdf` | `p12` |  |", "| `report.pdf#p12` | `report.pdf` | `p12` |")
        self.assertFailsWith("has 3 cells, not 4")

    def test_a_record_of_locators_with_no_vector_table_fails(self) -> None:
        self.replace_text("0002-locators.md", "| Input | Path | Part | Error |", "| Input | Path | Part | Mistake |")
        self.assertFailsWith("0002-locators.md: no table with the header '| Input | Path | Part | Error |'")


if __name__ == "__main__":
    unittest.main()
