#!/usr/bin/env python3

from __future__ import annotations

import argparse
import csv
import re
import sys
import zipfile
from pathlib import Path
from xml.sax.saxutils import escape

DECIMAL = re.compile(r"^-?(0|[1-9][0-9]*)(\.([0-9]+))?$")
EXCEL_DIGITS = 15
FORMULA_START = ("=", "+", "-", "@", "\t", "\r")
ZIP_TIME = (1980, 1, 1, 0, 0, 0)
STYLE_TEXT, STYLE_QUOTED = 0, 1
NOT_XML = {cp: f"_x{cp:04X}_" for cp in (*range(0x00, 0x09), 0x0B, 0x0C, *range(0x0E, 0x20), 0xFFFE, 0xFFFF)}
ESCAPE_LIKE = re.compile(r"_(x[0-9A-Fa-f]{4}_)")

Table = list[list[str]]


class InputError(Exception):
    pass


def read_csv(path: Path) -> tuple[Table, set[int]]:
    with path.open(newline="", encoding="utf-8-sig") as handle:
        reader = csv.reader(handle)
        table = []
        for row in reader:
            if table and len(row) > len(table[0]):
                raise InputError(f"{path}:{reader.line_num}: {len(row)} cells, but the header has {len(table[0])}")
            table.append(row)
    return table, set()


def xml_text(value: str) -> str:
    value = ESCAPE_LIKE.sub(r"_x005F_\1", value)
    return escape(value.translate(NOT_XML))


def read_yaml(path: Path) -> tuple[Table, set[int]]:
    records: list[dict[str, tuple[str, bool]]] = []
    for number, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
        stripped = line.strip()
        if not stripped or stripped.startswith("#"):
            continue
        if stripped.startswith("- "):
            records.append({})
            stripped = stripped[2:]
        key, sep, value = stripped.partition(":")
        if not sep or not records:
            raise InputError(f"{path}:{number}: expected '- key: value' or 'key: value'")
        value = value.strip()
        quoted = len(value) >= 2 and value[0] == value[-1] and value[0] in "\"'"
        records[-1][key.strip()] = (value[1:-1] if quoted else value, quoted)
    header = list(dict.fromkeys(key for record in records for key in record))
    rows = [[record.get(key, ("", False))[0] for key in header] for record in records]
    quoted_columns = {i for i, key in enumerate(header) if any(record.get(key, ("", False))[1] for record in records)}
    return [header, *rows], quoted_columns


def number_places(rows: Table, column: int) -> int | None:
    values = [row[column] for row in rows if column < len(row) and row[column] != ""]
    matches = [DECIMAL.match(value) for value in values]
    if not values or not all(matches) or any(sum(ch.isdigit() for ch in v) > EXCEL_DIGITS for v in values):
        return None
    return max(len(match.group(3) or "") for match in matches)


def column_name(index: int) -> str:
    name = ""
    index += 1
    while index:
        index, rest = divmod(index - 1, 26)
        name = chr(65 + rest) + name
    return name


