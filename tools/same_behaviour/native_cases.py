"""The cases of the part `native`."""

import dataclasses
import hashlib
import json
import re
import shlex
import zipfile
from collections.abc import Mapping
from pathlib import Path

import pdf_fixtures
from sides import REPO, entries, load_module

CRATES = REPO / "crates"
ENCRYPTED = CRATES / "weavon-pdf" / "tests" / "fixtures" / "encrypted"
REFUSED_WITHOUT_PASSWORD = "aes-128.pdf"
EURO_IN_PDF_DOC_ENCODING = "\xa0"
READER_FIXTURES = REPO / "conformance" / "fixtures" / "reader-baseline"
EDIT_FIXTURES = CRATES / "weavon-docx" / "tests" / "data" / "edit"
ADDRESSES = CRATES / "weavon-c" / "tests" / "parity" / "addresses"
MANUAL = REPO / "benchmarks" / "inputs" / "doc-x10.md"
REPOSITORY_PDFS = (
    ADDRESSES / "report.pdf",
    CRATES / "weavon-pdf" / "fuzz" / "seeds" / "pdf_read" / "page-flate.pdf",
    REPO / "plugins" / "ocr" / "tests" / "fixtures" / "layout-g4.pdf",
)
WRITER_INPUTS = (MANUAL, REPO / "conformance" / "fixtures" / "files" / "media-sample.md")

FIRST_PART = {".epub": "b2", ".pdf": "p1", ".pptx": "p1"}

FAKE_LATEX = '#!/bin/sh\ncp "$(dirname "$0")/../work/in.pdf" fragment.pdf\n'
FRAGMENT = "Before.\n\n```{=latex}\n\\begin{tikzpicture}\\draw (0,0);\\end{tikzpicture}\n```\n\nAfter.\n"
COVER = "# Cover\n\nA page of its own.\n"
SECRET_TEXT = "# Contact\n\nWrite to ada@example.com or call 555-010-0199.\nThe key is AKIAIOSFODNN7EXAMPLE.\n\n| Name | Card |\n|---|---|\n| Ada | 4111 1111 1111 1111 |\n"
FILL_DATA = '{"name": "Ada", "client": {"name": "Ada"}, "items": [{"name": "Pens", "price": 4}, {"name": "Ink", "price": 9}]}'
ROW_OPS = """[
  {"op": "insert-row", "sheet": "SHEET", "row": 2, "count": 2},
  {"op": "delete-row", "sheet": "SHEET", "row": 1}
]"""
CELL_OPS = """[
  {"op": "set-cell", "at": "SHEET/A1", "value": "Item"},
  {"op": "set-cell", "at": "SHEET/B1", "value": "Cost"},
  {"op": "set-cell", "at": "SHEET/A2", "value": "Pens"},
  {"op": "set-cell", "at": "SHEET/B2", "value": 42}
]"""


@dataclasses.dataclass(frozen=True)
class Case:
    name: str
    steps: tuple[tuple[str, ...], ...]
    files: Mapping[str, Path | str]
    env: Mapping[str, str] = dataclasses.field(default_factory=dict)
    scripts_on_path: Mapping[str, str] = dataclasses.field(default_factory=dict)

    @property
    def reads_pdf(self):
        return any(name.endswith(".pdf") for name in self.files)


def steps(*lines):
    return tuple(tuple(shlex.split(line)) for line in lines)


