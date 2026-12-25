#!/usr/bin/env python3
"""Write the input files of the address parity test."""

from __future__ import annotations

import zipfile
from pathlib import Path

OUT = Path(__file__).resolve().parent.parent / "tests" / "parity" / "addresses"

REL = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
RELS = "http://schemas.openxmlformats.org/package/2006/relationships"
SHEET = "http://schemas.openxmlformats.org/spreadsheetml/2006/main"
WORD = "http://schemas.openxmlformats.org/wordprocessingml/2006/main"
ODF = "urn:oasis:names:tc:opendocument:xmlns"

CONTRACT = """# 4 Money

## 4.1 Price

The price is *fixed*.

## 4.2 Payment

Pay in 30 days.

A late payment has a fee.

## 4.10 Tax

Tax is extra.

# Schedule

## 4.1 Price

The schedule price.
"""

PAGES = [
    [(20, "4 Money"), (12, "The price is fixed."), (16, "4.2 Payment"), (12, "Pay in 30 days.")],
    [(12, "A late payment has a fee."), (16, "4.3 Tax"), (12, "Tax is extra.")],
]

SLIDES = [("Plan", ["Ship in May."]), ("", ["Ask the team."]), ("4.2 Payment", ["Pay in 30 days.", "Cash only."])]

SHEETS = [
    ("Summary", [["Region", "Total"], ["North", "10"], ["South", "20"]]),
    ("Empty", []),
    ("Q1#A%C", [["", "Widgets"], ["Late", ""]]),
]


def package(name: str, parts: list[tuple[str, str]]) -> None:
    with zipfile.ZipFile(OUT / name, "w") as file:
        for path, text in parts:
            file.writestr(zipfile.ZipInfo(path, (1980, 1, 1, 0, 0, 0)), text)


def rels(targets: list[tuple[str, str]]) -> str:
    items = "".join(
        f'<Relationship Id="rId{number}" Type="{REL}/{kind}" Target="{target}"/>'
        for number, (kind, target) in enumerate(targets, 1)
    )
    return f'<Relationships xmlns="{RELS}">{items}</Relationships>'


def docx() -> None:
    def paragraph(text: str, style: str = "") -> str:
        properties = f'<w:pPr><w:pStyle w:val="{style}"/></w:pPr>' if style else ""
        return f"<w:p>{properties}<w:r><w:t>{text}</w:t></w:r></w:p>"

    def level(at: int, text: str) -> str:
        return f'<w:lvl w:ilvl="{at}"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="{text}"/></w:lvl>'

    def style(number: int) -> str:
        return (
            f'<w:style w:type="paragraph" w:styleId="Heading{number}"><w:name w:val="heading {number}"/><w:pPr><w:numPr>'
            f'<w:ilvl w:val="{number - 1}"/><w:numId w:val="1"/></w:numPr><w:outlineLvl w:val="{number - 1}"/></w:pPr></w:style>'
        )

    body = (
        paragraph("Money", "Heading1")
        + paragraph("Price", "Heading2")
        + paragraph("The price is fixed.")
        + paragraph("Payment", "Heading2")
        + paragraph("Pay in 30 days.")
    )
    package("numbered.docx", [
        ("_rels/.rels", rels([("officeDocument", "word/document.xml")])),
        ("word/document.xml", f'<w:document xmlns:w="{WORD}"><w:body>{body}</w:body></w:document>'),
        ("word/_rels/document.xml.rels", rels([("styles", "styles.xml"), ("numbering", "numbering.xml")])),
        ("word/styles.xml", f'<w:styles xmlns:w="{WORD}">{style(1)}{style(2)}</w:styles>'),
        (
            "word/numbering.xml",
            f'<w:numbering xmlns:w="{WORD}"><w:abstractNum w:abstractNumId="0"><w:multiLevelType w:val="multilevel"/>'
            f'{level(0, "%1.")}{level(1, "%1.%2")}</w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num></w:numbering>',
        ),
    ])


def pptx() -> None:
    ns = (
        'xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" '
        f'xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="{REL}"'
    )

    def shape(text: str, kind: str = "") -> str:
        return (
            f'<p:sp><p:nvSpPr><p:cNvPr id="2" name="x"/><p:cNvSpPr/><p:nvPr>{kind}</p:nvPr></p:nvSpPr><p:spPr/>'
            f"<p:txBody><a:bodyPr/><a:p><a:r><a:t>{text}</a:t></a:r></a:p></p:txBody></p:sp>"
        )

    heading = '<p:ph type="title"/>'
    ids = "".join(f'<p:sldId id="{255 + n}" r:id="rId{n}"/>' for n in range(1, len(SLIDES) + 1))
    package("deck.pptx", [
        ("_rels/.rels", rels([("officeDocument", "ppt/presentation.xml")])),
        ("ppt/presentation.xml", f"<p:presentation {ns}><p:sldIdLst>{ids}</p:sldIdLst></p:presentation>"),
        ("ppt/_rels/presentation.xml.rels", rels([("slide", f"slides/slide{n}.xml") for n in range(1, len(SLIDES) + 1)])),
        *(
            (
                f"ppt/slides/slide{number}.xml",
                f"<p:sld {ns}><p:cSld><p:spTree>{shape(title, heading) if title else ''}"
                f"{''.join(map(shape, texts))}</p:spTree></p:cSld></p:sld>",
            )
            for number, (title, texts) in enumerate(SLIDES, 1)
        ),
    ])


