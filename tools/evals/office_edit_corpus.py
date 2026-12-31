#!/usr/bin/env python3
"""The 1,000-case Office edit gate (claims M11c, M11f and M39).

750 text cases replace text, track changes, add comments or set a cell.
200 structural cases insert paragraphs, table rows, slides or sheet rows,
or delete sheet rows. 50 chart cases add an editable chart to a slide or a sheet.

A case passes when the output passes tools/check_ooxml_package.py, each
untouched part keeps its bytes, the edit gives the expected text or cells,
and each untouched paragraph, shape, slide and cell keeps its locator.

usage: office_edit_corpus.py generate CORPUS
       office_edit_corpus.py reference CORPUS OUTPUTS
       office_edit_corpus.py run CORPUS OUTPUTS --weavon PROGRAM [--report FILE]
       office_edit_corpus.py verify CORPUS OUTPUTS [--report FILE]
       office_edit_corpus.py selftest
       office_edit_corpus.py lock [--write]
"""

from __future__ import annotations

import argparse
import json
import shutil
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import corpus
import office_charts as charts
import office_structure as structure
import office_text as text
from corpus import Gate, Op, main

HERE = Path(__file__).resolve().parent
CHECKER_FILES = (
    "corpus.py",
    "office_charts.py",
    "office_edit_corpus.py",
    "office_structure.py",
    "office_text.py",
    "ooxml.py",
)


def checker_digest() -> str:
    return corpus.sha256_hex(
        corpus.canonical_json([(name, corpus.sha256_hex((HERE / name).read_bytes())) for name in CHECKER_FILES])
    )

GATE = Gate(
    "office",
    (
        Op("docx.replace_text", "docx", 200, text.build_docx_replace, text.apply_docx_replace, text.check_docx_paragraphs),
        Op("docx.track_changes", "docx", 25, text.build_tracked, text.apply_review, text.check_docx_paragraphs),
        Op("docx.comment", "docx", 25, text.build_comment, text.apply_review, text.check_docx_paragraphs),
        Op("pptx.replace_text", "pptx", 250, text.build_pptx_replace, text.apply_pptx_replace, text.check_pptx_shapes),
        Op("xlsx.replace_text", "xlsx", 125, text.build_xlsx_replace, text.apply_xlsx_replace, text.check_xlsx_cells),
        Op("xlsx.set_cell", "xlsx", 125, text.build_xlsx_set_cell, text.apply_xlsx_set_cell, text.check_xlsx_cells),
        Op("docx.insert_paragraph", "docx", 50, structure.build_docx_insert_paragraph, structure.apply_docx_insert_paragraph, text.check_docx_paragraphs),
        Op("docx.insert_table_row", "docx", 50, structure.build_docx_insert_row, structure.apply_docx_insert_row, text.check_docx_paragraphs),
        Op("pptx.insert_slide", "pptx", 50, structure.build_pptx_insert_slide, structure.apply_pptx_insert_slide, structure.check_pptx_slides),
        Op("xlsx.delete_row", "xlsx", 25, structure.build_xlsx_delete_row, structure.apply_xlsx_delete_row, text.check_xlsx_cells),
        Op("xlsx.insert_row", "xlsx", 25, structure.build_xlsx_insert_row, structure.apply_xlsx_insert_row, text.check_xlsx_cells),
        *charts.chart_ops(),
    ),
    HERE / "office_corpus.lock",
)

CELL_TYPES = {"string": "text", "number": "number", "boolean": "bool", "formula": "formula"}


def slide(part: str) -> int:
    return int(part.removeprefix("ppt/slides/slide").removesuffix(".xml"))


def chart_block(chart: dict) -> str:
    block = {"type": chart["type"], "title": chart["title"]}
    if chart["type"] == "scatter":
        xs = [json.loads(value) for value in chart["categories"]]
        block["series"] = [{"name": s["name"], "x": xs, "y": [json.loads(v) for v in s["values"]]} for s in chart["series"]]
    else:
        block["labels"] = chart["categories"]
        block["series"] = [{"name": s["name"], "values": [json.loads(v) for v in s["values"]]} for s in chart["series"]]
    return json.dumps(block)


def edit_spec(op: str, p: dict) -> list[dict]:
    if op in ("docx.replace_text", "docx.track_changes", "docx.comment"):
        fields = {"para-id": p["locator"], "find": p["old"]}
        if op != "docx.replace_text":
            fields.update(author=p["author"], date=p["date"])
        if op == "docx.comment":
            return [{"op": "comment", **fields, "text": p["comment"]}]
        if op == "docx.track_changes":
            fields["track-changes"] = True
        return [{"op": "replace-text", **fields, "replace": p["new"]}]
    if op == "docx.insert_paragraph":
        return [{"op": "insert-paragraph", "para-id": p["after"], "text": p["text"]}]
    if op == "docx.insert_table_row":
        return [{"op": "insert-table-row", "table": p["table"] + 1, "after-row": p["after_row"], "cell": p["cells"]}]
    if op == "pptx.replace_text":
        return [{"op": "replace-text", "slide": slide(p["part"]), "shape": int(p["shape"]), "find": p["old"], "replace": p["new"]}]
    if op == "pptx.insert_slide":
        return [{"op": "insert-slide", "slide": p["after"] + 1, "title": p["title"], "body": p["body"]}]
    if op.startswith("pptx.insert_chart."):
        return [{"op": "chart", "slide": slide(p["part"]), "spec": chart_block(p["chart"])}]
    if op == "xlsx.replace_text":
        return [{"op": "replace-text", "at": f"{p['sheet']}/{p['cell']}", "find": p["old"], "replace": p["new"]}]
    if op == "xlsx.set_cell":
        return [{"op": "set-cell", "at": f"{p['sheet']}/{p['cell']}", "value": p["value"], "type": CELL_TYPES[p["type"]]}]
    if op == "xlsx.delete_row":
        return [{"op": "delete-row", "sheet": p["sheet"], "row": p["at"]}]
    if op == "xlsx.insert_row":
        cells = [
            {"op": "set-cell", "at": f"{p['sheet']}/{column}{p['at']}", "value": value, "type": "number" if index else "text"}
            for index, (column, value) in enumerate(zip("ABCDEFGH", p["values"]))
        ]
        return [{"op": "insert-row", "sheet": p["sheet"], "row": p["at"]}, *cells]
    if op.startswith("xlsx.insert_chart."):
        return [{"op": "chart", "at": f"{p['sheet']}/{p['range']}", "type": p["type"], "title": p["title"]}]
    raise ValueError(f"no weavon edit operation for {op}")


