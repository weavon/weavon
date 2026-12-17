"""Tests of the release checks in tools/evals.

Each check must pass its reference result and fail each planted fault.
"""

from __future__ import annotations

import contextlib
import io
import json
import re
import tempfile
import unittest
from collections import Counter
from pathlib import Path

import corpus
import office_edit_corpus
import ooxml as o

OFFICE = office_edit_corpus.GATE
OFFICE_CASES = corpus.build_cases(OFFICE)


def first(cases: list[corpus.Case], op: str, where=lambda case: True) -> corpus.Case:
    return next(case for case in cases if case.op == op and where(case))


def edited_parts(gate: corpus.Gate, case: corpus.Case) -> o.Parts:
    return o.read_package(gate.op(case.op).apply(case.inputs, case.params))


def faults_of(gate: corpus.Gate, case: corpus.Case, output: bytes) -> list[str]:
    return corpus.verify_case(gate, case, output)


def quiet(function, *args):
    stream = io.StringIO()
    with contextlib.redirect_stdout(stream):
        code = function(*args)
    return code, stream.getvalue()


class OfficeGateTest(unittest.TestCase):
    def test_the_gate_has_the_case_counts_of_the_plan(self) -> None:
        families = Counter(case.tags["family"] for case in OFFICE_CASES)
        self.assertEqual(len(OFFICE_CASES), 1000)
        self.assertEqual(families, {"text": 750, "structure": 200, "chart": 50})
        charts = Counter(case.tags["chart"] for case in OFFICE_CASES if case.tags["family"] == "chart")
        self.assertEqual(charts, {kind: 10 for kind in ("bar", "line", "area", "pie", "scatter")})

    def test_the_generator_matches_the_frozen_lock(self) -> None:
        self.assertEqual(corpus.check_lock(OFFICE, OFFICE_CASES), [])

    def test_each_input_passes_the_repository_ooxml_checker(self) -> None:
        failing = [case.id for case in OFFICE_CASES if o.package_faults(case.inputs[0])]
        self.assertEqual(failing, [])

    def test_the_reference_edit_passes_each_case(self) -> None:
        report = corpus.run_report(OFFICE, OFFICE_CASES, corpus.reference_output(OFFICE))
        self.assertEqual((report["passed"], report["failures"]), (1000, []))

    def test_an_unedited_output_fails_each_case(self) -> None:
        report = corpus.run_report(OFFICE, OFFICE_CASES, lambda case: case.inputs[0])
        self.assertEqual(report["passed"], 0)

    def test_a_missing_output_fails(self) -> None:
        self.assertEqual(corpus.verify_case(OFFICE, OFFICE_CASES[0], None), ["no output"])

    def test_a_planted_change_of_an_untouched_part_fails(self) -> None:
        for op in sorted({case.op for case in OFFICE_CASES}):
            case = first(OFFICE_CASES, op)
            parts = edited_parts(OFFICE, case)
            parts["docProps/core.xml"] = parts["docProps/core.xml"].replace(b"<dc:creator>Weavon", b"<dc:creator>Planted")
            with self.subTest(op=op):
                self.assertIn("docProps/core.xml: an untouched part changed", faults_of(OFFICE, case, o.write_package(parts)))

    def test_a_planted_new_part_fails(self) -> None:
        case = first(OFFICE_CASES, "docx.replace_text")
        parts = edited_parts(OFFICE, case)
        parts["word/extra.xml"] = b"<x/>"
        self.assertTrue(any("word/extra.xml: a new part" in fault for fault in faults_of(OFFICE, case, o.write_package(parts))))

    def test_replacing_the_second_copy_of_the_phrase_fails(self) -> None:
        case = first(OFFICE_CASES, "docx.replace_text", lambda c: f"See also {c.params['old']}".encode() in c.inputs[0])
        copy, changed = f"See also {case.params['old']}".encode(), f"See also {case.params['new']}".encode()
        parts = {name: data.replace(copy, changed) for name, data in edited_parts(OFFICE, case).items()}
        faults = faults_of(OFFICE, case, o.write_package(parts))
        self.assertTrue(any("has text 'See also" in fault for fault in faults), faults)

    def test_a_plain_byte_replace_of_the_phrase_fails(self) -> None:
        def byte_replace(case: corpus.Case) -> bytes:
            old, new = case.params["old"].encode(), case.params["new"].encode()
            return o.write_package({name: data.replace(old, new) for name, data in o.read_package(case.inputs[0]).items()})

        cases = [case for case in OFFICE_CASES if case.op.endswith("replace_text")]
        self.assertEqual(corpus.run_report(OFFICE, cases, byte_replace)["passed"], 0)

    def test_a_changed_paragraph_locator_fails(self) -> None:
        case = first(OFFICE_CASES, "docx.replace_text", lambda c: c.params["part"] == "word/document.xml")
        parts = edited_parts(OFFICE, case)
        parts["word/document.xml"] = parts["word/document.xml"].replace(case.params["locator"].encode(), b"7FFFFFFE")
        faults = faults_of(OFFICE, case, o.write_package(parts))
        self.assertTrue(any("locator 7FFFFFFE, expected" in fault for fault in faults), faults)

    def test_an_inserted_row_without_moved_formulas_fails(self) -> None:
        case = first(OFFICE_CASES, "xlsx.insert_row", lambda c: c.tags["place"] == "middle")
        parts = edited_parts(OFFICE, case)
        before = o.read_package(case.inputs[0])["xl/worksheets/sheet1.xml"].decode()
        old_formulas = iter(re.findall(r"<f>(.*?)</f>", before))
        sheet = parts["xl/worksheets/sheet1.xml"].decode()
        parts["xl/worksheets/sheet1.xml"] = re.sub(r"<f>.*?</f>", lambda m: f"<f>{next(old_formulas)}</f>", sheet).encode()
        faults = faults_of(OFFICE, case, o.write_package(parts))
        self.assertTrue(any("formula" in fault for fault in faults), faults)

    def test_a_new_slide_must_not_reuse_a_slide_id(self) -> None:
        case = first(OFFICE_CASES, "pptx.insert_slide")
        parts = edited_parts(OFFICE, case)
        ids = re.findall(rb'<p:sldId id="(\d+)"', parts["ppt/presentation.xml"])
        position = case.expect["position"]
        reused = ids[1] if position == 0 else ids[0]
        parts["ppt/presentation.xml"] = parts["ppt/presentation.xml"].replace(b'id="%s"' % ids[position], b'id="%s"' % reused, 1)
        self.assertNotEqual(faults_of(OFFICE, case, o.write_package(parts)), [])

    def test_a_chart_with_literal_values_is_not_editable(self) -> None:
        case = first(OFFICE_CASES, "pptx.insert_chart.bar")
        parts = edited_parts(OFFICE, case)
        name = next(n for n in parts if n.startswith("ppt/charts/chart"))
        chart = re.sub(
            r"<c:val><c:numRef><c:f>[^<]*</c:f><c:numCache>(.*?)</c:numCache></c:numRef></c:val>",
            r"<c:val><c:numLit>\1</c:numLit></c:val>",
            parts[name].decode(),
        )
        parts[name] = chart.encode()
        faults = faults_of(OFFICE, case, o.write_package(parts))
        self.assertTrue(any("has no formula, so Office cannot edit its data" in fault for fault in faults), faults)

    def test_a_chart_whose_cells_differ_from_its_cache_fails(self) -> None:
        case = first(OFFICE_CASES, "xlsx.insert_chart.line")
        parts = edited_parts(OFFICE, case)
        sheet = parts["xl/worksheets/sheet1.xml"].decode()
        parts["xl/worksheets/sheet1.xml"] = re.sub(r'(<c r="B2"><v>)(\d+)', lambda m: m[1] + str(int(m[2]) + 1), sheet).encode()
        faults = faults_of(OFFICE, case, o.write_package(parts))
        self.assertTrue(any("differ from the cached values" in fault for fault in faults), faults)

    def test_the_command_line_verifies_a_corpus_folder(self) -> None:
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            self.assertEqual(quiet(office_edit_corpus.main, OFFICE, ["generate", str(root / "c")])[0], 0)
            self.assertEqual(quiet(office_edit_corpus.main, OFFICE, ["reference", str(root / "c"), str(root / "out")])[0], 0)
            code, output = quiet(office_edit_corpus.main, OFFICE, ["verify", str(root / "c"), str(root / "out"), "--report", str(root / "r.json")])
            self.assertEqual(code, 0, output)
            self.assertEqual(json.loads((root / "r.json").read_text())["passed"], 1000)
            (root / "out" / "office-0001.docx").unlink()
            (root / "c" / "inputs" / "office-0002.docx").write_bytes(b"changed")
            code, output = quiet(office_edit_corpus.main, OFFICE, ["verify", str(root / "c"), str(root / "out")])
            self.assertEqual(code, 1)
            self.assertIn("office-0001 (docx.replace_text): no output", output)
            self.assertIn("inputs/office-0002.docx: the input file changed or is missing", output)


if __name__ == "__main__":
    unittest.main()