PDF_STEPS = {
    "info": steps("pdf info in.pdf", "pdf info in.pdf --json"),
    "convert": steps("in.pdf -t json", "in.pdf -t markdown", "in.pdf -s -o out.html -o out.docx"),
    "inspect": steps("inspect in.pdf --json", "inspect in.pdf --ast"),
    "read": steps("read in.pdf", "read in.pdf#p1", "read in.pdf --max-tokens 40 --json"),
    "extract": steps("extract in.pdf", "extract in.pdf -t chunks --max-tokens 60", "extract in.pdf --stream", "extract in.pdf --overlay boxes"),
    "check": steps("check in.pdf --checks all --format json", "in.pdf --pdf-check=all", "check --preflight in.pdf --json"),
    "forms": steps("pdf forms in.pdf", "pdf forms in.pdf --format json"),
    "rotate": steps("pdf rotate in.pdf 90 --pages 1 -o out.pdf"),
    "crop": steps("pdf crop in.pdf 20 20 300 390 -o out.pdf", "pdf crop in.pdf 20 -20 5000 390 -o clipped.pdf"),
    "set-info": steps("pdf set-info in.pdf Title Changed -o out.pdf"),
    "extract pages": steps("pdf extract in.pdf 1 -o out.pdf"),
    "reorder": steps("pdf reorder in.pdf 3,1-2 -o out.pdf"),
    "merge": steps("pdf merge in.pdf other.pdf in.pdf -o out.pdf", "pdf info out.pdf"),
    "repair": steps("pdf repair in.pdf -o out.pdf"),
    "optimize": steps("pdf optimize in.pdf -o out.pdf"),
    "stamp": steps("pdf stamp in.pdf --text DRAFT --position diagonal --opacity 0.5 -o out.pdf"),
    "fill": steps("pdf fill in.pdf --set name=Grace -o filled.pdf", "pdf fill in.pdf --flatten -o flat.pdf"),
    "pdf redact": steps(
        "pdf redact in.pdf --term Ada -o term.pdf",
        "pdf verify-redaction term.pdf --term Ada",
        "pdf redact in.pdf --rect 1:60,560,320,720 -o rect.pdf",
        "pdf verify-redaction in.pdf --term Ada --rect 1:60,560,320,720",
    ),
    "redact": steps("redact in.pdf -o out.pdf --report json --verify", "redact in.pdf -t markdown --typed-placeholders"),
    "import": steps("cover.md --pdf-prepend=in.pdf --pdf-append=other.pdf --pdf-bates=CASE-0001 --pdf-watermark=DRAFT -o out.pdf"),
}


def encrypted_fixtures():
    return load_module("same_behaviour_encrypted", CRATES / "weavon-pdf" / "tools" / "encrypted_fixtures.py").FIXTURES


def pdf_inputs(folder, made):
    folder.mkdir()
    for name, data in pdf_fixtures.files().items():
        (folder / f"{name}.pdf").write_bytes(data)
    encrypted = [ENCRYPTED / name for name, fixture in encrypted_fixtures().items() if not fixture.user or name == REFUSED_WITHOUT_PASSWORD]
    return [*entries(folder), *REPOSITORY_PDFS, *encrypted, *made]


def pdf_cases(inputs, other):
    for path in inputs:
        files = {"in.pdf": path, "other.pdf": other, "cover.md": COVER}
        for name, commands in PDF_STEPS.items():
            yield Case(f"{path.name}: {name}", commands, files)
        yield Case(
            f"{path.name}: import a LaTeX fragment",
            steps("fragment.md --pdf-fallback=fragment -o out.pdf"),
            {"in.pdf": path, "fragment.md": FRAGMENT},
            scripts_on_path={"pdflatex": FAKE_LATEX},
        )


def password_cases():
    for name, fixture in encrypted_fixtures().items():
        for role, password in (("user", fixture.user), ("owner", fixture.owner), ("wrong", "wrong")):
            if isinstance(password, bytes):
                password = password.decode("latin-1").replace(EURO_IN_PDF_DOC_ENCODING, "\u20ac")
            if password:
                commands = steps("in.pdf --password-env=SECRET -t json")
                if role == "user":
                    commands += steps("extract in.pdf --password-env SECRET --stream", "inspect in.pdf --password-env SECRET --json")
                yield Case(f"{name}: {role} password", commands, {"in.pdf": ENCRYPTED / name}, {"SECRET": password})


def in_place_case(path):
    digest = hashlib.sha256(path.read_bytes()).hexdigest()
    return Case(
        f"{path.name}: edit in place",
        steps(f"pdf rotate in.pdf 180 --in-place --expect-sha256 {digest}", "pdf info in.pdf"),
        {"in.pdf": path},
    )


