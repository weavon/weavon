#!/usr/bin/env python3
from __future__ import annotations

import contextlib
import copy
import csv
import io
import json
import os
import pathlib
import sys
import tempfile
import unittest
import xml.etree.ElementTree as ElementTree
import zipfile
from unittest import mock

BENCH_DIR = pathlib.Path(__file__).resolve().parent
if str(BENCH_DIR) not in sys.path:
    sys.path.insert(0, str(BENCH_DIR))

import breadth  # noqa: E402
import breadth_inputs  # noqa: E402

OLD, NEW = "3.14", "3.15"
FAKE = """\
#!/bin/sh
case "$*" in
  *--version*) echo "{version}"; exit 0 ;;
  --list-input-formats) printf 'csv\\nris\\n{extra}\\n'; exit 0 ;;
  --list-output-formats) printf 'html\\npdf\\n'; exit 0 ;;
  *"-f {broken}"*) echo "cannot read $HOME/x" >&2; exit 1 ;;
  *"-f {silent}"*) exit 0 ;;
esac
while [ $# -gt 0 ]; do [ "$1" = -o ] && out=$2; shift; done
printf '{{"pandoc-api-version":[{api}],"blocks":[],"meta":{{}}}}' > "$out"
"""


def tool(instructions: list[int] | None = None, cpu: float = 10.0, **other: object) -> dict:
    record = {"cpu_ms": [cpu], "wall_ms": [cpu], "output_bytes": 100, "output_sha256": "a", **other}
    return record | {"instructions": instructions} if instructions else record


def job(name: str, scale: int = 200, **tools: dict) -> dict:
    return {"id": name, "suite": name.partition(":")[0], "scale": scale, "tools": {key.replace("_", "-"): value for key, value in tools.items()}}


def result(*jobs: dict) -> dict:
    return {"jobs": list(jobs)}


class ProgramTest(unittest.TestCase):
    def setUp(self) -> None:
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.dir = pathlib.Path(folder.name)
        self.weavon = self.fake("weavon", f"weavon 1.{NEW} (compatible with Pandoc {OLD})", broken="ris")
        self.new = self.fake("new", f"pandoc {NEW}", extra="onlynew")
        self.old = self.fake("old", f"pandoc {OLD}")

    def fake(self, name: str, version: str, extra: str = "", broken: str = "none", silent: str = "none") -> pathlib.Path:
        path = self.dir / name
        api = "1,23,1,2" if version == f"pandoc {OLD}" else "1,24"
        path.write_text(FAKE.format(api=api, version=version, extra=extra, broken=broken, silent=silent), encoding="utf-8")
        path.chmod(0o755)
        return path

    def main(self, *args: object) -> tuple[int, str, str]:
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            code = breadth.main([str(arg) for arg in args])
        return code, out.getvalue(), err.getvalue()

    def measure(self, *args: object) -> dict:
        out = self.dir / "result.json"
        code, _, err = self.main("run", "--weavon", self.weavon, "--pandoc", self.new, "--pandoc", self.old, "--runs", 2, "--out", out, *args)
        self.assertEqual(code, 0, err)
        return json.loads(out.read_text(encoding="utf-8"))


