#!/usr/bin/env python3
"""Writes the character table of the OMML to TeX conversion from the Pandoc oracle.

Usage:
    python3 tools/math-parity/omml_table.py [--check]

The script puts each character of the ranges in `RANGES` in Word equations
and reads them with the declared oracle ($WEAVON_ORACLE_PANDOC):

- alone in a run, which gives the TeX of the character in a run
- between two letters in one run, which shows the space around it, or the
  braces around it
- alone in a delimiter, which shows whether the delimiter needs `\\left`
- as the base of a lower limit, which shows a large operator
- as the character of an accent, which gives the TeX of the character in an
  attribute

It writes `crates/weavon-archive/cold_tables/omml_tex.txt`. Each row has four
fields that end with a NUL character: the character, the TeX in a run, the
flags, and the TeX in an attribute when it differs from the TeX in a run.
The flags are `c` (a control sequence: a letter or a digit after it
takes a space), `s` (a space on each side), `g` (in braces), `b` (a
delimiter around it needs `\\left`) and `o` (a large operator). A character with no row
is itself in both places, with no flags.

`--check` compares the oracle with the file and exits with 1 when they differ.
"""

from __future__ import annotations

import argparse
import os
import pathlib
import re
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import omml_diff  # noqa: E402
import oracle  # noqa: E402  (omml_diff puts tools/ on the path)

ROOT = pathlib.Path(__file__).resolve().parents[2]
TABLE = ROOT / "crates/weavon-archive/cold_tables/omml_tex.txt"

RANGES = [
    (0x20, 0x7E),
    (0xA0, 0x24F),
    (0x2B0, 0x36F),
    (0x370, 0x3FF),
    (0x400, 0x45F),
    (0x2000, 0x27FF),
    (0x2900, 0x2BFF),
    (0x3000, 0x303F),
    (0xFE00, 0xFE0F),
    (0xFE30, 0xFE4F),
    (0xFF01, 0xFF5E),
    (0x1D400, 0x1D7FF),
]
# The oracle cannot read a document that holds a line or a paragraph separator.
SKIP = {0x2028, 0x2029}


def escape(text: str) -> str:
    return text.replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;").replace('"', "&quot;")


def run(text: str) -> str:
    return f'<m:r><m:t xml:space="preserve">{escape(text)}</m:t></m:r>'


def probes(char: str) -> list[str]:
    attribute = escape(char)
    return [
        run(char),
        run(f"a{char}b"),
        f"<m:d><m:e>{run(char)}</m:e></m:d>",
        f"<m:limLow><m:e>{run(char)}</m:e><m:lim>{run('a')}</m:lim></m:limLow>",
        f'<m:acc><m:accPr><m:chr m:val="{attribute}"/></m:accPr><m:e>{run("x")}</m:e></m:acc>',
    ]


def tex(block: dict) -> str:
    inlines = block["c"]
    if len(inlines) != 1 or inlines[0]["t"] != "Math":
        raise SystemExit(f"unexpected oracle block {block}")
    return inlines[0]["c"][1]


def row(char: str, outputs: list[str]) -> str | None:
    alone, between, delimited, limit, accent = outputs
    if between == f"a {alone} b":
        flags, symbol = "s", alone
    elif between == f"a{{{alone}}}b":
        flags, symbol = "g", f"{{{alone}}}"
    elif between == f"a{alone}b":
        flags, symbol = "", alone
    elif between == f"a{alone} b":
        flags, symbol = "c", alone
    else:
        raise SystemExit(f"{char!r}: unknown spacing {between!r}")
    if delimited.startswith("\\left( "):
        flags += "b"
    elif delimited.replace(" ", "") != f"({symbol})".replace(" ", ""):
        raise SystemExit(f"{char!r}: unknown delimiter output {delimited!r}")
    if limit == f"{symbol}_{{a}}":
        flags += "o"
    match = re.fullmatch(r"\\overset\{(.*)\}\{x\}", accent, re.S)
    attribute = match.group(1) if match and match.group(1) != alone else ""
    if alone == char and not flags and not attribute:
        return None
    return f"{char}\0{alone}\0{flags}\0{attribute}\0"


def build() -> str:
    pandoc = os.environ.get("WEAVON_ORACLE_PANDOC")
    oracle.checked_oracle(pandoc)
    chars = [chr(code) for low, high in RANGES for code in range(low, high + 1) if code not in SKIP]
    fragments = [probe for char in chars for probe in probes(char)]
    blocks = omml_diff.blocks([pandoc], omml_diff.docx(fragments), "the oracle")
    if len(blocks) != len(fragments):
        raise SystemExit(f"{len(fragments)} fragments gave {len(blocks)} oracle blocks")
    count = len(probes("x"))
    rows = []
    for index, char in enumerate(chars):
        outputs = [tex(block) for block in blocks[count * index : count * (index + 1)]]
        text = row(char, outputs)
        if text:
            rows.append(text)
    return "".join(rows)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    text = build()
    if args.check:
        if TABLE.read_text(encoding="utf-8") != text:
            print(f"{TABLE.relative_to(ROOT)} differs from the oracle")
            return 1
        print(f"{TABLE.relative_to(ROOT)} is equal to the oracle")
        return 0
    TABLE.write_text(text, encoding="utf-8")
    print(f"wrote {text.count(chr(0)) // 4} rows to {TABLE.relative_to(ROOT)}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