def workbook(table: Table, text_columns: set[int], sheet: str) -> dict[str, str]:
    header, rows = table[0], table[1:]
    places = {c: None if c in text_columns else number_places(rows, c) for c in range(len(header))}
    formats = sorted({p for p in places.values() if p is not None})
    style_of = {p: 2 + i for i, p in enumerate(formats)}

    def cell(ref: str, value: str, column: int | None) -> str:
        if value == "":
            return ""
        if column is not None and places[column] is not None:
            return f'<c r="{ref}" s="{style_of[places[column]]}"><v>{value}</v></c>'
        style = STYLE_QUOTED if value.startswith(FORMULA_START) else STYLE_TEXT
        return f'<c r="{ref}" s="{style}" t="inlineStr"><is><t xml:space="preserve">{xml_text(value)}</t></is></c>'

    sheet_rows = []
    for r, row in enumerate([header, *rows], 1):
        cells = "".join(cell(f"{column_name(c)}{r}", value, c if r > 1 else None) for c, value in enumerate(row))
        sheet_rows.append(f'<row r="{r}">{cells}</row>')
    num_fmts = "".join(
        f'<numFmt numFmtId="{164 + i}" formatCode="{"0." + "0" * p if p else "0"}"/>' for i, p in enumerate(formats)
    )
    number_xfs = "".join(f'<xf numFmtId="{164 + i}" fontId="0" fillId="0" borderId="0" applyNumberFormat="1"/>' for i in range(len(formats)))
    main = "http://schemas.openxmlformats.org/spreadsheetml/2006/main"
    rel = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
    return {
        "[Content_Types].xml": (
            '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>'
            '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">'
            '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>'
            '<Default Extension="xml" ContentType="application/xml"/>'
            '<Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>'
            '<Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>'
            '<Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/>'
            "</Types>"
        ),
        "_rels/.rels": (
            '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>'
            '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">'
            f'<Relationship Id="rId1" Type="{rel}/officeDocument" Target="xl/workbook.xml"/>'
            "</Relationships>"
        ),
        "xl/workbook.xml": (
            f'<?xml version="1.0" encoding="UTF-8" standalone="yes"?><workbook xmlns="{main}" xmlns:r="{rel}">'
            f'<sheets><sheet name="{escape(sheet)}" sheetId="1" r:id="rId1"/></sheets></workbook>'
        ),
        "xl/_rels/workbook.xml.rels": (
            '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>'
            '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">'
            f'<Relationship Id="rId1" Type="{rel}/worksheet" Target="worksheets/sheet1.xml"/>'
            f'<Relationship Id="rId2" Type="{rel}/styles" Target="styles.xml"/>'
            "</Relationships>"
        ),
        "xl/styles.xml": (
            f'<?xml version="1.0" encoding="UTF-8" standalone="yes"?><styleSheet xmlns="{main}">'
            f'<numFmts count="{len(formats)}">{num_fmts}</numFmts>'
            '<fonts count="1"><font><sz val="11"/><name val="Calibri"/></font></fonts>'
            '<fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills>'
            '<borders count="1"><border/></borders>'
            '<cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs>'
            f'<cellXfs count="{2 + len(formats)}">'
            '<xf numFmtId="49" fontId="0" fillId="0" borderId="0" applyNumberFormat="1"/>'
            '<xf numFmtId="49" fontId="0" fillId="0" borderId="0" applyNumberFormat="1" quotePrefix="1"/>'
            f"{number_xfs}</cellXfs></styleSheet>"
        ),
        "xl/worksheets/sheet1.xml": (
            f'<?xml version="1.0" encoding="UTF-8" standalone="yes"?><worksheet xmlns="{main}">'
            f'<sheetData>{"".join(sheet_rows)}</sheetData></worksheet>'
        ),
    }


def write_xlsx(parts: dict[str, str], output: Path) -> None:
    with zipfile.ZipFile(output, "w", zipfile.ZIP_DEFLATED) as archive:
        for name, text in parts.items():
            archive.writestr(zipfile.ZipInfo(name, ZIP_TIME), text.encode("utf-8"), zipfile.ZIP_DEFLATED)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Write a CSV or YAML account list to an XLSX workbook.")
    parser.add_argument("input", type=Path, help=".csv file, or .yaml file with a list of flat mappings")
    parser.add_argument("-o", "--output", type=Path, required=True)
    parser.add_argument("--sheet", default="Accounts")
    parser.add_argument("--text", action="append", default=[], metavar="COLUMN", help="keep this column as text")
    args = parser.parse_args(argv)
    try:
        reader = read_yaml if args.input.suffix.lower() in (".yaml", ".yml") else read_csv
        table, text_columns = reader(args.input)
        if not table:
            raise InputError(f"{args.input}: no header row")
        missing = [name for name in args.text if name not in table[0]]
        if missing:
            raise InputError(f"--text names no column of the header: {', '.join(missing)}")
        text_columns |= {table[0].index(name) for name in args.text}
        if any(ord(c) in NOT_XML for c in args.sheet):
            raise InputError("--sheet has a control character")
        write_xlsx(workbook(table, text_columns, args.sheet), args.output)
    except (OSError, UnicodeDecodeError, csv.Error, InputError) as error:
        print(f"finance_workbook: {error}", file=sys.stderr)
        return 2
    return 0


if __name__ == "__main__":
    sys.exit(main())