class RunTest(ProgramTest):
    def test_the_matrix_has_each_format_that_all_versions_list(self):
        measured = self.measure("--suite", "matrix", "--only", "read:")
        self.assertEqual({job["id"] for job in measured["jobs"]}, {"read:csv", "read:ris"})
        csv_job = next(job for job in measured["jobs"] if job["id"] == "read:csv" and job["scale"] == 200)
        self.assertEqual(set(csv_job["tools"]), {"weavon", f"pandoc-{NEW}", f"pandoc-{OLD}"})
        self.assertEqual([len(tool["cpu_ms"]) for tool in csv_job["tools"].values()], [2, 2, 2])
        self.assertNotIn(str(self.dir), json.dumps(measured))
        outputs = {(row.rival, row.output) for row in breadth.rows(measured)}
        self.assertEqual(outputs, {(f"pandoc-{NEW}", "equal"), (f"pandoc-{OLD}", "different")})

    def test_a_changed_api_version_is_not_equal_even_for_the_current_oracle(self):
        self.weavon.write_text(self.weavon.read_text().replace("[1,24]", "[1,25]"))
        measured = self.measure("--suite", "matrix", "--only", "read:csv")
        current = {row.output for row in breadth.rows(measured) if row.rival == f"pandoc-{NEW}"}
        self.assertEqual(current, {"different"})

    def test_each_timed_output_must_match_the_warmup(self):
        document = b'{"pandoc-api-version":[1,24],"blocks":[],"meta":{}}'
        for changed in (document.replace(b"24", b"25"), document + b" "):
            with self.subTest(changed=changed):
                job = breadth.Job("read:csv", "matrix", "in", ("-t", "json"))
                record = self.run_outputs(job, [document, document, changed])
                self.assertEqual(record.error, "output mismatch on run 2")
                self.assertEqual(len(record.cpu_ms), 1)

    def test_missing_or_invalid_timed_output_names_the_run(self):
        document = b'{"pandoc-api-version":[1,24],"blocks":[],"meta":{}}'
        job = breadth.Job("read:csv", "matrix", "in", ("-t", "json"))
        for changed in (None, b"{}", b""):
            with self.subTest(changed=changed):
                record = self.run_outputs(job, [document, changed])
                self.assertIn("output mismatch on run 1", record.error)
                self.assertEqual(record.cpu_ms, [])

    def test_a_changed_pdf_page_count_invalidates_the_sample(self):
        (job,) = breadth_inputs.pdf_jobs()
        with mock.patch.object(breadth.pdf_engines, "count_pdf_pages", side_effect=[2, 1]):
            record = self.run_outputs(job, [b"pdf", b"pdf"])
        self.assertEqual(record.error, "output mismatch on run 1")
        self.assertEqual(record.pages, 2)
        self.assertEqual(record.cpu_ms, [])

    def run_outputs(self, job, outputs):
        data = iter(outputs)

        def run_once(*args, **kwargs):
            if (output := next(data)) is not None:
                (self.dir / job.output).write_bytes(output)
            return 0, breadth.bench_run.Sample(1, 1, 0, 1, 1)

        tool = breadth.Tool("weavon", self.weavon)
        with mock.patch.object(breadth.bench_run, "run_once", run_once):
            return breadth.run_job(job, [tool], self.dir / "in", len(outputs) - 1, 5, self.dir)["weavon"]

    def test_a_format_that_only_weavon_fails_breaks_the_check(self):
        self.measure("--suite", "matrix", "--only", "read:ris")
        code, out, _ = self.main("check", self.dir / "result.json")
        self.assertEqual(code, 1)
        for scale in breadth_inputs.MATRIX_SCALES:
            self.assertIn(f"Weavon fails: read:ris x{scale}: exit code 1: cannot read ~/x", out)
        self.assertIn("| read:ris x200 | weavon | exit code 1: cannot read ~/x |", self.main("show", self.dir / "result.json")[1])

    def test_a_program_that_writes_no_file_fails(self):
        self.weavon = self.fake("weavon", f"weavon 1.{NEW}", silent="ris")
        self.measure("--suite", "matrix", "--only", "read:ris")
        code, out, _ = self.main("check", self.dir / "result.json")
        self.assertEqual(code, 1)
        self.assertIn("Weavon fails: read:ris x200: no output file", out)

    def test_a_json_output_without_a_document_fails(self):
        text = self.weavon.read_text(encoding="utf-8")
        for broken in (text.replace('"blocks":[],', ""), text.replace("printf '{\"pandoc", "printf 'pandoc")):
            self.assertNotEqual(broken, text)
            self.weavon.write_text(broken, encoding="utf-8")
            self.measure("--suite", "matrix", "--only", "read:csv")
            self.assertIn("Weavon fails: read:csv x200: the output is not a valid json file", self.main("check", self.dir / "result.json")[1])

    def test_the_inputs_stay_in_the_work_folder(self):
        work = self.dir / "work"
        first = self.measure("--suite", "matrix", "--only", "read:csv", "--work", work)
        times = {path: path.stat().st_mtime_ns for path in work.rglob("*.csv")}
        second = self.measure("--suite", "matrix", "--only", "read:csv", "--work", work)
        self.assertEqual(first["inputs"], second["inputs"])
        self.assertEqual(times, {path: path.stat().st_mtime_ns for path in work.rglob("*.csv")})

    def test_a_wrong_program_is_an_error(self):
        out = self.dir / "result.json"
        code, _, err = self.main("run", "--weavon", self.old, "--pandoc", self.new, "--out", out)
        self.assertEqual((code, out.exists()), (2, False))
        self.assertIn("is not Weavon", err)
        code, _, err = self.main("run", "--weavon", self.weavon, "--pandoc", self.weavon, "--out", out)
        self.assertEqual(code, 2)
        self.assertIn("is not a Pandoc version", err)
        code, _, err = self.main("run", "--weavon", self.weavon, "--pandoc", self.new, "--pandoc", self.new, "--out", out)
        self.assertEqual(code, 2)
        self.assertIn("the same version", err)

    def test_a_run_without_a_job_is_an_error(self):
        code, _, err = self.main("run", "--weavon", self.weavon, "--pandoc", self.new, "--suite", "start", "--only", "absent", "--out", self.dir / "x")
        self.assertEqual(code, 2)
        self.assertIn("no job matches", err)

    def test_a_file_that_is_not_a_result_is_an_error(self):
        other = self.dir / "other.json"
        other.write_text('{"kind": "x"}', encoding="utf-8")
        code, _, err = self.main("check", other)
        self.assertEqual(code, 2)
        self.assertIn("is not a weavon-breadth-result file", err)


