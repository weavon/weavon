#!/usr/bin/env python3
"""Tests for the benchmark of a long PDF."""

from __future__ import annotations

import pathlib
import stat
import sys
import tempfile
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import long_pdf  # noqa: E402

FAKE_CONVERTER = """#!/usr/bin/env python3
import os, sys
source = open(sys.argv[1], encoding="utf-8").read()
nonce = os.getpid() if {changes} else 0
with open(sys.argv[sys.argv.index("-o") + 1], "w", encoding="utf-8") as out:
    out.write(f"%PDF-1.7\\n{{len(source)}} {{sys.argv[4:]}} {{nonce}}\\n{end}\\n")
"""


class BookTest(unittest.TestCase):
    def test_the_same_arguments_give_the_same_book(self) -> None:
        self.assertEqual(long_pdf.book(2), long_pdf.book(2))
        self.assertNotEqual(long_pdf.book(2), long_pdf.book(2, seed=1))

    def test_the_book_has_the_chapters_and_each_kind_of_block(self) -> None:
        lines = long_pdf.book(12).splitlines()
        chapters = [line for line in lines if line.startswith("# Chapter ")]
        self.assertEqual(len(chapters), 12)
        self.assertEqual(sum(line.startswith("## ") for line in lines), 72)
        for start in ("- ", "1. ", "> ", "| Item ", "    "):
            self.assertTrue(any(line.startswith(start) for line in lines), start)


class TimeReportTest(unittest.TestCase):
    REPORT = """        0.31 real         0.22 user         0.03 sys
            98500608  maximum resident set size
          2976000000  instructions retired
"""

    def test_reads_the_values_of_the_macos_command(self) -> None:
        values = long_pdf.time_report(self.REPORT)
        self.assertEqual(values["instructions"], 2_976_000_000)
        self.assertEqual(values["peak"], 98_500_608)
        self.assertEqual((values["user"], values["sys"]), (0.22, 0.03))

    def test_a_report_without_a_value_is_an_error(self) -> None:
        with self.assertRaisesRegex(ValueError, "instructions"):
            long_pdf.time_report("0.31 real 0.22 user 0.03 sys")


@unittest.skipUnless(sys.platform == "darwin", "the instruction count needs macOS, I-SETUP-04")
class MeasureTest(unittest.TestCase):
    def program(self, folder: str, *, changes: bool = False, end: str = "%%EOF") -> str:
        path = pathlib.Path(folder) / "program"
        path.write_text(FAKE_CONVERTER.format(changes=changes, end=end), encoding="utf-8")
        path.chmod(path.stat().st_mode | stat.S_IXUSR)
        return str(path)

    def measure(self, folder: str, program: str) -> dict[str, object]:
        source = pathlib.Path(folder) / "book.md"
        source.write_text("text", encoding="utf-8")
        return long_pdf.measure([program], source, "toc", 2)[program]

    def test_gives_the_cost_and_the_digest_of_a_program(self) -> None:
        with tempfile.TemporaryDirectory() as folder:
            result = self.measure(folder, self.program(folder))
        self.assertEqual(result["runs"], 2)
        for field in ("wall_ms", "cpu_ms", "instructions", "peak_kib"):
            self.assertGreater(result[field]["median"], 0, field)

    def test_a_program_with_different_files_is_an_error(self) -> None:
        with tempfile.TemporaryDirectory() as folder:
            program = self.program(folder, changes=True)
            with self.assertRaisesRegex(ValueError, "different files"):
                self.measure(folder, program)

    def test_an_incomplete_file_is_an_error(self) -> None:
        with tempfile.TemporaryDirectory() as folder:
            program = self.program(folder, end="cut")
            with self.assertRaisesRegex(ValueError, "complete PDF"):
                self.measure(folder, program)


if __name__ == "__main__":
    unittest.main()