def shield_cases(corpus):
    records = json.loads((corpus / "manifest.json").read_text(encoding="utf-8"))["cases"]
    first_of_technique = {(record["technique"], record["format"]): record for record in reversed(records)}
    for record in records:
        path = Path(record["path"])
        name = f"in{path.suffix}"
        commands = steps(f"check {name} --checks injection --format json --fail-on never")
        if path.suffix == ".pdf":
            commands += steps("redact in.pdf -o out.pdf --report json")
        if path.suffix == ".pdf" or record is first_of_technique[record["technique"], record["format"]]:
            yield Case(f"shield {path}", commands, {name: corpus / path})


def writer_cases(formats):
    for path in WRITER_INPUTS:
        for name in formats:
            yield Case(f"{path.name} -> {name}", ((path.name, "-s", "-t", name, "-o", "out"),), {path.name: path})
    manual = {"in.md": MANUAL}
    for option in (
        *(f"--pdf-preset={name}" for name in ("article", "report", "book", "letter", "resume", "slides")),
        *(f"--pdf-standard={name}" for name in ("none", "pdfa-2b", "pdfa-2u", "pdfua-1")),
        "--toc -N --pdf-check=all",
        "--pdf-bates=A-01 --pdf-watermark=DRAFT -V papersize=a5",
    ):
        yield Case(f"PDF writer {option}", steps(f"in.md {option} -o out.pdf"), manual)
    yield Case("fan-out to many files", steps("in.md -s -o a.html -o a.docx -o a.pdf -o a.epub -o a.tex -o a.odt -o a.pptx -o a.typ"), manual)
    into_folder = steps("in.md -o a.html -o sub/a.docx -o a.pdf")
    yield Case("fan-out into a new folder", into_folder, manual)
    yield Case("fan-out with a target that fails", into_folder, {**manual, "sub": "a file"})
    yield Case("lists of formats", steps("--list-input-formats", "--list-output-formats", "--list-extensions", "--version"), {})


def first_sheet(path):
    with zipfile.ZipFile(path) as package:
        return re.search(r'<sheet [^>]*name="([^"]*)"', package.read("xl/workbook.xml").decode()).group(1)


def document_cases():
    folders = [*entries(READER_FIXTURES), *entries(ADDRESSES)]
    for path in [*(path for path in folders if path.suffix in (".docx", ".pptx", ".xlsx", ".odt", ".epub")), MANUAL]:
        name = f"in{path.suffix}"
        part = f"{first_sheet(path)}/A1:B2" if path.suffix == ".xlsx" else FIRST_PART.get(path.suffix, "b1")
        yield Case(
            f"{path.name}: read commands",
            steps(
                f"inspect {name} --json", f"inspect {name} --ast", f"inspect {name} --meta", f"read {name}", f"read '{name}#{part}'",
                f"read {name} --max-tokens 30 --json", f"extract {name}", f"extract {name} -t json", f"extract {name} -t chunks --max-tokens 60",
                f"extract {name} --clean --envelope", f"chunk {name}", f"lint {name} --diagnostics json", f"audit {name} -t plain --format json",
                f"check {name} --checks all --format json", f"check {name} --to docx --checks audit,lint --format sarif",
            ),
            {name: path},
        )
    yield Case(
        "redact text",
        steps(
            "redact in.md", "redact in.md --typed-placeholders --report json", "redact in.md --profile pii --term key --ignore-case",
            "redact in.md --pattern AK* --replacement X --dry-run", "redact in.md -o out.docx --verify", "redact in.md -o out.pdf --verify",
            "redact out.docx -o again.docx --report text --verify", "redact in.md -o out.html --scrub-metadata",
        ),
        {"in.md": SECRET_TEXT},
    )
    yield Case(
        "check with evidence",
        steps(
            "check in.md --checks all", "check in.md --checks all --fail-on any --format sarif",
            "check in.md --evidence bundle.zip --signing-key seed", "check --evidence bundle.zip --format json",
            "in.md -o out.pdf", "check --preflight out.pdf --json --overlay marks --contact-sheet",
        ),
        {"in.md": SECRET_TEXT, "seed": "0" * 64},
    )
    yield Case(
        "text commands",
        steps(
            "fmt in.md --wrap auto --columns 60", "fmt --check in.md", "diff in.md new.md", "diff in.md new.md --stats --exit-code -t json",
            "diff in.md new.md --author Ada --date 2026-01-02T03:04:05Z -o diff.docx", "diff in.md new.md -o diff.pdf",
            "merge row.md --data rows.csv --output-dir rows -t docx --json", "build in.md new.md --output-dir site -t html -s --no-cache",
        ),
        {"in.md": MANUAL, "new.md": SECRET_TEXT, "row.md": "# {{name}}\n\nPay {{sum}}.\n", "rows.csv": "name,sum\nAda,4\nGrace,9\n"},
    )