class CommandLineTest(unittest.TestCase):
    def test_only_pandoc_gets_a_heap_limit(self):
        with mock.patch.dict(os.environ, {"GHCRTS": "-M3g"}):
            self.assertNotIn("GHCRTS", breadth.Tool("weavon", pathlib.Path("w")).env())
            self.assertEqual(breadth.Tool(f"pandoc-{NEW}", pathlib.Path("p"), heap="-M20g").env()["GHCRTS"], "-M20g")

    def test_a_native_job_has_no_compat_mode(self):
        weavon = breadth.Tool("weavon", pathlib.Path("w"), ("--compat=x",))
        source, out = pathlib.Path("in"), pathlib.Path("out.pdf")
        (pdf,), (_, empty) = breadth_inputs.pdf_jobs(), breadth_inputs.start_jobs()
        self.assertNotIn("--compat=x", breadth.argv_of(weavon, pdf, source, out))
        self.assertIn("--compat=x", breadth.argv_of(weavon, empty, source, out))

    def test_the_book_for_pdf_has_no_citations_because_typst_needs_a_bibliography(self):
        (pdf,) = breadth_inputs.pdf_jobs()
        self.assertIn("markdown-citations", pdf.options)


class SummaryTest(unittest.TestCase):
    def test_the_ratio_is_the_smaller_one_of_time_and_instructions(self):
        (row,) = breadth.rows(result(job("read:a", weavon=tool([10], cpu=2.0), pandoc_3=tool([30], cpu=20.0))))
        self.assertEqual((row.cpu_ratio, row.instruction_ratio, row.ratio), (10.0, 3.0, 3.0))
        (row,) = breadth.rows(result(job("read:a", weavon=tool(cpu=2.0), pandoc_3=tool([30], cpu=20.0))))
        self.assertEqual((row.instruction_ratio, row.ratio), (None, 10.0))

    def test_the_verdict_names_the_catch_up(self):
        times = {0.9: "Pandoc is faster", 1.5: "no speed claim", 4.9: "find the limiter", 5.0: ""}
        for ratio, verdict in times.items():
            (row,) = breadth.rows(result(job("read:a", weavon=tool(cpu=1.0), pandoc_3=tool(cpu=ratio))))
            self.assertEqual(row.verdict, verdict)

    def test_the_output_state_shows_a_document_that_lost_content(self):
        weavon = tool()
        self.assertEqual(breadth.output_state(weavon, tool()), "equal")
        self.assertEqual(breadth.output_state(weavon, tool(output_sha256="b", output_bytes=105)), "different")
        self.assertEqual(breadth.output_state(weavon, tool(output_sha256="b", output_bytes=900)), f"different size, 100 against {900} B")

    def test_the_growth_does_not_depend_on_the_fixed_cost(self):
        jobs = [job("matrix:a", scale, weavon=tool([5_000 + scale**2])) for scale in (50, 100, 200)]
        jobs += [job("matrix:b", scale, weavon=tool([9_000 + 300 * scale])) for scale in (50, 100, 200)]
        found = breadth.growth(result(*jobs))
        self.assertAlmostEqual(found["matrix:a"], 2.0)
        self.assertAlmostEqual(found["matrix:b"], 1.0)
        self.assertEqual(breadth.broken_limits(result(*jobs)), ["matrix:a: growth exponent 2.00, limit 1.10"])

    def test_a_growth_that_the_fixed_cost_hides_has_no_exponent(self):
        costs = {50: 26_370_000, 100: 28_320_000, 200: 33_690_000}
        jobs = [job("matrix:a", scale, weavon=tool([cost])) for scale, cost in costs.items()]
        self.assertEqual(breadth.growth(result(*jobs)), {})

    def test_the_first_use_is_the_difference_of_two_documents(self):
        jobs = [
            job("first-use:emoji", 1, weavon=tool([25_000_000]), pandoc_3=tool([230_000_000])),
            job("first-use:emoji/without", 1, weavon=tool([20_000_000]), pandoc_3=tool([229_000_000])),
        ]
        self.assertEqual(breadth.first_use(result(*jobs)), {"emoji": {"weavon": 5_000_000, "pandoc-3": 1_000_000}})
        self.assertIn("first use of emoji: 5.0M instructions, limit 1M", breadth.broken_limits(result(*jobs)))

    def test_a_format_that_no_tool_can_do_is_not_a_failure_of_weavon(self):
        failed = {"error": "exit code 1"}
        both = job("read:a", weavon=failed, pandoc_3=copy.copy(failed), empty_program=tool())
        self.assertEqual(breadth.weavon_failures(result(both, job("read:a", 100, weavon=copy.copy(failed)))), [])

    def test_a_job_that_only_weavon_runs_and_fails_is_a_failure(self):
        failed = {"error": "exit code 1: line 5\nlimit"}
        works = job("read:a", weavon=tool(), pandoc_3=tool())
        for jobs in ((works, job("read:a", 100, weavon=failed)), (job("pdf:book", 100, weavon=failed),)):
            (found,) = breadth.broken_limits(result(*jobs))
            self.assertTrue(found.endswith(" x100: exit code 1: line 5 limit"), found)

    def test_the_summary_shows_how_many_rows_have_equal_output(self):
        jobs = [
            job("read:a", weavon=tool(cpu=1.0), pandoc_3=tool(cpu=10.0)),
            job("read:b", weavon=tool(cpu=1.0), pandoc_3=tool(cpu=1000.0, output_sha256="b")),
        ]
        (row,) = breadth.summary_rows(list(breadth.rows(result(*jobs))))
        self.assertEqual((row[2], row[3], row[-2], row[-1]), (2, "100.0", 1, "10.0"))

    def test_an_empty_program_that_fails_does_not_stop_the_report(self):
        machine = {"cpu_model": "cpu", "load_avg_start": [1], "load_avg_end": [1]}
        shown = result(job("start:version", 1, weavon=tool(), pandoc_3=tool(), empty_program={"error": "time limit"}))
        text = breadth.render(shown | {"measured_utc": "", "machine": machine, "settings": {"runs": 1}, "tools": {}})
        self.assertIn("| start:version x1 | empty-program | time limit |", text)

    def test_the_content_of_a_presentation_has_each_slide(self):
        with tempfile.TemporaryDirectory() as tmp:
            contents = []
            for last in ("one", "two"):
                path = pathlib.Path(tmp, f"{last}.pptx")
                with zipfile.ZipFile(path, "w") as archive:
                    archive.writestr("docProps/core.xml", last)
                    archive.writestr("ppt/slides/slide1.xml", "same")
                    archive.writestr("ppt/slides/slide2.xml", last)
                contents.append(breadth.content(path, "pptx"))
        self.assertEqual(contents, [b"same\0one", b"same\0two"])


