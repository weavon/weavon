#!/usr/bin/env python3
"""Unit and planted-fault tests for tools/bench/rival_bench.py."""

from __future__ import annotations

import json
import os
import pathlib
import sys
import tempfile
import unittest

BENCH_DIR = pathlib.Path(__file__).resolve().parent
ROOT = BENCH_DIR.parents[1]
if str(BENCH_DIR) not in sys.path:
    sys.path.insert(0, str(BENCH_DIR))

import rival_bench  # noqa: E402
import suite as bench_suite  # noqa: E402


class DeterministicPdfFixtureTests(unittest.TestCase):
    def test_two_column_pdf_is_deterministic_and_valid(self) -> None:
        a = rival_bench.build_two_column_pdf(pages=4)
        b = rival_bench.build_two_column_pdf(pages=4)
        self.assertEqual(a, b)
        self.assertTrue(a.startswith(b"%PDF-1.4\n"))
        self.assertTrue(a.endswith(b"%%EOF\n"))
        self.assertIn(b"page1 left column paragraph1 verifies order", a)
        self.assertIn(b"page4 right column paragraph4 verifies order", a)

    def test_scanned_pdf_has_image_and_no_text_operators(self) -> None:
        raw = rival_bench.build_scanned_image_pdf()
        self.assertTrue(raw.startswith(b"%PDF-1.4\n"))
        self.assertIn(b"/Subtype /Image", raw)
        self.assertNotIn(b" Tj", raw)
        self.assertNotIn(b" TJ", raw)


class VerifierAndPlantedFaultTests(unittest.TestCase):
    def test_ordered_phrase_recall_catches_scrambled_columns(self) -> None:
        phrases = rival_bench.two_column_expected_phrases(pages=1)
        clean_text = "\n".join(phrases)
        self.assertEqual(rival_bench.ordered_phrase_recall(clean_text, phrases), 1.0)

        left = phrases[:4]
        right = phrases[4:]
        row_interleaved = "\n".join(item for pair in zip(left, right) for item in pair)
        score = rival_bench.ordered_phrase_recall(row_interleaved, phrases)
        self.assertLess(score, 0.75)

    def test_planted_fault_empty_and_invalid_outputs_fail_verification(self) -> None:
        self.assertFalse(rival_bench.verify_html(b"").ok)
        self.assertFalse(rival_bench.verify_html(b"<p>plain</p>").ok)
        self.assertTrue(rival_bench.verify_html(b"<h1>Title</h1><table><tr><td>1</td></tr></table>").ok)

        self.assertFalse(rival_bench.verify_pdf_output(b"not a pdf").ok)
        self.assertTrue(rival_bench.verify_pdf_output(rival_bench.build_two_column_pdf(pages=1)).ok)

        self.assertFalse(rival_bench.verify_markdown_docx(b"").ok)
        self.assertFalse(rival_bench.verify_markdown_docx(b"unrelated text").ok)
        self.assertTrue(
            rival_bench.verify_markdown_docx(b"Part 1: the pump station\nPart 10\nPart 50\n").ok
        )

    def test_scanned_verifier_distinguishes_silent_empty_from_warning(self) -> None:
        silent = rival_bench.verify_scanned_extraction(b"", "", 0)
        self.assertTrue(silent.quality["empty_without_ocr"])
        self.assertFalse(silent.quality["warned_on_scan"])

        warned = rival_bench.verify_scanned_extraction(b"", "warning: scanned PDF contains no text", 0)
        self.assertTrue(warned.quality["warned_on_scan"])


