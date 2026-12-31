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
import verify_results  # noqa: E402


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

    def test_timed_output_divergence_fails_verification_and_blocks_publishable(self) -> None:
        with tempfile.TemporaryDirectory() as tmp_str:
            tmp = pathlib.Path(tmp_str)
            fake_weavon = self._make_fake_script(
                tmp / "candidate",
                'if [ "$1" = "--version" ]; then echo "weavon-test 0.0"; exit 0; fi\n'
                'case "$1" in --compat*) mode=compat;; *) mode=native;; esac\n'
                f'if [ -e "{tmp}/$mode" ]; then printf x; else touch "{tmp}/$mode"; printf "<h1>ok</h1><table></table>"; fi\n',
            )
            fake_pandoc = self._make_fake_script(
                tmp / "oracle",
                'if [ "$1" = "--version" ]; then echo "upstream-pandoc 0.0"; exit 0; fi\n'
                'printf "<h1>ok</h1><table></table>"\n',
            )
            out_json = tmp / "ctrl-a.json"
            orig_loadavg = getattr(os, "getloadavg", None)
            try:
                os.getloadavg = lambda: (0.0, 0.0, 0.0)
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
            finally:
                if orig_loadavg is not None:
                    os.getloadavg = orig_loadavg

            self.assertEqual(rc, 0)
            record = json.loads(out_json.read_text(encoding="utf-8"))
            wl = record["workloads"][0]
            self.assertFalse(record["summary"]["publishable"])
            for key in ("weavon-native", "weavon-compat"):
                self.assertFalse(wl["tools"][key]["verified"], wl["tools"][key])
                self.assertEqual(wl["tools"][key]["runs"], 0, wl["tools"][key])
                self.assertEqual(wl["tools"][key]["error_count"], 5, wl["tools"][key])
            for comp in wl["comparisons"].values():
                self.assertNotEqual(comp["output_equal"], True, comp)

    def test_pdf_timed_equivalence_allows_trailer_jitter_and_rejects_corrupt_output(self) -> None:
        with tempfile.TemporaryDirectory() as tmp_str:
            tmp = pathlib.Path(tmp_str)
            pdf_a = rival_bench.build_two_column_pdf(pages=1)
            pdf_b = pdf_a.replace(b"%%EOF\n", b"%id=2\n%%EOF\n")
            (tmp / "a.pdf").write_bytes(pdf_a)
            (tmp / "b.pdf").write_bytes(pdf_b)
            nondet_weavon = self._make_fake_script(
                tmp / "weavon",
                'if [ "$1" = "--version" ]; then echo "weavon-test 0.0"; exit 0; fi\n'
                'out=""\n'
                'while [ $# -gt 0 ]; do if [ "$1" = "-o" ]; then out="$2"; shift 2; else shift; fi; done\n'
                f'if [ -e "{tmp}/seen" ]; then cp "{tmp}/b.pdf" "$out"; else touch "{tmp}/seen"; cp "{tmp}/a.pdf" "$out"; fi\n',
            )
            corrupt_weavon = self._make_fake_script(
                tmp / "weavon-corrupt",
                'if [ "$1" = "--version" ]; then echo "weavon-test 0.0"; exit 0; fi\n'
                'out=""\n'
                'while [ $# -gt 0 ]; do if [ "$1" = "-o" ]; then out="$2"; shift 2; else shift; fi; done\n'
                f'if [ -e "{tmp}/corrupt.seen" ]; then printf x > "$out"; else touch "{tmp}/corrupt.seen"; cp "{tmp}/a.pdf" "$out"; fi\n',
            )
            orig_loadavg = getattr(os, "getloadavg", None)
            try:
                os.getloadavg = lambda: (0.0, 0.0, 0.0)
                ok_out = tmp / "pdf-ok.json"
                rival_bench.main(
                    [
                        "run",
                        "--weavon",
                        str(nondet_weavon),
                        "--workloads",
                        "docx-to-pdf",
                        "--runs",
                        "5",
                        "--warmup",
                        "0",
                        "--out",
                        str(ok_out),
                    ]
                )
                bad_out = tmp / "pdf-bad.json"
                rival_bench.main(
                    [
                        "run",
                        "--weavon",
                        str(corrupt_weavon),
                        "--workloads",
                        "docx-to-pdf",
                        "--runs",
                        "5",
                        "--warmup",
                        "0",
                        "--out",
                        str(bad_out),
                    ]
                )
            finally:
                if orig_loadavg is not None:
                    os.getloadavg = orig_loadavg

            ok_rec = json.loads(ok_out.read_text(encoding="utf-8"))
            self.assertTrue(ok_rec["workloads"][0]["tools"]["weavon-native"]["verified"])
            self.assertEqual(ok_rec["workloads"][0]["tools"]["weavon-native"]["runs"], 5)

            bad_rec = json.loads(bad_out.read_text(encoding="utf-8"))
            bad_entry = bad_rec["workloads"][0]["tools"]["weavon-native"]
            self.assertFalse(bad_entry["verified"])
            self.assertEqual(bad_entry["runs"], 0)
            self.assertEqual(bad_entry["error_count"], 5)

    def test_end_to_end_scanned_arbitrary_failure_is_not_verified_or_publishable(self) -> None:
        with tempfile.TemporaryDirectory() as tmp_str:
            tmp = pathlib.Path(tmp_str)
            bad_scan = self._make_fake_script(
                tmp / "candidate",
                'if [ "$1" = "--version" ]; then echo "weavon-test 0.0"; exit 0; fi\n'
                'echo "conversion failed at /Users/NAME/doc.pdf" >&2; exit 42\n',
            )
            out_json = tmp / "scan.json"
            orig_loadavg = getattr(os, "getloadavg", None)
            try:
                os.getloadavg = lambda: (0.0, 0.0, 0.0)
                rival_bench.main(
                    [
                        "run",
                        "--weavon",
                        str(bad_scan),
                        "--workloads",
                        "pdf-extract-scanned",
                        "--runs",
                        "5",
                        "--warmup",
                        "0",
                        "--out",
                        str(out_json),
                    ]
                )
            finally:
                if orig_loadavg is not None:
                    os.getloadavg = orig_loadavg

            record = json.loads(out_json.read_text(encoding="utf-8"))
            entry = record["workloads"][0]["tools"]["weavon-native"]
            self.assertFalse(entry["verified"])
            self.assertGreaterEqual(entry["error_count"], 1)
            self.assertEqual(entry["runs"], 0)
            self.assertFalse(record["summary"]["publishable"])
            self.assertEqual(verify_results.find_local_path_leaks(record), [])

    def test_end_to_end_scanned_documented_refusal_passes_and_timed_drift_fails(self) -> None:
        with tempfile.TemporaryDirectory() as tmp_str:
            tmp = pathlib.Path(tmp_str)
            ok_scan = self._make_fake_script(
                tmp / "weavon-ok",
                'if [ "$1" = "--version" ]; then echo "weavon-test 0.0"; exit 0; fi\n'
                'echo "E_OCR_PACK_MISSING: The scan needs an OCR model." >&2; exit 4\n',
            )
            drifting_scan = self._make_fake_script(
                tmp / "weavon-drift",
                'if [ "$1" = "--version" ]; then echo "weavon-test 0.0"; exit 0; fi\n'
                f'if [ -e "{tmp}/drift.seen" ]; then echo "conversion failed" >&2; exit 42; '
                f'else touch "{tmp}/drift.seen"; echo "E_OCR_PACK_MISSING: The scan needs an OCR model." >&2; exit 4; fi\n',
            )
            fake_pdftotext = self._make_fake_script(
                tmp / "pdftotext-bad",
                'if [ "$1" = "-v" ]; then echo "pdftotext 25.0"; exit 0; fi\n'
                'echo "The scan needs an OCR model." >&2; exit 4\n',
            )
            orig_loadavg = getattr(os, "getloadavg", None)
            try:
                os.getloadavg = lambda: (0.0, 0.0, 0.0)
                ok_out = tmp / "scan-ok.json"
                rival_bench.main(
                    [
                        "run",
                        "--weavon",
                        str(ok_scan),
                        "--pdftotext",
                        str(fake_pdftotext),
                        "--workloads",
                        "pdf-extract-scanned",
                        "--runs",
                        "5",
                        "--warmup",
                        "0",
                        "--out",
                        str(ok_out),
                    ]
                )
                drift_out = tmp / "scan-drift.json"
                rival_bench.main(
                    [
                        "run",
                        "--weavon",
                        str(drifting_scan),
                        "--workloads",
                        "pdf-extract-scanned",
                        "--runs",
                        "5",
                        "--warmup",
                        "0",
                        "--out",
                        str(drift_out),
                    ]
                )
            finally:
                if orig_loadavg is not None:
                    os.getloadavg = orig_loadavg

            ok_rec = json.loads(ok_out.read_text(encoding="utf-8"))
            self.assertTrue(ok_rec["workloads"][0]["tools"]["weavon-native"]["verified"])
            self.assertEqual(ok_rec["workloads"][0]["tools"]["weavon-native"]["runs"], 5)
            self.assertFalse(ok_rec["workloads"][0]["tools"]["pdftotext"]["verified"])
            self.assertEqual(ok_rec["workloads"][0]["tools"]["pdftotext"]["runs"], 0)

            drift_rec = json.loads(drift_out.read_text(encoding="utf-8"))
            drift_entry = drift_rec["workloads"][0]["tools"]["weavon-native"]
            self.assertFalse(drift_entry["verified"])
            self.assertEqual(drift_entry["runs"], 0)
            self.assertEqual(drift_entry["error_count"], 5)

    def test_missing_rss_records_unavailable_none_and_omits_ratio(self) -> None:
        with tempfile.TemporaryDirectory() as tmp_str:
            tmp = pathlib.Path(tmp_str)
            w = self._make_fake_script(
                tmp / "weavon",
                'if [ "$1" = "--version" ]; then echo "weavon-test 0.0"; exit 0; fi\n'
                'printf "<h1>Hi</h1><table></table>"\n',
            )
            p = self._make_fake_script(
                tmp / "oracle",
                'if [ "$1" = "--version" ]; then echo "upstream-pandoc 0.0"; exit 0; fi\n'
                'printf "<h1>Hi</h1><table></table>"\n',
            )
            out_json = tmp / "rss.json"
            orig_loadavg = getattr(os, "getloadavg", None)
            orig_use = bench_suite._use_linux_time_rss
            orig_measure = bench_suite._measure_linux_rss_bytes
            try:
                os.getloadavg = lambda: (0.0, 0.0, 0.0)
                bench_suite._use_linux_time_rss = lambda: True
                bench_suite._measure_linux_rss_bytes = lambda *a: None
                rival_bench.main(
                    [
                        "run",
                        "--weavon",
                        str(w),
                        "--pandoc",
                        str(p),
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
            finally:
                if orig_loadavg is not None:
                    os.getloadavg = orig_loadavg
                bench_suite._use_linux_time_rss = orig_use
                bench_suite._measure_linux_rss_bytes = orig_measure

            record = json.loads(out_json.read_text(encoding="utf-8"))
            entry = record["workloads"][0]["tools"]["weavon-native"]
            self.assertIsNone(entry["peak_memory_bytes"])
            self.assertIsNone(entry["peak_memory_mib"])
            self.assertEqual(entry["peak_memory_samples_bytes"], [])
            self.assertEqual(entry["peak_memory_method"], "unavailable")
            self.assertNotIn("rss_ratio", record["workloads"][0]["comparisons"]["pandoc"])
            self.assertFalse(record["summary"]["publishable"])
            self.assertIn("n/a", rival_bench.render_markdown(record))

    def test_zero_rss_sample_filters_before_method_selection_and_omits_ratio(self) -> None:
        with tempfile.TemporaryDirectory() as tmp_str:
            tmp = pathlib.Path(tmp_str)
            w = self._make_fake_script(
                tmp / "weavon",
                'if [ "$1" = "--version" ]; then echo "weavon-test 0.0"; exit 0; fi\n'
                'printf "<h1>Hi</h1><table></table>"\n',
            )
            p = self._make_fake_script(
                tmp / "oracle",
                'if [ "$1" = "--version" ]; then echo "upstream-pandoc 0.0"; exit 0; fi\n'
                'printf "<h1>Hi</h1><table></table>"\n',
            )
            out_json = tmp / "rss-zero.json"
            orig_loadavg = getattr(os, "getloadavg", None)
            orig_use = bench_suite._use_linux_time_rss
            orig_measure = bench_suite._measure_linux_rss_bytes
            try:
                os.getloadavg = lambda: (0.0, 0.0, 0.0)
                bench_suite._use_linux_time_rss = lambda: True
                bench_suite._measure_linux_rss_bytes = lambda *a: 0
                rival_bench.main(
                    [
                        "run",
                        "--weavon",
                        str(w),
                        "--pandoc",
                        str(p),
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
            finally:
                if orig_loadavg is not None:
                    os.getloadavg = orig_loadavg
                bench_suite._use_linux_time_rss = orig_use
                bench_suite._measure_linux_rss_bytes = orig_measure

            record = json.loads(out_json.read_text(encoding="utf-8"))
            entry = record["workloads"][0]["tools"]["weavon-native"]
            self.assertEqual(entry["peak_memory_method"], "unavailable")
            self.assertIsNone(entry["peak_memory_bytes"])
            self.assertEqual(entry["peak_memory_samples_bytes"], [])
            self.assertNotIn("rss_ratio", record["workloads"][0]["comparisons"]["pandoc"])
            self.assertFalse(record["summary"]["publishable"])

    def test_scanned_refusal_requires_zero_raw_bytes_and_error_diagnostic_not_warning(self) -> None:
        ws_refusal = rival_bench.verify_scanned_extraction(
            b" \n", "E_OCR_PACK_MISSING: The scan needs an OCR model.", 4, rival_id="weavon"
        )
        self.assertFalse(ws_refusal.ok)

        warn_only = rival_bench.verify_scanned_extraction(
            b"", "W_PDF_SCANNED_PAGE_NEEDS_OCR", 4, rival_id="weavon"
        )
        self.assertFalse(warn_only.ok)

        warn_msg_only = rival_bench.verify_scanned_extraction(
            b"", "ScannedPageNeedsOcr: page 1 contains images with no extractable text", 4, rival_id="weavon"
        )
        self.assertFalse(warn_msg_only.ok)

        with tempfile.TemporaryDirectory() as tmp_str:
            tmp = pathlib.Path(tmp_str)
            warn_after_probe = self._make_fake_script(
                tmp / "weavon-warn-drift",
                'if [ "$1" = "--version" ]; then echo "weavon-test 0.0"; exit 0; fi\n'
                f'if [ -e "{tmp}/seen" ]; then echo "W_PDF_SCANNED_PAGE_NEEDS_OCR" >&2; exit 4; '
                f'else touch "{tmp}/seen"; echo "The scan needs an OCR model." >&2; exit 4; fi\n',
            )
            ws_stdout = self._make_fake_script(
                tmp / "weavon-ws",
                'if [ "$1" = "--version" ]; then echo "weavon-test 0.0"; exit 0; fi\n'
                'printf " \\n"; echo "The scan needs an OCR model." >&2; exit 4\n',
            )
            fake_pdftotext = self._make_fake_script(
                tmp / "pdftotext-empty",
                'if [ "$1" = "-v" ]; then echo "pdftotext 25.0"; exit 0; fi\n'
                'exit 0\n',
            )
            orig_loadavg = getattr(os, "getloadavg", None)
            try:
                os.getloadavg = lambda: (0.0, 0.0, 0.0)
                warn_out = tmp / "warn-drift.json"
                rival_bench.main(
                    [
                        "run",
                        "--weavon",
                        str(warn_after_probe),
                        "--pdftotext",
                        str(fake_pdftotext),
                        "--workloads",
                        "pdf-extract-scanned",
                        "--runs",
                        "5",
                        "--warmup",
                        "0",
                        "--out",
                        str(warn_out),
                    ]
                )
                ws_out = tmp / "ws.json"
                rival_bench.main(
                    [
                        "run",
                        "--weavon",
                        str(ws_stdout),
                        "--pdftotext",
                        str(fake_pdftotext),
                        "--workloads",
                        "pdf-extract-scanned",
                        "--runs",
                        "5",
                        "--warmup",
                        "0",
                        "--out",
                        str(ws_out),
                    ]
                )
            finally:
                if orig_loadavg is not None:
                    os.getloadavg = orig_loadavg

            warn_rec = json.loads(warn_out.read_text(encoding="utf-8"))
            self.assertFalse(warn_rec["workloads"][0]["tools"]["weavon-native"]["verified"])
            self.assertEqual(warn_rec["workloads"][0]["tools"]["weavon-native"]["runs"], 0)
            self.assertFalse(warn_rec["summary"]["publishable"])

            ws_rec = json.loads(ws_out.read_text(encoding="utf-8"))
            self.assertFalse(ws_rec["workloads"][0]["tools"]["weavon-native"]["verified"])
            self.assertEqual(ws_rec["workloads"][0]["tools"]["weavon-native"]["runs"], 0)
            self.assertFalse(ws_rec["summary"]["publishable"])

    def test_summarize_results_requires_positive_publication_flags(self) -> None:
        base_entry = bench_suite.build_tool_metrics(
            tool="pandoc",
            version="upstream-pandoc 0.0",
            command=["pandoc"],
            input_record=None,
            warmup=0,
            samples_ms=[50.0, 51.0, 52.0, 53.0, 54.0],
            peak_memory_samples_bytes=[20_000_000] * 5,
            output_bytes=10,
            output_sha256="a" * 64,
            extra={"rival": "pandoc", "error_count": 0, "verified": True},
        )
        weavon_entry = bench_suite.build_tool_metrics(
            tool="weavon-native",
            version="weavon-test 0.0",
            command=["weavon"],
            input_record=None,
            warmup=0,
            samples_ms=[5.0, 5.1, 5.2, 5.3, 5.4],
            peak_memory_samples_bytes=[5_000_000] * 5,
            output_bytes=10,
            output_sha256="a" * 64,
            extra={"rival": "weavon", "error_count": 0, "verified": True},
        )
        record = {
            "rivals": {
                "weavon": {"status": "installed"},
                "pandoc": {"status": "installed"},
            },
            "machine": {"busy_host": False},
            "settings": {"ballpark": False, "ghcrts_unset": True, "arena_eligible_name": True},
            "workloads": [
                {
                    "id": "md-to-html-1m",
                    "tools": {"weavon-native": weavon_entry, "pandoc": base_entry},
                    "comparisons": {
                        "pandoc": rival_bench.compare_rival_entries(
                            "md-to-html-1m",
                            weavon_entry,
                            base_entry,
                            candidate_key="weavon-native",
                            baseline_key="pandoc",
                            check_output_equal=True,
                        )
                    },
                }
            ],
        }
        self.assertTrue(rival_bench.summarize_results(record)["publishable"])

        for label, target_dict, key in (
            ("missing busy_host", "machine", "busy_host"),
            ("missing ghcrts_unset", "settings", "ghcrts_unset"),
            ("missing arena_eligible_name", "settings", "arena_eligible_name"),
        ):
            with self.subTest(label=label):
                mutated = json.loads(json.dumps(record))
                mutated[target_dict].pop(key)
                self.assertFalse(rival_bench.summarize_results(mutated)["publishable"])

    def test_rival_bench_unsets_weavon_compat_for_native_runs(self) -> None:
        old = os.environ.get("WEAVON_COMPAT")
        try:
            os.environ["WEAVON_COMPAT"] = "pandoc"
            with tempfile.TemporaryDirectory() as tmp_str:
                tmp = pathlib.Path(tmp_str)
                trace = tmp / "compat.trace"
                w = self._make_fake_script(
                    tmp / "weavon",
                    f'echo "${{WEAVON_COMPAT-unset}} $1" >> "{trace}"\n'
                    'if [ "$1" = "--version" ]; then echo "weavon-test 0.0"; exit 0; fi\n'
                    'printf "<h1>Hi</h1><table></table>"\n',
                )
                p = self._make_fake_script(
                    tmp / "oracle",
                    'if [ "$1" = "--version" ]; then echo "upstream-pandoc 0.0"; exit 0; fi\n'
                    'printf "<h1>Hi</h1><table></table>"\n',
                )
                out_json = tmp / "compat.json"
                rc = rival_bench.main(
                    [
                        "run",
                        "--weavon",
                        str(w),
                        "--pandoc",
                        str(p),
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
                lines = trace.read_text(encoding="utf-8").splitlines()
                self.assertTrue(lines)
                self.assertTrue(all(line.startswith("unset ") for line in lines), lines)
        finally:
            if old is None:
                os.environ.pop("WEAVON_COMPAT", None)
            else:
                os.environ["WEAVON_COMPAT"] = old

    def test_sanitize_diagnostic_text_redacts_spaces_windows_and_mnt_paths(self) -> None:
        vol_path = "/" + "Volumes/External Drive/Private Project/input.pdf"
        cleaned_vol = rival_bench.sanitize_diagnostic_text(f"conversion failed at {vol_path}")
        self.assertEqual(cleaned_vol, "conversion failed at <path>")
        self.assertNotIn("Drive", cleaned_vol)
        self.assertNotIn("Private Project", cleaned_vol)

        cleaned_win = rival_bench.sanitize_diagnostic_text(r"failed reading D:\Private\job.pdf")
        self.assertEqual(cleaned_win, "failed reading <path>")
        self.assertNotIn("Private", cleaned_win)

        cleaned_mnt = rival_bench.sanitize_diagnostic_text("failed reading /mnt/work/private/file.pdf")
        self.assertEqual(cleaned_mnt, "failed reading <path>")
        self.assertNotIn("private", cleaned_mnt)

        cleaned_ptmp = rival_bench.sanitize_diagnostic_text("failed reading /private/tmp/work/out.pdf")
        self.assertEqual(cleaned_ptmp, "failed reading <path>")

        with tempfile.TemporaryDirectory() as tmp_str:
            tmp = pathlib.Path(tmp_str)
            bad_scan = self._make_fake_script(
                tmp / "weavon",
                'if [ "$1" = "--version" ]; then echo "weavon-test 0.0"; exit 0; fi\n'
                f'echo "conversion failed at {vol_path}" >&2; exit 42\n',
            )
            out_json = tmp / "space-leak.json"
            rival_bench.main(
                [
                    "run",
                    "--weavon",
                    str(bad_scan),
                    "--workloads",
                    "pdf-extract-scanned",
                    "--runs",
                    "5",
                    "--warmup",
                    "0",
                    "--out",
                    str(out_json),
                ]
            )
            raw_text = out_json.read_text(encoding="utf-8")
            self.assertNotIn("External Drive", raw_text)
            self.assertNotIn("Private Project", raw_text)
            self.assertEqual(verify_results.find_local_path_leaks(json.loads(raw_text)), [])

    def test_pandoc_named_candidate_stages_as_weavon_no_rival_not_publishable_and_no_path_leaks(self) -> None:
        with tempfile.TemporaryDirectory() as tmp_str:
            tmp = pathlib.Path(tmp_str)
            trace = tmp / "trace"
            w = self._make_fake_script(
                tmp / "pandoc",
                'if [ "$1" = "--version" ]; then\n'
                '  if [ "${0##*/}" = "pandoc" ]; then echo "upstream-pandoc 0.0"; else echo "weavon-test 0.0"; fi\n'
                "  exit 0\n"
                "fi\n"
                f'echo "${{0##*/}} ${{GHCRTS-unset}} $1" >> "{trace}"\n'
                'printf "<h1>Hi</h1><table></table>"\n',
            )
            out_json = tmp / "absent.json"
            orig_loadavg = getattr(os, "getloadavg", None)
            try:
                os.getloadavg = lambda: (0.0, 0.0, 0.0)
                rival_bench.main(
                    [
                        "run",
                        "--weavon",
                        str(w),
                        "--pandoc",
                        "/Users/NAME/missing/pandoc",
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
            finally:
                if orig_loadavg is not None:
                    os.getloadavg = orig_loadavg

            record = json.loads(out_json.read_text(encoding="utf-8"))
            traced = sorted(set(trace.read_text(encoding="utf-8").splitlines()))
            expected_compat = f"weavon unset --compat=pandoc-{rival_bench.repo_oracle.declared_number()}"
            self.assertEqual(traced, [expected_compat, "weavon unset -f"])
            self.assertEqual(record["settings"]["executable_name"], "weavon")
            self.assertTrue(record["settings"]["staged_symlink"])
            self.assertEqual(record["rivals"]["weavon"]["version"], "weavon-test 0.0")
            self.assertFalse(record["summary"]["publishable"])
            self.assertEqual(record["summary"]["external_comparisons"], 0)
            skipped = record["workloads"][0]["skipped_rivals"]
            self.assertEqual(len(skipped), 1)
            self.assertEqual(skipped[0]["rival"], "pandoc")
            self.assertNotIn("/Users/", skipped[0]["reason"])
            self.assertEqual(verify_results.find_local_path_leaks(record), [])


if __name__ == "__main__":
    unittest.main()