def xlsx() -> None:
    def cell(row: int, col: int, text: str) -> str:
        place = f"{chr(64 + col)}{row}"
        if text.isdigit():
            return f'<c r="{place}"><v>{text}</v></c>'
        return f'<c r="{place}" t="inlineStr"><is><t>{text}</t></is></c>'

    def sheet(rows: list[list[str]]) -> str:
        data = "".join(
            f'<row r="{row}">{"".join(cell(row, col, text) for col, text in enumerate(texts, 1) if text)}</row>'
            for row, texts in enumerate(rows, 1)
        )
        return f'<worksheet xmlns="{SHEET}"><sheetData>{data}</sheetData></worksheet>'

    names = "".join(
        f'<sheet name="{name}" sheetId="{number}" r:id="rId{number}"/>' for number, (name, _) in enumerate(SHEETS, 1)
    )
    package("book.xlsx", [
        ("_rels/.rels", rels([("officeDocument", "xl/workbook.xml")])),
        ("xl/workbook.xml", f'<workbook xmlns="{SHEET}" xmlns:r="{REL}"><sheets>{names}</sheets></workbook>'),
        ("xl/_rels/workbook.xml.rels", rels([("worksheet", f"worksheets/sheet{n}.xml") for n in range(1, len(SHEETS) + 1)])),
        *((f"xl/worksheets/sheet{number}.xml", sheet(rows)) for number, (_, rows) in enumerate(SHEETS, 1)),
    ])


def ods() -> None:
    def cell(text: str) -> str:
        if not text:
            return "<table:table-cell/>"
        return f'<table:table-cell office:value-type="string"><text:p>{text}</text:p></table:table-cell>'

    tables = "".join(
        f'<table:table table:name="{name}">'
        + "".join(f"<table:table-row>{''.join(map(cell, row))}</table:table-row>" for row in rows)
        + "</table:table>"
        for name, rows in SHEETS
    )
    package("book.ods", [
        ("mimetype", "application/vnd.oasis.opendocument.spreadsheet"),
        (
            "content.xml",
            f'<office:document-content xmlns:office="{ODF}:office:1.0" xmlns:table="{ODF}:table:1.0" '
            f'xmlns:text="{ODF}:text:1.0" office:version="1.3"><office:body><office:spreadsheet>{tables}'
            "</office:spreadsheet></office:body></office:document-content>",
        ),
    ])


def pdf() -> None:
    kids = " ".join(f"{4 + 2 * at} 0 R" for at in range(len(PAGES)))
    objects = [
        "<</Type/Catalog/Pages 2 0 R>>",
        f"<</Type/Pages/Count {len(PAGES)}/Kids[{kids}]/MediaBox[0 0 612 792]/Resources<</Font<</F1 3 0 R>>>>>>",
        "<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>",
    ]
    for at, lines in enumerate(PAGES):
        shown = " ".join(
            f"BT /F1 {size} Tf 72 {700 - 60 * row} Td ({text}) Tj ET" for row, (size, text) in enumerate(lines)
        )
        objects.append(f"<</Type/Page/Parent 2 0 R/Contents {5 + 2 * at} 0 R>>")
        objects.append(f"<</Length {len(shown)}>>\nstream\n{shown}\nendstream")
    out, offsets = "%PDF-1.7\n", []
    for number, text in enumerate(objects, 1):
        offsets.append(len(out))
        out += f"{number} 0 obj {text} endobj\n"
    table = "".join(f"{offset:010} 00000 n \n" for offset in offsets)
    size = len(objects) + 1
    out += f"xref\n0 {size}\n0000000000 65535 f \n{table}trailer <</Size {size}/Root 1 0 R>>\nstartxref\n{len(out)}\n%%EOF\n"
    (OUT / "report.pdf").write_bytes(out.encode("ascii"))


def main() -> None:
    OUT.mkdir(parents=True, exist_ok=True)
    (OUT / "contract.md").write_text(CONTRACT, encoding="utf-8", newline="\n")
    for write in (docx, pptx, xlsx, ods, pdf):
        write()


if __name__ == "__main__":
    main()