class ComparisonVerdictTests(unittest.TestCase):
    def _entry(self, samples_ms: list[float], *, recall: float = 1.0, errors: int = 0) -> dict:
        return bench_suite.build_tool_metrics(
            tool="tool",
            version="tool 1.0",
            command=["tool"],
            input_record=None,
            warmup=1,
            samples_ms=samples_ms,
            peak_memory_samples_bytes=[10_000_000] * len(samples_ms),
            output_bytes=100,
            output_sha256="a" * 64,
            extra={
                "error_count": errors,
                "verified": errors == 0,
                "quality": {"ordered_phrase_recall": recall},
            },
        )

    def test_overlapping_ranges_classify_as_tie(self) -> None:
        a = self._entry([10.0, 11.0, 12.0, 13.0, 14.0])
        b = self._entry([11.5, 12.5, 13.5, 14.5, 15.5])
        comp = rival_bench.compare_rival_entries(
            "md-to-html-1m", a, b, candidate_key="weavon", baseline_key="pandoc", check_output_equal=True
        )
        self.assertEqual(comp["speed_verdict"], "tie")
        self.assertTrue(comp["noise_floor_overlap"])

    def test_faster_but_worse_reading_order_surfaces_honest_tradeoff(self) -> None:
        fast_bad = self._entry([5.0, 5.1, 5.2, 5.3, 5.4], recall=0.50)
        slow_good = self._entry([20.0, 21.0, 22.0, 23.0, 24.0], recall=0.95)
        comp = rival_bench.compare_rival_entries(
            "pdf-extract-two-column",
            fast_bad,
            slow_good,
            candidate_key="weavon-native",
            baseline_key="pdftotext",
            check_output_equal=False,
        )
        self.assertEqual(comp["speed_verdict"], "win")
        self.assertEqual(comp["quality_verdict"], "loss")
        self.assertEqual(comp["overall_verdict"], "tradeoff")

    def test_error_in_candidate_surfaces_as_error_not_win(self) -> None:
        broken = self._entry([1.0, 1.0, 1.0, 1.0, 1.0], errors=1)
        ok = self._entry([50.0, 51.0, 52.0, 53.0, 54.0], errors=0)
        comp = rival_bench.compare_rival_entries(
            "md-to-html-1m", broken, ok, candidate_key="weavon", baseline_key="pandoc", check_output_equal=True
        )
        self.assertEqual(comp["speed_verdict"], "error")
        self.assertEqual(comp["overall_verdict"], "error")