def edit_cases():
    for path in entries(EDIT_FIXTURES, "*.docx"):
        yield Case(
            f"{path.name}: edit",
            steps(
                "edit fill in.docx --data data.json -o fill.docx", "edit fill in.docx --data data.json --missing empty -o empty.docx",
                "edit replace-text in.docx --find the --replace THE --all -o text.docx",
                "edit replace-text in.docx --find the --replace THE --all --track-changes --author Ada -o tracked.docx",
                "edit comment in.docx --text Why --author Ada --at b1 -o comment.docx",
                "edit insert-paragraph in.docx --text New --at b1 -o paragraph.docx",
                "edit insert-table-row in.docx --table 1 --after-row 1 --cell a --cell b -o row.docx",
            ),
            {"in.docx": path, "data.json": FILL_DATA},
        )
    for path in entries(READER_FIXTURES, "*.xlsx"):
        sheet = first_sheet(path)
        yield Case(
            f"{path.name}: edit",
            steps(
                "edit in.xlsx --ops rows.json -o rows.xlsx", "edit in.xlsx --ops cells.json -o cells.xlsx", "cells.xlsx -t json",
                f"edit set-cell in.xlsx --at '{sheet}/C3' --value =1+1 --type formula -o cell.xlsx",
                f"edit chart cells.xlsx --at '{sheet}/A1:B2' --type bar --title Costs -o chart.xlsx",
            ),
            {"in.xlsx": path, "rows.json": ROW_OPS.replace("SHEET", sheet), "cells.json": CELL_OPS.replace("SHEET", sheet)},
        )
    for path in [*entries(READER_FIXTURES, "*.pptx"), ADDRESSES / "deck.pptx"]:
        yield Case(
            f"{path.name}: edit",
            steps(
                "edit replace-text in.pptx --find e --replace E --at p1 --all -o text.pptx",
                "edit insert-slide in.pptx --slide 2 --title New --body One --body Two -o slide.pptx", "slide.pptx -t json",
            ),
            {"in.pptx": path},
        )


def index_case(pdf):
    return Case(
        "index and search a folder",
        steps(
            "index docs --json", "index docs", "grep pump docs --index", "grep Ada docs --index --json", "grep pump docs --index --any --limit 2",
            "grep pump docs --index --kind heading", "grep nothing-has-this docs --index", "grep pump docs", "grep Ada docs --json",
            "index docs --rebuild --json", "read docs/book.pdf#p2",
        ),
        {
            "docs/manual.md": MANUAL, "docs/note.md": SECRET_TEXT, "docs/book.pdf": pdf, "docs/deck.pptx": ADDRESSES / "deck.pptx",
            "docs/book.xlsx": ADDRESSES / "book.xlsx", "docs/book.ods": ADDRESSES / "book.ods", "docs/numbered.docx": ADDRESSES / "numbered.docx", "docs/broken.pdf": "%PDF-1.7\nno objects\n",
        },
    )


def all_cases(pdfs, shield_corpus, output_formats):
    book = next(path for path in pdfs if path.name == "book.pdf")
    return [
        *pdf_cases(pdfs, book), *password_cases(), in_place_case(book), *shield_cases(shield_corpus),
        *writer_cases(output_formats), *document_cases(), *edit_cases(), index_case(book),
    ]