def _resolve_program(weavon: str) -> Path:
    found = shutil.which(weavon)
    path = Path(found if found is not None else weavon)
    if not path.is_file():
        raise FileNotFoundError(f"weavon binary not found: {weavon}")
    return path.resolve()


def _program_version(program: Path) -> str:
    done = subprocess.run([str(program), "--version"], capture_output=True, text=True, check=False)
    lines = [line.strip() for line in done.stdout.splitlines() if line.strip()]
    if done.returncode != 0 or not lines:
        message = done.stderr.strip() or f"exit {done.returncode}"
        raise RuntimeError(f"{program} --version failed: {message}")
    return lines[0]


def run_weavon(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(prog="office_edit_corpus.py run", description="Run weavon edit on each case, then verify the outputs.")
    parser.add_argument("corpus", type=Path)
    parser.add_argument("outputs", type=Path)
    parser.add_argument("--weavon", required=True, help="the weavon program, a default build or a build that has the office-edit feature")
    parser.add_argument("--report", type=Path, help="write the JSON report to this file")
    args = parser.parse_args(argv)
    program = _resolve_program(args.weavon)
    binary_sha256 = corpus.sha256_hex(program.read_bytes())
    weavon_version = _program_version(program)
    records = json.loads((args.corpus / "cases.json").read_text(encoding="utf-8"))["records"]
    args.outputs.mkdir(parents=True, exist_ok=True)

    def edit(record: dict) -> tuple[str | None, str | None, str | None]:
        output = args.outputs / Path(record["output"]).name
        output.unlink(missing_ok=True)
        command = [str(program), "edit", str(args.corpus / record["inputs"][0]["path"]), "--ops", "-", "-o", str(output), "--json"]
        spec = json.dumps(edit_spec(record["op"], record["params"])).encode()
        done = subprocess.run(command, input=spec, capture_output=True, check=False)
        message = done.stderr.decode(errors="replace").strip()
        if done.returncode != 0:
            return f"{record['id']} ({record['op']}): weavon edit exited with {done.returncode}: {message}", None, None
        try:
            receipt = json.loads(done.stdout.decode("utf-8"))
        except (UnicodeDecodeError, ValueError) as error:
            return None, f"{record['id']} ({record['op']}): invalid edit receipt JSON: {error}", None
        if not isinstance(receipt, dict) or receipt.get("schema") != "weavon.edit":
            return None, f"{record['id']} ({record['op']}): unexpected edit receipt schema", None
        if receipt.get("binary_sha256") != binary_sha256:
            return None, f"{record['id']} ({record['op']}): receipt binary_sha256 disagrees with {program}", None
        if receipt.get("input_sha256") != record["inputs"][0]["sha256"]:
            return None, f"{record['id']} ({record['op']}): receipt input_sha256 disagrees with corpus input", None
        if not output.is_file() or receipt.get("output_sha256") != corpus.sha256_hex(output.read_bytes()):
            return None, f"{record['id']} ({record['op']}): receipt output_sha256 disagrees with written output", None
        checker_version = receipt.get("checker_version")
        if not isinstance(checker_version, str) or not checker_version:
            return None, f"{record['id']} ({record['op']}): receipt missing checker_version", None
        return None, None, checker_version

    with ThreadPoolExecutor() as pool:
        outcomes = list(pool.map(edit, records))
    refusals = [line for line, _, _ in outcomes if line]
    receipt_faults = [fault for _, fault, _ in outcomes if fault]
    versions = sorted({version for _, _, version in outcomes if version})
    if len(versions) > 1:
        receipt_faults.append(f"inconsistent checker_version across receipts: {', '.join(versions)}")
    checker_version = versions[0] if len(versions) == 1 else ""
    print("\n".join(refusals) or f"weavon edit wrote {len(records)} outputs")
    cases = corpus.build_cases(GATE)
    report = corpus.run_report(GATE, cases, corpus.load_output(args.outputs))
    fault_lines = corpus.read_inputs_unchanged(args.corpus, cases)
    report.update(
        {
            "producer": "weavon",
            "binary_sha256": binary_sha256,
            "weavon_version": weavon_version,
            "checker_version": checker_version,
            "checker_sha256": checker_digest(),
            "input_faults": fault_lines,
            "receipt_faults": receipt_faults,
        }
    )
    if args.report:
        corpus.write_json(args.report, report)
    for failure in report["failures"]:
        for fault in failure["faults"]:
            print(f"{failure['id']} ({failure['op']}): {fault}")
    for fault in fault_lines:
        print(fault)
    for fault in receipt_faults:
        print(fault)
    print(corpus.summary_line(report))
    return 0 if not refusals and not receipt_faults and report["failed"] == 0 and not fault_lines else 1


if __name__ == "__main__":
    sys.exit(run_weavon(sys.argv[2:]) if sys.argv[1:2] == ["run"] else main(GATE))