class EndToEndFakeRivalTests(unittest.TestCase):
    def _make_fake_script(self, path: pathlib.Path, body: str) -> pathlib.Path:
        path.write_text("#!/bin/sh\n" + body, encoding="utf-8")
        path.chmod(0o755)
        return path

    def test_cli_enforces_min_runs_and_runs_end_to_end_with_absent_rivals(self) -> None:
        with tempfile.TemporaryDirectory() as tmp_str:
            tmp = pathlib.Path(tmp_str)
            fake_weavon = self._make_fake_script(
                tmp / "weavon",
                'if [ "$1" = "--version" ]; then echo "weavon-test 0.0"; exit 0; fi\n'
                'case "$*" in\n'
                '  *"-t html"*) printf "<h1>Heading</h1><table><tr><td>x</td></tr></table>\\n" ;;\n'
                '  *"-t plain"*) printf "page1 left column paragraph1 verifies order\\n" ;;\n'
                '  *) printf "Part 1: the pump station\\nPart 10\\nPart 50\\n" ;;\n'
                'esac\n',
            )
            fake_pandoc = self._make_fake_script(
                tmp / "pandoc",
                'if [ "$1" = "--version" ]; then echo "upstream-pandoc 0.0"; exit 0; fi\n'
                'printf "<h1>Heading</h1><table><tr><td>x</td></tr></table>\\n"\n',
            )
            out_json = tmp / "result.json"
            out_md = tmp / "report.md"

            with self.assertRaises(SystemExit) as ctx:
                rival_bench.main(
                    [
                        "run",
                        "--weavon",
                        str(fake_weavon),
                        "--pandoc",
                        str(fake_pandoc),
                        "--workloads",
                        "md-to-html-1m",
                        "--runs",
                        "2",
                        "--out",
                        str(out_json),
                    ]
                )
            self.assertNotEqual(ctx.exception.code, 0)

            old_path = os.environ.get("PATH", "")
            old_ghcrts = os.environ.get("GHCRTS")
            try:
                os.environ["GHCRTS"] = "-M3g"
                os.environ["PATH"] = str(tmp) + os.pathsep + "/usr/bin:/bin"
                rc = rival_bench.main(
                    [
                        "run",
                        "--weavon",
                        str(fake_weavon),
                        "--pandoc",
                        str(fake_pandoc),
                        "--workloads",
                        "md-to-html-1m,docx-to-pdf",
                        "--runs",
                        "5",
                        "--warmup",
                        "1",
                        "--out",
                        str(out_json),
                        "--markdown-out",
                        str(out_md),
                    ]
                )
            finally:
                os.environ["PATH"] = old_path
                if old_ghcrts is None:
                    os.environ.pop("GHCRTS", None)
                else:
                    os.environ["GHCRTS"] = old_ghcrts

            self.assertEqual(rc, 0)
            record = json.loads(out_json.read_text(encoding="utf-8"))
            self.assertEqual(record["kind"], rival_bench.RESULT_KIND)
            self.assertTrue(record["settings"]["ghcrts_unset"])
            self.assertTrue(record["settings"]["interleaved"])
            self.assertEqual(record["rivals"]["weavon"]["status"], "installed")
            self.assertEqual(record["rivals"]["pandoc"]["status"], "installed")
            self.assertEqual(record["rivals"]["soffice"]["status"], "absent")

            md_wl = next(w for w in record["workloads"] if w["id"] == "md-to-html-1m")
            self.assertTrue(md_wl["tools"]["weavon-native"]["verified"])
            self.assertTrue(md_wl["tools"]["weavon-compat"]["verified"])
            self.assertTrue(md_wl["comparisons"]["compat-vs-pandoc"]["output_equal"])
            for entry in md_wl["tools"].values():
                for arg in entry["command"]:
                    self.assertNotIn("/Users/", arg)
                    self.assertNotIn("/home/", arg)

            docx_pdf_wl = next(w for w in record["workloads"] if w["id"] == "docx-to-pdf")
            self.assertTrue(any(s["rival"] == "soffice" for s in docx_pdf_wl["skipped_rivals"]))

            md_text = out_md.read_text(encoding="utf-8")
            self.assertIn("# Rival benchmark comparison report", md_text)
            self.assertIn("Honest limits and tradeoffs", md_text)

            rerendered = tmp / "rerendered.md"
            self.assertEqual(rival_bench.main(["render", str(out_json), "--out", str(rerendered)]), 0)
            self.assertEqual(rerendered.read_text(encoding="utf-8"), md_text)

    def test_planted_fault_failing_rival_records_error_and_does_not_claim_win(self) -> None:
        with tempfile.TemporaryDirectory() as tmp_str:
            tmp = pathlib.Path(tmp_str)
            fake_weavon = self._make_fake_script(
                tmp / "weavon",
                'if [ "$1" = "--version" ]; then echo "weavon-test 0.0"; exit 0; fi\n'
                'echo "simulated failure" >&2; exit 2\n',
            )
            fake_pandoc = self._make_fake_script(
                tmp / "pandoc",
                'if [ "$1" = "--version" ]; then echo "upstream-pandoc 0.0"; exit 0; fi\n'
                'printf "<h1>Heading</h1><table><tr><td>x</td></tr></table>\\n"\n',
            )
            out_json = tmp / "fail.json"
            rc = rival_bench.main(
                [
                    "run",
                    "--weavon",
                    str(fake_weavon),
                    "--pandoc",
                    str(fake_pandoc),
                    "--workloads",
                    "md-to-html-1m",
                    "--runs",
                    "5",
                    "--warmup",
                    "0",
                    "--out",
                    str(out_json),
                ]
            )
            self.assertEqual(rc, 0)
            record = json.loads(out_json.read_text(encoding="utf-8"))
            wl = record["workloads"][0]
            self.assertFalse(wl["tools"]["weavon-native"]["verified"])
            self.assertGreaterEqual(wl["tools"]["weavon-native"]["error_count"], 1)
            self.assertEqual(wl["comparisons"]["pandoc"]["overall_verdict"], "error")
            self.assertFalse(record["summary"]["publishable"])


if __name__ == "__main__":
    unittest.main()