class InputTest(unittest.TestCase):
    def test_each_scale_of_the_matrix_doubles_because_the_growth_needs_it(self):
        small, middle, large = breadth_inputs.MATRIX_SCALES
        self.assertEqual((middle, large), (2 * small, 4 * small))

    def test_the_xml_and_json_records_are_valid_at_each_scale(self):
        for scale in (1, 3):
            for name in ("bits", "endnotexml"):
                ElementTree.fromstring(breadth_inputs.RECORDS[name].text(scale).encode())
            self.assertEqual(len(json.loads(breadth_inputs.RECORDS["csljson"].text(scale))), scale)

    def test_a_record_has_no_open_placeholder(self):
        for name, records in breadth_inputs.RECORDS.items():
            text = records.text(2)
            self.assertNotIn("{n}", text, name)
            self.assertNotEqual(records.text(1), records.text(2), name)

    def test_the_workbook_has_the_rows_of_the_csv_file(self):
        rows = list(csv.reader(breadth_inputs.RECORDS["csv"].text(1).splitlines()))
        with tempfile.TemporaryDirectory() as tmp:
            first, second = pathlib.Path(tmp, "1.xlsx"), pathlib.Path(tmp, "2.xlsx")
            breadth_inputs.workbook(first, rows)
            breadth_inputs.workbook(second, rows)
            self.assertEqual(first.read_bytes(), second.read_bytes())
            with zipfile.ZipFile(first) as archive:
                sheet = ElementTree.fromstring(archive.read("xl/worksheets/sheet1.xml"))
                for name in archive.namelist():
                    ElementTree.fromstring(archive.read(name))
        cells = [["".join(cell.itertext()) for cell in row] for row in sheet[0]]
        self.assertEqual(cells, rows)

    def test_a_trigger_and_its_base_are_different_jobs(self):
        jobs = {job.id: job for job in breadth_inputs.first_use_jobs()}
        texts = breadth_inputs.trigger_texts()
        for name in breadth_inputs.TRIGGERS:
            used, without = jobs[f"first-use:{name}"], jobs[f"first-use:{name}/without"]
            self.assertNotEqual((texts[used.source], used.options), (texts[without.source], without.options), name)

    def test_a_document_that_pandoc_cannot_write_stops_the_run(self):
        with tempfile.TemporaryDirectory() as tmp:
            inputs = breadth_inputs.Inputs(pathlib.Path(tmp), pathlib.Path("/usr/bin/false"), "pandoc")
            with self.assertRaisesRegex(breadth_inputs.InputError, "cannot write the input 2.docx"):
                inputs.path(("docx", 2))
            self.assertEqual([path.name for path in inputs.folder.iterdir()], ["2.markdown"])


if __name__ == "__main__":
    unittest.main()
